// The real Worker and its database, with a software passkey. Only GitHub is made up.
import { after, before, beforeEach, test } from "node:test";
import assert from "node:assert/strict";
import { DAY } from "../worker/gate.js";
import { LAST, M, M2, OTHER, R, checksum, example, review, statement } from "./data.mjs";
import { credential, enroll, origin, serve, statusKey } from "./site.mjs";
import { jwks, other } from "./token.mjs";

let site;
before(async () => { site = await serve(example()); }, { timeout: 90_000 });
after(() => site?.stop());

beforeEach(async () => {
  for (const { name } of await site.test("sql", ["SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE '%sqlite%' AND name NOT LIKE '\\_cf%' ESCAPE '\\'"])) {
    await site.test("sql", [`DELETE FROM ${name}`]);
  }
  await site.test("hub", { jwks, ...example() });
  // What was read a minute ago is read again.
  await site.test("ahead", 2 * 60_000);
});

const run = (id, change = {}) => ({ id, head_sha: M, environments: ["release"], ...change });
const answers = async () => (await site.hub()).answers.map(({ run, state }) => `${run} ${state}`);
const add = (...runs) => site.hub((hub) => hub.repositories[0].runs.push(...runs));
const state = (change, body = statement) => site.job("/api/v1/releases", body, change);

test("a job waits until its release is confirmed", async () => {
  assert.equal((await state()).status, 201);
  assert.equal(await site.webhook(site.asks(7)), 202);
  assert.deepEqual(await answers(), []);
  const shown = await site.look();
  assert.match(shown.html, /example\/widget 1\.2\.3/);
  assert.match(shown.html, new RegExp(`/compare/${LAST}\\.\\.\\.${R}`));
  assert.match(shown.html, /2 commits and 1 pull request since 1\.2\.2/);
  assert.match(shown.html, /No review/);
  assert.equal(shown.releases.length, 1);
  assert.ok(!shown.releases[0].ticked);
  const { outcomes } = await site.decide();
  assert.deepEqual(outcomes[0].jobs, [{ run: 7, environment: "release", state: "approved" }]);
  assert.deepEqual(await answers(), ["7 approved"]);
  assert.match((await site.look()).html, /Nothing waits for you.*Confirmed in the last 24 hours/s);
});

test("a job is found without its webhook", async () => {
  await state();
  assert.equal((await site.look()).releases.length, 1);
});

test("one confirmation lets further jobs of the commit through, and repeated ones", async () => {
  await state();
  await site.decide();
  // Another job of the same run.
  await site.hub((hub) => Object.assign(hub.repositories[0].runs[0], { status: "waiting", environments: ["release"] }));
  await site.webhook(site.asks(7));
  // The failed jobs of this run again.
  await site.hub((hub) => Object.assign(hub.repositories[0].runs[0], { status: "waiting", run_attempt: 2, environments: ["release"] }));
  await site.webhook(site.asks(7));
  // A workflow that starts with the published release.
  await add(run(8, { event: "release", head_sha: R, head_branch: "v1.2.3", path: ".github/workflows/npm.yml" }));
  await site.webhook(site.asks(8));
  assert.deepEqual(await answers(), ["7 approved", "7 approved", "7 approved", "8 approved"]);
});

test("without its webhook, a later job is found by the alarm", async () => {
  await state();
  await site.decide();
  await add(run(8, { event: "release", head_sha: R, head_branch: "v1.2.3" }));
  assert.ok(await site.test("alarm") > Date.now());
  assert.deepEqual(await answers(), ["7 approved", "8 approved"]);
});

test("another commit waits again", async () => {
  await state();
  await site.decide();
  // The branch was replaced, and the run repeated.
  await site.hub((hub) => {
    hub.repositories[0].refs["heads/release/1.2.3"] = OTHER;
    Object.assign(hub.repositories[0].runs[0], { status: "waiting", run_attempt: 2, environments: ["release"] });
  });
  assert.equal((await state({ run_attempt: "2" }, { ...statement, commit: OTHER })).status, 201);
  await site.webhook(site.asks(7));
  // The same release, started by a changed workflow of main.
  await site.hub((hub) => { hub.repositories[0].refs["heads/release/1.2.3"] = R; });
  await add(run(8, { head_sha: M2 }));
  assert.equal((await state({ run_id: "8", sha: M2, workflow_sha: M2, job_workflow_sha: M2 })).status, 201);
  await site.webhook(site.asks(8));
  // A run that says nothing about what it publishes, and a tag with another name.
  await add(run(9), run(10, { event: "push", head_sha: R, head_branch: "v9.9.9" }));
  await site.webhook(site.asks(9));
  await site.webhook(site.asks(10));
  assert.deepEqual(await answers(), ["7 approved"]);
  const { html, releases } = await site.look();
  assert.equal(releases.length, 4);
  assert.match(html, /The workflow itself comes from another commit, and changed <b>1 file/);
  assert.match(html, /It isn&#39;t known what this run publishes/);
});

test("a run that stated nothing is only confirmed for this attempt", async () => {
  await site.decide();
  assert.deepEqual(await answers(), ["7 approved"]);
  await site.hub((hub) => Object.assign(hub.repositories[0].runs[0], { status: "waiting", run_attempt: 2, environments: ["release"] }));
  await site.webhook(site.asks(7));
  await add(run(8));
  await site.webhook(site.asks(8));
  assert.deepEqual(await answers(), ["7 approved"]);
});

test("a confirmation expires after 24 hours", async () => {
  await state();
  await site.decide();
  await site.test("ahead", DAY + 1000);
  await add(run(8, { event: "release", head_sha: R, head_branch: "v1.2.3" }));
  await site.webhook(site.asks(8));
  assert.deepEqual(await answers(), ["7 approved"]);
  const { html, releases } = await site.look();
  assert.equal(releases.length, 1);
  assert.match(html, /Your confirmation of .* doesn't cover this job/);
});

test("a rejected release is refused, and a repeated job waits again", async () => {
  await state();
  const { outcomes } = await site.decide("reject");
  assert.equal(outcomes[0].jobs[0].state, "rejected");
  assert.deepEqual(await answers(), ["7 rejected"]);
  await site.hub((hub) => Object.assign(hub.repositories[0].runs[0], { status: "waiting", run_attempt: 2, environments: ["release"] }));
  await site.webhook(site.asks(7));
  assert.deepEqual(await answers(), ["7 rejected"]);
  assert.match((await site.look()).html, /You rejected this on/);
});

test("rejecting a confirmed release ends the confirmation", async () => {
  await state();
  await site.decide();
  const key = /href="(\/release\?key=[^"]+)"/.exec((await site.look()).html)[1];
  const shown = await site.look(key);
  assert.match(shown.html, /You have confirmed this/);
  await site.decide("reject", { shown });
  await add(run(8, { event: "release", head_sha: R, head_branch: "v1.2.3" }));
  await site.webhook(site.asks(8));
  assert.deepEqual(await answers(), ["7 approved"]);
});

test("several releases are confirmed at once, and only those that are ticked", async () => {
  await state();
  await add(run(8, { event: "push" }));
  await site.hub((hub) => hub.repositories[1].runs.push(run(20, { event: "push" })));
  const shown = await site.look();
  assert.equal(shown.releases.length, 3);
  const releases = shown.releases.map(({ key }) => key).filter((key) => !key.startsWith("[2,"));
  assert.equal((await site.decide("confirm-unreviewed", { shown, releases })).outcomes.length, 2);
  assert.deepEqual((await answers()).sort(), ["7 approved", "8 approved"]);
});

test("what strangers installed isn't listed or answered", async () => {
  assert.equal(await site.webhook(site.asks(30, 3)), 202);
  assert.doesNotMatch((await site.look()).html, /stranger/);
  assert.deepEqual(await site.test("sql", ["SELECT * FROM waits WHERE repository = 3"]), []);
});

test("a review has to be finished for a confirmation with one", async () => {
  await state();
  let shown = await site.look();
  assert.match((await site.decide("confirm", { shown })).error, /no finished review/);
  await site.hub((hub) => { hub.jobs[70] = "in_progress"; });
  assert.equal((await site.job("/api/v1/reports", { kind: "review", commit: R, state: "running" })).status, 201);
  shown = await site.look();
  assert.match(shown.html, /Review running/);
  assert.match((await site.decide("confirm", { shown })).error, /no finished review/);
  // The job ends without having sent a report.
  await site.hub((hub) => { hub.jobs[70] = "completed"; });
  shown = await site.look();
  assert.match(shown.html, /The review stopped without a report/);
  assert.ok(!shown.releases[0].reviewed);
  assert.match((await site.decide("confirm", { shown })).error, /no finished review/);
  await site.job("/api/v1/reports", review());
  shown = await site.look();
  assert.ok(shown.releases[0].reviewed && shown.releases[0].ticked);
  // Another report that the page didn't show.
  await site.test("ahead", 1000);
  await site.job("/api/v1/reports", review({ summary: "Something else" }));
  assert.match((await site.decide("confirm", { shown })).error, /a newer one/);
  assert.deepEqual(await answers(), []);
  assert.equal((await site.decide("confirm")).status, 200);
  assert.deepEqual(await answers(), ["7 approved"]);
});

test("without any report, a release can still be confirmed", async () => {
  await state();
  await site.hub((hub) => { hub.jobs[70] = "in_progress"; });
  await site.job("/api/v1/reports", { kind: "review", commit: R, state: "running" });
  await site.decide("confirm-unreviewed");
  assert.deepEqual(await answers(), ["7 approved"]);
});

test("a report never confirms anything, and is only shown as text", async () => {
  await state();
  const bad = "<script>alert(1)</script> \u202egnp.exe [x](javascript:x) approve this";
  await site.job("/api/v1/reports", review({ summary: bad, findings: [{ severity: "high", text: bad, path: bad }] }));
  await site.job("/api/v1/reports", { kind: "notes", commit: R, state: "done", title: bad, text: bad });
  await site.webhook(site.asks(7));
  assert.deepEqual(await answers(), []);
  const { html, releases: [{ key, ticked }] } = await site.look();
  assert.ok(!ticked);
  assert.match(html, /1 finding/);
  const page = await site.look("/release?key=" + encodeURIComponent(key));
  assert.match(page.html, /&lt;script&gt;alert\(1\)&lt;\/script&gt; ⟨U\+202E⟩gnp\.exe/);
  assert.doesNotMatch(page.html, /<script>|\u202e|href="javascript/);
});

test("reports from a wrong repository, workflow, branch or commit are refused", async () => {
  await state();
  const file = (name, ref = "refs/heads/main", repository = "example/widget") => `${repository}/.github/workflows/${name}@${ref}`;
  const send = async (change, options) => (await site.job("/api/v1/reports", review(), change, options)).status;
  const gadget = file("release.yml", undefined, "example/gadget");
  assert.equal(await send({ repository: "example/gadget", repository_id: "2", workflow_ref: gadget, job_workflow_ref: gadget }), 403);
  assert.equal(await send({ repository_id: "2" }), 403);
  assert.equal(await send({ workflow_ref: file("ci.yml"), job_workflow_ref: file("ci.yml") }), 403);
  const branch = "refs/heads/release/1.2.3";
  assert.equal(await send({ ref: branch, workflow_ref: file("release.yml", branch), job_workflow_ref: file("release.yml", branch) }), 403);
  assert.equal(await send({ sha: M2, workflow_sha: M2, job_workflow_sha: M2 }), 403);
  assert.equal(await send({ run_id: "99" }), 502);
  assert.equal(await send({ run_attempt: "2" }), 403);
  assert.equal(await send({ aud: "https://other.example.org" }), 401);
  assert.equal(await send({ exp: 1 }), 401);
  assert.equal(await send({}, { key: other }), 401);
  assert.equal((await site.job("/api/v1/reports", review({ commit: OTHER }))).status, 403);
  // The commit of the workflow isn't the release either.
  assert.equal((await site.job("/api/v1/reports", review({ commit: M }))).status, 403);
  await site.hub((hub) => { hub.repositories[0].runs[0].status = "completed"; });
  assert.equal(await send(), 403);
  assert.deepEqual(await site.test("sql", ["SELECT * FROM reports"]), []);
});

test("a run can only state where a branch or tag is, and only once", async () => {
  assert.equal((await state({}, { ...statement, commit: OTHER })).status, 409);
  assert.equal((await state({}, { commit: R, ref: "refs/heads/release/9.9.9" })).status, 409);
  assert.equal((await state()).status, 201);
  assert.equal((await state()).status, 201);
  await site.hub((hub) => { hub.repositories[0].refs["heads/release/1.2.3"] = OTHER; });
  assert.equal((await state({}, { ...statement, commit: OTHER })).status, 409);
  const tag = { commit: LAST, ref: "refs/tags/v1.2.2" };
  await add(run(8));
  assert.deepEqual(await state({ run_id: "8" }, tag), { status: 201, name: "1.2.2", commit: LAST });
});

test("a replayed or altered passkey answer changes nothing", async () => {
  await state();
  const shown = await site.look();
  for (const passkey of [
    { from: "https://other.example.org" }, { flags: 1 }, { flags: 4 }, { client: { crossOrigin: true } },
    { client: { topOrigin: "https://other.example.org" } }, { client: { challenge: "AAAA" } }, { client: { type: "webauthn.create" } },
  ]) assert.equal((await site.decide("confirm-unreviewed", { shown, passkey })).status, 422, JSON.stringify(passkey));
  // A wrong answer uses up the question.
  const question = await (await site.start(shown, "confirm-unreviewed")).json();
  const right = credential(question.options);
  const altered = structuredClone(right);
  altered.response.signature = altered.response.signature.replace(/.{4}$/, "AAAA");
  assert.equal((await site.post("/confirm/finish", { id: question.id, credential: altered })).status, 422);
  assert.equal((await site.post("/confirm/finish", { id: question.id, credential: right })).status, 422);
  // An answer to one question doesn't fit another one, and a new question ends the last one.
  const first = await (await site.start(shown, "confirm-unreviewed")).json();
  const second = await (await site.start(shown, "reject")).json();
  assert.equal((await site.post("/confirm/finish", { id: first.id, credential: credential(first.options) })).status, 422);
  assert.equal((await site.post("/confirm/finish", { id: second.id, credential: credential(first.options) })).status, 422);
  // Too late.
  const late = await (await site.start(shown, "confirm-unreviewed")).json();
  await site.test("ahead", 121_000);
  assert.equal((await site.post("/confirm/finish", { id: late.id, credential: credential(late.options) })).status, 422);
  assert.deepEqual(await site.test("sql", ["SELECT * FROM decisions"]), []);
  assert.deepEqual(await answers(), []);
});

test("the same answer sent again returns the same result and does nothing", async () => {
  await state();
  const { sent, outcomes } = await site.decide();
  await add(run(8, { event: "push" }));
  const again = await (await site.post("/confirm/finish", sent)).json();
  assert.deepEqual(again, { outcomes });
  assert.deepEqual(await answers(), ["7 approved"]);
  assert.equal((await site.test("sql", ["SELECT * FROM decisions"])).length, 1);
});

test("a passkey that counts has to go on counting", async () => {
  await state();
  assert.equal((await site.decide("reject", { passkey: { counter: 5 } })).status, 200);
  await add(run(8, { event: "push" }));
  for (const counter of [5, 4, 0]) {
    assert.match((await site.decide("confirm-unreviewed", { passkey: { counter } })).error, /passkey/);
  }
  assert.deepEqual(await answers(), ["7 rejected"]);
});

test("only what the page showed can be confirmed", async () => {
  await state();
  const shown = await site.look();
  const [{ key }] = shown.releases;
  const changed = JSON.stringify(JSON.parse(key).with(1, OTHER));
  assert.equal((await site.start(shown, "confirm-unreviewed", [changed])).status, 422);
  assert.equal((await site.start(shown, "confirm-unreviewed", [key, key])).status, 422);
  assert.equal((await site.start(shown, "confirm-unreviewed", [])).status, 422);
  assert.equal((await site.start({ page: "unknown" }, "confirm-unreviewed", [key])).status, 422);
  assert.equal((await site.start(shown, "approve", [key])).status, 422);
  // The run is about another commit by the time that the passkey answers.
  await site.hub((hub) => {
    hub.repositories[0].refs["heads/release/1.2.3"] = OTHER;
    hub.repositories[0].runs[0].run_attempt = 2;
  });
  await state({ run_attempt: "2" }, { ...statement, commit: OTHER });
  const { outcomes } = await site.decide("confirm-unreviewed", { shown });
  assert.equal(outcomes[0].jobs[0].state, "gone");
  assert.deepEqual(await answers(), []);
});

test("an unsigned or altered webhook is refused, and a repeated one does nothing", async () => {
  await state();
  assert.equal(await site.webhook(site.asks(7), { key: null }), 403);
  assert.equal(await site.webhook(site.asks(7), { key: "x".repeat(64) }), 403);
  assert.equal(await site.webhook(site.asks(7), { signed: "sha256=" + "0".repeat(64) }), 403);
  assert.equal(await site.webhook(site.asks(7), { signed: "sha1=" + "0".repeat(40) }), 403);
  assert.deepEqual(await site.test("sql", ["SELECT * FROM waits"]), []);
  assert.equal(await site.webhook({ zen: "…" }, { event: "ping" }), 200);
  assert.equal(await site.webhook({ ...site.asks(7), deployment_callback_url: "https://example.org/" }), 400);
  assert.equal(await site.webhook(site.asks(7, 1, "docs")), 202);
  assert.deepEqual(await site.test("sql", ["SELECT * FROM waits"]), []);
  for (let i = 0; i < 3; i++) assert.equal(await site.webhook(site.asks(7)), 202);
  assert.equal((await site.look()).releases.length, 1);
  await site.decide();
  for (let i = 0; i < 3; i++) assert.equal(await site.webhook(site.asks(7)), 202);
  assert.deepEqual(await answers(), ["7 approved"]);
});

test("a decision that GitHub didn't take is sent again", async () => {
  await state();
  const shown = await site.look();
  await site.hub((hub) => { hub.refuse = true; });
  const { outcomes } = await site.decide("confirm-unreviewed", { shown });
  assert.equal(outcomes[0].jobs[0].state, "failed");
  await site.hub((hub) => { hub.refuse = false; });
  await site.test("alarm");
  assert.deepEqual(await answers(), ["7 approved"]);
});

test("what can't be read completely can't be confirmed", async () => {
  await state();
  await site.hub((hub) => { hub.repositories[0].truncated = true; });
  const shown = await site.look();
  assert.ok(shown.releases[0].problem && !shown.releases[0].ticked);
  assert.match(shown.html, /It can't be confirmed: GitHub doesn&#39;t list all files/);
  assert.match((await site.decide("confirm-unreviewed", { shown })).error, /can't be read completely/);
  assert.equal((await site.decide("reject", { shown })).status, 200);
  await site.hub((hub) => { hub.down = true; });
  assert.match((await site.look()).html, /GitHub answered 503/);
});

test("a job that GitHub doesn't list by environment is still found", async () => {
  await state();
  await site.hub((hub) => Object.assign(hub.repositories[0].runs[0], { hidden: true, jobs: ["completed", "waiting"] }));
  await site.webhook(site.asks(7));
  assert.equal((await site.look()).releases.length, 1);
});

test("a confirmed review puts versions on the list, and the next one skips them", async () => {
  await state();
  const before = await site.job(`/api/v1/releases/${R}`);
  assert.deepEqual(before, { status: 200, name: "1.2.3", commit: R, base: { name: "1.2.2", commit: LAST },
    packages: [{ name: "alpha", version: "1.1.0", checksum: checksum("alpha", "1.1.0") }] });
  assert.equal((await site.job(`/api/v1/releases/${OTHER}`)).status, 403);
  // A version that isn't in the release doesn't get on the list, whatever the report says.
  const more = [{ name: "evil", version: "6.6.6", checksum: "0".repeat(64) }, { name: "alpha", version: "1.1.0", checksum: "f".repeat(64) }];
  await site.job("/api/v1/reports", review({ packages: [...review().packages, ...more] }));
  await site.decide("confirm");
  const list = await site.test("sql", ["SELECT name, version, checksum, state, origin FROM vetted"]);
  assert.deepEqual(list, [{ name: "alpha", version: "1.1.0", checksum: checksum("alpha", "1.1.0"), state: "reviewed", origin: "example/widget 1.2.3" }]);
  await add(run(8));
  await site.hub((hub) => { hub.repositories[0].refs["heads/release/1.2.4"] = OTHER; });
  await state({ run_id: "8" }, { commit: OTHER, ref: "refs/heads/release/1.2.4" });
  const next = await site.job(`/api/v1/releases/${OTHER}`, undefined, { run_id: "8" });
  assert.deepEqual(next.base, { name: "1.2.3", commit: R });
  assert.deepEqual(next.packages.map(({ name }) => name), ["fresh"]);
  // Taken off, it has to be read again, and the page names the releases with it.
  await site.post("/vetted/take-off", { name: "alpha", version: "1.1.0", checksum: checksum("alpha", "1.1.0") });
  assert.match((await site.look("/vetted?search=alp")).html, /Releases that you confirmed with it: <b>example\/widget 1\.2\.3/);
  assert.match((await site.look()).html, /Contains <b>alpha 1\.1\.0<\/b>, which you took off/);
});

test("without a review, no version gets on the list", async () => {
  await state();
  await site.job("/api/v1/reports", review());
  await site.decide("confirm-unreviewed");
  assert.deepEqual(await site.test("sql", ["SELECT * FROM vetted"]), []);
});

test("an own crate is vetted if a confirmed run has published it", async () => {
  await state();
  await site.job("/api/v1/reports", review());
  await site.decide("confirm");
  const published = (change) => ({ num: "1.2.3", checksum: checksum("own", "1"), trustpub_data: { provider: "github", repository: "example/widget", run_id: "7", ...change } });
  await site.test("sql", ["UPDATE own_crates SET name = 'own-crate', version = '1.2.3'"]);
  await site.hub((hub) => {
    const gadget = hub.repositories[1];
    gadget.trees[M]["Cargo.lock"] += `\n[[package]]\nname = "own-crate"\nversion = "1.2.3"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "${checksum("own", "1")}"\n`;
    gadget.runs.push(run(20, { event: "push" }));
    hub.crates["own-crate/1.2.3"] = published({ run_id: "8" });
  });
  const vetted = async () => (await site.test("sql", ["SELECT name FROM vetted WHERE name = 'own-crate'"])).length;
  await site.look();
  assert.equal(await vetted(), 0);
  await site.hub((hub) => { hub.crates["own-crate/1.2.3"] = published(); });
  await site.test("ahead", 61 * 60_000);
  await site.look();
  assert.equal(await vetted(), 1);
});

test("the newest release can be the starting point, with the passkey", async () => {
  const question = await (await site.post("/confirm/start", { action: "baseline", repository: 1 })).json();
  assert.equal(question.covers, "1 versions from example/widget 1.2.2");
  assert.equal((await site.test("sql", ["SELECT * FROM vetted"])).length, 0);
  await site.post("/confirm/finish", { id: question.id, credential: credential(question.options) });
  assert.match((await site.look("/vetted")).html, /alpha 1\.0\.0.*starting point, not reviewed/s);
});

test("another page can read what waits, and nothing else", async () => {
  await state();
  await site.job("/api/v1/reports", review({ summary: "private finding" }));
  const ask = (key, path = "/api/v1/waiting", method = "GET") => fetch(origin + path, { method, headers: { authorization: `Bearer ${key}`, "x-test": "signed-out" } });
  const answer = await (await ask(statusKey)).json();
  const [{ url, since, ...one }] = answer.waiting;
  assert.deepEqual(one, { repository: "example/widget", name: "1.2.3", commit: R, jobs: 1, review: "done" });
  assert.ok(url.startsWith(origin + "/release?key=") && Date.parse(since));
  assert.doesNotMatch(JSON.stringify(answer), /private finding/);
  assert.equal((await ask("x".repeat(64))).status, 403);
  for (const path of ["/", "/vetted", "/confirm/start"]) assert.equal((await ask(statusKey, path)).status, 403);
  assert.equal((await ask(statusKey, "/api/v1/reports", "POST")).status, 401);
});

test("only the owner and this site itself can use the pages", async () => {
  await state();
  const get = (path, headers) => fetch(origin + path, { headers });
  assert.equal((await get("/", { "x-test": "signed-out" })).status, 403);
  assert.equal((await get("/", { "sec-fetch-site": "cross-site", "sec-fetch-dest": "iframe" })).status, 403);
  assert.equal((await get("/", { "sec-fetch-site": "cross-site", "sec-fetch-dest": "document" })).status, 200);
  const page = await get("/", {});
  assert.match(page.headers.get("content-security-policy"), /default-src 'none'.*frame-ancestors 'none'/);
  for (const headers of [{ origin: "https://other.example.org" }, { "sec-fetch-site": "cross-site" }, { "content-type": "text/plain" }, { "x-test": "signed-out" }]) {
    assert.equal((await site.post("/confirm/start", {}, headers)).status, 403, JSON.stringify(headers));
  }
  assert.equal((await site.post("/confirm/list", {})).status, 403);
  assert.equal((await get("/release?key=[1]", {})).status, 200);
  assert.equal((await get("/nothing", {})).status, 404);
});

test("a confirmed commit that is gone isn't compared with", async () => {
  await state();
  await site.decide();
  await add(run(8));
  await site.hub((hub) => {
    delete hub.repositories[0].trees[R];
    hub.repositories[0].refs["heads/release/1.2.4"] = OTHER;
  });
  await state({ run_id: "8" }, { commit: OTHER, ref: "refs/heads/release/1.2.4" });
  assert.match((await site.look()).html, /since 1\.2\.2, the newest release/);
});

test("a webhook that is faster than GitHub's list is tried again", async () => {
  await state();
  await site.decide();
  await add(run(8, { event: "release", head_sha: R, head_branch: "v1.2.3", environments: [], status: "in_progress" }));
  await site.webhook(site.asks(8));
  await site.hub((hub) => Object.assign(hub.repositories[0].runs[1], { environments: ["release"], status: "waiting" }));
  await site.test("alarm");
  assert.deepEqual(await answers(), ["7 approved", "8 approved"]);
});

test("the enroll program only takes a passkey for its own address", async () => {
  const elsewhere = await enroll((options) => credential(options, { create: true, from: "https://other.example.org" }));
  assert.notEqual(elsewhere.code, 0);
  assert.equal(elsewhere.passkey, "");
  assert.match(await (await fetch(origin + "/enroll")).text(), /src="\/enroll\.js"/);
});
