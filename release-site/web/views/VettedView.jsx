import { useCallback, useEffect, useRef, useState } from "preact/hooks";
import { fetchJson, postJson, whyNot } from "../api.js";
import { AlertTriangleIcon, SearchIcon } from "../icons.jsx";
import { VETTED_STATES, formatTime, many, v } from "../utils.js";

function vettedUrl(search, state) {
  const params = new URLSearchParams();
  if (search) params.set("search", search);
  if (state && state !== "all") params.set("state", state);
  const qs = params.toString();
  return qs ? `/vetted?${qs}` : "/vetted";
}

export function VettedView({ initialSearch, initialState = "all", navigate, onTopBarSync, onAuthExpired }) {
  const [query, setQuery] = useState(initialSearch ?? "");
  const [submitted, setSubmitted] = useState(initialSearch ?? "");
  const [stateFilter, setStateFilter] = useState(initialState);
  const [data, setData] = useState(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(null);
  const [refreshError, setRefreshError] = useState(null);
  const [busyId, setBusyId] = useState(null);
  const [status, setStatus] = useState(null);

  const reqIdRef = useRef(0);
  const abortRef = useRef(null);
  const dataRef = useRef(null);
  dataRef.current = data;
  const currentFilterRef = useRef({ search: submitted, state: stateFilter });
  currentFilterRef.current = { search: submitted, state: stateFilter };

  useEffect(() => {
    setQuery(initialSearch ?? "");
    setSubmitted(initialSearch ?? "");
    setStateFilter(initialState ?? "all");
  }, [initialSearch, initialState]);

  const load = useCallback(async (search, state, background = false) => {
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    const reqId = ++reqIdRef.current;

    setLoading(true);
    if (!background) {
      setData(null);
      setError(null);
      setRefreshError(null);
    }
    try {
      const params = new URLSearchParams();
      if (search) params.set("search", search);
      if (state && state !== "all") params.set("state", state);
      const qs = params.toString();
      const next = await fetchJson(`/app/vetted${qs ? `?${qs}` : ""}`, { signal: controller.signal });
      if (reqId !== reqIdRef.current) return;
      setData({ ...next, _filterKey: `${search}\0${state}` });
      setError(null);
      setRefreshError(null);
    } catch (err) {
      if (err.name === "AbortError" || reqId !== reqIdRef.current) return;
      if (err.authExpired) return onAuthExpired();
      if (!background) setError(err.message || "Could not load vetted versions");
      else setRefreshError(err.message || "Could not refresh vetted versions");
    } finally {
      if (reqId === reqIdRef.current) setLoading(false);
    }
  }, [onAuthExpired]);

  useEffect(() => {
    load(submitted, stateFilter, false);
    return () => {
      abortRef.current?.abort();
      reqIdRef.current++;
    };
  }, [submitted, stateFilter, load]);

  const matchedData = data && data._filterKey === `${submitted}\0${stateFilter}` ? data : null;

  useEffect(() => {
    onTopBarSync({
      waitingCount: null,
      polling: false,
      pollPaused: false,
      loading,
      onRefresh: () => load(submitted, stateFilter, Boolean(matchedData)),
    });
  }, [matchedData, loading, submitted, stateFilter, load, onTopBarSync]);

  const handleSubmit = (event) => {
    event.preventDefault();
    const trimmed = query.trim();
    setSubmitted(trimmed);
    navigate(vettedUrl(trimmed, stateFilter), { replace: true });
  };

  const handleStateChange = (nextState) => {
    setStateFilter(nextState);
    navigate(vettedUrl(submitted, nextState), { replace: true });
  };

  const handleTakeOff = async (item) => {
    const id = `${item.name}@${item.version}:${item.checksum}`;
    setBusyId(id);
    setStatus(null);
    try {
      await postJson("/vetted/take-off", { name: item.name, version: item.version, checksum: item.checksum });
      setStatus({ text: `Removed ${v(item.name)} ${v(item.version)} from vetted versions.`, bad: false });
      const { search, state } = currentFilterRef.current;
      const hasMatched = dataRef.current?._filterKey === `${search}\0${state}`;
      await load(search, state, hasMatched);
    } catch (err) {
      if (err.authExpired) return onAuthExpired();
      setStatus({ text: whyNot(err), bad: true });
    } finally {
      setBusyId(null);
    }
  };

  const versions = matchedData?.versions ?? [];

  return (
    <div class="page-medium">
      <div class="page-header">
        <div>
          <h1>{matchedData ? many(matchedData.count, "vetted version") : "Vetted versions"}</h1>
          <p class="muted">
            Reviews skip dependencies already on this list. A version is added when you confirm a release whose review read it, or via a starting point.
          </p>
        </div>
        <a
          class="btn btn-primary"
          href="/vetted/start"
          onClick={(e) => {
            if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
            e.preventDefault();
            navigate("/vetted/start");
          }}
        >
          Add starting point
        </a>
      </div>

      <div class="card filter-bar-card">
        <form class="vetted-search-form" onSubmit={handleSubmit}>
          <div class="search-wrap search-wrap-grow">
            <SearchIcon size={15} />
            <input
              type="search"
              class="input"
              placeholder="Search crate name…"
              value={query}
              onInput={(e) => setQuery(e.currentTarget.value)}
              aria-label="Search vetted crate name"
            />
          </div>
          <button type="submit" class="btn btn-subtle">Search</button>
          {submitted && (
            <button
              type="button"
              class="btn btn-ghost"
              onClick={() => {
                setQuery("");
                setSubmitted("");
                navigate(vettedUrl("", stateFilter), { replace: true });
              }}
            >
              Clear
            </button>
          )}
        </form>

        <div class="filter-chips" role="group" aria-label="Filter by state">
          {[
            ["all", "All"],
            ["reviewed", "Reviewed"],
            ["baseline", "Starting point"],
            ["removed", "Taken off"],
          ].map(([id, label]) => (
            <button
              key={id}
              type="button"
              class={`chip${stateFilter === id ? " active" : ""}`}
              onClick={() => handleStateChange(id)}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {refreshError && (
        <div class="banner banner-bad" role="status">
          <AlertTriangleIcon size={16} />
          <div>
            <strong>Refresh failed</strong>
            <p>{v(refreshError)}.</p>
            <button type="button" class="link-btn" onClick={() => load(submitted, stateFilter, true)}>Try again</button>
          </div>
        </div>
      )}

      {status && (
        <p class={`status-banner${status.bad ? " bad" : ""}`} role="status">{status.text}</p>
      )}

      {!matchedData && !error ? (
        <div class="card empty-card"><div class="spinner" aria-hidden="true" /><p>Reading vetted versions…</p></div>
      ) : error && !matchedData ? (
        <div class="card error-card">
          <p>{v(error)}.</p>
          <button type="button" class="btn btn-primary btn-sm" onClick={() => load(submitted, stateFilter, false)}>Try again</button>
        </div>
      ) : versions.length === 0 ? (
        <div class="card empty-card">
          <p>No vetted versions{submitted ? ` matching "${v(submitted)}"` : ""}{stateFilter !== "all" ? ` in state "${stateFilter}"` : ""}.</p>
        </div>
      ) : (
        <ul class="card vetted-list">
          {versions.map((item) => {
            const id = `${item.name}@${item.version}:${item.checksum}`;
            const meta = VETTED_STATES[item.state] ?? { label: item.state, tone: "neutral" };
            return (
              <li key={id} class="vetted-row">
                <div class="vetted-row-main">
                  <div class="vetted-row-top">
                    <span class="mono vetted-name"><strong>{v(item.name)}</strong> {v(item.version)}</span>
                    <span class={`badge badge-${meta.tone}`}>{meta.label}</span>
                  </div>
                  <p class="muted small">
                    {formatTime(item.at)} · {v(item.origin)}
                  </p>
                  {item.state === "removed" && (
                    <p class="small removed-note">
                      {item.releases?.length
                        ? <>Confirmed releases containing it: <strong>{item.releases.map((r) => `${v(r.repository)} ${v(r.name)}`).join(", ")}</strong></>
                        : "No confirmed release contains this version."}
                    </p>
                  )}
                </div>
                {item.state !== "removed" && (
                  <button
                    type="button"
                    class="btn btn-subtle btn-sm"
                    disabled={busyId === id}
                    onClick={() => handleTakeOff(item)}
                  >
                    {busyId === id ? "Removing…" : "Take off"}
                  </button>
                )}
              </li>
            );
          })}
        </ul>
      )}

      {matchedData && versions.length === 300 && (
        <p class="muted small table-footnote">Showing the first 300 entries. Search for a crate name to narrow results.</p>
      )}
    </div>
  );
}
