// Shows the site with made-up data, at http://localhost:8896. Confirming needs a passkey, so
// it only works in a browser with a software one.
import { pathToFileURL } from "node:url";
import { sum } from "./hub.js";
import { checksum, example, lock } from "./data.mjs";
import { origin, serve } from "./site.mjs";

const sha = (text) => sum("demo " + text);

/** One repository with a waiting run. */
function repository(id, name, { version, last, packages, before, change = {}, main = {}, pulls }) {
  const [release, old, program] = ["release", "last", "main"].map((what) => sha(name + what));
  const base = { "src/main.rs": "one\n", ".github/workflows/release.yml": "name: release\n", "scripts/publish.sh": "one\n" };
  const commits = pulls.map(([number]) => sha(name + number));
  return {
    id, installation: 5, name, releases: ["v" + last],
    refs: { "heads/main": program, [`heads/release/${version}`]: release, [`tags/v${last}`]: old },
    trees: {
      [old]: { ...base, "Cargo.lock": lock(before) },
      [release]: { ...base, "src/main.rs": "two\n", "src/cache.rs": "new\n", "Cargo.lock": lock(packages), ...change },
      [program]: { ...base, "Cargo.lock": lock(before), ...main },
    },
    compare: { [`${old}...${release}`]: { commits: [...commits, release] } },
    pulls: Object.fromEntries(pulls.map(([number, title]) => [sha(name + number), title ? [{ number, title }] : []])),
    runs: [{ id: id * 100, head_sha: program, environments: ["release"], display_title: "Publish release" }],
    demo: { release, program, version, last, old, packages },
  };
}

/** So many that nobody wants to look for one in a list. Each has a release, but nothing waits. */
function many() {
  const words = ["amber", "birch", "cedar", "delta", "ember", "fjord", "grove", "harbor", "indigo", "juniper"];
  const crates = (from) => Object.fromEntries(Array.from({ length: 34 }, (_, i) => [`${words[i % 10]}-crate-${from + i}`, `1.${i % 7}.0`]));
  return Array.from({ length: 1000 }, (_, i) => {
    const name = `example/${words[i % 10]}-${words[Math.floor(i / 10) % 10]}${i < 100 ? "" : `-${Math.floor(i / 100)}`}`;
    const commit = sha(name);
    return { id: 1000 + i, installation: 5, name, releases: i % 25 === 24 ? [] : ["v1.4.0"], refs: { "tags/v1.4.0": commit },
      trees: { [commit]: { "Cargo.lock": i % 25 === 23 ? "version = 4\n" : lock(crates(i % 20)) } }, compare: {}, pulls: {}, runs: [] };
  });
}

export function demo() {
  const all = { serde: "1.0.230", tokio: "1.52.0", toml: "1.1.0" };
  return { ...example(), repositories: [
    repository(1, "example/widget", { version: "3.8.0", last: "3.7.2", before: all,
      packages: { ...all, tokio: "1.52.1", "left-padding": "0.1.0" },
      change: { ".github/workflows/release.yml": "two\n", "scripts/publish.sh": "two\n" },
      main: { ".github/workflows/publish.yml": "new\n" },
      pulls: [[2230, "feat(run): show which task failed first"], [2234, "fix(cache): keep entries when the clock goes backwards"],
        [2236, "ci: publish with a shorter job"], [2237, ""]] }),
    repository(2, "example/gadget", { version: "0.14.1", last: "0.14.0", before: all, packages: { ...all, toml: "1.1.1" },
      pulls: [[140, "refactor(store): split reads from writes"], [141, "fix(store): close the file"]] }),
    repository(3, "example/sprocket", { version: "2.0.3", last: "2.0.2", before: all, packages: all,
      pulls: [[58, "fix(cli): say which file couldn't be read"]] }),
    ...many(),
  ], jobs: { 270: "in_progress" } };
}

const notes = `\`widget run\` now says which task failed first, and keeps its cache when the clock goes backwards.

## Added

- **First failure on top** ([#2230](https://github.com/example/widget/pull/2230)): the summary starts with the task that failed first.
  \`\`\`sh
  widget run --all
  \`\`\`

## Fixed

- **The cache keeps its entries** ([#2234](https://github.com/example/widget/pull/2234)): they were lost when the clock went backwards.
- Files that aren't used anymore are closed.

**Full Changelog**: https://github.com/example/widget/compare/v3.7.2...v3.8.0
`;

/** What the jobs of these runs have sent. */
export async function report(site, hub) {
  const [widget, gadget, sprocket] = hub.repositories;
  const send = ({ id, name, demo: { program } }, path, body) => {
    const file = `${name}/.github/workflows/release.yml@refs/heads/main`;
    return site.job(path, body, { repository: name, repository_id: String(id), run_id: String(id * 100), check_run_id: String(id * 70 + 130),
      sha: program, workflow_sha: program, job_workflow_sha: program, workflow_ref: file, job_workflow_ref: file });
  };
  for (const one of [widget, gadget, sprocket]) {
    const { release: commit, version, last, old } = one.demo;
    // The owner has confirmed the last release.
    await site.test("sql", ["INSERT INTO decisions (confirmation, state, repository, repository_name, sha, name, program, only, reviewed, waits, at) " +
      "VALUES ('', 'confirmed', ?, ?, ?, ?, ?, NULL, 1, '[]', ?)", one.id, one.name, old, last, old, Date.now() - 9 * 24 * 60 * 60 * 1000]);
    await send(one, "/api/v1/releases", { commit, ref: `refs/heads/release/${version}` });
    await send(one, "/api/v1/reports", { kind: "notes", commit, state: "done", title: `v${version}: smaller fixes`, text: notes });
  }
  const versions = (all) => Object.entries(all).map(([name, version]) => ({ name, version, checksum: checksum(name, version) }));
  const review = (one, more) => send(one, "/api/v1/reports", { kind: "review", commit: one.demo.release, state: "done",
    summary: "Read all changed files. No sign of malware.", read: ["src/", ".github/", "scripts/"],
    packages: versions(one.demo.packages), ...more });
  const model = "claude-haiku-5-5";
  await review(widget, { summary: "Read all changed files. One thing deserves a look.",
    verdict: { light: "red", model, text: "The publish script downloads a file and runs it without checking its checksum, next to the key for publishing." }, unread: ["tests/fixtures/archive.bin (not text)"],
    findings: [{ severity: "medium", path: "scripts/publish.sh", line: 12, text: "The script now downloads a file from downloads.example.net and doesn't check its checksum." }], });
  await review(sprocket, { verdict: { light: "green", model, text: "Only an error message changed. Nothing has to be looked up first." } });
  await send(gadget, "/api/v1/reports", { kind: "review", commit: gadget.demo.release, state: "running" });
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const hub = demo();
  const site = await serve(hub);
  await report(site, hub);
  console.log(`Ready at ${origin}`);
  process.on("SIGINT", () => site.stop().then(() => process.exit()));
}
