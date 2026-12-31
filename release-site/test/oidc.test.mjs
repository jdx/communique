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
const from = (changes) => reporter({ ...claims(site), ...changes }, rules);
const at = (file, ref = "refs/heads/main") => `example/widget/.github/workflows/${file}@${ref}`;

test("only listed repositories, workflows and branches may report", () => {
  assert.deepEqual(from(), {
    repository: 1, name: "example/widget", ref: "refs/heads/main", workflow: "release.yml", called: "release.yml",
    program: M, run: 7, attempt: 1, job: 70,
  });
  assert.equal(from({ job_workflow_ref: at("publish.yml") }).called, "publish.yml");
  const branch = "refs/heads/release/1.2.3";
  assert.equal(from({ ref: branch, workflow_ref: at("release.yml", branch), job_workflow_ref: at("release.yml", branch) }).ref, branch);
  for (const [what, change] of Object.entries({
    "another repository": { repository: "example/other" },
    "a repository named like a property": { repository: "constructor" },
    "another branch": { ref: "refs/heads/topic", workflow_ref: at("release.yml", "refs/heads/topic") },
    "only the folder": { ref: "refs/heads/release/", workflow_ref: at("release.yml", "refs/heads/release/") },
    "a workflow of another branch": { workflow_ref: at("release.yml", "refs/heads/topic") },
    "another workflow": { workflow_ref: at("ci.yml") },
    "another called workflow": { job_workflow_ref: at("ci.yml") },
    "a called workflow of another repository": { job_workflow_ref: "example/shared/.github/workflows/release.yml@refs/heads/main" },
    "a pull request": { event_name: "pull_request_target" },
    "a workflow of another commit": { workflow_sha: "c".repeat(40) },
    "a called workflow of another commit": { job_workflow_sha: "c".repeat(40) },
    "no commit": { sha: "main" },
    "no run": { run_id: "x" },
  })) assert.throws(() => from(change), { status: 403 }, what);
});

test("the run on GitHub has to be the one of the token", () => {
  const run = { id: 7, repository: { id: 1 }, head_sha: M, run_attempt: 1, status: "in_progress", path: ".github/workflows/release.yml" };
  assert.ok(sameRun(run, from()));
  assert.ok(sameRun({ ...run, path: run.path + "@refs/heads/main" }, from()));
  for (const change of [{ id: 8 }, { repository: { id: 2 } }, { head_sha: "c".repeat(40) }, { run_attempt: 2 },
    { status: "completed" }, { path: ".github/workflows/ci.yml" }]) {
    assert.ok(!sameRun({ ...run, ...change }, from()), JSON.stringify(change));
  }
});
