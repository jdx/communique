import { useCallback, useEffect, useMemo, useRef, useState } from "preact/hooks";
import { confirmWithPasskey, fetchJson, whyNot } from "../api.js";
import { AlertTriangleIcon, ArrowLeftIcon, CheckCircleIcon, ExternalLinkIcon, SearchIcon } from "../icons.jsx";
import { GITHUB, linkToStart, many, shortSha, v } from "../utils.js";

const MOST_MATCHES = 50;
const FULL_REPO = /^[\w-]+\/[\w.-]+$/;

const rankName = (name, part) =>
  name === part || name.endsWith("/" + part) ? 0 : name.includes("/" + part) ? 1 : name.startsWith(part) ? 2 : 3;

export function StartingPointView({ repoName, navigate, onTopBarSync, onAuthExpired }) {
  const [data, setData] = useState(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(null);
  const [refreshError, setRefreshError] = useState(null);
  const [input, setInput] = useState(repoName ?? "");
  const [activeIndex, setActiveIndex] = useState(0);
  const [dropdownOpen, setDropdownOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState(null);
  const [addedResult, setAddedResult] = useState(null);

  const listRef = useRef(null);
  const reqIdRef = useRef(0);
  const abortRef = useRef(null);

  const load = useCallback(async (background = false) => {
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    const reqId = ++reqIdRef.current;

    setLoading(true);
    if (!background) {
      setData(null);
      setError(null);
      setRefreshError(null);
      setAddedResult(null);
      setStatus(null);
    }
    try {
      const path = repoName
        ? "/app/vetted/start/" + repoName.split("/").map(encodeURIComponent).join("/")
        : "/app/vetted/start";
      const next = await fetchJson(path, { signal: controller.signal });
      if (reqId !== reqIdRef.current) return;
      setData(next);
      setError(null);
      setRefreshError(null);
      setInput(next.repository ? "" : (next.query ?? ""));
    } catch (err) {
      if (err.name === "AbortError" || reqId !== reqIdRef.current) return;
      if (err.authExpired) return onAuthExpired();
      if (!background) setError(err.message || "Could not load starting point");
      else setRefreshError(err.message || "Could not refresh starting point");
    } finally {
      if (reqId === reqIdRef.current) setLoading(false);
    }
  }, [repoName, onAuthExpired]);

  useEffect(() => {
    setData(null);
    setError(null);
    setRefreshError(null);
    setAddedResult(null);
    setStatus(null);
    load(false);
    return () => {
      abortRef.current?.abort();
      reqIdRef.current++;
    };
  }, [load]);

  useEffect(() => {
    onTopBarSync({
      waitingCount: null,
      polling: false,
      pollPaused: false,
      loading,
      onRefresh: () => {
        if (addedResult) {
          setData(null);
          setAddedResult(null);
          load(false);
        } else {
          load(Boolean(data));
        }
      },
    });
  }, [data, addedResult, loading, load, onTopBarSync]);

  const names = data?.names ?? [];
  const options = useMemo(() => {
    const typed = input.trim();
    const part = typed.toLowerCase();
    const found = part ? names.filter((name) => name.toLowerCase().includes(part)) : [];
    found.sort((a, b) => rankName(a.toLowerCase(), part) - rankName(b.toLowerCase(), part));
    const list = found.slice(0, MOST_MATCHES).map((name) => {
      const at = name.toLowerCase().indexOf(part);
      return { name, before: name.slice(0, at), match: name.slice(at, at + part.length), after: name.slice(at + part.length), lookup: false };
    });
    const showLookup = FULL_REPO.test(typed) && typed !== (data?.query ?? "") && !names.some((n) => n.toLowerCase() === part);
    if (showLookup) {
      list.unshift({ name: typed, lookup: true });
    }
    return { list, total: found.length, showLookup };
  }, [input, names, data?.query]);

  useEffect(() => {
    setActiveIndex(options.showLookup && options.total > 0 ? 1 : options.list.length > 0 ? 0 : -1);
  }, [options]);

  useEffect(() => {
    if (dropdownOpen && activeIndex >= 0) {
      listRef.current?.children?.[activeIndex]?.scrollIntoView?.({ block: "nearest" });
    }
  }, [dropdownOpen, activeIndex]);

  const openRepo = (name) => {
    setDropdownOpen(false);
    navigate(linkToStart(name));
  };

  const handleKeyDown = (event) => {
    if (!dropdownOpen || options.list.length === 0 || event.isComposing) return;
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setActiveIndex((i) => (i + 1) % options.list.length);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setActiveIndex((i) => (i - 1 + options.list.length) % options.list.length);
    } else if (event.key === "Escape") {
      event.preventDefault();
      setDropdownOpen(false);
    }
  };

  const handleSubmit = (event) => {
    event.preventDefault();
    const typed = input.trim();
    if (dropdownOpen && activeIndex >= 0 && options.list[activeIndex]) {
      openRepo(options.list[activeIndex].name);
    } else if (FULL_REPO.test(typed)) {
      openRepo(typed);
    } else {
      setStatus({ text: "No repository matches that name. Enter owner/name to look it up on GitHub.", bad: true });
    }
  };

  const handleAddBaseline = async () => {
    if (!data?.repository || !data?.release || busy) return;
    setBusy(true);
    setStatus({ text: "Preparing passkey request…", bad: false });
    try {
      const { added } = await confirmWithPasskey(
        { action: "baseline", repository: data.repository.id, commit: data.release.commit },
        (text) => setStatus({ text, bad: false }),
      );
      setAddedResult({ added, name: data.repository.name });
      setStatus(null);
      window.scrollTo(0, 0);
    } catch (err) {
      if (err.authExpired) return onAuthExpired();
      setStatus({ text: whyNot(err), bad: true });
    } finally {
      setBusy(false);
    }
  };

  if (addedResult) {
    return (
      <div class="page-narrow">
        <div class="card outcome-card">
          <div class="outcome-head">
            <span class="outcome-icon tone-ok"><CheckCircleIcon size={22} /></span>
            <div>
              <h1>Starting point added</h1>
              <p class="muted">
                <strong>{many(addedResult.added, "version")}</strong> from <strong>{v(addedResult.name)}</strong>{" "}
                {addedResult.added === 1 ? "is" : "are"} now on your vetted list, marked as not reviewed.
              </p>
            </div>
          </div>
          <div class="action-row">
            <button type="button" class="btn btn-primary" onClick={() => navigate("/vetted/start")}>Choose another repository</button>
            <button type="button" class="btn btn-subtle" onClick={() => navigate("/vetted")}>View vetted versions</button>
          </div>
        </div>
      </div>
    );
  }

  if (loading && !data) {
    return (
      <div class="boot-shell">
        <div class="boot-card">
          <div class="spinner" aria-hidden="true" />
          <p class="boot-title">{repoName ? "Reading the newest release from GitHub…" : "Reading connected repositories…"}</p>
        </div>
      </div>
    );
  }

  if (error && !data) {
    return (
      <div class="page-narrow">
        <div class="card error-card">
          <h1>Could not load starting point</h1>
          <p>{v(error)}.</p>
          <div class="action-row">
            <button type="button" class="btn btn-primary" onClick={() => load(false)}>Try again</button>
          </div>
        </div>
      </div>
    );
  }

  // Repository picker view
  if (!data?.repository) {
    const missingName = data?.query;
    const activeOptionId = dropdownOpen && activeIndex >= 0 && options.list[activeIndex]
      ? `repo-match-${activeIndex}`
      : undefined;

    return (
      <div class="page-narrow">
        <div class="card start-card">
          <h1>Add a starting point</h1>
          <p class="muted">
            Import dependencies from a repository's newest published release into your vetted list so its first review doesn't have to inspect every crate. Imported versions are marked as not reviewed.
          </p>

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

          {missingName && (
            <div class="banner banner-warn">
              <AlertTriangleIcon size={16} />
              <div>
                <strong>Repository “<bdi>{v(missingName)}</bdi>” not found</strong>
                <p>Either the GitHub App isn't installed in it, or its account isn't listed in <code>ACCOUNTS</code>. If you just installed it, try again in a minute.</p>
              </div>
            </div>
          )}

          <form class="repo-picker-form" onSubmit={handleSubmit}>
            <div class="search-wrap search-wrap-grow">
              <SearchIcon size={15} />
              <input
                type="search"
                class="input"
                placeholder="Type any part of owner/repo…"
                value={input}
                autoComplete="off"
                autoCapitalize="none"
                spellCheck={false}
                role="combobox"
                aria-expanded={dropdownOpen && options.list.length > 0}
                aria-controls="repo-matches"
                aria-autocomplete="list"
                aria-activedescendant={activeOptionId}
                onInput={(e) => {
                  setInput(e.currentTarget.value);
                  setDropdownOpen(true);
                  setStatus(null);
                }}
                onFocus={() => setDropdownOpen(true)}
                onKeyDown={handleKeyDown}
              />
            </div>
            <button type="submit" class="btn btn-primary">Open</button>
          </form>

          <p class="muted small">
            {input.trim()
              ? options.total > 0
                ? `${options.total.toLocaleString("en")} of ${names.length.toLocaleString("en")} repositories${options.total > MOST_MATCHES ? ` (showing first ${MOST_MATCHES})` : ""}`
                : "No cached repository matches that text."
              : `${many(names.length, "connected repository", "connected repositories")}`}
          </p>

          {dropdownOpen && options.list.length > 0 && (
            <ul id="repo-matches" ref={listRef} class="match-list" role="listbox" aria-label="Repositories">
              {options.list.map((opt, idx) => (
                <li
                  key={opt.lookup ? `lookup:${opt.name}` : opt.name}
                  id={`repo-match-${idx}`}
                  role="option"
                  aria-selected={idx === activeIndex}
                  class={`match-item mono${idx === activeIndex ? " active" : ""}`}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    openRepo(opt.name);
                  }}
                >
                  {opt.lookup ? (
                    <>Look for <mark>{v(opt.name)}</mark> on GitHub</>
                  ) : (
                    <>{v(opt.before)}<mark>{v(opt.match)}</mark>{v(opt.after)}</>
                  )}
                </li>
              ))}
            </ul>
          )}

          {status && <p class={`status-text${status.bad ? " bad" : ""}`} role="status">{status.text}</p>}
        </div>
      </div>
    );
  }

  // Repository preview view
  const { repository, release, count, versions, removed, problem } = data;
  const known = problem ? 0 : count - versions.length - removed;

  return (
    <div class="page-narrow">
      <div class="card start-card">
        <button type="button" class="back-btn" onClick={() => navigate("/vetted/start")}>
          <ArrowLeftIcon size={15} />
          <span>Choose another repository</span>
        </button>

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

        <h1>
          Starting point for{" "}
          <a href={`${GITHUB}${repository.name}`} target="_blank" rel="noreferrer">
            {v(repository.name)} <ExternalLinkIcon size={14} />
          </a>
        </h1>

        {problem ? (
          <div class="banner banner-warn">
            <AlertTriangleIcon size={16} />
            <p>Cannot create a starting point: {v(problem)}.</p>
          </div>
        ) : (
          <>
            <div class="metrics-strip">
              <div class="metric-box">
                <span class="metric-label">Newest release</span>
                <span class="metric-value">
                  <strong>{v(release.name)}</strong>{" "}
                  <a class="mono link-inline" href={`${GITHUB}${repository.name}/commit/${release.commit}`} target="_blank" rel="noreferrer">
                    {shortSha(release.commit)}
                  </a>
                </span>
              </div>
              <div class="metric-box">
                <span class="metric-label">To add</span>
                <span class="metric-value tone-text-info">{many(versions.length, "version")}</span>
              </div>
              <div class="metric-box">
                <span class="metric-label">Already vetted</span>
                <span class="metric-value">{known.toLocaleString("en")}</span>
              </div>
              {removed > 0 && (
                <div class="metric-box">
                  <span class="metric-label">Taken off (stays off)</span>
                  <span class="metric-value tone-text-warn">{removed.toLocaleString("en")}</span>
                </div>
              )}
            </div>

            {versions.length === 0 ? (
              <div class="banner banner-ok">
                <CheckCircleIcon size={16} />
                <p>There is nothing new to add from {v(release.name)}.</p>
              </div>
            ) : (
              <>
                <div class="banner banner-warn">
                  <AlertTriangleIcon size={16} />
                  <p>No review has read these versions. Future reviews will skip them unless you take a version off the vetted list.</p>
                </div>

                <div class="action-row">
                  <button type="button" class="btn btn-primary" disabled={busy} onClick={handleAddBaseline}>
                    {busy ? "Waiting for passkey…" : `Add ${many(versions.length, "version")} with passkey`}
                  </button>
                </div>
              </>
            )}

            {status && <p class={`status-text${status.bad ? " bad" : ""}`} role="status">{status.text}</p>}
          </>
        )}
      </div>
    </div>
  );
}
