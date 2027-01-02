import { useCallback, useEffect, useRef, useState } from "preact/hooks";
import { confirmWithPasskey, fetchJson, whyNot } from "../api.js";
import { ActionDock } from "../components/ActionDock.jsx";
import { CopyPrompt } from "../components/CopyPrompt.jsx";
import { OutcomeView } from "../components/OutcomeView.jsx";
import { byLight, follow, hasRunningWork, lightOf, linkToRelease, many, reconcileSelection, relativeTime, selectionSnapshot, v } from "../utils.js";

const POLL_MS = 15_000;

function Row({ release, checked, disabled, onToggle, navigate }) {
  const { key, repository, about, waits, problem } = release;
  const light = lightOf(release);
  const path = linkToRelease(key);
  const name = `${v(repository.name)} ${v(about.name)}`;
  return (
    <li class={`row light-${light.color}`}>
      {onToggle && (
        <label class="row-check">
          <input type="checkbox" checked={checked} disabled={disabled} onChange={onToggle} aria-label={`Select ${name}`} />
        </label>
      )}
      <a class="row-main" href={path} onClick={follow(navigate, path)}>
        <span class="lamp" aria-hidden="true" />
        <span class="row-text">
          <span class="row-name">{v(repository.name)} <span class="version">{v(about.name)}</span></span>
          <span class="row-title">{light.title}<span class="muted"> · {relativeTime(Math.min(...waits.map(({ at }) => at)))}</span></span>
          {problem ? <span class="row-why">This can't be confirmed: {v(problem)}.</span> : light.text && <span class="row-why">{light.text}</span>}
        </span>
      </a>
      <CopyPrompt release={release} class="btn row-copy" onFail={() => navigate(path)} />
    </li>
  );
}

export function QueueView({ most, navigate, onTopBarSync, onAuthExpired }) {
  const [data, setData] = useState(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(null);
  const [selected, setSelected] = useState(() => new Set());
  const [busy, setBusy] = useState(false);
  const [dockStatus, setDockStatus] = useState(null);
  const [outcome, setOutcome] = useState(null);

  const snapshotRef = useRef(new Map());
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
    try {
      const next = await fetchJson("/app/releases", { signal: controller.signal });
      if (reqId !== reqIdRef.current) return;
      const before = snapshotRef.current;
      setSelected((prev) => reconcileSelection(prev, before, next.releases));
      snapshotRef.current = selectionSnapshot(next.releases);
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
  }, [onAuthExpired]);

  useEffect(() => {
    load();
    return () => {
      abortRef.current?.abort();
      inFlightRef.current = false;
      reqIdRef.current++;
    };
  }, [load]);

  useEffect(() => onTopBarSync({ loading, onRefresh: () => load() }), [loading, load, onTopBarSync]);

  const running = Boolean(data?.releases.some(hasRunningWork));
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

  if (outcome) {
    return (
      <OutcomeView
        action={outcome.action}
        outcomes={outcome.outcomes}
        onBack={() => {
          setOutcome(null);
          setData(null);
          load();
        }}
      />
    );
  }

  if (!data) {
    return (
      <div class="page page-empty">
        {error ? (
          <>
            <h1>The releases can't be shown now</h1>
            <p class="muted">{v(error)}.</p>
            <div class="action-row"><button type="button" class="btn btn-strong" onClick={() => load()}>Try again</button></div>
          </>
        ) : (
          <>
            <div class="spinner" aria-hidden="true" />
            <p class="muted">Reading waiting releases from GitHub…</p>
          </>
        )}
      </div>
    );
  }

  const releases = byLight(data.releases);
  const several = releases.length > 1;
  const targets = several ? releases.filter(({ key }) => selected.has(key)) : [];

  const toggle = (key) => {
    setDockStatus(null);
    setSelected((prev) => {
      const next = new Set(prev);
      if (!next.delete(key)) next.add(key);
      return next;
    });
  };

  const handleAction = async (action) => {
    if (busy || !targets.length) return;
    setBusy(true);
    setDockStatus({ text: "Asking the site…", bad: false });
    try {
      const { outcomes } = await confirmWithPasskey(
        { action, page: data.page, releases: targets.map(({ key }) => key) },
        (text) => setDockStatus({ text, bad: false }),
      );
      setOutcome({ action, outcomes });
      setSelected(new Set());
      setDockStatus(null);
      window.scrollTo(0, 0);
    } catch (err) {
      if (err.authExpired) return onAuthExpired();
      setDockStatus({ text: whyNot(err), bad: true });
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <div class={`page${targets.length ? " page-with-dock" : ""}`}>
        <h1>{releases.length ? `${many(releases.length, "release")} ${releases.length === 1 ? "waits" : "wait"} for you` : "Nothing waits for you"}</h1>

        {error && <p class="notice notice-bad" role="status">The last refresh failed: {v(error)}.</p>}
        {data.failed.map(({ name, why }, i) => (
          <p key={i} class="notice notice-warn">Something may be missing here. {v(name)}: {v(why)}</p>
        ))}

        {releases.length > 0 && (
          <ul class="rows">
            {releases.map((release) => (
              <Row
                key={release.key}
                release={release}
                checked={selected.has(release.key)}
                disabled={busy}
                onToggle={several ? () => toggle(release.key) : null}
                navigate={navigate}
              />
            ))}
          </ul>
        )}

        {data.confirmed.length > 0 && (
          <section class="confirmed">
            <h2 class="eyebrow">Confirmed in the last 24 hours</h2>
            <ul>
              {data.confirmed.map(({ repository, about, at }) => {
                const path = linkToRelease(JSON.stringify([repository.id, about.commit, about.name, about.program, about.only]));
                return (
                  <li key={path}>
                    <a href={path} onClick={follow(navigate, path)}>{v(repository.name)} {v(about.name)}</a>
                    <span class="muted"> {relativeTime(at)}</span>
                  </li>
                );
              })}
            </ul>
          </section>
        )}
      </div>

      {targets.length > 0 && (
        <ActionDock releases={targets} most={most} busy={busy} status={dockStatus} onAction={handleAction} onClear={() => setSelected(new Set())} />
      )}
    </>
  );
}
