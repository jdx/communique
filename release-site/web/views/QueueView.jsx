import { useCallback, useEffect, useMemo, useRef, useState } from "preact/hooks";
import { confirmWithPasskey, fetchJson, whyNot } from "../api.js";
import { ActionDock } from "../components/ActionDock.jsx";
import { OutcomeView } from "../components/OutcomeView.jsx";
import { ReleaseInspector } from "../components/ReleaseInspector.jsx";
import { AlertTriangleIcon, CheckCircleIcon, ChevronIcon, SearchIcon } from "../icons.jsx";
import {
  formatTime,
  hasRunningWork,
  initialSelection,
  linkToRelease,
  many,
  queueSignals,
  reconcileQueueState,
  relativeTime,
  resolveActionTargets,
  selectionSnapshot,
  shortSha,
  splitRepo,
  v,
} from "../utils.js";

const POLL_MS = 15_000;

function QueueItem({ release, active, checked, showCheckbox, isDesktop, disabled, onToggleCheck, onInspect, navigate }) {
  const { owner, repo } = splitRepo(release.repository.name);
  const signals = useMemo(() => queueSignals(release), [release]);
  const oldestWait = release.waits.length ? Math.min(...release.waits.map((w) => w.at)) : null;

  const handleCardClick = (event) => {
    if (disabled || event.target.closest("input, label.check-hit, a")) return;
    if (!isDesktop) {
      navigate(linkToRelease(release.key));
    } else {
      onInspect(release.key);
    }
  };

  return (
    <li
      class={`queue-item${showCheckbox ? "" : " no-check"}${active ? " active" : ""}${release.closely ? " closely" : " calm"}${release.problem ? " blocked" : ""}`}
      onClick={handleCardClick}
    >
      {showCheckbox && (
        <label
          class="check-hit"
          title="Select for batch action"
          aria-label={`Select ${v(release.repository.name)} ${v(release.about.name)} for batch action`}
        >
          <input
            type="checkbox"
            checked={checked}
            disabled={disabled}
            onChange={() => onToggleCheck(release.key)}
          />
        </label>
      )}
      <div class="queue-item-body">
        <div class="queue-item-top">
          <a
            class="queue-item-name"
            href={linkToRelease(release.key)}
            onClick={(e) => {
              if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
              e.preventDefault();
              if (disabled) return;
              if (!isDesktop) navigate(linkToRelease(release.key));
              else onInspect(release.key);
            }}
          >
            <span class="repo-owner">{owner}</span>
            <span class="repo-name">{repo}</span>
          </a>
          <span class="version-chip version-chip-sm">{v(release.about.name)}</span>
        </div>

        <div class="signal-row">
          {signals.map((sig, i) => (
            <span key={i} class={`badge badge-${sig.tone}`}>{sig.label}</span>
          ))}
        </div>

        <div class="queue-item-meta">
          <span class="mono">{shortSha(release.about.commit)}</span>
          {oldestWait !== null && (
            <span title={formatTime(oldestWait)}>waits {relativeTime(oldestWait)}</span>
          )}
          {release.waits.length > 1 && <span>{release.waits.length} jobs</span>}
        </div>
      </div>
    </li>
  );
}

export function QueueView({ most, navigate, onTopBarSync, onAuthExpired }) {
  const [data, setData] = useState(null);
  const [loading, setLoading] = useState(true);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState(null);
  const [refreshError, setRefreshError] = useState(null);
  const [queueState, setQueueState] = useState(() => ({
    initialized: false,
    activeKey: null,
    selected: new Set(),
    requirePick: false,
  }));
  const [filterText, setFilterText] = useState("");
  const [filterMode, setFilterMode] = useState("all"); // all | closely | ready | running
  const [repoFilter, setRepoFilter] = useState("");
  const [showConfirmed, setShowConfirmed] = useState(false);
  const [showRepos, setShowRepos] = useState(false);
  const [busy, setBusy] = useState(false);
  const [dockStatus, setDockStatus] = useState(null);
  const [outcome, setOutcome] = useState(null);
  const [pollPaused, setPollPaused] = useState(false);
  const [isDesktop, setIsDesktop] = useState(() =>
    typeof window !== "undefined" && typeof window.matchMedia === "function"
      ? window.matchMedia("(min-width: 1024px)").matches
      : true,
  );

  const prevSnapshotRef = useRef(new Map());
  const isDesktopRef = useRef(isDesktop);
  isDesktopRef.current = isDesktop;
  const reqIdRef = useRef(0);
  const abortRef = useRef(null);
  const inFlightRef = useRef(false);

  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return;
    const mq = window.matchMedia("(min-width: 1024px)");
    const onChange = (e) => setIsDesktop(e.matches);
    setIsDesktop(mq.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);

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

    try {
      const next = await fetchJson("/app/releases", { signal: controller.signal });
      if (reqId !== reqIdRef.current) return;
      setData(next);
      setError(null);
      setRefreshError(null);
      const prevSnapshot = prevSnapshotRef.current;
      const hasInspector = isDesktopRef.current;
      setQueueState((prev) => reconcileQueueState(prev, prevSnapshot, next.releases, { hasInspector }));
      prevSnapshotRef.current = selectionSnapshot(next.releases);
    } catch (err) {
      if (err.name === "AbortError" || reqId !== reqIdRef.current) return;
      if (err.authExpired) return onAuthExpired();
      if (!background) setError(err.message || "Could not load releases");
      else setRefreshError(err.message || "Could not refresh releases");
    } finally {
      if (reqId === reqIdRef.current) {
        inFlightRef.current = false;
        setLoading(false);
        setRefreshing(false);
      }
    }
  }, [onAuthExpired]);

  useEffect(() => {
    load(false);
    return () => {
      abortRef.current?.abort();
      inFlightRef.current = false;
      reqIdRef.current++;
    };
  }, [load]);

  const anyRunning = useMemo(
    () => Boolean(data?.releases?.some(hasRunningWork)),
    [data],
  );

  // Sync topbar controls
  useEffect(() => {
    onTopBarSync({
      waitingCount: data?.releases?.length ?? 0,
      polling: anyRunning && !outcome,
      pollPaused,
      onTogglePoll: () => setPollPaused((p) => !p),
      loading: loading || refreshing,
      onRefresh: () => load(Boolean(data)),
    });
  }, [data, anyRunning, outcome, pollPaused, loading, refreshing, load, onTopBarSync]);

  // Auto-poll while reviews or release notes are running (skips if a request is already in flight).
  useEffect(() => {
    if (!anyRunning || pollPaused || busy || outcome) return;
    const tick = () => {
      if (!document.hidden) load(true, { skipIfBusy: true });
    };
    const timer = setInterval(tick, POLL_MS);
    const onVis = () => {
      if (!document.hidden) load(true, { skipIfBusy: true });
    };
    document.addEventListener("visibilitychange", onVis);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", onVis);
    };
  }, [anyRunning, pollPaused, busy, outcome, load]);

  const toggleCheck = (key) => {
    if (busy) return;
    setDockStatus(null);
    setQueueState((prev) => {
      const next = new Set(prev.selected);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return { ...prev, selected: next, requirePick: false };
    });
  };

  const releases = data?.releases ?? [];
  const look = useMemo(() => releases.filter((r) => r.closely), [releases]);
  const ready = useMemo(() => releases.filter((r) => !r.closely), [releases]);

  const q = filterText.trim().toLowerCase();
  const filterActive = q !== "" || filterMode !== "all";
  const matchesFilter = (r) => {
    if (filterMode === "closely" && !r.closely) return false;
    if (filterMode === "ready" && r.closely) return false;
    if (filterMode === "running" && !hasRunningWork(r)) return false;
    if (!q) return true;
    return r.repository.name.toLowerCase().includes(q) ||
      r.about.name.toLowerCase().includes(q) ||
      r.about.commit.toLowerCase().startsWith(q);
  };

  const { activeKey, selected, requirePick } = queueState;
  const filteredLook = look.filter(matchesFilter);
  const filteredReady = ready.filter(matchesFilter);
  const visibleKeys = new Set([...filteredLook, ...filteredReady].map((r) => r.key));
  const allowBatch = releases.length > 1;
  const target = resolveActionTargets(releases, selected, activeKey, {
    hasInspector: isDesktop,
    requirePick,
  });
  const targetReleases = target.releases;
  const hiddenSelectedCount = target.mode === "batch" && filterActive
    ? targetReleases.filter((r) => !visibleKeys.has(r.key)).length
    : 0;
  const activeRelease = releases.find((r) => r.key === activeKey) ?? null;

  const inspectRelease = (key) => {
    if (busy) return;
    setDockStatus(null);
    setQueueState((prev) => ({ ...prev, activeKey: key, requirePick: false }));
  };

  const selectReady = () => {
    if (busy) return;
    setDockStatus(null);
    setQueueState((prev) => ({
      ...prev,
      selected: initialSelection(ready, most),
      requirePick: false,
    }));
  };

  const clearSelection = () => {
    if (busy) return;
    setDockStatus(null);
    setQueueState((prev) => ({ ...prev, selected: new Set(), requirePick: false }));
  };

  const handleAction = async (action) => {
    if (!data || busy || targetReleases.length === 0) return;
    setBusy(true);
    setDockStatus({ text: "Preparing passkey request…", bad: false });
    try {
      const { outcomes } = await confirmWithPasskey(
        { action, page: data.page, releases: targetReleases.map((r) => r.key) },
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
        onBack={() => {
          setOutcome(null);
          setQueueState({ initialized: false, activeKey: null, selected: new Set(), requirePick: false });
          load(false);
        }}
      />
    );
  }

  if (loading && !data) {
    return (
      <div class="boot-shell">
        <div class="boot-card">
          <div class="spinner" aria-hidden="true" />
          <p class="boot-title">Reading waiting releases from GitHub…</p>
          <p class="boot-note">This site verifies every waiting run directly against GitHub, so it takes a few seconds.</p>
        </div>
      </div>
    );
  }

  if (error && !data) {
    return (
      <div class="page-narrow">
        <div class="card error-card">
          <span class="badge badge-bad">Load failed</span>
          <h1>This can't be shown now</h1>
          <p>{v(error)}.</p>
          <p class="muted small">Nothing can be confirmed from here. Any releases you already confirmed remain active.</p>
          <div class="action-row">
            <button type="button" class="btn btn-primary" onClick={() => load(false)}>Try again</button>
          </div>
        </div>
      </div>
    );
  }

  const confirmed = data.confirmed ?? [];
  const repositories = data.repositories ?? [];
  const failed = data.failed ?? [];
  const filteredRepos = repoFilter.trim()
    ? repositories.filter((name) => name.toLowerCase().includes(repoFilter.trim().toLowerCase()))
    : repositories;

  const go = (path) => (event) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return;
    event.preventDefault();
    navigate(path);
  };

  return (
    <div class="workspace-wrap">
      <div class={`workspace${releases.length === 0 ? " workspace-empty" : ""}`}>
        {/* Left Queue Column */}
        <aside class="queue-pane" aria-label="Release queue">
          <div class="queue-head">
            <h1>
              {releases.length
                ? many(releases.length, "waiting release")
                : "All clear"}
            </h1>
            <p class="muted small">
              {releases.length
                ? `${look.length} look closely · ${ready.length} ready`
                : "No release jobs are waiting for confirmation."}
            </p>
          </div>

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

          {failed.length > 0 && (
            <div class="banner banner-warn" role="status">
              <AlertTriangleIcon size={16} />
              <div>
                <strong>Something may be missing</strong>
                {failed.map(({ name, why }, i) => <p key={i}>{v(name)}: {v(why)}</p>)}
                <button type="button" class="link-btn" onClick={() => load(true)}>Retry refresh</button>
              </div>
            </div>
          )}

          {(releases.length > 1 || filterActive) && (
            <div class="queue-controls">
              <div class="search-wrap">
                <SearchIcon size={14} />
                <input
                  type="search"
                  class="input input-sm"
                  placeholder="Filter queue…"
                  value={filterText}
                  onInput={(e) => setFilterText(e.currentTarget.value)}
                  aria-label="Filter waiting releases"
                />
              </div>
              <div class="filter-chips" role="group" aria-label="Filter by status">
                {[
                  ["all", `All (${releases.length})`],
                  ["closely", `Look closely (${look.length})`],
                  ["ready", `Ready (${ready.length})`],
                  ...(anyRunning || filterMode === "running" ? [["running", "Running"]] : []),
                ].map(([id, label]) => (
                  <button
                    key={id}
                    type="button"
                    class={`chip${filterMode === id ? " active" : ""}`}
                    onClick={() => setFilterMode(id)}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>
          )}

          {releases.length === 0 ? (
            <div class="card empty-queue-card">
              <CheckCircleIcon size={24} />
              <strong>Nothing waits for you</strong>
              <p class="muted small">When a GitHub Actions workflow reaches a protected release environment, it will appear here for passkey confirmation.</p>
            </div>
          ) : (
            <div class="queue-sections">
              {filteredLook.length > 0 && (
                <section class="queue-group">
                  <div class="queue-group-head">
                    <span class="queue-group-title tone-text-warn">Look closely ({filteredLook.length})</span>
                  </div>
                  <ul class="queue-list">
                    {filteredLook.map((r) => (
                      <QueueItem
                        key={r.key}
                        release={r}
                        active={isDesktop && !requirePick && r.key === activeKey}
                        checked={selected.has(r.key)}
                        showCheckbox={allowBatch}
                        isDesktop={isDesktop}
                        disabled={busy}
                        onToggleCheck={toggleCheck}
                        onInspect={inspectRelease}
                        navigate={navigate}
                      />
                    ))}
                  </ul>
                </section>
              )}

              {filteredReady.length > 0 && (
                <section class="queue-group">
                  <div class="queue-group-head">
                    <span class="queue-group-title tone-text-ok">Reviewed & calm ({filteredReady.length})</span>
                  </div>
                  <ul class="queue-list">
                    {filteredReady.map((r) => (
                      <QueueItem
                        key={r.key}
                        release={r}
                        active={isDesktop && !requirePick && r.key === activeKey}
                        checked={selected.has(r.key)}
                        showCheckbox={allowBatch}
                        isDesktop={isDesktop}
                        disabled={busy}
                        onToggleCheck={toggleCheck}
                        onInspect={inspectRelease}
                        navigate={navigate}
                      />
                    ))}
                  </ul>
                </section>
              )}

              {filteredLook.length === 0 && filteredReady.length === 0 && (
                <div class="card empty-card">
                  <p>No waiting releases match your filter.</p>
                  {filterActive && (
                    <button
                      type="button"
                      class="btn btn-subtle btn-xs"
                      onClick={() => {
                        setFilterText("");
                        setFilterMode("all");
                      }}
                    >
                      Clear filters
                    </button>
                  )}
                </div>
              )}
            </div>
          )}

          {/* Confirmed in last 24h */}
          {confirmed.length > 0 && (
            <section class="sidebar-fold">
              <button type="button" class="section-toggle" onClick={() => setShowConfirmed((x) => !x)} aria-expanded={showConfirmed}>
                <ChevronIcon size={14} open={showConfirmed} />
                <span>Confirmed in last 24h ({confirmed.length})</span>
              </button>
              {showConfirmed && (
                <ul class="confirmed-list">
                  {confirmed.map((one, idx) => {
                    const key = JSON.stringify([one.repository.id, one.about.commit, one.about.name, one.about.program, one.about.only]);
                    const href = linkToRelease(key);
                    return (
                      <li key={idx} class="confirmed-row">
                        <a href={href} onClick={go(href)} class="confirmed-link">
                          <span>{v(one.repository.name)} <span class="mono-pill">{v(one.about.name)}</span></span>
                          <span class="muted xs">{many(one.jobs, "answer")} · {relativeTime(one.at)}</span>
                        </a>
                      </li>
                    );
                  })}
                </ul>
              )}
            </section>
          )}

          {/* Connected Repositories */}
          <section class="sidebar-fold">
            <button type="button" class="section-toggle" onClick={() => setShowRepos((x) => !x)} aria-expanded={showRepos}>
              <ChevronIcon size={14} open={showRepos} />
              <span>Connected repositories ({repositories.length.toLocaleString("en")})</span>
            </button>
            {showRepos && (
              <div class="repo-drawer">
                {repositories.length > 10 && (
                  <input
                    type="search"
                    class="input input-sm"
                    placeholder="Filter repositories…"
                    value={repoFilter}
                    onInput={(e) => setRepoFilter(e.currentTarget.value)}
                  />
                )}
                <ul class="repo-list">
                  {filteredRepos.slice(0, 100).map((name) => (
                    <li key={name} class="mono small">{v(name)}</li>
                  ))}
                  {filteredRepos.length > 100 && (
                    <li class="muted xs">Showing first 100 of {filteredRepos.length.toLocaleString("en")}.</li>
                  )}
                </ul>
              </div>
            )}
          </section>
        </aside>

        {/* Right Detail Inspector Pane (Desktop) */}
        {releases.length > 0 && (
          <section class="detail-pane" aria-label="Selected release details">
            <ReleaseInspector
              release={activeRelease}
              failed={failed}
              navigate={navigate}
            />
          </section>
        )}
      </div>

      {releases.length > 0 && (
        <ActionDock
          mode={target.mode}
          selectedReleases={targetReleases}
          hiddenSelectedCount={hiddenSelectedCount}
          totalCount={releases.length}
          readyCount={ready.filter((r) => !r.problem).length}
          requirePick={requirePick}
          hasInspector={isDesktop}
          most={most}
          busy={busy}
          status={dockStatus}
          onSelectReady={selectReady}
          onClearSelection={clearSelection}
          onClearFilter={() => {
            setFilterText("");
            setFilterMode("all");
          }}
          onAction={handleAction}
        />
      )}
    </div>
  );
}
