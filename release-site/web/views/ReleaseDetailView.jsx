import { useCallback, useEffect, useRef, useState } from "preact/hooks";
import { confirmWithPasskey, fetchJson, whyNot } from "../api.js";
import { ActionDock } from "../components/ActionDock.jsx";
import { OutcomeView } from "../components/OutcomeView.jsx";
import { ReleaseCard } from "../components/ReleaseCard.jsx";
import { ArrowLeftIcon } from "../icons.jsx";
import { follow, hasRunningWork, v } from "../utils.js";

const POLL_MS = 15_000;

export function ReleaseDetailView({ releaseKey, run, most, navigate, onTopBarSync, onAuthExpired }) {
  const [data, setData] = useState(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(null);
  const [busy, setBusy] = useState(false);
  const [dockStatus, setDockStatus] = useState(null);
  const [outcome, setOutcome] = useState(null);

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

  useEffect(() => onTopBarSync({ waitingCount: null, loading, onRefresh: () => load() }), [loading, load, onTopBarSync]);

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
      <div class="boot-shell">
        <div class="boot-card">
          {error ? (
            <>
              <p class="boot-title">This release can't be shown now</p>
              <p class="boot-note">{v(error)}.</p>
              <div class="action-row">
                <button type="button" class="btn btn-primary" onClick={() => load()}>Try again</button>
                <button type="button" class="btn" onClick={() => navigate("/")}>All releases</button>
              </div>
            </>
          ) : (
            <>
              <div class="spinner" aria-hidden="true" />
              <p class="boot-title">Reading this release from GitHub…</p>
            </>
          )}
        </div>
      </div>
    );
  }

  const { release, failed } = data;
  const canAct = release.waits.length > 0 || release.active;

  return (
    <>
      <div class="page-release">
        <a class="back-btn" href="/" onClick={follow(navigate, "/")}><ArrowLeftIcon size={14} />All releases</a>
        {error && <p class="banner banner-bad" role="status">The last refresh failed: {v(error)}.</p>}
        {failed.map(({ name, why }, i) => (
          <p key={i} class="banner banner-warn">Something may be missing here. {v(name)}: {v(why)}</p>
        ))}
        <ReleaseCard release={release} navigate={navigate} />
      </div>

      {canAct && <ActionDock releases={[release]} most={most} busy={busy} status={dockStatus} onAction={handleAction} />}
    </>
  );
}
