import { useEffect, useMemo, useState } from "preact/hooks";
import {
  AlertTriangleIcon,
  ArrowLeftIcon,
  CheckCircleIcon,
  CheckIcon,
  ChevronIcon,
  CopyIcon,
  DiffIcon,
  ExternalLinkIcon,
  NoteIcon,
  PackageIcon,
  PullRequestIcon,
  RefreshIcon,
  ShieldCheckIcon,
  XCircleIcon,
} from "../icons.jsx";
import {
  GITHUB,
  NOTES_LABELS,
  REVIEW_LABELS,
  canBeginStartingPoint,
  collectWarnings,
  formatTime,
  linkToStart,
  many,
  ownWorkflow,
  relativeTime,
  reviewStatusText,
  reviewTone,
  shortSha,
  sizeSummary,
  splitRepo,
  v,
} from "../utils.js";
import { DiffFile } from "./DiffViewer.jsx";

const SEVERITY_ORDER = { high: 0, medium: 1, low: 2 };
const SEVERITY_TONE = { high: "bad", medium: "warn", low: "neutral" };

function CommitLink({ repo, commit, full = false }) {
  return (
    <a class="mono link-inline" href={`${GITHUB}${repo}/commit/${commit}`} target="_blank" rel="noreferrer">
      {full ? commit : shortSha(commit)}
    </a>
  );
}

function OriginLine({ repository, report }) {
  const { from, at } = report;
  if (!from) return null;
  return (
    <p class="origin-line">
      Sent by{" "}
      <a href={`${GITHUB}${repository.name}/actions/runs/${from.run}`} target="_blank" rel="noreferrer">
        run {from.run}
      </a>
      {" · "}
      <span class="mono">{v(from.workflow)}</span> at <CommitLink repo={repository.name} commit={from.program} />
      {from.shared && (
        <>
          {" via "}
          <span class="mono">{v(from.shared.name)}/{v(from.shared.file)}</span> at{" "}
          <CommitLink repo={from.shared.name} commit={from.shared.commit} />
        </>
      )}
      {" · "}
      <time dateTime={new Date(at).toISOString()} title={formatTime(at)}>{formatTime(at)}</time>
    </p>
  );
}

function SilentRun({ repository, waits, run }) {
  const workflow = waits.find((w) => w.run === run)?.workflow;
  return (
    <div class="banner banner-warn">
      <AlertTriangleIcon size={15} />
      <p>
        <a href={`${GITHUB}${repository.name}/actions/runs/${run}`} target="_blank" rel="noreferrer">Run {run}</a>
        {workflow ? ` (${v(workflow)})` : ""} has not sent a report.
      </p>
    </div>
  );
}

export function ReleaseInspector({
  release,
  failed = [],
  standalone = false,
  onBack,
  onRefresh,
  refreshing = false,
  navigate,
}) {
  const [tab, setTab] = useState("overview");
  const [copied, setCopied] = useState(false);
  const [depFilter, setDepFilter] = useState("");
  const [prFilter, setPrFilter] = useState("");
  const [expandedDiffs, setExpandedDiffs] = useState({});
  const [showOtherFiles, setShowOtherFiles] = useState(false);
  const [showUnvetted, setShowUnvetted] = useState(true);
  const [showRemovedDeps, setShowRemovedDeps] = useState(false);

  // Reset per-release UI state when switching to a different release.
  useEffect(() => {
    setDepFilter("");
    setPrFilter("");
    setShowOtherFiles(false);
    setShowRemovedDeps(false);
    // Pre-expand workflow and release file patches by default (up to 6) for immediate visibility.
    const initial = {};
    const sensitive = [
      ...(release?.found?.files?.workflows ?? []),
      ...(release?.found?.files?.release ?? []),
    ];
    sensitive.slice(0, 6).forEach((f) => {
      if (f.patch) initial[f.path] = true;
    });
    setExpandedDiffs(initial);
  }, [release?.key]);

  const warnings = useMemo(() => (release ? collectWarnings(release) : []), [release]);

  const found = release?.found ?? null;
  const patchableKeys = useMemo(() => {
    if (!found) return [];
    const list = [
      ...found.files.workflows.map((f) => ({ id: f.path, patch: f.patch })),
      ...(found.setup?.files ?? []).map((f) => ({ id: `setup:${f.path}`, patch: f.patch })),
      ...found.files.release.map((f) => ({ id: f.path, patch: f.patch })),
      ...found.files.dependencies.map((f) => ({ id: f.path, patch: f.patch })),
      ...(showOtherFiles ? found.files.other.map((f) => ({ id: f.path, patch: f.patch })) : []),
    ];
    return list.filter((f) => Boolean(f.patch)).map((f) => f.id);
  }, [found, showOtherFiles]);

  if (!release) {
    return (
      <div class="inspector-empty">
        <ShieldCheckIcon size={28} />
        <p class="inspector-empty-title">Select a release to inspect</p>
        <p class="muted">Review workflow diffs, dependency changes, AI findings, and release notes before confirming with your passkey.</p>
      </div>
    );
  }

  const { about, repository, waits, active, review, reviews, notes, vetted, doubts } = release;
  const { owner, repo } = splitRepo(repository.name);
  const rTone = reviewTone(review, doubts);

  const allDiffsExpanded = patchableKeys.length > 0 && patchableKeys.every((id) => expandedDiffs[id]);
  const setAllDiffs = (open) => {
    const next = { ...expandedDiffs };
    for (const id of patchableKeys) next[id] = open;
    setExpandedDiffs(next);
  };
  const toggleDiff = (id) => setExpandedDiffs((prev) => ({ ...prev, [id]: !prev[id] }));

  const copySha = async () => {
    try {
      await navigator.clipboard.writeText(about.commit);
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    } catch {}
  };

  const go = (path) => (event) => {
    if (!navigate || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return;
    event.preventDefault();
    navigate(path);
  };

  const sensitiveCount = found
    ? found.files.workflows.length + found.files.release.length + (found.setup?.files.length ?? 0)
    : 0;
  const totalChangedFiles = found ? found.files.count : 0;
  const depChangeCount = found ? found.packages.added.length + found.packages.updated.length : 0;
  const prCount = found ? found.pulls.length : 0;
  const findingCount = review?.findings?.length ?? 0;
  const notesCount = (notes ?? []).filter((n) => n.state !== "none").length;

  const tabs = [
    { id: "overview", label: "Overview", badge: warnings.length > 0 ? warnings.length : null, tone: warnings.some((w) => w.level === "bad") ? "bad" : warnings.length > 0 ? "warn" : "ok" },
    { id: "review", label: "Review", icon: <ShieldCheckIcon />, badge: findingCount || (review?.state === "running" ? "…" : null), tone: rTone },
    { id: "diffs", label: "Diffs", icon: <DiffIcon />, badge: totalChangedFiles || null, tone: sensitiveCount > 0 ? "warn" : "neutral" },
    { id: "deps", label: "Dependencies", icon: <PackageIcon />, badge: depChangeCount || null, tone: found?.packages?.added?.length || found?.packages?.updated?.some((p) => p.moved) ? "warn" : "neutral" },
    { id: "prs", label: "PRs & Commits", icon: <PullRequestIcon />, badge: prCount || (found?.without?.length ? `!${found.without.length}` : null), tone: found?.without?.length ? "warn" : "neutral" },
    { id: "notes", label: "Notes & Jobs", icon: <NoteIcon />, badge: waits.length || notesCount || null, tone: "neutral" },
  ];

  // Filtered dependencies & PRs
  const depQuery = depFilter.trim().toLowerCase();
  const matchesDep = (p) => !depQuery || p.name.toLowerCase().includes(depQuery) || (p.version ?? "").toLowerCase().includes(depQuery);
  const filteredAdded = (found?.packages?.added ?? []).filter(matchesDep);
  const filteredUpdated = (found?.packages?.updated ?? []).filter(matchesDep);
  const filteredUnknown = (vetted?.unknown ?? []).filter(matchesDep);

  const prQuery = prFilter.trim().toLowerCase();
  const filteredPulls = (found?.pulls ?? []).filter(
    (pr) => !prQuery || String(pr.number).includes(prQuery) || pr.title.toLowerCase().includes(prQuery),
  );

  const oldestWait = waits.length ? Math.min(...waits.map((w) => w.at)) : null;

  return (
    <div class="inspector">
      <div class="inspector-header">
        <div class="inspector-header-top">
          <div class="inspector-title-group">
            {onBack && (
              <button type="button" class="back-btn" onClick={onBack}>
                <ArrowLeftIcon size={15} />
                <span>Queue</span>
              </button>
            )}
            <div class="inspector-heading">
              <div class="inspector-repo-row">
                <h1>
                  <span class="repo-owner">{owner}</span>
                  <span class="repo-name">{repo}</span>
                </h1>
                <span class="version-chip">{v(about.name)}</span>
                {active && <span class="badge badge-ok">Confirmed · 24h active</span>}
                {!active && release.problem && <span class="badge badge-bad">Blocked</span>}
                {!active && !release.problem && !release.closely && <span class="badge badge-ok">Ready</span>}
                {!active && !release.problem && release.closely && <span class="badge badge-warn">Look closely</span>}
              </div>
              <div class="inspector-meta-row">
                <span class="meta-item">
                  Commit <CommitLink repo={repository.name} commit={about.commit} />
                  <button type="button" class="copy-btn" onClick={copySha} title="Copy full commit SHA" aria-label="Copy full commit SHA">
                    {copied ? <CheckIcon size={12} /> : <CopyIcon size={12} />}
                  </button>
                </span>
                {found?.base && (
                  <a class="meta-link" href={`${GITHUB}${repository.name}/compare/${found.base.commit}...${about.commit}`} target="_blank" rel="noreferrer">
                    Compare on GitHub <ExternalLinkIcon size={12} />
                  </a>
                )}
                {oldestWait !== null && (
                  <span class="meta-item" title={formatTime(oldestWait)}>
                    Waits since {formatTime(oldestWait)} ({relativeTime(oldestWait)})
                  </span>
                )}
              </div>
            </div>
          </div>

          {standalone && onRefresh && (
            <button type="button" class="btn btn-subtle btn-sm" onClick={onRefresh} disabled={refreshing}>
              <RefreshIcon size={14} spin={refreshing} />
              <span>{refreshing ? "Refreshing…" : "Refresh"}</span>
            </button>
          )}
        </div>

        {/* Metrics Strip */}
        <div class="metrics-strip">
          <div class="metric-box">
            <span class="metric-label">Scope</span>
            <span class="metric-value">{found ? sizeSummary(release) : "Unavailable"}</span>
          </div>
          <div class="metric-box">
            <span class="metric-label">Review</span>
            <span class={`metric-value tone-text-${rTone}`}>{reviewStatusText(review)}</span>
          </div>
          <div class="metric-box">
            <span class="metric-label">Waiting jobs</span>
            <span class="metric-value">{waits.length ? many(waits.length, "job") : "None waiting"}</span>
          </div>
          {vetted && (vetted.known.length + vetted.unknown.length > 0) && (
            <div class="metric-box">
              <span class="metric-label">Vetted deps</span>
              <span class="metric-value">
                {vetted.known.length} / {vetted.known.length + vetted.unknown.length}
              </span>
            </div>
          )}
        </div>

        {/* Contextual Banners */}
        {failed.length > 0 && (
          <div class="banner banner-warn" role="status">
            <AlertTriangleIcon size={16} />
            <div>
              <strong>Something may be missing here</strong>
              {failed.map(({ name, why }, i) => <p key={i}>{v(name)}: {v(why)}</p>)}
            </div>
          </div>
        )}

        {active && (
          <div class="banner banner-ok">
            <CheckCircleIcon size={16} />
            <p>You confirmed this release. Further jobs for this commit proceed automatically for 24 hours.</p>
          </div>
        )}

        {canBeginStartingPoint(release) && (
          <div class="banner banner-info">
            <PackageIcon size={15} />
            <p>
              This repository has no starting point yet, so reviews inspect all dependencies.{" "}
              <a href={linkToStart(repository.name)} onClick={go(linkToStart(repository.name))}>
                Mark its newest release as known →
              </a>
            </p>
          </div>
        )}

        {/* Segmented Tab Bar */}
        <div class="tab-bar" role="tablist" aria-label="Release details">
          {tabs.map((t) => (
            <button
              key={t.id}
              type="button"
              role="tab"
              aria-selected={tab === t.id}
              class={`tab-btn${tab === t.id ? " active" : ""}`}
              onClick={() => setTab(t.id)}
            >
              {t.icon}
              <span>{t.label}</span>
              {t.badge !== null && t.badge !== undefined && (
                <span class={`tab-badge tone-${t.tone}`}>{t.badge}</span>
              )}
            </button>
          ))}
        </div>
      </div>

      {/* Tab Content */}
      <div class="inspector-body">
        {tab === "overview" && (
          <div class="tab-panel">
            {warnings.length > 0 ? (
              <section class="panel-section">
                <h2 class="section-title">Signals to review ({warnings.length})</h2>
                <div class="warning-grid">
                  {warnings.map((w) => (
                    <div key={w.id} class={`warning-card warning-${w.level}`}>
                      <div class="warning-card-icon">
                        {w.level === "bad" ? <XCircleIcon size={16} /> : <AlertTriangleIcon size={16} />}
                      </div>
                      <div class="warning-card-body">
                        <div class="warning-card-title">{w.title}</div>
                        {w.detail && <p class="warning-card-detail">{w.detail}</p>}
                      </div>
                      {w.tab && w.tab !== "overview" && (
                        <button type="button" class="btn btn-subtle btn-xs" onClick={() => setTab(w.tab)}>
                          Inspect
                        </button>
                      )}
                    </div>
                  ))}
                </div>
              </section>
            ) : (
              <div class="calm-banner">
                <CheckCircleIcon size={20} />
                <div>
                  <strong>Nothing unusual stands out</strong>
                  <p class="muted">Finished review with no findings, no workflow or release script changes, no new dependencies, and all commits came through merged pull requests.</p>
                </div>
              </div>
            )}

            {/* Quick Summary Cards */}
            {found && (
              <div class="overview-cards">
                <div class="card mini-card">
                  <div class="mini-card-head">
                    <h3>Review verdict</h3>
                    <button type="button" class="link-btn" onClick={() => setTab("review")}>Open review →</button>
                  </div>
                  <p class={`badge badge-${rTone}`}>{reviewStatusText(review)}</p>
                  {reviews.find((r) => r.summary)?.summary && (
                    <p class="mini-excerpt">{v(reviews.find((r) => r.summary).summary)}</p>
                  )}
                </div>

                <div class="card mini-card">
                  <div class="mini-card-head">
                    <h3>Files & dependencies</h3>
                    <button type="button" class="link-btn" onClick={() => setTab(sensitiveCount > 0 ? "diffs" : "deps")}>
                      {sensitiveCount > 0 ? "View diffs →" : "View deps →"}
                    </button>
                  </div>
                  <ul class="mini-stats">
                    <li><span>Workflows & release scripts</span><strong class={sensitiveCount ? "tone-text-warn" : ""}>{sensitiveCount}</strong></li>
                    <li><span>New dependencies</span><strong class={found.packages.added.length ? "tone-text-warn" : ""}>{found.packages.added.length}</strong></li>
                    <li><span>Updated dependencies</span><strong>{found.packages.updated.length}</strong></li>
                    <li><span>Total files changed</span><strong>{totalChangedFiles}</strong></li>
                  </ul>
                </div>
              </div>
            )}

            {/* Release Notes preview if present */}
            {notes.some((n) => n.state === "done" && (n.title || n.text)) && (
              <section class="panel-section">
                <div class="section-head">
                  <h2 class="section-title">Release notes preview</h2>
                  <button type="button" class="link-btn" onClick={() => setTab("notes")}>Full notes & jobs →</button>
                </div>
                {notes.filter((n) => n.state === "done" && (n.title || n.text)).slice(0, 1).map((n, i) => (
                  <div key={i} class="card prose-box">
                    {n.title && <div class="prose-title">{v(n.title)}</div>}
                    <pre class="prose-pre">{v(n.text)}</pre>
                  </div>
                ))}
              </section>
            )}

            <p class="trust-footnote">
              Warnings are based on file names and Cargo.lock metadata; other files can still introduce risk. Titles, release notes, and reviews are untrusted text from jobs or contributors.
            </p>
          </div>
        )}

        {tab === "review" && (
          <div class="tab-panel">
            {reviews.every((r) => r.state === "none") ? (
              <div class="card empty-card">
                <p>No waiting run has sent a review.</p>
              </div>
            ) : (
              <>
                {review.state !== "done" && review.done > 0 && (
                  <div class="banner banner-warn">
                    <AlertTriangleIcon size={15} />
                    <p>Only {review.done} of {review.runs} waiting runs have a finished review.</p>
                  </div>
                )}
                {(doubts?.unread ?? 0) > 0 && (
                  <div class="banner banner-warn">
                    <AlertTriangleIcon size={15} />
                    <p>The review did not read {many(doubts.unread, "dependency", "dependencies")} not on your vetted list.</p>
                  </div>
                )}

                {reviews.map((each, i) => {
                  if (each.state === "none") return <SilentRun key={i} repository={repository} waits={waits} run={each.run} />;
                  const sortedFindings = [...(each.findings ?? [])].sort(
                    (a, b) => (SEVERITY_ORDER[a.severity] ?? 9) - (SEVERITY_ORDER[b.severity] ?? 9),
                  );
                  return (
                    <div key={i} class="card review-card">
                      <div class="review-card-head">
                        <span class={`badge badge-${each.state === "done" ? (sortedFindings.length ? "warn" : "ok") : each.state === "running" ? "info" : "bad"}`}>
                          {each.state === "done"
                            ? (sortedFindings.length ? many(sortedFindings.length, "finding") : "No findings")
                            : REVIEW_LABELS[each.state] ?? each.state}
                        </span>
                        <span class="mono muted">Run {each.run}</span>
                      </div>

                      {each.summary && <pre class="prose-pre review-summary">{v(each.summary)}</pre>}

                      {sortedFindings.length > 0 && (
                        <div class="findings-list">
                          {sortedFindings.map((f, idx) => (
                            <div key={idx} class={`finding-card finding-${SEVERITY_TONE[f.severity] ?? "neutral"}`}>
                              <div class="finding-head">
                                <span class={`badge badge-${SEVERITY_TONE[f.severity] ?? "neutral"}`}>{v(f.severity)}</span>
                                {f.path && (
                                  <span class="mono finding-loc">
                                    {v(f.path)}{f.line ? `:${f.line}` : ""}
                                  </span>
                                )}
                              </div>
                              <pre class="prose-pre finding-text">{v(f.text)}</pre>
                            </div>
                          ))}
                        </div>
                      )}

                      {each.unread?.length > 0 && (
                        <details class="fold-card" open>
                          <summary>Not read ({each.unread.length})</summary>
                          <ul class="mono-list">{each.unread.map((item, k) => <li key={k}>{v(item)}</li>)}</ul>
                        </details>
                      )}

                      {each.read?.length > 0 && (
                        <details class="fold-card">
                          <summary>Read ({each.read.length})</summary>
                          <ul class="mono-list">{each.read.map((item, k) => <li key={k}>{v(item)}</li>)}</ul>
                        </details>
                      )}

                      <OriginLine repository={repository} report={each} />
                    </div>
                  );
                })}
              </>
            )}
          </div>
        )}

        {tab === "diffs" && (
          <div class="tab-panel">
            {!found ? (
              <div class="card empty-card"><p>Diff details could not be read from GitHub.</p></div>
            ) : (
              <>
                <div class="toolbar-row">
                  <span class="muted small">
                    {many(totalChangedFiles, "changed file")} · {patchableKeys.length} with inline diff
                  </span>
                  {patchableKeys.length > 0 && (
                    <div class="toolbar-actions">
                      <button type="button" class="btn btn-subtle btn-xs" onClick={() => setAllDiffs(!allDiffsExpanded)}>
                        {allDiffsExpanded ? "Collapse all diffs" : "Expand all diffs"}
                      </button>
                    </div>
                  )}
                </div>

                {found.files.workflows.length > 0 && (
                  <section class="panel-section">
                    <h2 class="section-title">Workflows ({found.files.workflows.length})</h2>
                    <div class="diff-group">
                      {found.files.workflows.map((f) => (
                        <DiffFile key={f.path} file={f} expanded={Boolean(expandedDiffs[f.path])} onToggle={() => toggleDiff(f.path)} />
                      ))}
                    </div>
                  </section>
                )}

                {found.setup && (
                  <section class="panel-section">
                    <h2 class="section-title">The workflow commit itself</h2>
                    <div class="card info-card">
                      <p>
                        Runs from commit <CommitLink repo={repository.name} commit={about.program} />,{" "}
                        {ownWorkflow({ about }) ? "which is the release commit (previously ran from another commit)." : "not the release commit."}
                        {" "}
                        {found.setup.files.length > 0
                          ? <>Since {found.setup.from ? <CommitLink repo={repository.name} commit={found.setup.from} /> : "the beginning"}, these files changed there:</>
                          : "No workflow, release, or tool file changed there since the last time."}
                      </p>
                      {found.setup.from && found.setup.files.length > 0 && (
                        <p class="small">
                          <a href={`${GITHUB}${repository.name}/compare/${found.setup.from}...${about.program}`} target="_blank" rel="noreferrer">
                            Compare workflow commit on GitHub <ExternalLinkIcon size={12} />
                          </a>
                        </p>
                      )}
                    </div>
                    {found.setup.files.length > 0 && (
                      <div class="diff-group">
                        {found.setup.files.map((f) => {
                          const setupId = `setup:${f.path}`;
                          return (
                            <DiffFile key={setupId} file={f} expanded={Boolean(expandedDiffs[setupId])} onToggle={() => toggleDiff(setupId)} />
                          );
                        })}
                      </div>
                    )}
                  </section>
                )}

                {found.files.release.length > 0 && (
                  <section class="panel-section">
                    <h2 class="section-title">Files for releases ({found.files.release.length})</h2>
                    <div class="diff-group">
                      {found.files.release.map((f) => (
                        <DiffFile key={f.path} file={f} expanded={Boolean(expandedDiffs[f.path])} onToggle={() => toggleDiff(f.path)} />
                      ))}
                    </div>
                  </section>
                )}

                {found.files.dependencies.length > 0 && (
                  <section class="panel-section">
                    <h2 class="section-title">Dependency files ({found.files.dependencies.length})</h2>
                    <div class="diff-group">
                      {found.files.dependencies.map((f) => (
                        <DiffFile key={f.path} file={f} expanded={Boolean(expandedDiffs[f.path])} onToggle={() => toggleDiff(f.path)} />
                      ))}
                    </div>
                  </section>
                )}

                {(found.files.other.length + found.files.more) > 0 && (
                  <section class="panel-section">
                    <button type="button" class="section-toggle" onClick={() => setShowOtherFiles((x) => !x)}>
                      <ChevronIcon size={14} open={showOtherFiles} />
                      <span>Other changed files ({many(found.files.other.length + found.files.more, "file")})</span>
                    </button>
                    {showOtherFiles && (
                      <div class="diff-group">
                        {found.files.other.map((f) => (
                          <DiffFile key={f.path} file={f} expanded={Boolean(expandedDiffs[f.path])} onToggle={() => toggleDiff(f.path)} />
                        ))}
                        {found.files.more > 0 && <p class="muted small">And {many(found.files.more, "more file")}.</p>}
                      </div>
                    )}
                  </section>
                )}

                {totalChangedFiles === 0 && !found.setup && (
                  <div class="card empty-card"><p>No file changes detected.</p></div>
                )}
              </>
            )}
          </div>
        )}

        {tab === "deps" && (
          <div class="tab-panel">
            {!found ? (
              <div class="card empty-card"><p>Dependency details could not be read.</p></div>
            ) : (
              <>
                <div class="search-field">
                  <input
                    type="search"
                    class="input"
                    placeholder="Filter dependencies by crate name or version…"
                    value={depFilter}
                    onInput={(e) => setDepFilter(e.currentTarget.value)}
                  />
                </div>

                {vetted && (vetted.known.length + vetted.unknown.length > 0) && (() => {
                  const total = vetted.known.length + vetted.unknown.length;
                  const unreviewed = vetted.known.filter((p) => p.state === "baseline").length;
                  const pct = Math.round((vetted.known.length / total) * 100);
                  return (
                    <section class="panel-section card vetted-summary-card">
                      <div class="vetted-summary-head">
                        <div>
                          <h2 class="section-title">Vetted coverage</h2>
                          <p class="muted small">
                            {vetted.known.length} of {total} dependencies on your vetted list
                            {unreviewed > 0 ? ` (${unreviewed} from starting points, not reviewed)` : ""}.
                          </p>
                        </div>
                        <span class="mono vetted-pct">{pct}%</span>
                      </div>
                      <progress class="progress-bar" value={vetted.known.length} max={total} aria-label={`${pct}% vetted`} />
                      {vetted.unknown.length > 0 && (
                        <div class="vetted-unknown-block">
                          <button type="button" class="section-toggle" onClick={() => setShowUnvetted((x) => !x)}>
                            <ChevronIcon size={14} open={showUnvetted} />
                            <span>Not on vetted list ({filteredUnknown.length}{depQuery ? ` of ${vetted.unknown.length}` : ""})</span>
                          </button>
                          {showUnvetted && (
                            <ul class="dep-list">
                              {filteredUnknown.map((p, idx) => (
                                <li key={idx} class="dep-row">
                                  <span class="mono">{v(p.name)} <span class="muted">{v(p.version)}</span></span>
                                  {p.removed
                                    ? <span class="badge badge-bad">Taken off {formatTime(p.removed)}</span>
                                    : !p.checksum
                                      ? <span class="badge badge-warn">No checksum</span>
                                      : <span class="badge badge-neutral">Unvetted</span>}
                                </li>
                              ))}
                            </ul>
                          )}
                        </div>
                      )}
                    </section>
                  );
                })()}

                {filteredAdded.length > 0 && (
                  <section class="panel-section">
                    <h2 class="section-title">New dependencies ({filteredAdded.length})</h2>
                    <ul class="card dep-list">
                      {filteredAdded.map((p, idx) => (
                        <li key={idx} class="dep-row">
                          <span class="mono"><strong>{v(p.name)}</strong> {v(p.version)}</span>
                          <span class="dep-tags">
                            <span class="badge badge-warn">New</span>
                            {p.source && !p.source.startsWith("registry+https://github.com/rust-lang/crates.io-index") && (
                              <span class="badge badge-bad mono">{v(p.source)}</span>
                            )}
                          </span>
                        </li>
                      ))}
                    </ul>
                  </section>
                )}

                {filteredUpdated.length > 0 && (
                  <section class="panel-section">
                    <h2 class="section-title">Updated dependencies ({filteredUpdated.length})</h2>
                    <ul class="card dep-list">
                      {filteredUpdated.map((p, idx) => (
                        <li key={idx} class="dep-row">
                          <span class="mono">
                            <strong>{v(p.name)}</strong>{" "}
                            <span class="muted">{p.before ? `${p.before.map(v).join(", ")} → ` : ""}</span>
                            {v(p.version)}
                          </span>
                          <span class="dep-tags">
                            {p.moved && <span class="badge badge-bad">Source/checksum changed</span>}
                            {p.source && !p.source.startsWith("registry+https://github.com/rust-lang/crates.io-index") && (
                              <span class="badge badge-warn mono">{v(p.source)}</span>
                            )}
                          </span>
                        </li>
                      ))}
                    </ul>
                  </section>
                )}

                {found.packages.added.length === 0 && found.packages.updated.length === 0 && (
                  <div class="card empty-card"><p>No new or updated versions in Cargo.lock.</p></div>
                )}

                {found.packages.removed.length > 0 && (
                  <section class="panel-section">
                    <button type="button" class="section-toggle" onClick={() => setShowRemovedDeps((x) => !x)}>
                      <ChevronIcon size={14} open={showRemovedDeps} />
                      <span>Removed dependencies ({found.packages.removed.length})</span>
                    </button>
                    {showRemovedDeps && (
                      <div class="card mono small removed-deps">{found.packages.removed.map(v).join(", ")}</div>
                    )}
                  </section>
                )}
              </>
            )}
          </div>
        )}

        {tab === "prs" && (
          <div class="tab-panel">
            {!found ? (
              <div class="card empty-card"><p>Pull request details could not be read.</p></div>
            ) : (
              <>
                {found.without.length > 0 && (
                  <div class="banner banner-warn">
                    <AlertTriangleIcon size={16} />
                    <div>
                      <strong>{many(found.without.length, "commit")} without a merged pull request</strong>
                      <p class="mono-wrap">
                        {found.without.slice(0, 50).map((commit, i) => (
                          <span key={commit}>{i > 0 && ", "}<CommitLink repo={repository.name} commit={commit} /></span>
                        ))}
                        {found.without.length > 50 && ` and ${found.without.length - 50} more`}
                      </p>
                    </div>
                  </div>
                )}

                {found.pulls.length > 5 && (
                  <div class="search-field">
                    <input
                      type="search"
                      class="input"
                      placeholder="Filter pull requests by number or title…"
                      value={prFilter}
                      onInput={(e) => setPrFilter(e.currentTarget.value)}
                    />
                  </div>
                )}

                {filteredPulls.length > 0 ? (
                  <ul class="card pr-list">
                    {filteredPulls.map(({ number, title }) => (
                      <li key={number} class="pr-row">
                        <a class="mono pr-num" href={`${GITHUB}${repository.name}/pull/${number}`} target="_blank" rel="noreferrer">
                          #{number}
                        </a>
                        <span class="pr-title"><bdi>{v(title)}</bdi></span>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <div class="card empty-card">
                    <p>{prQuery ? "No pull requests match that filter." : "No merged pull requests in this range."}</p>
                  </div>
                )}
              </>
            )}
          </div>
        )}

        {tab === "notes" && (
          <div class="tab-panel">
            <section class="panel-section">
              <h2 class="section-title">Release notes</h2>
              {notes.every((n) => n.state === "none") ? (
                <div class="card empty-card"><p>No waiting run has sent release notes.</p></div>
              ) : (
                notes.map((each, i) => {
                  if (each.state === "none") return <SilentRun key={i} repository={repository} waits={waits} run={each.run} />;
                  return (
                    <div key={i} class="card prose-box">
                      {each.state !== "done" && (
                        <div class={`badge badge-${each.state === "running" ? "info" : "warn"}`}>
                          {NOTES_LABELS[each.state] ?? each.state}
                        </div>
                      )}
                      {each.title && <div class="prose-title">{v(each.title)}</div>}
                      {each.text && <pre class="prose-pre">{v(each.text)}</pre>}
                      <OriginLine repository={repository} report={each} />
                    </div>
                  );
                })
              )}
            </section>

            <section class="panel-section">
              <h2 class="section-title">Waiting jobs ({waits.length})</h2>
              {waits.length === 0 ? (
                <div class="card empty-card"><p>No jobs are currently waiting.</p></div>
              ) : (
                <ul class="card job-list">
                  {waits.map((w, i) => (
                    <li key={i} class="job-row">
                      <div class="job-row-head">
                        <a class="mono job-name" href={`${GITHUB}${repository.name}/actions/runs/${w.run}`} target="_blank" rel="noreferrer">
                          {v(w.workflow)} <ExternalLinkIcon size={12} />
                        </a>
                        <span class="badge badge-info">{v(w.environment)}</span>
                      </div>
                      <p class="muted small">
                        Run #{w.run} · attempt {w.attempt} · triggered by <strong>{v(w.event)}</strong>
                        {w.actor ? <> of <strong>{v(w.actor)}</strong></> : null} on <span class="mono">{v(w.branch)}</span>
                      </p>
                      {w.title && <p class="small">Title: <bdi>{v(w.title)}</bdi></p>}
                    </li>
                  ))}
                </ul>
              )}
            </section>
          </div>
        )}
      </div>
    </div>
  );
}
