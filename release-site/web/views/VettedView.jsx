import { useCallback, useEffect, useState } from "preact/hooks";
import { fetchJson, postJson, whyNot } from "../api.js";
import { SearchIcon } from "../icons.jsx";
import { VETTED_STATES, formatTime, many, v } from "../utils.js";

export function VettedView({ initialSearch, navigate, onTopBarSync, onAuthExpired }) {
  const [query, setQuery] = useState(initialSearch ?? "");
  const [submitted, setSubmitted] = useState(initialSearch ?? "");
  const [stateFilter, setStateFilter] = useState("all");
  const [data, setData] = useState(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(null);
  const [busyId, setBusyId] = useState(null);
  const [status, setStatus] = useState(null);

  useEffect(() => {
    setQuery(initialSearch ?? "");
    setSubmitted(initialSearch ?? "");
  }, [initialSearch]);

  const load = useCallback(async (search) => {
    setLoading(true);
    setError(null);
    try {
      const qs = search ? `?search=${encodeURIComponent(search)}` : "";
      const next = await fetchJson(`/app/vetted${qs}`);
      setData(next);
    } catch (err) {
      if (err.authExpired) return onAuthExpired();
      setError(err.message || "Could not load vetted versions");
    } finally {
      setLoading(false);
    }
  }, [onAuthExpired]);

  useEffect(() => {
    load(submitted);
  }, [submitted, load]);

  useEffect(() => {
    onTopBarSync({
      waitingCount: null,
      polling: false,
      pollPaused: false,
      loading,
      onRefresh: () => load(submitted),
    });
  }, [loading, submitted, load, onTopBarSync]);

  const handleSubmit = (event) => {
    event.preventDefault();
    const trimmed = query.trim();
    setSubmitted(trimmed);
    const nextUrl = trimmed ? `/vetted?search=${encodeURIComponent(trimmed)}` : "/vetted";
    navigate(nextUrl, { replace: true });
  };

  const handleTakeOff = async (item) => {
    const id = `${item.name}@${item.version}:${item.checksum}`;
    setBusyId(id);
    setStatus(null);
    try {
      await postJson("/vetted/take-off", { name: item.name, version: item.version, checksum: item.checksum });
      setStatus({ text: `Removed ${v(item.name)} ${v(item.version)} from vetted versions.`, bad: false });
      await load(submitted);
    } catch (err) {
      if (err.authExpired) return onAuthExpired();
      setStatus({ text: whyNot(err), bad: true });
    } finally {
      setBusyId(null);
    }
  };

  const versions = data?.versions ?? [];
  const filtered = stateFilter === "all" ? versions : versions.filter((item) => item.state === stateFilter);

  return (
    <div class="page-medium">
      <div class="page-header">
        <div>
          <h1>{data ? many(data.count, "vetted version") : "Vetted versions"}</h1>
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
                navigate("/vetted", { replace: true });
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
              onClick={() => setStateFilter(id)}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {status && (
        <p class={`status-banner${status.bad ? " bad" : ""}`} role="status">{status.text}</p>
      )}

      {loading && !data ? (
        <div class="card empty-card"><div class="spinner" aria-hidden="true" /><p>Reading vetted versions…</p></div>
      ) : error ? (
        <div class="card error-card">
          <p>{v(error)}.</p>
          <button type="button" class="btn btn-primary btn-sm" onClick={() => load(submitted)}>Try again</button>
        </div>
      ) : filtered.length === 0 ? (
        <div class="card empty-card">
          <p>No vetted versions{submitted ? ` matching "${v(submitted)}"` : ""}{stateFilter !== "all" ? ` in state "${stateFilter}"` : ""}.</p>
        </div>
      ) : (
        <ul class="card vetted-list">
          {filtered.map((item) => {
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

      {data && versions.length === 300 && (
        <p class="muted small table-footnote">Showing the first 300 entries. Search for a crate name to narrow results.</p>
      )}
    </div>
  );
}
