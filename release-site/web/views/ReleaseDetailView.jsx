import { useCallback, useEffect, useRef, useState } from "preact/hooks";
import { confirmWithPasskey, fetchJson, whyNot } from "../api.js";
import { ActionDock } from "../components/ActionDock.jsx";
import { OutcomeView } from "../components/OutcomeView.jsx";
import { ReleaseInspector } from "../components/ReleaseInspector.jsx";
import { AlertTriangleIcon } from "../icons.jsx";
import { hasRunningWork, v } from "../utils.js";

const POLL_MS = 15_000;

export function ReleaseDetailView({ releaseKey, run, most, navigate, onTopBarSync, onAuthExpired }) {
  const [data, setData] = useState(null);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState(null);
  const [refreshError, setRefreshError] = useState(null);
  const [busy, setBusy] = useState(false);
  const [dockStatus, setDockStatus] = useState(null);
  const [outcome, setOutcome] = useState(null);
  const [pollPaused, setPollPaused] = useState(false);

  const reqIdRef = useRef(0);
  const abortRef = useRef(null);
  const inFlightRef = useRef(false);

  const load = useCallback(async (background = false, { skipIfBusy = false } = {}) => {
    if (skipIfBusy && inFlightRef.current) return;
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    const reqId = ++reqIdRef.current;
    inFlightRef.current = true;

    if (background) setRefreshing(true);
    else setLoading(true);
    if (!background) setError(null);

    const params = new URLSearchParams();
    if (releaseKey !== null) params.set("key", releaseKey);
    if (run !== null) params.set("run", run);
    try {
      const next = await fetchJson("/app/release?" + params.toString(), { signal: controller.signal });
      if (reqId !== reqIdRef.current) return;
      setData(next);
      setError(null);
      setRefreshError(null);
    } catch (err) {
      if (err.name === "AbortError" || reqId !== reqIdRef.current) return;
      if (err.authExpired) return onAuthExpired();
      if (!background) setError(err.message || "Could not load this release");
      else setRefreshError(err.message || "Could not refresh this release");
    } finally {
      if (reqId === reqIdRef.current) {
        inFlightRef.current = false;
        setLoading(false);
        setRefreshing(false);
      }
    }
  }, [releaseKey, run, onAuthExpired]);

  useEffect(() => {
    setData(null);
    setError(null);
    setRefreshError(null);
    setOutcome(null);
    setDockStatus(null);
    load(false);
    return () => {
      abortRef.current?.abort();
      inFlightRef.current = false;
      reqIdRef.current++;
    };
  }, [load]);

  const running = hasRunningWork(data?.release);

  useEffect(() => {
    onTopBarSync({
      waitingCount: null,
      polling: running && !outcome,
      pollPaused,
      onTogglePoll: () => setPollPaused((p) => !p),
      loading: loading || refreshing,
      onRefresh: () => load(Boolean(data)),
    });
  }, [data, running, outcome, pollPaused, loading, refreshing, load, onTopBarSync]);

  useEffect(() => {
    if (!running || pollPaused || busy || outcome) return;
    const timer = setInterval(() => {
      if (!document.hidden) load(true, { skipIfBusy: true });
    }, POLL_MS);
    const onVis = () => {
      if (!document.hidden) load(true, { skipIfBusy: true });
    };
    document.addEventListener("visibilitychange", onVis);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", onVis);
    };
  }, [running, pollPaused, busy, outcome, load]);

  const handleAction = async (action) => {
    if (!data || busy) return;
    setBusy(true);
    setDockStatus({ text: "Preparing passkey request…", bad: false });
    try {
      const { outcomes } = await confirmWithPasskey(
        { action, page: data.page, releases: [data.release.key] },
        (text) => setDockStatus({ text, bad: false }),
      );
      setOutcome({ action, outcomes });
      setDockStatus(null);
      window.scrollTo(0, 0);
    } catch (err) {
      if (err.authExpired) return onAuthExpired();
      setDockStatus({ text: whyNot(err), bad: true });
    } finally {
      setBusy(false);
    }
  };

  if (outcome) {
    return (
      <OutcomeView
        action={outcome.action}
        outcomes={outcome.outcomes}
        onBack={() => navigate("/")}
      />
    );
  }

  if (loading && !data) {
    return (
      <div class="boot-shell">
        <div class="boot-card">
          <div class="spinner" aria-hidden="true" />
          <p class="boot-title">Reading this release from GitHub…</p>
          <p class="boot-note">Verifying commits, diffs, dependencies, and review status directly from GitHub.</p>
        </div>
      </div>
    );
  }

  if (error && !data) {
    return (
      <div class="page-narrow">
        <div class="card error-card">
          <span class="badge badge-bad">Unavailable</span>
          <h1>This release can't be shown now</h1>
          <p>{v(error)}.</p>
          <p class="muted small">Nothing can be confirmed from here. Any releases you already confirmed remain active.</p>
          <div class="action-row">
            <button type="button" class="btn btn-primary" onClick={() => load(false)}>Try again</button>
            <button type="button" class="btn btn-subtle" onClick={() => navigate("/")}>Back to queue</button>
          </div>
        </div>
      </div>
    );
  }

  const { release, failed } = data;
  const canAct = release.waits.length > 0 || release.active;

  return (
    <div class="workspace-wrap">
      <div class="page-wide">
        {refreshError && (
          <div class="banner banner-bad" role="status">
            <AlertTriangleIcon size={16} />
            <div>
              <strong>Refresh failed</strong>
              <p>{v(refreshError)}.</p>
              <button type="button" class="link-btn" onClick={() => load(true)}>Try again</button>
            </div>
          </div>
        )}

        <ReleaseInspector
          release={release}
          failed={failed}
          standalone
          onBack={() => navigate("/")}
          onRefresh={() => load(true)}
          refreshing={refreshing}
          navigate={navigate}
        />
      </div>

      {canAct && (
        <ActionDock
          mode="single"
          selectedReleases={[release]}
          totalCount={1}
          readyCount={release.closely || release.problem ? 0 : 1}
          most={most}
          busy={busy}
          status={dockStatus}
          onAction={handleAction}
        />
      )}
    </div>
  );
}
