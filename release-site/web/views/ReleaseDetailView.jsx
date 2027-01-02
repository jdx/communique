import { useCallback, useEffect, useRef, useState } from "preact/hooks";
import { confirmWithPasskey, fetchJson, whyNot } from "../api.js";
import { ActionDock } from "../components/ActionDock.jsx";
import { CopyPrompt } from "../components/CopyPrompt.jsx";
import { Notes } from "../components/Notes.jsx";
import { OutcomeView } from "../components/OutcomeView.jsx";
import { ArrowLeftIcon } from "../icons.jsx";
import { promptFor } from "../prompt.js";
import { GITHUB, canBeginStartingPoint, follow, hasRunningWork, lightOf, linkToStart, notices, shortSha, v } from "../utils.js";

const POLL_MS = 15_000;

function Facts({ release, navigate }) {
  const { repository, about, found, waits } = release;
  const repo = GITHUB + repository.name;
  const runs = [...new Set(waits.map(({ run }) => run))];
  return (
    <p class="facts">
      <a class="mono" href={`${repo}/commit/${about.commit}`} target="_blank" rel="noreferrer">{shortSha(about.commit)}</a>
      {found?.base && (
        <a href={`${repo}/compare/${found.base.commit}...${about.commit}`} target="_blank" rel="noreferrer">
          Changes since {v(found.base.name)}
        </a>
      )}
      {runs.map((run) => (
        <a key={run} href={`${repo}/actions/runs/${run}`} target="_blank" rel="noreferrer">
          {runs.length > 1 ? `Waiting run ${run}` : "Waiting run"}
        </a>
      ))}
      {canBeginStartingPoint(release) && (
        <a href={linkToStart(repository.name)} onClick={follow(navigate, linkToStart(repository.name))}>Add a starting point</a>
      )}
    </p>
  );
}

export function ReleaseDetailView({ releaseKey, run, most, navigate, onTopBarSync, onAuthExpired }) {
  const [data, setData] = useState(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(null);
  const [busy, setBusy] = useState(false);
  const [dockStatus, setDockStatus] = useState(null);
  const [outcome, setOutcome] = useState(null);
  const [promptOpen, setPromptOpen] = useState(false);

  const reqIdRef = useRef(0);
  const abortRef = useRef(null);
  const inFlightRef = useRef(false);

  const load = useCallback(async ({ skipIfBusy = false } = {}) => {
    if (skipIfBusy && inFlightRef.current) return;
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    const reqId = ++reqIdRef.current;
    inFlightRef.current = true;
    setLoading(true);

    const params = new URLSearchParams();
    if (releaseKey !== null) params.set("key", releaseKey);
    if (run !== null) params.set("run", run);
    try {
      const next = await fetchJson("/app/release?" + params.toString(), { signal: controller.signal });
      if (reqId !== reqIdRef.current) return;
      setData(next);
      setError(null);
    } catch (err) {
      if (err.name === "AbortError" || reqId !== reqIdRef.current) return;
      if (err.authExpired) return onAuthExpired();
      setError(err.message || "the site didn't answer");
    } finally {
      if (reqId === reqIdRef.current) {
        inFlightRef.current = false;
        setLoading(false);
      }
    }
  }, [releaseKey, run, onAuthExpired]);

  useEffect(() => {
    load();
    return () => {
      abortRef.current?.abort();
      inFlightRef.current = false;
      reqIdRef.current++;
    };
  }, [load]);

  useEffect(() => onTopBarSync({ loading, onRefresh: () => load() }), [loading, load, onTopBarSync]);

  const running = hasRunningWork(data?.release);
  useEffect(() => {
    if (!running || busy || outcome) return;
    const look = () => {
      if (!document.hidden) load({ skipIfBusy: true });
    };
    const timer = setInterval(look, POLL_MS);
    document.addEventListener("visibilitychange", look);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", look);
    };
  }, [running, busy, outcome, load]);

  const handleAction = async (action) => {
    if (!data || busy) return;
    setBusy(true);
    setDockStatus({ text: "Asking the site…", bad: false });
    try {
      const { outcomes } = await confirmWithPasskey(
        { action, page: data.page, releases: [data.release.key] },
        (text) => setDockStatus({ text, bad: false }),
      );
      setOutcome({ action, outcomes });
      window.scrollTo(0, 0);
    } catch (err) {
      if (err.authExpired) return onAuthExpired();
      setDockStatus({ text: whyNot(err), bad: true });
    } finally {
      setBusy(false);
    }
  };

  if (outcome) return <OutcomeView action={outcome.action} outcomes={outcome.outcomes} onBack={() => navigate("/")} />;

  if (!data) {
    return (
      <div class="page page-empty">
        {error ? (
          <>
            <h1>This release can't be shown now</h1>
            <p class="muted">{v(error)}.</p>
            <div class="action-row">
              <button type="button" class="btn btn-strong" onClick={() => load()}>Try again</button>
              <button type="button" class="btn" onClick={() => navigate("/")}>All releases</button>
            </div>
          </>
        ) : (
          <>
            <div class="spinner" aria-hidden="true" />
            <p class="muted">Reading this release from GitHub…</p>
          </>
        )}
      </div>
    );
  }

  const { release, failed } = data;
  const { repository, about, waits, active } = release;
  const light = lightOf(release);
  const canAct = waits.length > 0 || active;

  return (
    <>
      <div class={`page${canAct ? " page-with-dock" : ""}`}>
        <a class="back" href="/" onClick={follow(navigate, "/")}><ArrowLeftIcon size={15} />All releases</a>
        <h1 class="release-title">
          {v(repository.name)} <span class="version">{v(about.name)}</span>
        </h1>

        {error && <p class="notice notice-bad" role="status">The last refresh failed: {v(error)}.</p>}
        {failed.map(({ name, why }, i) => (
          <p key={i} class="notice notice-warn">Something may be missing here. {v(name)}: {v(why)}</p>
        ))}
        {notices(release).map(({ tone, text }) => <p key={text} class={`notice notice-${tone}`}>{text}</p>)}

        <section class={`verdict light-${light.color}`} aria-label="Verdict">
          <span class="lamp" aria-hidden="true" />
          <div>
            <h2>{light.title}</h2>
            {light.text && <p class="verdict-text">{light.text}</p>}
            {light.source && <p class="verdict-source">{light.source}.</p>}
          </div>
        </section>

        <div class="prompt">
          <CopyPrompt release={release} class="btn btn-primary btn-large" label="Copy prompt for your agent" onFail={() => setPromptOpen(true)} />
          <button type="button" class="btn btn-ghost" aria-expanded={promptOpen} onClick={() => setPromptOpen((open) => !open)}>
            {promptOpen ? "Hide prompt" : "Show prompt"}
          </button>
          {promptOpen && <pre class="prompt-text" tabIndex={0}>{promptFor(release)}</pre>}
        </div>

        <Notes notes={release.notes} />
        <Facts release={release} navigate={navigate} />
      </div>

      {canAct && <ActionDock releases={[release]} most={most} busy={busy} status={dockStatus} onAction={handleAction} />}
    </>
  );
}
