import { test } from "node:test";
import assert from "node:assert/strict";
import { reporter, sameRun, verifyToken } from "../worker/oidc.js";
import { M, claims, jwks, other, sign } from "./token.mjs";

const site = "https://releases.example.org";
globalThis.fetch = async (url) => {
  assert.equal(url, "https://token.actions.githubusercontent.com/.well-known/jwks");
  return Response.json(jwks);
};
const refused = (token, status = 401) => assert.rejects(verifyToken(token, site), { status });

test("a token of GitHub for this site is accepted", async () => {
  assert.equal((await verifyToken(sign(claims(site)), site)).run_id, "7");
});

test("no other token is accepted", async () => {
  const now = Math.floor(Date.now() / 1000);
  await refused(sign(claims("https://other.example.org")));
  await refused(sign({ ...claims(site), aud: [site, "https://other.example.org"] }));
  await refused(sign({ ...claims(site), iss: "https://token.example.org" }));
  await refused(sign({ ...claims(site), exp: now - 1 }));
  await refused(sign({ ...claims(site), exp: undefined }));
  await refused(sign({ ...claims(site), nbf: now + 600 }));
  await refused(sign(claims(site), { key: other }));
  await refused(sign(claims(site), { header: { alg: "none" } }));
  await refused(sign(claims(site), { header: { alg: "HS256" } }));
  await refused(sign(claims(site), { header: { kid: "unknown" } }));
  const [head, , signature] = sign(claims(site)).split(".");
  const changed = Buffer.from(JSON.stringify({ ...claims(site), repository: "example/other" })).toString("base64url");
  await refused([head, changed, signature].join("."));
  for (const wrong of [undefined, "", "a.b", "a.b.c", "..", "x".repeat(20_000)]) await refused(wrong);
});

const rules = { "example/widget": { workflows: ["release.yml", "publish.yml"], refs: ["refs/heads/main", "refs/heads/release/*"] } };
const at = (file, ref = "refs/heads/main", repository = "example/widget") => `${repository}/.github/workflows/${file}@${ref}`;
const under = (rules) => (changes) => reporter({ ...claims(site), ...changes }, ["example"], rules);
const from = under(null), limited = under(rules);
const everywhere = (ref, repository) => ({ ref, workflow_ref: at("release.yml", ref, repository), job_workflow_ref: at("release.yml", ref, repository) });

const sharedAt = (ref, repository = "example/shared") =>
  ({ job_workflow_ref: at("library.yml", ref, repository), job_workflow_sha: "d".repeat(40) });

/** Refused with and without the setting. */
const NEVER = {
  "a stranger's repository": { repository: "stranger/widget", ...everywhere("refs/heads/main", "stranger/widget") },
  "an account named like a property": { repository: "constructor/widget", ...everywhere("refs/heads/main", "constructor/widget") },
  "no repository": { repository: undefined },
  "a tag": everywhere("refs/tags/v1.2.3"),
  "a pull request's branch": everywhere("refs/pull/3/merge"),
  "a workflow of another branch": { workflow_ref: at("release.yml", "refs/heads/topic") },
  "a called workflow of another branch": { job_workflow_ref: at("release.yml", "refs/heads/topic") },
  "a workflow of another repository": { workflow_ref: at("release.yml", undefined, "example/shared") },
  "a called workflow of another repository": { job_workflow_ref: at("release.yml", undefined, "example/shared") },
  "a called workflow of a stranger": { job_workflow_ref: at("release.yml", undefined, "stranger/widget") },
  "a stranger's workflow by its commit": sharedAt("d".repeat(40), "stranger/shared"),
  "a shared workflow by a branch": sharedAt("refs/heads/main"),
  "a shared workflow by a tag": sharedAt("refs/tags/v1.2.3"),
  "a shared workflow by a short commit": sharedAt("d".repeat(7)),
  "a shared workflow that ran another commit": { ...sharedAt("d".repeat(40)), job_workflow_sha: "e".repeat(40) },
  "a shared workflow without its commit": { ...sharedAt("d".repeat(40)), job_workflow_sha: undefined },
  "this repository by another commit": sharedAt("d".repeat(40), "example/widget"),
  "a shared workflow in a folder": { job_workflow_ref: `example/shared/.github/workflows/a/library.yml@${"d".repeat(40)}`, job_workflow_sha: "d".repeat(40) },
  "a shared workflow called by a topic branch's file": { ...sharedAt("d".repeat(40)), workflow_ref: at("release.yml", "refs/heads/topic") },
  "a file elsewhere": { workflow_ref: "example/widget/dynamic/release.yml@refs/heads/main" },
  "a file in a folder": { workflow_ref: at("a/release.yml") },
  "no workflow": { workflow_ref: undefined },
  "a workflow of another commit": { workflow_sha: "c".repeat(40) },
  "a called workflow of another commit": { job_workflow_sha: "c".repeat(40) },
  "no commit": { sha: "main" },
  "no run": { run_id: "x" },
};
for (const event of ["pull_request_target", "pull_request", "pull_request_review", "issue_comment", "issues", "workflow_run", "discussion",
  "discussion_comment", "fork", "watch", "release", "repository_dispatch", "merge_group", "constructor", undefined]) {
  NEVER[`the event ${event}`] = { event_name: event };
}

test("a workflow of the repository's own branch may report, without being listed", () => {
  assert.deepEqual(from(), {
    repository: 1, name: "example/widget", ref: "refs/heads/main", event: "workflow_dispatch", workflow: "release.yml",
    called: "release.yml", shared: null, program: M, run: 7, attempt: 1, job: 70,
  });
  for (const event of ["push", "schedule"]) assert.equal(from({ event_name: event }).event, event);
  assert.equal(from({ workflow_ref: at("ci.yml") }).workflow, "ci.yml");
  assert.equal(from({ job_workflow_ref: at("publish.yml") }).called, "publish.yml");
  const shared = from(sharedAt("d".repeat(40)));
  assert.equal(shared.called, "example/shared/library.yml");
  // Its commit is another one than that of the calling file.
  assert.deepEqual([shared.workflow, shared.program], ["release.yml", M]);
  assert.deepEqual(shared.shared, { name: "example/shared", file: "library.yml", commit: "d".repeat(40) });
  // Which branch is the default one is GitHub's to say, so this is compared later.
  assert.equal(from(everywhere("refs/heads/trunk")).ref, "refs/heads/trunk");
  const upper = { repository: "Example/widget", ...everywhere("refs/heads/main", "Example/widget") };
  assert.equal(from(upper).name, "Example/widget");
  for (const [what, change] of Object.entries(NEVER)) assert.throws(() => from(change), { status: 403 }, what);
});

test("REPORTERS limits it further, and allows nothing else", () => {
  assert.deepEqual(limited(), from());
  assert.equal(limited({ job_workflow_ref: at("publish.yml") }).called, "publish.yml");
  assert.equal(limited(sharedAt("d".repeat(40))).called, "example/shared/library.yml");
  assert.throws(() => limited({ ...sharedAt("d".repeat(40)), workflow_ref: at("ci.yml") }), { status: 403 });
  assert.equal(limited(everywhere("refs/heads/release/1.2.3")).ref, "refs/heads/release/1.2.3");
  const generous = under({ ...rules, "stranger/widget": rules["example/widget"],
    "example/widget": { workflows: ["release.yml", "publish.yml"], refs: ["refs/heads/*", "refs/tags/*"] } });
  for (const [what, change] of Object.entries(NEVER)) {
    assert.throws(() => limited(change), { status: 403 }, what);
    assert.throws(() => generous(change), { status: 403 }, what);
  }
  for (const [what, change] of Object.entries({
    "another repository": { repository: "example/other", ...everywhere("refs/heads/main", "example/other") },
    "another branch": everywhere("refs/heads/topic"),
    "only the folder": everywhere("refs/heads/release/"),
    "another workflow": { workflow_ref: at("ci.yml") },
    "another called workflow": { job_workflow_ref: at("ci.yml") },
  })) {
    assert.throws(() => limited(change), { status: 403 }, what);
    assert.throws(() => under({})(change), { status: 403 }, what);
  }
  assert.throws(() => under({})(), { status: 403 });
  assert.throws(() => reporter({ ...claims(site), repository: "example/constructor", ...everywhere("refs/heads/main", "example/constructor") },
    ["example"], {}), { status: 403 });
});

test("the run on GitHub has to be the one of the token", () => {
  const run = { id: 7, repository: { id: 1 }, head_sha: M, run_attempt: 1, status: "in_progress", event: "workflow_dispatch",
    path: ".github/workflows/release.yml" };
  assert.ok(sameRun(run, from()));
  assert.ok(sameRun({ ...run, path: run.path + "@refs/heads/main" }, from()));
  for (const change of [{ id: 8 }, { repository: { id: 2 } }, { head_sha: "c".repeat(40) }, { run_attempt: 2 },
    { status: "completed" }, { event: "pull_request_target" }, { path: ".github/workflows/ci.yml" }]) {
    assert.ok(!sameRun({ ...run, ...change }, from()), JSON.stringify(change));
  }
});
