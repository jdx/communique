import { visible } from "../worker/html.js";

export const v = (text) => (text === null || text === undefined ? "" : visible(String(text)));

export const GITHUB = "https://github.com/";

export const many = (n, one, more = one + "s") => `${n.toLocaleString("en")} ${n === 1 ? one : more}`;

export const shortSha = (commit) => (commit ? String(commit).slice(0, 10) : "");

export const linkToRelease = (key) => "/release?key=" + encodeURIComponent(key);

export const linkToStart = (name) => "/vetted/start/" + name.split("/").map(encodeURIComponent).join("/");

export const ownWorkflow = ({ about }) => about.program === about.commit;

export const splitRepo = (fullName) => {
  const safe = v(fullName);
  const slash = safe.indexOf("/");
  if (slash < 0) return { owner: "", repo: safe };
  return { owner: safe.slice(0, slash + 1), repo: safe.slice(slash + 1) };
};

export function formatTime(at) {
  if (!at && at !== 0) return "";
  return new Date(at).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });
}

export function relativeTime(at, now = Date.now()) {
  if (!at && at !== 0) return "";
  const diff = Math.max(0, Math.floor((now - at) / 1000));
  if (diff < 45) return "just now";
  const mins = Math.floor(diff / 60);
  if (mins < 60) return `${mins}m ago`;
  const hrs = Math.floor(mins / 60);
  if (hrs < 24) return `${hrs}h ago`;
  const days = Math.floor(hrs / 24);
  return `${days}d ago`;
}

const READ_LOCK = new Set(["cargo.lock", "cargo.toml"]);
export const unlistedDeps = (found) =>
  (found?.files?.dependencies ?? []).filter(({ path, unlocked }) => unlocked || !READ_LOCK.has(path.toLowerCase().split("/").at(-1)));

export const someList = (items, limit = 6) =>
  items.slice(0, limit).map(v).join(", ") + (items.length > limit ? ` and ${items.length - limit} more` : "");

export const REVIEW_LABELS = {
  done: "Reviewed",
  running: "Review running",
  failed: "Review failed",
  stopped: "Review stopped",
  none: "No review",
};

export const NOTES_LABELS = {
  running: "Release notes are being written",
  failed: "Writing release notes failed",
  stopped: "The job stopped without sending release notes",
};

export const VETTED_STATES = {
  reviewed: { label: "Reviewed", tone: "ok" },
  baseline: { label: "Starting point", tone: "neutral" },
  removed: { label: "Taken off", tone: "warn" },
};

export function reviewStatusText(review) {
  if (!review) return REVIEW_LABELS.none;
  if (review.state === "done") {
    const n = review.findings?.length ?? 0;
    return n ? `${many(n, "finding")}` : "Clean review";
  }
  if (review.done > 0) return `${review.done} of ${review.runs} runs reviewed`;
  return REVIEW_LABELS[review.state] ?? "No review";
}

export function reviewTone(review, doubts) {
  if (!review) return "warn";
  if (review.state === "failed" || review.state === "stopped") return "bad";
  if (review.state === "running") return "info";
  if (review.state !== "done") return "warn";
  if (review.findings?.some((f) => f.severity === "high")) return "bad";
  if (review.findings?.length > 0 || review.unread?.length > 0 || (doubts?.unread ?? 0) > 0) return "warn";
  return "ok";
}

export function hasRunningWork(release) {
  if (!release) return false;
  if (release.review?.state === "running") return true;
  if (release.reviews?.some((r) => r.state === "running")) return true;
  if (release.notes?.some((n) => n.state === "running")) return true;
  return false;
}

export function sizeSummary(release) {
  const { found } = release;
  if (!found) return "";
  if (!found.base) return many(found.files.count, "file");
  const baseLabel = found.base.kind === "confirmed" ? "last confirmed" : "newest published";
  return `${many(found.commits, "commit")} · ${many(found.pulls.length, "PR")} since ${v(found.base.name)} (${baseLabel})`;
}

/** Structured list of risk/attention items for a release, with target tab for quick navigation. */
export function collectWarnings(one) {
  const { found, about, vetted, problem, earlier, active, doubts, review } = one;
  if (problem) {
    return [{ id: "problem", level: "bad", title: "Cannot be confirmed", detail: `${v(problem)}.`, tab: "overview" }];
  }
  const items = [];
  const push = (id, level, title, detail, tab = "overview") => items.push({ id, level, title, detail, tab });

  if (about.only) {
    push("only", "warn", "Unstated release target",
      "It isn't known what this run publishes. It can have inputs GitHub doesn't show, so a confirmation only covers this single attempt.", "notes");
  }
  if (earlier?.state === "rejected") {
    push("rejected", "warn", "Previously rejected", `You rejected this release on ${formatTime(earlier.at)}.`, "overview");
  }
  if (earlier?.state === "confirmed" && !active) {
    push("expired", "warn", "Earlier confirmation no longer covers this job",
      `Your confirmation from ${formatTime(earlier.at)} has expired or does not match this workflow.`, "overview");
  }
  if (found) {
    if (!found.base) {
      push("no-base", "warn", "First release in repository", "There is no earlier release to compare with, so every file is treated as new.", "diffs");
    } else if (found.base.kind !== "confirmed") {
      push("unconfirmed-base", "warn", "Comparing against unconfirmed release",
        `You haven't confirmed a release here yet. Changes are shown relative to published ${v(found.base.name)}.`, "diffs");
    }
    if (found.base && !found.ahead) {
      push("not-ahead", "warn", `Not built on top of ${v(found.base.name)}`,
        "Commits from the previous release may be missing in this branch.", "prs");
    }
    const { files, setup, packages } = found;
    const wfCount = files.workflows.length;
    const relCount = files.release.length;
    if (wfCount || relCount) {
      const parts = [
        wfCount && many(wfCount, "workflow file"),
        relCount && many(relCount, "release file"),
      ].filter(Boolean);
      push("sensitive-files", "warn", `Changes ${parts.join(" and ")}`,
        [...files.workflows, ...files.release].map((f) => v(f.path)).slice(0, 6).join(", "), "diffs");
    }
    if (setup?.files.length) {
      push("setup-files", "warn",
        `Workflow commit changed ${many(setup.files.length, "file")}`,
        `Runs from ${ownWorkflow({ about }) ? "the release commit" : "another commit"}: ${someList(setup.files.map((f) => f.path))}`, "diffs");
    }
    if (packages.added.length) {
      push("new-deps", "warn", `${many(packages.added.length, "new dependency", "new dependencies")}`,
        someList(packages.added.map((p) => p.name)), "deps");
    }
    const moved = packages.updated.filter((p) => p.moved);
    if (moved.length) {
      push("moved-deps", "bad", "Dependencies changed source or checksum",
        someList(moved.map((p) => p.name)), "deps");
    }
    const more = unlistedDeps(found);
    if (more.length) {
      push("unlisted-deps", "warn", "Other dependency files changed",
        `May change dependencies not parsed from Cargo.lock: ${someList(more.map((f) => f.path))}`, "diffs");
    }
    if (doubts?.calls?.length) {
      push("moving-calls", "warn", "Unpinned reusable workflow calls",
        `Calls ${someList(doubts.calls)} by branch or tag instead of a commit SHA.`, "notes");
    }
    const removed = (vetted?.unknown ?? []).filter((p) => p.removed);
    if (removed.length) {
      push("removed-vetted", "bad", "Contains previously removed vetted versions",
        removed.map((p) => `${v(p.name)} ${v(p.version)}`).join(", "), "deps");
    }
    if (found.without.length) {
      push("without-pr", "warn", `${many(found.without.length, "commit")} without a merged PR`,
        "Commits pushed directly or from unmerged history are included in this release.", "prs");
    }
    found.gaps.forEach((gap, i) => {
      push(`gap-${i}`, "warn", "Incomplete comparison", v(gap), "overview");
    });
  }
  if (review && review.state !== "done") {
    const level = review.state === "failed" || review.state === "stopped" ? "bad" : review.state === "running" ? "info" : "warn";
    push("review-state", level, reviewStatusText(review),
      review.findings?.length ? `${many(review.findings.length, "finding")} reported so far.` : "A complete review from every waiting run is needed before standard confirmation.", "review");
  } else if (review) {
    if (review.findings?.length) {
      const high = review.findings.some((f) => f.severity === "high");
      push("review-findings", high ? "bad" : "warn", `Review reported ${many(review.findings.length, "finding")}`,
        "Inspect findings in the Review tab before confirming.", "review");
    }
    const missing = [
      review.unread?.length && many(review.unread.length, "file or folder", "files or folders"),
      doubts?.unread && many(doubts.unread, "unvetted dependency", "unvetted dependencies"),
    ].filter(Boolean);
    if (missing.length) {
      push("review-unread", "warn", `Review skipped ${missing.join(" and ")}`,
        "Some changed files or unvetted crates were not read by the review.", "review");
    }
  }
  return items;
}

/** Compact badges for the sidebar queue item. */
export function queueSignals(one) {
  const pills = [];
  if (one.problem) {
    pills.push({ label: "Blocked", tone: "bad" });
    return pills;
  }
  const { found, review, doubts, about, vetted } = one;
  if (review.state === "running") pills.push({ label: "Reviewing…", tone: "info" });
  else if (review.state === "failed" || review.state === "stopped") pills.push({ label: REVIEW_LABELS[review.state], tone: "bad" });
  else if (review.state !== "done") pills.push({ label: reviewStatusText(review), tone: "warn" });
  else if (review.findings.length > 0) {
    const high = review.findings.some((f) => f.severity === "high");
    pills.push({ label: many(review.findings.length, "finding"), tone: high ? "bad" : "warn" });
  } else if (review.unread.length > 0 || (doubts?.unread ?? 0) > 0) {
    pills.push({ label: "Partial review", tone: "warn" });
  } else {
    pills.push({ label: "Reviewed", tone: "ok" });
  }

  if (about.only) pills.push({ label: "Unstated", tone: "warn" });
  if (found) {
    const sensitive = found.files.workflows.length + found.files.release.length + (found.setup?.files.length ?? 0);
    if (sensitive > 0) pills.push({ label: sensitive === 1 ? "Workflow/script" : `${sensitive} CI/release files`, tone: "warn" });
    if (found.packages.added.length > 0) pills.push({ label: `+${found.packages.added.length} dep${found.packages.added.length === 1 ? "" : "s"}`, tone: "warn" });
    if (found.packages.updated.some((p) => p.moved)) pills.push({ label: "Source changed", tone: "bad" });
    if ((vetted?.unknown ?? []).some((p) => p.removed)) pills.push({ label: "Removed crate", tone: "bad" });
    if (found.without.length > 0) pills.push({ label: `${found.without.length} no-PR`, tone: "warn" });
    if (doubts?.calls?.length > 0) pills.push({ label: "Unpinned call", tone: "warn" });
    if (!found.base || found.base.kind !== "confirmed") pills.push({ label: !found.base ? "First release" : "Unconfirmed base", tone: "neutral" });
  }
  return pills;
}

export function canBeginStartingPoint({ found, vetted, begun }) {
  return Boolean(found?.base && !begun && vetted?.unknown?.some(({ checksum }) => checksum));
}

/** Tick calm, non-blocked releases up to `most` (used by "Select ready"). */
export function initialSelection(releases, most) {
  const selected = new Set();
  for (const r of releases) {
    if (!r.closely && !r.problem && selected.size < most) selected.add(r.key);
  }
  return selected;
}

/**
 * Determine which releases the queue action dock acts on:
 * - When multiple releases are waiting and one or more checkboxes are ticked, act on those checked releases (batch mode).
 * - When a refresh cleared the active release or batch selection (`requirePick`), disable actions until the user picks again.
 * - When only one release is waiting, act on it directly without requiring a checkbox.
 * - When multiple releases are waiting with no checkboxes ticked and the inspector pane is visible, act on the currently inspected release.
 * - On narrow viewports with multiple releases and no checkboxes ticked, wait until the user opens a release or ticks checkboxes.
 */
export function resolveActionTargets(releases, selected, activeKey, { hasInspector = true, requirePick = false } = {}) {
  if (releases.length > 1 && selected.size > 0) {
    const checked = releases.filter((r) => selected.has(r.key));
    if (checked.length > 0) return { mode: "batch", releases: checked };
  }
  if (requirePick) {
    return { mode: "none", releases: [] };
  }
  if (releases.length === 1) {
    return { mode: "active", releases: [releases[0]] };
  }
  if (hasInspector && activeKey) {
    const active = releases.find((r) => r.key === activeKey);
    if (active) return { mode: "active", releases: [active] };
  }
  return { mode: "none", releases: [] };
}

/**
 * Reconcile active release and checkbox selection after a queue load or refresh:
 * - On the first non-empty load (or after returning from an outcome), open the topmost release with no checkboxes ticked.
 * - On subsequent refreshes, never silently retarget Confirm/Reject onto another release:
 *   - If all previously checked releases are dropped (or the queue drops to <= 1 release while batch items were checked), clear `selected` and set `requirePick = true`.
 *   - If the previously inspected release disappears while nothing is checked, clear `activeKey` and set `requirePick = true`.
 *   - While `requirePick` is true, keep actions paused across further refreshes until the user explicitly inspects or ticks a release.
 */
export function reconcileQueueState(prev, prevSnapshot, nextReleases, { hasInspector = true } = {}) {
  if (!prev.initialized) {
    const first = (nextReleases.find((r) => r.closely) ?? nextReleases[0])?.key ?? null;
    return {
      initialized: nextReleases.length > 0,
      activeKey: first,
      selected: new Set(),
      requirePick: false,
    };
  }

  const hasKey = (key) => Boolean(key) && nextReleases.some((r) => r.key === key);
  const nextSelected = nextReleases.length <= 1
    ? new Set()
    : reconcileSelection(prev.selected, prevSnapshot, nextReleases);

  const hadActiveTarget = hasInspector || prevSnapshot.size === 1;
  const batchCleared = prev.selected.size > 0 && nextSelected.size === 0;
  const activeChanged = prev.selected.size === 0 && hadActiveTarget && Boolean(prev.activeKey) &&
    reconcileSelection(new Set([prev.activeKey]), prevSnapshot, nextReleases).size === 0;
  const requirePick = nextReleases.length > 0 && (prev.requirePick || batchCleared || activeChanged);
  const nextActiveKey = hasKey(prev.activeKey)
    ? prev.activeKey
    : (!requirePick && nextReleases.length === 1 ? nextReleases[0].key : null);

  return {
    initialized: nextReleases.length > 0,
    activeKey: nextActiveKey,
    selected: nextSelected,
    requirePick,
  };
}

function reviewSignature(release) {
  return JSON.stringify({
    state: release.review?.state ?? "none",
    done: release.review?.done ?? 0,
    runs: release.review?.runs ?? 0,
    reports: (release.reviews ?? [])
      .map(({ run, state, at }) => [run, state, at ?? null])
      .sort((a, b) => a[0] - b[0]),
  });
}

/** Snapshot of risk flags and review identities per release key used to detect changes on refresh. */
export function selectionSnapshot(releases) {
  return new Map(releases.map((r) => [r.key, {
    closely: Boolean(r.closely),
    problem: Boolean(r.problem),
    reviewSig: reviewSignature(r),
  }]));
}

/**
 * Reconcile user selections after a queue refresh:
 * - Drops releases that are no longer waiting.
 * - Unticks a release if it newly became risky (`closely`) or blocked (`problem`).
 * - Unticks a release if its review state or reports changed (so new findings must be re-reviewed).
 * - Preserves unchanged selections on releases that were already risky or blocked (e.g. ticked for rejection).
 */
export function reconcileSelection(prevSelected, prevSnapshot, nextReleases) {
  const byKey = new Map(nextReleases.map((r) => [r.key, r]));
  const kept = new Set();
  for (const key of prevSelected) {
    const item = byKey.get(key);
    if (!item) continue;
    const prev = prevSnapshot.get(key);
    if (prev && (
      (item.closely && !prev.closely) ||
      (item.problem && !prev.problem) ||
      reviewSignature(item) !== prev.reviewSig
    )) continue;
    kept.add(key);
  }
  return kept;
}

/** Parse a unified diff patch into structured lines with old/new line numbers. */
export function parsePatch(patch) {
  const lines = v(patch).split("\n");
  const out = [];
  let oldLine = 0;
  let newLine = 0;
  for (const raw of lines) {
    const hunk = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(raw);
    if (hunk) {
      oldLine = Number(hunk[1]);
      newLine = Number(hunk[2]);
      out.push({ kind: "hunk", oldNum: "", newNum: "", text: raw });
    } else if (raw.startsWith("+")) {
      out.push({ kind: "add", oldNum: "", newNum: newLine++, text: raw });
    } else if (raw.startsWith("-")) {
      out.push({ kind: "del", oldNum: oldLine++, newNum: "", text: raw });
    } else if (raw.startsWith("\\")) {
      out.push({ kind: "meta", oldNum: "", newNum: "", text: raw });
    } else {
      out.push({ kind: "ctx", oldNum: oldLine ? oldLine++ : "", newNum: newLine ? newLine++ : "", text: raw });
    }
  }
  return out;
}
