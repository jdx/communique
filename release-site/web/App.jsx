import { useCallback, useEffect, useState } from "preact/hooks";
import { TopBar } from "./components/TopBar.jsx";
import { QueueView } from "./views/QueueView.jsx";
import { ReleaseDetailView } from "./views/ReleaseDetailView.jsx";
import { StartingPointView } from "./views/StartingPointView.jsx";
import { VettedView } from "./views/VettedView.jsx";

function safeDecode(text) {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
}

function parseRoute(pathname, search) {
  const params = new URLSearchParams(search);
  if (pathname === "/release") {
    return { kind: "release", key: params.get("key"), run: params.get("run") };
  }
  if (pathname === "/vetted") {
    const rawState = params.get("state") ?? "";
    const state = ["reviewed", "baseline", "removed"].includes(rawState) ? rawState : "all";
    return { kind: "vetted", search: params.get("search") ?? "", state };
  }
  const start = /^\/vetted\/start(?:\/(.*))?$/.exec(pathname);
  if (start) {
    const repo = (start[1] ? safeDecode(start[1]) : params.get("repository") ?? "").trim();
    return { kind: "start", repoName: repo };
  }
  return { kind: "queue" };
}

function initialTheme() {
  try {
    const saved = localStorage.getItem("release-site-theme");
    if (saved === "light" || saved === "dark") return saved;
  } catch {}
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

export function App({ config }) {
  const [route, setRoute] = useState(() => parseRoute(location.pathname, location.search));
  const [theme, setTheme] = useState(initialTheme);
  const [authBanner, setAuthBanner] = useState(false);
  const [topBar, setTopBar] = useState({
    waitingCount: null,
    polling: false,
    pollPaused: false,
    onTogglePoll: null,
    loading: false,
    onRefresh: null,
  });

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    try {
      localStorage.setItem("release-site-theme", theme);
    } catch {}
  }, [theme]);

  useEffect(() => {
    const titles = {
      queue: "Releases",
      release: "Release · Releases",
      vetted: "Vetted versions · Releases",
      start: "Starting point · Releases",
    };
    document.title = titles[route.kind] ?? "Releases";
  }, [route.kind]);

  useEffect(() => {
    const onPop = () => setRoute(parseRoute(location.pathname, location.search));
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  }, []);

  const navigate = useCallback((to, { replace = false } = {}) => {
    const url = new URL(to, location.origin);
    if (replace) history.replaceState(null, "", url.pathname + url.search);
    else history.pushState(null, "", url.pathname + url.search);
    setRoute(parseRoute(url.pathname, url.search));
    window.scrollTo(0, 0);
  }, []);

  const onAuthExpired = useCallback(() => {
    setAuthBanner(true);
    setTimeout(() => location.reload(), 600);
  }, []);

  const toggleTheme = useCallback(() => {
    setTheme((prev) => (prev === "dark" ? "light" : "dark"));
  }, []);

  return (
    <div class="app-shell">
      <TopBar
        route={route}
        navigate={navigate}
        backUrl={config.backUrl}
        waitingCount={topBar.waitingCount}
        polling={topBar.polling}
        pollPaused={topBar.pollPaused}
        onTogglePoll={topBar.onTogglePoll}
        loading={topBar.loading}
        onRefresh={topBar.onRefresh}
        theme={theme}
        onToggleTheme={toggleTheme}
      />

      {authBanner && (
        <div class="auth-banner" role="alert">
          Session expired — reloading to re-authenticate with Cloudflare Access…
        </div>
      )}

      <main class="app-main">
        {route.kind === "queue" && (
          <QueueView
            most={config.most}
            navigate={navigate}
            onTopBarSync={setTopBar}
            onAuthExpired={onAuthExpired}
          />
        )}
        {route.kind === "release" && (
          <ReleaseDetailView
            key={`${route.key ?? ""}:${route.run ?? ""}`}
            releaseKey={route.key}
            run={route.run}
            most={config.most}
            navigate={navigate}
            onTopBarSync={setTopBar}
            onAuthExpired={onAuthExpired}
          />
        )}
        {route.kind === "vetted" && (
          <VettedView
            initialSearch={route.search}
            initialState={route.state}
            navigate={navigate}
            onTopBarSync={setTopBar}
            onAuthExpired={onAuthExpired}
          />
        )}
        {route.kind === "start" && (
          <StartingPointView
            key={route.repoName}
            repoName={route.repoName}
            navigate={navigate}
            onTopBarSync={setTopBar}
            onAuthExpired={onAuthExpired}
          />
        )}
      </main>
    </div>
  );
}
