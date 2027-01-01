import { test } from "node:test";
import assert from "node:assert/strict";
import { care } from "../worker/care.js";
import { GitHub } from "../worker/github.js";
import { CRATES_IO, changed, packages, unique } from "../worker/lockfile.js";
import { closely, details, lockedAt, published } from "../worker/release.js";
import { report, statement } from "../worker/reports.js";
import { environments, reporters, wrong } from "../worker/settings.js";

test("files that deserve care are found by their names", () => {
  for (const [path, expected] of Object.entries({
    "src/main.rs": [], "docs/index.md": [], "src/promise.rs": [], "src/clock.rs": [], "src/lock.rs": [],
    "src/blocks/list.json": [], "docs/locking.md": [],
    ".github/workflows/ci.yml": ["workflows"], ".GitHub/Workflows/ci.yml": ["workflows"],
    "tools/setup/action.yml": ["workflows"], ".github/workflows/release.yml": ["workflows", "release"],
    "scripts/publish.sh": ["release"], "crates/widget/build.rs": ["release"],
    "Cargo.lock": ["dependencies"], "web/package-lock.json": ["dependencies"], "web/yarn.lock": ["dependencies"],
    "mise.toml": ["dependencies"], ".mise.toml": ["dependencies"], ".cargo/config.toml": ["dependencies"],
    "requirements_lock.txt": ["dependencies"], "infra/.terraform.lock.hcl": ["dependencies"],
  })) assert.deepEqual(care(path), expected, path);
});

const entry = (name, version, more = `source = "${CRATES_IO}"\nchecksum = "${"0".repeat(64)}"`) =>
  `[[package]]\nname = "${name}"\nversion = "${version}"\n${more}\n`;
const lock = (...entries) => `# Cargo writes this\nversion = 4\n\n${entries.join("\n")}`;

test("the packages of a lock file are read", () => {
  const found = packages(lock(entry("alpha", "1.0.0"), entry("widget", "2.0.0", 'dependencies = [\n "alpha",\n "beta 1.0.0",\n]')));
  assert.deepEqual(found, [
    { name: "alpha", version: "1.0.0", source: CRATES_IO, checksum: "0".repeat(64) },
    { name: "widget", version: "2.0.0", source: null, checksum: null },
  ]);
  assert.equal(unique([...found, ...found]).length, 2);
});

test("a lock file that Cargo wouldn't write is refused", () => {
  for (const text of [
    lock('[[package]]\nname = "a"\n'), lock(entry("a", "1.0.0", 'checksum = "x"')),
    lock(entry("a", "1.0.0", 'name = "b"')), lock(entry("a", "1.0.0", "dependencies = [")),
    lock("package = [{ name = 'hidden' }]"), "<<<<<<< HEAD\n", "", "# Only a comment\n", 'version = 4\n\n[[packag]]\nname = "a"\nversion = "1.0.0"\n', lock(" [[package]]"),
  ]) assert.throws(() => packages(text), text);
});

test("new packages are told apart from updated ones", () => {
  const before = packages(lock(entry("alpha", "1.0.0"), entry("gone", "1.0.0"), entry("widget", "1.0.0", "")));
  const after = packages(lock(entry("alpha", "1.1.0"), entry("fresh", "0.1.0"), entry("widget", "2.0.0", "")));
  const { added, updated, removed } = changed(before, after);
  assert.deepEqual(added.map(({ name }) => name), ["fresh"]);
  assert.deepEqual(updated.map(({ name, version, before }) => [name, version, before]), [["alpha", "1.1.0", ["1.0.0"]]]);
  assert.deepEqual(removed, ["gone"]);
  // The same version from somewhere else, or with other contents, is a change too.
  const fork = packages(lock(entry("gone", "1.0.0", 'source = "git+https://example.org/gone#1234"')));
  assert.equal(changed(before, fork).updated[0].moved, true);
  const altered = before.map((one) => ({ ...one, checksum: one.checksum && "1".repeat(64) }));
  assert.deepEqual(changed(before, altered).updated.map(({ name, moved }) => [name, moved]), [["alpha", true], ["gone", true]]);
  assert.equal(updated[0].moved, false);
  const git = (revision) => packages(lock(entry("gone", "1.0.0", `source = "git+https://example.org/gone?rev=${revision}#${revision}"`)));
  assert.equal(changed(git("1234"), git("5678")).updated[0].moved, true);
  // The name was already known at the new place, and the old place is gone.
  const place = (version, source) => ({ name: "alpha", version, source, checksum: null });
  const both = [place("1.0.0", "registry+a"), place("2.0.0", "registry+b")];
  assert.equal(changed(both, [both[1], place("2.1.0", "registry+b")]).updated[0].moved, true);
  assert.equal(changed(both, [...both, place("2.1.0", "registry+b")]).updated[0].moved, false);
});

test("a release stands out if something in it needs a look", () => {
  const calm = { base: { kind: "confirmed" }, gaps: [], ahead: true, without: [], setup: null,
    files: { workflows: [], release: [], dependencies: [{ path: "Cargo.lock" }, { path: "lib/Cargo.toml" }] },
    packages: { added: [], updated: [{ name: "alpha", moved: false }] } };
  assert.equal(closely(calm), false);
  const file = [{ path: "x" }];
  for (const change of [
    { base: null }, { base: { kind: "published" } }, { gaps: ["Something"] }, { ahead: false }, { without: ["1"] },
    { setup: { files: file } }, { files: { ...calm.files, workflows: file } }, { files: { ...calm.files, release: file } },
    { files: { ...calm.files, dependencies: [{ path: "mise.toml" }] } }, { files: { ...calm.files, dependencies: [{ path: ".cargo/config.toml" }] } },
    { packages: { added: file, updated: [] } }, { packages: { added: [], updated: [{ name: "alpha", moved: true }] } },
  ]) assert.equal(closely({ ...calm, ...change }), true, JSON.stringify(change));
});

test("an incomplete answer isn't taken for an empty one", async () => {
  const base = "1".repeat(40);
  const github = (text, object) => ({
    read: async (_, path) => {
      if (path.startsWith("git/trees")) return { truncated: false, tree: [{ type: "blob", mode: "100644", path: "Cargo.lock", sha: "2".repeat(40) }] };
      if (path.startsWith("git/blobs")) return { encoding: "base64", content: btoa(text) };
      return { status: "ahead", total_commits: 1, commits: [{ sha: commit }], files: [] };
    },
    query: async () => ({ repository: { c0: object } }),
  });
  const good = lock(entry("alpha", "1.0.0")), one = { name: "example/widget", id: 1 };
  const about = { commit, program: commit, name: "1.0.0" }, from = { commit: base, kind: "confirmed" };
  assert.equal((await lockedAt(github(good), one, commit)).length, 1);
  await assert.rejects(lockedAt(github("broken"), one, commit), /unexpected form/);
  assert.equal(closely(await details(github(good, { associatedPullRequests: { nodes: [] } }), one, about, from)), false);
  await assert.rejects(details(github(good, null), one, about, from), /doesn't tell the pull requests/);
});

test("the tools of a workflow from another commit are compared too", async () => {
  const program = "3".repeat(40), old = "4".repeat(40);
  const names = ["mise.toml", ".cargo/config.toml", "Cargo.lock", "src/main.rs"];
  const github = { read: async (_, path) => ({ truncated: false, tree: path.startsWith(`git/trees/${program}`) || path.startsWith(`git/trees/${old}`)
    ? names.filter((name) => name !== "Cargo.lock" || path.includes(program)).map((name) => ({ type: "blob", mode: "100644", path: name, sha: path.slice(10, 50) })) : [],
  status: "identical", total_commits: 0, commits: [], files: [] }) };
  const found = await details(github, { name: "example/widget", id: 1 }, { commit, program, name: "1.0.0" }, { commit: "1".repeat(40), program: old, kind: "confirmed" });
  assert.deepEqual(found.setup.files.map(({ path }) => path), [".cargo/config.toml", "mise.toml"]);
  assert.equal(closely(found), true);
});

/** GitHub with these files, as `{ commit: { path: contents } }`. */
const tree = (commits) => ({ read: async (_, path) => {
  if (path.startsWith("git/blobs")) return { encoding: "base64", content: btoa(lock(entry("alpha", "1.0.0"))) };
  const files = commits[path.slice(10, 50)] ?? {};
  return { truncated: false, tree: Object.entries(files).map(([name, sha]) => ({ type: "blob", mode: "100644", path: name, sha })),
    status: "identical", total_commits: 0, commits: [], files: [] };
} });
const widget = { name: "example/widget", id: 1 }, last = "1".repeat(40);

test("a manifest without a lock file stands out", async () => {
  const look = (before, after) => details(tree({ [last]: before, [commit]: after }), widget,
    { commit, program: commit, name: "1.0.0" }, { commit: last, program: last, kind: "confirmed" }).then(closely);
  assert.equal(await look({ "Cargo.toml": "1" }, { "Cargo.toml": "2" }), true);
  assert.equal(await look({ "Cargo.toml": "1", "Cargo.lock": "1" }, { "Cargo.toml": "2", "Cargo.lock": "1" }), false);
  assert.equal(await look({ "a/b/Cargo.toml": "1", "Cargo.lock": "1" }, { "a/b/Cargo.toml": "2", "Cargo.lock": "1" }), false);
  assert.equal(await look({ "a/Cargo.toml": "1", "b/Cargo.lock": "1" }, { "a/Cargo.toml": "2", "b/Cargo.lock": "1" }), true);
  // Nothing says anymore which versions are used.
  assert.equal(await look({ "Cargo.toml": "1", "Cargo.lock": "1" }, { "Cargo.toml": "1" }), true);
  assert.equal(await look({ "a/Cargo.lock": "1", "Cargo.lock": "1" }, { "Cargo.lock": "1" }), true);
});

test("a workflow that comes from the release now is compared with the last one", async () => {
  const main = "2".repeat(40);
  const github = tree({ [last]: { "mise.toml": "old" }, [main]: { "mise.toml": "new" }, [commit]: { "mise.toml": "old" } });
  const about = { commit, program: commit, name: "1.0.0" };
  const found = await details(github, widget, about, { commit: last, program: main, kind: "confirmed" });
  assert.deepEqual(found.setup, { from: main, files: [{ path: "mise.toml", change: "changed" }] });
  assert.equal(closely(found), true);
  assert.equal((await details(github, widget, about, { commit: last, program: last, kind: "confirmed" })).setup, null);
  assert.equal((await details(github, widget, about, null)).setup, null);
});

test("the last release is found behind many others", async () => {
  const github = (count) => ({
    read: async (_, path) => {
      const page = Number(/&page=(\d+)$/.exec(path)[1]);
      const all = [...Array(count).fill({ prerelease: true, tag_name: "v2.0.0-rc" }), { tag_name: "v1.0.0" }];
      return all.slice((page - 1) * 100, page * 100);
    },
    tip: async () => "1".repeat(40),
  });
  const find = (count) => published(github(count), { name: "example/widget" }, { name: "2.0.0", commit });
  assert.equal((await find(250)).name, "1.0.0");
  await assert.rejects(find(1000), /can't be found among its newest 1000/);
});

const commit = "a".repeat(40);

test("a statement names a complete commit and ref", () => {
  assert.deepEqual(statement({ commit, ref: "refs/heads/release/1.2.3" }), { commit, ref: "refs/heads/release/1.2.3" });
  for (const wrong of [null, [], {}, { commit }, { commit: "abc", ref: "refs/heads/main" }, { commit, ref: "main" },
    { commit, ref: "refs/heads/../../x" }, { commit, ref: "refs/heads/a?b" }, { commit, ref: "refs/pull/1/merge" },
    { commit, ref: "refs/heads/main", version: "1" }]) assert.throws(() => statement(wrong), JSON.stringify(wrong));
});

test("a report has a fixed form", () => {
  const review = { kind: "review", commit, state: "done", summary: "Nothing found",
    findings: [{ severity: "low", text: "Look at this", path: "src/main.rs", line: 3 }], read: ["src/"],
    packages: [{ name: "alpha", version: "1.0.0", checksum: "0".repeat(64) }] };
  assert.equal(report(review).findings[0].line, 3);
  assert.equal(report({ kind: "notes", commit, state: "running" }).text, null);
  assert.equal(report({ kind: "notes", commit, state: "done", text: "Changes" }).text, "Changes");
  for (const change of [{ kind: "approval" }, { state: "confirmed" }, { state: undefined }, { commit: "main" }, { summary: "" },
    { summary: undefined }, { approve: true }, { findings: {} }, { findings: [{ severity: "none", text: "x" }] },
    { findings: [{ severity: "low", text: "x", line: "3" }] }, { summary: "x".repeat(200_001) },
    { packages: [{ name: "alpha", version: "1", checksum: "x" }] }]) {
    assert.throws(() => report({ ...review, ...change }), JSON.stringify(change).slice(0, 80));
  }
  for (const wrong of [null, "review", []]) assert.throws(() => report(wrong));
});

test("emails need a sender and the binding, and only if they are wanted", () => {
  const names = (env) => wrong(env).map(({ name }) => name).filter((name) => /MAIL/.test(name));
  const EMAIL = { send() {} };
  assert.deepEqual(names({}), []);
  assert.deepEqual(names({ MAIL_FROM: "releases@mail.example.org", EMAIL }), []);
  assert.deepEqual(names({ MAIL_FROM: "releases@mail.example.org" }), ["EMAIL"]);
  assert.deepEqual(names({ MAIL_TO: "me@example.org", EMAIL }), ["MAIL_FROM"]);
  assert.deepEqual(names({ MAIL_FROM: "x", MAIL_TO: "a@example.org, b@example.org", EMAIL }), ["MAIL_FROM", "MAIL_TO"]);
});

test("the settings say what is wrong without quoting it", () => {
  assert.deepEqual(environments({}), ["release"]);
  assert.deepEqual(environments({ ENVIRONMENTS: "release, production" }), ["release", "production"]);
  const good = { "example/widget": { workflows: ["release.yml"], refs: ["refs/heads/main", "refs/heads/release/*"] } };
  assert.deepEqual(reporters({ REPORTERS: JSON.stringify(good) }), good);
  assert.deepEqual(reporters({}), null);
  assert.deepEqual(reporters({ REPORTERS: "{}" }), {});
  for (const bad of ["{", "[]", '{"widget":{"workflows":["a.yml"],"refs":["refs/heads/main"]}}',
    '{"example/widget":{"workflows":["../a.yml"],"refs":["refs/heads/main"]}}', '{"example/widget":{"workflows":["a.yml"],"refs":["*"]}}',
    '{"example/widget":{"workflows":["a.yml"],"refs":["refs/heads/*x"]}}', '{"example/widget":{"workflows":[],"refs":["refs/heads/main"]}}',
    '{"example/widget":{"workflows":["a.yml"]}}', '{"example/widget":{"workflows":["a.yml"],"refs":["refs/heads/main"],"branches":[]}}']) {
    assert.throws(() => reporters({ REPORTERS: bad }), bad);
  }
  const problems = wrong({ APP_ID: "secret-looking", WEBHOOK_SECRET: "short", REPORTERS: "{" });
  assert.deepEqual(problems.map(({ name }) => name), ["APP_ID", "APP_KEY", "WEBHOOK_SECRET", "ACCOUNTS", "PASSKEY", "REPORTERS"]);
  assert.doesNotMatch(JSON.stringify(problems), /secret-looking|short/);
});

test("a comment for GitHub can't carry a decision", async (t) => {
  const sent = [];
  t.mock.method(globalThis, "fetch", async (url, { body }) => {
    sent.push([url, JSON.parse(body)]);
    return url.endsWith("/access_tokens") ? Response.json({ token: "made-up" }) : new Response(null, { status: 204 });
  });
  const github = new GitHub({});
  github.login = async () => "made-up";
  const comment = await github.commenter({ id: 1, name: "example/widget", installation: 5 },
    { run: 7, environment: "release", state: "approved" });
  await comment("Look here", "approved");
  assert.deepEqual(sent.at(-1), ["https://api.github.com/repos/example/widget/actions/runs/7/deployment_protection_rule",
    { environment_name: "release", comment: "Look here" }]);
});
