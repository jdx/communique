import { visible } from "../worker/html.js";

export const v = (text) => (text === null || text === undefined ? "" : visible(String(text)));

/** Text of others on one line, so that it can't look like more than it is. */
export const line = (text) => v(text).replace(/\s+/g, " ").trim();

export const GITHUB = "https://github.com/";

export const many = (n, one, more = one + "s") => `${n.toLocaleString("en")} ${n === 1 ? one : more}`;

export const shortSha = (commit) => (commit ? String(commit).slice(0, 10) : "");

export const linkToRelease = (key) => "/release?key=" + encodeURIComponent(key);

export const linkToStart = (name) => "/vetted/start/" + name.split("/").map(encodeURIComponent).join("/");

/** Opens a link inside the app, unless the browser should open it somewhere else. */
export const follow = (navigate, path) => (event) => {
  if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return;
  event.preventDefault();
  navigate(path);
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

export const VETTED_STATES = {
  reviewed: { label: "Reviewed", tone: "ok" },
  baseline: { label: "Starting point", tone: "neutral" },
  removed: { label: "Taken off", tone: "warn" },
};

const LIGHTS = {
  red: "Don't release this yet",
  yellow: "Check this first",
  green: "Looks fine",
};

const WITHOUT = {
  running: "The review is still running",
  failed: "The review failed",
  stopped: "The review stopped",
  none: "No review",
};

/** `claude-haiku-5-5` as "Claude Haiku 5.5". */
export function modelName(model) {
  const [, kind, version] = /^claude-([a-z]+)-(\d+(?:-\d{1,2})?)(?:-\d{8})?$/.exec(model ?? "") ?? [];
  return kind ? `Claude ${kind[0].toUpperCase()}${kind.slice(1)} ${version.replace("-", ".")}` : line(model);
}

/** What the light of a release says: its color, a heading, the reason and where it comes from. */
export function lightOf({ verdict, review, doubts }) {
  if (!verdict) {
    const state = review?.state ?? "none";
    return {
      color: state === "running" ? "running" : "none",
      title: WITHOUT[state] ?? WITHOUT.none,
      text: review?.runs > 1 && review.done > 0 ? `${review.done} of ${review.runs} waiting runs have a finished review.` : "",
      source: "",
    };
  }
  const color = Object.hasOwn(LIGHTS, verdict.light) ? verdict.light : "yellow";
  if (verdict.text) {
    return { color, title: LIGHTS[color], text: v(verdict.text), source: `${modelName(verdict.model) || "The model"}, after a smoke test of the changes` };
  }
  const worst = ["high", "medium", "low"].find((severity) => review.findings.some((one) => one.severity === severity));
  const found = worst ? `The worst finding of the review is ${worst}.` : "The review found nothing.";
  const serious = worst === "high" || worst === "medium";
  const unread = doubts ? doubts.unread : 1;
  const skipped = review.unread?.length ?? 0;
  return {
    color,
    title: LIGHTS[color],
    text: serious || color === "green" ? found
      : unread > 0 ? `The review didn't read ${doubts ? many(unread, "dependency", "dependencies") : "some dependencies"} that nobody has vetted.`
        : skipped > 0 ? `The review didn't read ${many(skipped, "changed file or folder", "changed files or folders")}.`
          : found,
    source: "The light goes by the findings, because this review gave no usable verdict",
  };
}

export function hasRunningWork(release) {
  if (!release) return false;
  return [release.review, ...(release.reviews ?? []), ...(release.notes ?? [])].some((one) => one?.state === "running");
}

/** What matters about confirming itself, apart from what is in the release. */
export function notices({ problem, about, active, earlier }) {
  const found = [];
  if (problem) found.push({ tone: "bad", text: `This can't be confirmed: ${v(problem)}.` });
  if (active) found.push({ tone: "ok", text: "You confirmed this release. Its jobs go on by themselves for 24 hours." });
  if (about.only) {
    found.push({ tone: "warn", text: "It isn't known what this run publishes, so confirming only counts for this one attempt." });
  }
  if (earlier?.state === "rejected") found.push({ tone: "warn", text: `You rejected this release on ${formatTime(earlier.at)}.` });
  if (earlier?.state === "confirmed" && !active) {
    found.push({ tone: "warn", text: `You confirmed this on ${formatTime(earlier.at)}, but that doesn't cover the jobs that wait now.` });
  }
  return found;
}

const READ_LOCK = new Set(["cargo.lock", "cargo.toml"]);
const unlisted = (found) => found.files.dependencies
  .filter(({ path, unlocked }) => unlocked || !READ_LOCK.has(path.toLowerCase().split("/").at(-1)));

const MOST_NAMED = 60;
const names = (items) => items.slice(0, MOST_NAMED).map(line).join(", ") +
  (items.length > MOST_NAMED ? ` and ${items.length - MOST_NAMED} more` : "");

/** What the site itself finds unusual about a release. It goes by file names, commits and lock files. */
export function siteChecks({ found, doubts, vetted, problem }) {
  if (!found) return [{ title: "The site couldn't read this release, so it checked nothing", detail: line(problem) }];
  const { files, setup, packages, base } = found;
  const items = [];
  const check = (any, title, detail = "") => any && items.push({ title, detail });

  check(!base, "There is no earlier release", "Every file is new.");
  check(base && base.kind !== "confirmed", "The release it is compared with was never confirmed",
    "It is only known from its tag, which somebody could have moved in order to hide changes.");
  check(base && !found.ahead, "It isn't built on top of the release before it", "Commits of that release may be missing.");
  check(files.workflows.length, `Changes ${many(files.workflows.length, "workflow file")}`, names(files.workflows.map(({ path }) => path)));
  check(files.release.length, `Changes ${many(files.release.length, "file")} for releases`, names(files.release.map(({ path }) => path)));
  check(setup?.files.length, `${many(setup?.files.length ?? 0, "file")} changed where the workflow comes from`,
    names((setup?.files ?? []).map(({ path }) => path)));
  check(packages.added.length, many(packages.added.length, "new dependency", "new dependencies"),
    names(packages.added.map(({ name, version }) => `${name} ${version}`)));
  const moved = packages.updated.filter((one) => one.moved);
  check(moved.length, "Dependencies come from another source, or have another checksum", names(moved.map(({ name }) => name)));
  check(unlisted(found).length, "Other files that can bring dependencies changed", names(unlisted(found).map(({ path }) => path)));
  const removed = (vetted?.unknown ?? []).filter((one) => one.removed);
  check(removed.length, "Has versions that were taken off the vetted list", names(removed.map(({ name, version }) => `${name} ${version}`)));
  check(doubts?.calls?.length, "Calls workflows by a branch or a tag", names(doubts?.calls ?? []));
  check(found.without.length, `${many(found.without.length, "commit")} without a merged pull request`, names(found.without));
  for (const gap of found.gaps) check(true, "The comparison is incomplete", line(gap));
  return items;
}

/** Dependencies that are neither on the vetted list nor read by the review. */
export function unreadPackages({ vetted, review }) {
  const id = ({ name, version, checksum }) => JSON.stringify([name, version, checksum]);
  const read = new Set((review?.packages ?? []).map(id));
  return (vetted?.unknown ?? []).filter((one) => !read.has(id(one)));
}

export function canBeginStartingPoint({ found, vetted, begun }) {
  return Boolean(found?.base && !begun && vetted?.unknown?.some(({ checksum }) => checksum));
}

const RANK = { red: 0, yellow: 1, none: 2, running: 3, green: 4 };

/** What needs the owner most comes first. */
export const byLight = (releases) => [...releases].sort((a, b) => RANK[lightOf(a).color] - RANK[lightOf(b).color]);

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
 * - Unticks a release if its review state or reports changed (so the new light has to be seen first).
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
