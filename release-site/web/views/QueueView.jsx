import { useCallback, useEffect, useRef, useState } from "preact/hooks";
import { confirmWithPasskey, fetchJson, whyNot } from "../api.js";
import { ActionDock } from "../components/ActionDock.jsx";
import { OutcomeView } from "../components/OutcomeView.jsx";
import { ReleaseCard, RepoName } from "../components/ReleaseCard.jsx";
import { CheckCircleIcon } from "../icons.jsx";
import { byLight, follow, hasRunningWork, lightOf, linkToRelease, many, reconcileSelection, relativeTime, selectionSnapshot, v } from "../utils.js";

const POLL_MS = 15_000;
// Nothing is open until the owner chooses again.
const NONE = "";
const WIDE = "(min-width: 1024px)";

/** Whether there is room for a release next to the list. */
function useWide() {
  const [wide, setWide] = useState(() => window.matchMedia(WIDE).matches);
  useEffect(() => {
    const query = window.matchMedia(WIDE);
    const look = () => setWide(query.matches);
    query.addEventListener("change", look);
    return () => query.removeEventListener("change", look);
  }, []);
  return wide;
}

function QueueItem({ release, open, checked, disabled, onToggle, onOpen }) {
  const { key, repository, about, waits, problem } = release;
  const light = lightOf(release);
  const why = problem ? `This can't be confirmed: ${v(problem)}.` : light.text;
  return (
    <li class={`queue-item light-${light.color}${open ? " active" : ""}${onToggle ? "" : " no-check"}`}>
      {onToggle && (
        <label class="check-hit">
          <input
            type="checkbox"
            checked={checked}
            disabled={disabled}
            onChange={onToggle}
            aria-label={`Select ${v(repository.name)} ${v(about.name)}`}
          />
        </label>
      )}
      <a class="queue-item-body" href={linkToRelease(key)} aria-current={open ? "true" : undefined} onClick={onOpen}>
        <span class="queue-item-top">
          <RepoName name={repository.name} class="queue-item-name" />
          <span class="version-chip version-chip-sm">{v(about.name)}</span>
        </span>
        <span class="queue-item-light"><span class="lamp" aria-hidden="true" />{light.title}</span>
        {why && <span class="queue-item-why">{why}</span>}
        <span class="queue-item-meta">Started waiting {relativeTime(Math.min(...waits.map(({ at }) => at)))}</span>
      </a>
    </li>
  );
}

export function QueueView({ most, navigate, onTopBarSync, onAuthExpired }) {
  const wide = useWide();
  const [data, setData] = useState(null);
  const [openKey, setOpenKey] = useState(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(null);
  const [selected, setSelected] = useState(() => new Set());
  const [busy, setBusy] = useState(false);
  const [dockStatus, setDockStatus] = useState(null);
  const [outcome, setOutcome] = useState(null);

  const snapshotRef = useRef(new Map());
  const selectedRef = useRef(selected);
  const reqIdRef = useRef(0);
  const abortRef = useRef(null);
  const inFlightRef = useRef(false);

  const select = useCallback((keys) => {
    selectedRef.current = keys;
    setSelected(keys);
  }, []);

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
      const kept = reconcileSelection(selectedRef.current, snapshotRef.current, next.releases);
      // Without this, the buttons would turn to the open release once nothing is selected any more.
      if (selectedRef.current.size && !kept.size) setOpenKey(NONE);
      select(kept);
      snapshotRef.current = selectionSnapshot(next.releases);
      setData(next);
      // Stays with this release, so that a refresh never puts another one above the buttons.
      setOpenKey((key) => key ?? byLight(next.releases)[0]?.key ?? null);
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
  }, [onAuthExpired, select]);

  useEffect(() => {
    load();
    return () => {
      abortRef.current?.abort();
      inFlightRef.current = false;
      reqIdRef.current++;
    };
  }, [load]);

  const waitingCount = data?.releases.length ?? null;
  useEffect(() => onTopBarSync({ waitingCount, loading, onRefresh: () => load() }), [waitingCount, loading, load, onTopBarSync]);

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
          setOpenKey(null);
          load();
        }}
      />
    );
  }

  if (!data) {
    return (
      <div class="boot-shell">
        <div class="boot-card">
          {error ? (
            <>
              <p class="boot-title">The releases can't be shown now</p>
              <p class="boot-note">{v(error)}.</p>
              <button type="button" class="btn btn-primary" onClick={() => load()}>Try again</button>
            </>
          ) : (
            <>
              <div class="spinner" aria-hidden="true" />
              <p class="boot-title">Reading waiting releases from GitHub…</p>
            </>
          )}
        </div>
      </div>
    );
  }

  const releases = byLight(data.releases);
  const several = releases.length > 1;
  const shown = wide ? releases.find(({ key }) => key === openKey) ?? null : null;
  const picked = several ? releases.filter(({ key }) => selected.has(key)) : [];
  const targets = picked.length ? picked : shown ? [shown] : [];

  const open = (key) => follow(() => {
    // A decision that is on its way belongs to what is open now.
    if (busy) return;
    if (!wide) return navigate(linkToRelease(key));
    setDockStatus(null);
    setOpenKey(key);
  });

  const toggle = (key) => {
    setDockStatus(null);
    // A refresh can have dropped some that are still ticked on the page.
    const next = new Set(selectedRef.current);
    if (!next.delete(key)) next.add(key);
    select(next);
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
      select(new Set());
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
      <div class={`workspace${releases.length && wide ? "" : " workspace-empty"}`}>
        <section class="queue-pane" aria-label="Waiting releases">
          <div class="queue-head">
            <h1>{releases.length ? many(releases.length, "waiting release") : "Releases"}</h1>
          </div>

          {error && <p class="banner banner-bad" role="status">The last refresh failed: {v(error)}.</p>}
          {data.failed.map(({ name, why }, i) => (
            <p key={i} class="banner banner-warn">Something may be missing here. {v(name)}: {v(why)}</p>
          ))}

          {releases.length > 0 ? (
            <ul class="queue-list">
              {releases.map((release) => (
                <QueueItem
                  key={release.key}
                  release={release}
                  open={release === shown}
                  checked={selected.has(release.key)}
                  disabled={busy}
                  onToggle={several ? () => toggle(release.key) : null}
                  onOpen={open(release.key)}
                />
              ))}
            </ul>
          ) : (
            <div class="card empty-queue-card">
              <CheckCircleIcon size={26} />
              <strong>Nothing waits for you</strong>
            </div>
          )}

          {data.confirmed.length > 0 && (
            <section class="sidebar-fold">
              <h2 class="section-title">Confirmed in the last 24 hours</h2>
              <ul class="confirmed-list">
                {data.confirmed.map(({ repository, about, at }) => {
                  const path = linkToRelease(JSON.stringify([repository.id, about.commit, about.name, about.program, about.only]));
                  return (
                    <li key={path}>
                      <a class="confirmed-link" href={path} onClick={follow(navigate, path)}>
                        <span class="queue-item-top">
                          <RepoName name={repository.name} />
                          <span class="version-chip version-chip-sm">{v(about.name)}</span>
                        </span>
                        <span class="muted xs">{relativeTime(at)}</span>
                      </a>
                    </li>
                  );
                })}
              </ul>
            </section>
          )}
        </section>

        {wide && releases.length > 0 && (
          <div class="detail-pane">
            {shown
              ? <ReleaseCard key={shown.key} release={shown} navigate={navigate} />
              : <p class="inspector-empty">What you had open or selected has changed. Choose a release again.</p>}
          </div>
        )}
      </div>

      {targets.length > 0 && (
        <ActionDock
          releases={targets}
          most={most}
          busy={busy}
          status={dockStatus}
          onAction={handleAction}
          onClear={picked.length ? () => select(new Set()) : null}
        />
      )}
    </>
  );
}
