// Reads from GitHub what a release changes. All of it is about fixed commits, so what is
// read once stays true.

import { care } from "./care.js";
import { isCommit, releaseName } from "./gate.js";
import { packages, changed, unique } from "./lockfile.js";
import { must } from "./problem.js";

const MAX_COMMITS = 2000;
const MAX_LOCK_FILES = 30;
const MAX_RELEASE_PAGES = 10;
/** Longest change of one file that the page shows itself. */
const MAX_PATCH = 20_000;
const MAX_NAMES = 500;

/** Every file at a commit, with what is in it. */
async function files(github, repository, commit) {
  const { tree, truncated } = await github.read(repository, `git/trees/${commit}?recursive=1`, "the files");
  must(Array.isArray(tree) && truncated === false,
    `GitHub doesn't list all files of ${repository.name}, so changes could be missing`);
  return new Map(tree.filter(({ type }) => type !== "tree").map(({ path, mode, sha }) => [path, { mode, sha }]));
}

function difference(before, after) {
  const found = [];
  for (const [path, file] of after) {
    const old = before.get(path);
    if (!old) found.push({ path, change: "added" });
    else if (old.sha !== file.sha || old.mode !== file.mode) found.push({ path, change: "changed" });
  }
  for (const path of before.keys()) if (!after.has(path)) found.push({ path, change: "removed" });
  return found.sort((a, b) => (a.path < b.path ? -1 : 1));
}

/** The site reads what these two bring, if there is a `Cargo.lock`. The others only have a name. */
const READ = new Set(["cargo.lock", "cargo.toml"]);
const isRead = (path) => READ.has(path.toLowerCase().split("/").at(-1));

/** Changed files that can bring dependencies which the site doesn't list. */
export const unlisted = (found) => found.files.dependencies.filter(({ path, unlocked }) => unlocked || !isRead(path));

/** Whether Cargo looks for new versions on its own here, because no `Cargo.lock` says which. */
function isUnlocked({ path, change }, after) {
  const parts = path.split("/");
  const name = parts.pop().toLowerCase();
  // A lock file that is gone matters, and so does a manifest that isn't.
  if (!isRead(name) || (change === "removed") !== (name === "cargo.lock")) return false;
  // One further up doesn't have to cover this folder. It can be a workspace of its own.
  if (change === "removed") return true;
  for (;; parts.pop()) {
    if (after.has([...parts, "Cargo.lock"].join("/"))) return false;
    if (!parts.length) return true;
  }
}

/** Changes that matter where only the workflow comes from. `Cargo.lock` is about the release. */
const isSetup = ({ path }) => care(path).some((kind) => kind !== "dependencies" || !isRead(path));

/** The newest published release that isn't this one. */
export async function published(github, repository, subject) {
  for (let page = 1; page <= MAX_RELEASE_PAGES; page++) {
    const releases = await github.read(repository, `releases?per_page=100&page=${page}`, "the releases");
    for (const { draft, prerelease, tag_name: tag } of releases) {
      if (draft || prerelease || releaseName(tag) === subject.name) continue;
      const commit = await github.tip(repository, "refs/tags/" + tag);
      if (commit && commit !== subject.commit) {
        return { commit, name: releaseName(tag), program: null, kind: "published" };
      }
    }
    if (releases.length < 100) return null;
  }
  must(false, `the last release of ${repository.name} can't be found among its newest ${MAX_RELEASE_PAGES * 100}`);
}

async function history(github, repository, base, commit) {
  const commits = [];
  let status, patches, total;
  for (let page = 1; ; page++) {
    const found = await github.read(repository,
      `compare/${base}...${commit}?per_page=100&page=${page}`, "the commits");
    if (page === 1) {
      ({ status, total_commits: total } = found);
      // Only the first page has files, and only some of them in a large release.
      patches = new Map((found.files ?? []).map(({ filename, patch }) => [filename, patch]));
    }
    commits.push(...found.commits.map(({ sha }) => sha));
    if (commits.length >= Math.min(total, MAX_COMMITS)) break;
    must(found.commits.length, "GitHub doesn't list all commits");
  }
  must(commits.every(isCommit), "GitHub's list of commits has an unexpected form");
  return { commits, total, patches, ahead: status === "ahead" || status === "identical" };
}

/** The pull requests that brought these commits. */
async function pulls(github, repository, commits, release, gaps) {
  const [owner, name] = repository.name.split("/");
  const found = new Map(), without = [];
  let more = 0;
  for (let i = 0; i < commits.length; i += 50) {
    const part = commits.slice(i, i + 50);
    const { repository: data } = await github.query(repository,
      `query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) {
        ${part.map((sha, j) => `c${j}: object(oid: "${sha}") { ... on Commit {
          associatedPullRequests(first: 50) { pageInfo { hasNextPage } nodes { number title merged baseRepository { databaseId } } } } }`).join("\n")}
      } }`, { owner, name });
    part.forEach((sha, j) => {
      const known = data?.[`c${j}`]?.associatedPullRequests;
      must(Array.isArray(known?.nodes), `GitHub doesn't tell the pull requests of commit ${sha}`);
      const merged = known.nodes
        .filter((pull) => pull.merged && pull.baseRepository?.databaseId === repository.id);
      if (known.pageInfo?.hasNextPage) more++;
      for (const { number, title } of merged) found.set(number, title);
      // The pull request of the release's own commit isn't merged yet.
      if (!merged.length && sha !== release) without.push(sha);
    });
  }
  if (more) gaps.push(`GitHub knows more than 50 pull requests for ${more} of the commits. Only those were read.`);
  return { pulls: [...found].map(([number, title]) => ({ number, title })), without };
}

/** Every package that is locked anywhere. A file that isn't understood ends up in `gaps`. */
async function locked(github, repository, tree, gaps) {
  let paths = [...tree.keys()].filter((path) => path.split("/").at(-1) === "Cargo.lock");
  if (paths.length > MAX_LOCK_FILES) {
    gaps.push(`There are ${paths.length} files named Cargo.lock. Only the first ${MAX_LOCK_FILES} were read.`);
    paths = paths.slice(0, MAX_LOCK_FILES);
  }
  const all = await Promise.all(paths.map(async (path) => {
    const { content, encoding } = await github.read(repository, `git/blobs/${tree.get(path).sha}`, path);
    try {
      must(encoding === "base64", "");
      const bytes = Uint8Array.from(atob(content.replaceAll("\n", "")), (c) => c.charCodeAt(0));
      return packages(new TextDecoder().decode(bytes));
    } catch {
      gaps.push(`${path} has an unexpected form, so its dependencies aren't listed.`);
      return [];
    }
  }));
  return unique(all.flat());
}

/** The packages that a commit locks. This fails if some of them can't be read. */
export async function lockedAt(github, repository, commit) {
  const gaps = [];
  const all = await locked(github, repository, await files(github, repository, commit), gaps);
  must(!gaps.length, gaps.join(" ").replace(/\.$/, ""));
  return all;
}

/**
 * Everything that the page shows about a release. `base` is where the look begins: what was
 * confirmed or published last, or null. This fails if GitHub doesn't give a complete answer.
 * What the site itself can't take in is listed in `gaps`.
 */
export async function details(github, repository, subject, base) {
  const { commit, program } = subject;
  const gaps = [];
  const after = await files(github, repository, commit);
  const now = await locked(github, repository, after, gaps);
  // Only what is missing from this release counts here, not what comes after.
  const complete = !gaps.length;
  const before = base ? await files(github, repository, base.commit) : new Map();
  const past = base ? await history(github, repository, base.commit, commit) : null;
  const brought = past && await pulls(github, repository, past.commits, commit, gaps);
  if (past && past.total > past.commits.length) {
    gaps.push(`There are ${past.total} commits. Pull requests were only read for the first ${past.commits.length}.`);
  }

  const list = difference(before, after);
  const of = (kind) => list.filter(({ path }) => care(path).includes(kind)).map((file) => {
    const patch = past?.patches.get(file.path);
    return { ...file, patch: patch && patch.length <= MAX_PATCH ? patch : null, unlocked: isUnlocked(file, after) };
  });
  const [workflows, release, dependencies] = ["workflows", "release", "dependencies"].map(of);
  const other = list.filter(({ path }) => !care(path).length);

  // The workflow can come from another commit than the release, usually from main. The files
  // of the release already say it all if neither this one nor the last one did.
  let setup = null;
  const from = base?.program ?? base?.commit;
  if (program !== commit || from !== base?.commit) {
    const old = from ? await files(github, repository, from) : new Map();
    setup = { from: from ?? null, files: difference(old, await files(github, repository, program)).filter(isSetup) };
  }
  return {
    base,
    gaps,
    commits: past?.total ?? null,
    ahead: past?.ahead ?? null,
    pulls: brought?.pulls ?? [],
    without: brought?.without ?? [],
    files: {
      count: list.length, workflows, release: release.filter(({ path }) => !care(path).includes("workflows")),
      dependencies, other: other.slice(0, MAX_NAMES), more: Math.max(0, other.length - MAX_NAMES),
    },
    setup,
    packages: {
      ...changed(base ? await locked(github, repository, before, gaps) : [], now),
      complete,
      all: now.filter(({ source }) => source),
      own: now.filter(({ source }) => !source).map(({ name, version }) => ({ name, version })),
    },
  };
}

/** Whether there is something that the owner should look at before ticking it. */
export function closely(found) {
  // What somebody published isn't what the owner has confirmed.
  return found.base?.kind !== "confirmed" || found.gaps.length > 0 || !found.ahead || found.without.length > 0 || found.files.workflows.length > 0 ||
    found.files.release.length > 0 || Boolean(found.setup?.files.length) || found.packages.added.length > 0 ||
    found.packages.updated.some(({ moved }) => moved) || unlisted(found).length > 0;
}

