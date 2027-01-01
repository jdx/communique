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
  // What was read a minute ago is read again, and the list of repositories in any case.
  await site.test("ahead", 2 * 60_000);
  await site.test("settings", {});
});

const run = (id, change = {}) => ({ id, head_sha: M, environments: ["release"], ...change });
const answers = async () => (await site.hub()).answers.map(({ run, state }) => `${run} ${state}`);
const add = (...runs) => site.hub((hub) => hub.repositories[0].runs.push(...runs));
const state = (change, body = statement) => site.job("/api/v1/releases", body, change);
/** As if the owner had confirmed 1.2.2 two days ago. */
const confirmed = (id = 1, name = "example/widget", sha = LAST, version = "1.2.2") => site.test("sql", ["INSERT INTO decisions " +
  "(confirmation, state, repository, repository_name, sha, name, program, only, reviewed, waits, at) VALUES ('', 'confirmed', ?, ?, ?, ?, ?, NULL, 1, '[]', ?)",
id, name, sha, version, M, Date.now() - 2 * DAY]);

test("a job waits until its release is confirmed", async () => {
  assert.equal((await state()).status, 201);
  assert.equal(await site.webhook(site.asks(7)), 202);
  assert.deepEqual(await answers(), []);
  const shown = await site.look();
  assert.equal(shown.releases.length, 1);
  const [one] = shown.releases;
  assert.equal(one.repository.name, "example/widget");
  assert.equal(one.about.name, "1.2.3");
  assert.equal(one.about.commit, R);
  assert.equal(one.found.base.commit, LAST);
  assert.equal(one.found.base.name, "1.2.2");
  assert.equal(one.found.commits, 2);
  assert.equal(one.found.pulls.length, 1);
  assert.equal(one.review.state, "none");
  assert.ok(!one.ticked);
  const { outcomes } = await site.decide();
  assert.deepEqual(outcomes[0].jobs, [{ run: 7, environment: "release", state: "approved" }]);
  assert.deepEqual(await answers(), ["7 approved"]);
  const after = await site.look();
  assert.equal(after.releases.length, 0);
  assert.equal(after.data.confirmed.length, 1);
});

test("a job is found without its webhook", async () => {
  await state();
  assert.equal((await site.look()).releases.length, 1);
});

test("only repositories where something happened are searched", async () => {
  await site.hub((hub) => {
    for (let id = 1000; id < 1250; id++) {
      hub.repositories.push({ id, name: `example/other-${id}`, installation: hub.repositories[0].installation, runs: [], refs: {}, trees: {}, compare: {}, releases: [] });
    }
  });
  const { data, releases } = await site.look();
  assert.equal(releases.length, 1);
  assert.ok(data.repositories.includes("example/other-1249"));
  const { searched } = await site.hub();
  assert.ok(!searched.some((name) => name.startsWith("example/other-")), searched.join());
});

test("a job is found by its statement, or by a webhook that failed", async () => {
  await site.hub((hub) => { hub.repositories[0].silent = true; });
  assert.equal((await site.look()).releases.length, 0);
  const others = Array(100).fill({ event: "ping", repository_id: null, status_code: 200 });
  await site.hub((hub) => { hub.deliveries = [...others, { event: "deployment_protection_rule", repository_id: 1, status_code: 502 }]; });
  assert.equal((await site.look()).releases.length, 1);
  await site.test("sql", ["DELETE FROM waits"]);
  // No answer at all isn't a failure for GitHub, so it is only found while it is new.
  await site.hub((hub) => { hub.deliveries = [...others, { event: "deployment_protection_rule", repository_id: 1, status_code: 0 }]; });
  assert.equal((await site.look()).releases.length, 0);
  await site.hub((hub) => { hub.deliveries.shift(); });
  assert.equal((await site.look()).releases.length, 1);
  await site.test("sql", ["DELETE FROM waits"]);
  await site.hub((hub) => { hub.deliveries = []; });
  assert.equal((await site.look()).releases.length, 0);
  await state();
  assert.equal((await site.look()).releases.length, 1);
});

test("what is known is shown if GitHub doesn't list the webhooks", async () => {
  await state();
  await site.hub((hub) => { hub.forgetful = true; });
  const { data, releases } = await site.look();
  assert.equal(releases.length, 1);
  assert.deepEqual(data.failed, [{ name: "Lost webhooks", why: "GitHub answered 503 for the webhooks of the App" }]);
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
  // The branch was replaced, and a new run started.
  await site.hub((hub) => { hub.repositories[0].refs["heads/release/1.2.3"] = OTHER; });
  await add(run(11));
  assert.equal((await state({ run_id: "11" }, { ...statement, commit: OTHER })).status, 201);
  await site.webhook(site.asks(11));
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
  const { releases } = await site.look();
  assert.equal(releases.length, 4);
  assert.ok(releases.some((r) => r.found?.setup?.files?.length === 1));
  assert.ok(releases.some((r) => r.about.only !== null));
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
  const { releases } = await site.look();
  assert.equal(releases.length, 1);
  assert.equal(releases[0].earlier?.state, "confirmed");
  assert.equal(releases[0].active, false);
});

test("a rejected release is refused, and a repeated job waits again", async () => {
  await state();
  const { outcomes } = await site.decide("reject");
  assert.equal(outcomes[0].jobs[0].state, "rejected");
  assert.deepEqual(await answers(), ["7 rejected"]);
  await site.hub((hub) => Object.assign(hub.repositories[0].runs[0], { status: "waiting", run_attempt: 2, environments: ["release"] }));
  await site.webhook(site.asks(7));
  assert.deepEqual(await answers(), ["7 rejected"]);
  assert.equal((await site.look()).releases[0].earlier?.state, "rejected");
});

test("rejecting a confirmed release ends the confirmation", async () => {
  await state();
  await site.decide();
  const [{ repository, about }] = (await site.look()).data.confirmed;
  const key = "/release?key=" + encodeURIComponent(JSON.stringify([repository.id, about.commit, about.name, about.program, about.only]));
  const shown = await site.look(key);
  assert.equal(shown.releases[0].active, true);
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
  const after = await site.look();
  assert.ok(!after.data.repositories.some((name) => name.includes("stranger")));
  assert.ok(!after.releases.some((r) => r.repository.name.includes("stranger")));
  assert.deepEqual(await site.test("sql", ["SELECT * FROM waits WHERE repository = 3"]), []);
});

test("a repeated run can't state another commit", async () => {
  await state();
  await site.decide();
  // Only the failed jobs are repeated. They still publish what the first attempt has found out.
  await site.hub((hub) => {
    hub.repositories[0].refs["heads/release/1.2.3"] = OTHER;
    Object.assign(hub.repositories[0].runs[0], { status: "waiting", run_attempt: 2, environments: ["release"] });
  });
  assert.match((await state({ run_attempt: "2" }, { ...statement, commit: OTHER })).error, /Start a new one/);
  assert.equal((await state({ run_attempt: "2" }, { commit: LAST, ref: "refs/tags/v1.2.2" })).status, 409);
});

test("a run that publishes its own commit can't state another one", async () => {
  await add(run(8, { event: "push", head_sha: M }));
  assert.equal((await state({ run_id: "8", event_name: "push" })).status, 409);
  assert.equal((await state({ run_id: "8", event_name: "push" }, { commit: M, ref: "refs/heads/main" })).status, 201);
});

test("a release that was rejected later isn't what the next one is compared with", async () => {
  await confirmed();
  await state();
  await site.decide();
  const [{ repository, about }] = (await site.look()).data.confirmed;
  const key = "/release?key=" + encodeURIComponent(JSON.stringify([repository.id, about.commit, about.name, about.program, about.only]));
  await add(run(8));
  await site.hub((hub) => { hub.repositories[0].refs["heads/release/1.2.4"] = OTHER; });
  await state({ run_id: "8" }, { commit: OTHER, ref: "refs/heads/release/1.2.4" });
  let base = (await site.look()).releases[0].found.base;
  assert.deepEqual({ name: base.name, kind: base.kind }, { name: "1.2.3", kind: "confirmed" });
  await site.decide("reject", { shown: await site.look(key) });
  base = (await site.look()).releases[0].found.base;
  assert.deepEqual({ name: base.name, kind: base.kind }, { name: "1.2.2", kind: "confirmed" });
});

test("only a calm release with a complete review is ticked", async () => {
  await confirmed();
  await state();
  const ticked = async (change) => {
    await site.test("ahead", 1000);
    await site.job("/api/v1/reports", review(change));
    const { releases: [one] } = await site.look();
    return [one.ticked, one];
  };
  assert.equal((await ticked())[0], true);
  for (const [change, check] of [
    [{ unread: ["tests/data.bin"] }, (r) => assert.deepEqual(r.review.unread, ["tests/data.bin"])],
    [{ packages: [] }, (r) => assert.equal(r.doubts.unread, 1)],
    [{ findings: [{ severity: "low", text: "Look" }] }, (r) => assert.equal(r.review.findings.length, 1)],
  ]) {
    const [is, one] = await ticked(change);
    assert.equal(is, false);
    check(one);
  }
  await ticked();
  await site.hub((hub) => { hub.repositories[0].runs[0].referenced_workflows = [
    { path: "example/widget/.github/workflows/publish.yml@refs/heads/main", sha: M },
    { path: `example/shared/.github/workflows/a.yml@${OTHER}`, sha: OTHER }]; });
  assert.equal((await site.look()).releases[0].ticked, true);
  await site.hub((hub) => { hub.repositories[0].runs[0].referenced_workflows.push({ path: "example/shared/.github/workflows/b.yml@v1", sha: OTHER }); });
  const shown = await site.look();
  assert.equal(shown.releases[0].ticked, false);
  assert.deepEqual(shown.releases[0].doubts.calls, ["example/shared/.github/workflows/b.yml@v1"]);
});

test("a workflow that comes from the release now is compared with the last one", async () => {
  await confirmed();
  await site.hub((hub) => {
    const [widget] = hub.repositories;
    widget.trees[M]["mise.toml"] = "old";
    widget.trees[R]["mise.toml"] = widget.trees[LAST]["mise.toml"] = "new";
    widget.runs = [run(8, { event: "push", head_sha: R, head_branch: "release/1.2.3" })];
  });
  const shown = await site.look();
  assert.equal(shown.releases[0].about.program, R);
  assert.equal(shown.releases[0].about.commit, R);
  assert.equal(shown.releases[0].found.setup.files.length, 1);
  assert.ok(!shown.releases[0].ticked);
  const detail = await site.look("/release?key=" + encodeURIComponent(shown.releases[0].key));
  assert.equal(detail.releases[0].found.setup.from, M);
});

test("a review that arrives during the passkey prompt stops the confirmation", async () => {
  await state();
  const finish = async (action) => {
    const question = await (await site.start(await site.look(), action)).json();
    await site.test("ahead", 1000);
    await site.job("/api/v1/reports", review({ summary: "Something else" }));
    return (await site.post("/confirm/finish", { id: question.id, credential: credential(question.options) })).json();
  };
  assert.match((await finish("confirm-unreviewed")).error, /review has changed/);
  assert.match((await finish("confirm")).error, /review has changed/);
  assert.deepEqual(await site.test("sql", ["SELECT * FROM decisions"]), []);
  assert.deepEqual(await answers(), []);
});

test("a job of a repository that was just installed isn't forgotten", async () => {
  await site.look();
  await site.hub((hub) => { hub.repositories.push({ ...structuredClone(hub.repositories[0]), id: 9, name: "example/new" }); });
  await site.webhook(site.asks(7, 9));
  const kept = () => site.test("sql", ["SELECT about FROM waits WHERE repository = 9"]);
  assert.equal((await kept()).length, 1);
  await site.test("ahead", 61_000);
  assert.equal((await site.look()).releases.some((r) => r.repository.name === "example/new"), true);
});

test("a later job that waits right after an answer gets one too", async () => {
  await state();
  await site.decide();
  await site.hub((hub) => Object.assign(hub.repositories[0].runs[0], { status: "waiting", environments: ["release"] }));
  // It could still be the same job, so the site waits a minute.
  assert.equal((await site.look()).releases.length, 0);
  assert.deepEqual(await answers(), ["7 approved"]);
  await site.test("ahead", 61_000);
  await site.test("alarm");
  assert.deepEqual(await answers(), ["7 approved", "7 approved"]);
});

test("a review that replaces another one in the same moment is told apart", async () => {
  await state();
  await site.job("/api/v1/reports", review());
  // As if the first one had come later.
  await site.test("sql", ["UPDATE run_reports SET at = at + 600000"]);
  const [{ at }] = await site.test("sql", ["SELECT at FROM run_reports"]);
  await site.job("/api/v1/reports", review({ summary: "Something else." }));
  assert.equal((await site.test("sql", ["SELECT at FROM run_reports"]))[0].at, at + 1);
});

test("a run that is repeated just before the answer doesn't get it", async () => {
  await site.webhook(site.asks(7));
  const shown = await site.look();
  await site.hub((hub) => { hub.repeat = 7; });
  const { outcomes } = await site.decide("confirm-unreviewed", { shown });
  assert.equal(outcomes[0].jobs[0].state, "gone");
  assert.deepEqual(await answers(), []);
});

test("a second environment of a run is found without its webhook", async () => {
  await site.test("settings", { ENVIRONMENTS: "release,docs" });
  await state();
  await site.webhook(site.asks(7));
  await site.hub((hub) => { hub.repositories[0].runs[0].environments.push("docs"); });
  await site.look();
  assert.deepEqual((await site.test("sql", ["SELECT environment FROM waits ORDER BY environment"])).map(({ environment }) => environment), ["docs", "release"]);
  await site.test("settings", { ENVIRONMENTS: "release" });
});

test("a tag with hidden characters can be rejected", async () => {
  await add(run(8, { event: "push", head_branch: "v1.2.3\u200b" }));
  await site.hub((hub) => { hub.repositories[0].runs.shift(); });
  const shown = await site.look();
  assert.equal(shown.releases[0].about.name, "1.2.3\u200b");
  const { status, outcomes } = await site.decide("reject", { shown });
  assert.equal(status, 200);
  assert.equal(outcomes[0].name, "1.2.3⟨U+200B⟩");
});

// The second one is only too long in bytes.
for (const [kind, patch] of [["long", "+".repeat(19_000)], ["wide", "字".repeat(10_000)]]) test(`${kind} changes that are too long are left out, and the packages stay`, async () => {
  await state();
  await site.hub((hub) => {
    const [widget] = hub.repositories;
    const many = Object.fromEntries(Array.from({ length: 120 }, (_, i) => [`.github/workflows/${i}.yml`, `${i}`]));
    Object.assign(widget.trees[R], many);
    widget.compare[`${LAST}...${R}`].patches = Object.fromEntries(Object.keys(many).map((path) => [path, patch]));
  });
  await site.job("/api/v1/reports", review());
  assert.equal((await site.decide("confirm")).status, 200);
  assert.equal((await site.test("sql", ["SELECT * FROM vetted"])).length, 1);
  // The local database would take more than the 2 MB of the real one.
  const [{ size }] = await site.test("sql", ["SELECT MAX(LENGTH(CAST(text AS BLOB))) AS size FROM details"]);
  assert.ok(size < 2_000_000, `${size} bytes`);
});

test("a review has to be finished for a confirmation with one", async () => {
  await state();
  let shown = await site.look();
  assert.match((await site.decide("confirm", { shown })).error, /no finished review/);
  await site.hub((hub) => { hub.jobs[70] = "in_progress"; });
  assert.equal((await site.job("/api/v1/reports", { kind: "review", commit: R, state: "running" })).status, 201);
  shown = await site.look();
  assert.equal(shown.releases[0].review.state, "running");
  assert.match((await site.decide("confirm", { shown })).error, /no finished review/);
  // The job ends without having sent a report.
  await site.hub((hub) => { hub.jobs[70] = "completed"; });
  shown = await site.look();
  assert.equal(shown.releases[0].review.state, "stopped");
  assert.ok(!shown.releases[0].reviewed);
  assert.match((await site.decide("confirm", { shown })).error, /no finished review/);
  await site.job("/api/v1/reports", review());
  shown = await site.look();
  assert.ok(shown.releases[0].reviewed);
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
  const { releases: [{ key, ticked, review: rev }] } = await site.look();
  assert.ok(!ticked);
  assert.equal(rev.findings.length, 1);
  const page = await site.look("/release?key=" + encodeURIComponent(key));
  assert.equal(page.releases[0].reviews[0].summary, bad);
  assert.equal(page.releases[0].notes[0].title, bad);
});

test("reports from a wrong repository, workflow, branch or commit are refused", async () => {
  await state();
  const file = (name, ref = "refs/heads/main", repository = "example/widget") => `${repository}/.github/workflows/${name}@${ref}`;
  const send = async (change, options) => (await site.job("/api/v1/reports", review(), change, options)).status;
  const gadget = file("release.yml", undefined, "example/gadget");
  // This repository has the App too, but no run 7.
  assert.equal(await send({ repository: "example/gadget", repository_id: "2", workflow_ref: gadget, job_workflow_ref: gadget }), 502);
  assert.equal(await send({ repository_id: "2" }), 403);
  // GitHub knows that run 7 belongs to another workflow.
  assert.equal(await send({ workflow_ref: file("ci.yml"), job_workflow_ref: file("ci.yml") }), 403);
  const shared = file("release.yml", undefined, "example/shared");
  assert.equal(await send({ job_workflow_ref: shared }), 403);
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
  assert.deepEqual(await site.test("sql", ["SELECT * FROM run_reports"]), []);
});

test("a report from a shared workflow is shown with the commit of both files", async () => {
  await state();
  const commit = "d".repeat(40);
  const shared = { job_workflow_ref: `example/shared/.github/workflows/library.yml@${commit}`, job_workflow_sha: commit };
  const send = async (...calls) => {
    await site.hub((hub) => { hub.repositories[0].runs[0].referenced_workflows = calls.map((path) => ({ path, sha: path.split("@")[1] })); });
    return (await site.job("/api/v1/reports", review(), shared)).status;
  };
  // The token doesn't say what called the shared workflow. GitHub does.
  assert.equal(await send(), 403);
  assert.equal(await send(shared.job_workflow_ref, "example/other/.github/workflows/between.yml@main"), 403);
  assert.equal(await send(shared.job_workflow_ref), 201);
  const detail = await detailOf((await site.look()).releases[0].key);
  assert.deepEqual(detail.reviews[0].from.shared, { name: "example/shared", file: "library.yml", commit });
  assert.equal(detail.reviews[0].from.workflow, "release.yml");
  assert.equal(detail.reviews[0].from.program, M);
});

/** What a job of another repository says about itself. */
const elsewhere = (repository, id, run, ref = "refs/heads/main") => {
  const file = `${repository}/.github/workflows/release.yml@${ref}`;
  return { repository, repository_id: String(id), run_id: String(run), ref, workflow_ref: file, job_workflow_ref: file };
};
const own = { commit: M, ref: "refs/heads/main" };
const nothing = async () => {
  for (const table of ["statements", "run_reports"]) assert.deepEqual(await site.test("sql", [`SELECT * FROM ${table}`]), [], table);
};

test("a repository needs the App and a listed account, and no other setting", async () => {
  await site.hub((hub) => hub.repositories[1].runs.push(run(20)));
  // Its installation is known to GitHub, but not listed in ACCOUNTS.
  assert.match((await state(elsewhere("stranger/thing", 3, 30), own)).error, /account of this repository/);
  // The account is listed, and the App isn't installed there.
  assert.match((await state(elsewhere("example/without", 77, 7), own)).error, /App isn't installed/);
  // The name of a repository with the App, and another number.
  assert.match((await state(elsewhere("example/gadget", 77, 20), own)).error, /App isn't installed/);
  assert.match((await state(elsewhere("example/gadget", 1, 7), own)).error, /App isn't installed/);
  await nothing();
  assert.equal((await state(elsewhere("example/gadget", 2, 20), own)).status, 201);
});

test("only GitHub says which branch is the default one", async () => {
  const branch = elsewhere("example/widget", 1, 7, "refs/heads/trunk");
  assert.match((await state(branch)).error, /default branch/);
  assert.match((await state(elsewhere("example/widget", 1, 7, "refs/heads/release/1.2.3"))).error, /default branch/);
  await nothing();
  await site.hub((hub) => { hub.repositories[0].branch = "trunk"; });
  await site.test("ahead", 61_000);
  assert.match((await state()).error, /default branch/);
  await nothing();
  assert.equal((await state(branch)).status, 201);
});

test("a run that a stranger can cause is refused, whatever its token says", async () => {
  for (const event of ["pull_request_target", "issue_comment", "workflow_run", "release", "repository_dispatch"]) {
    await site.hub((hub) => { hub.repositories[0].runs[0].event = event; });
    assert.match((await state({ event_name: event })).error, new RegExp(`started by ${event}`));
    assert.match((await state()).error, /knows this run differently/);
  }
  await nothing();
});

test("REPORTERS limits further what may be sent, and allows no other branch", async () => {
  const rule = (workflows, refs) => site.test("settings", { REPORTERS: JSON.stringify({ "example/widget": { workflows, refs } }) });
  try {
    await rule(["other.yml"], ["refs/heads/main"]);
    assert.match((await state()).error, /this workflow isn't listed/);
    await rule(["release.yml"], ["refs/heads/release/*"]);
    assert.match((await state()).error, /this branch isn't listed/);
    assert.match((await state(elsewhere("example/widget", 1, 7, "refs/heads/release/1.2.3"))).error, /default branch/);
    await nothing();
    await rule(["release.yml"], ["refs/heads/main"]);
    assert.equal((await state()).status, 201);
  } finally {
    await site.test("settings", { REPORTERS: "" });
  }
});

const detailOf = async (key) => (await site.look("/release?key=" + encodeURIComponent(key))).releases[0];

test("a report of another run doesn't count for the one that waits", async () => {
  await confirmed();
  await state();
  // Another run states the same commit, and doesn't wait for anything.
  await add(run(8, { path: ".github/workflows/ci.yml", environments: [], status: "in_progress" }));
  const file = "example/widget/.github/workflows/ci.yml@refs/heads/main";
  const ci = { run_id: "8", check_run_id: "80", workflow_ref: file, job_workflow_ref: file };
  assert.equal((await state(ci)).status, 201);
  assert.equal((await site.job("/api/v1/reports", review({ summary: "All is well" }), ci)).status, 201);
  assert.equal((await site.job("/api/v1/reports", { kind: "notes", commit: R, state: "done", text: "Lovely" }, ci)).status, 201);
  let shown = await site.look();
  assert.ok(!shown.releases[0].reviewed && !shown.releases[0].ticked);
  assert.doesNotMatch(JSON.stringify(await detailOf(shown.releases[0].key)), /All is well|Lovely/);
  assert.match((await site.decide("confirm", { shown })).error, /no finished review/);
  const waiting = async () => (await (await fetch(origin + "/api/v1/waiting", { headers: { authorization: `Bearer ${statusKey}` } })).json()).waiting[0].review;
  assert.equal(await waiting(), "none");
  // Nor does it replace what the waiting run has sent.
  await site.job("/api/v1/reports", review({ findings: [{ severity: "high", text: "Look here" }], packages: [] }));
  await site.test("ahead", 1000);
  await site.job("/api/v1/reports", review({ summary: "All is well" }), ci);
  shown = await site.look();
  assert.equal(shown.releases[0].review.findings.length, 1);
  const detail = await detailOf(shown.releases[0].key);
  assert.equal(detail.reviews.length, 1);
  assert.equal(detail.reviews[0].from.run, 7);
  assert.equal(detail.reviews[0].findings[0].text, "Look here");
  assert.doesNotMatch(JSON.stringify(detail), /All is well/);
  assert.equal(await waiting(), "done");
  // The version that only the other run claims to have read doesn't get on the list.
  assert.equal((await site.decide("confirm", { shown })).status, 200);
  assert.deepEqual(await site.test("sql", ["SELECT * FROM vetted"]), []);
});

test("if several runs wait for a release, each needs a review of its own", async () => {
  await confirmed();
  await state();
  await add(run(8));
  const second = { run_id: "8", check_run_id: "80" };
  await state(second);
  await site.job("/api/v1/reports", review());
  let shown = await site.look();
  assert.equal(shown.releases.length, 1);
  assert.equal(shown.releases[0].review.done, 1);
  assert.equal(shown.releases[0].review.runs, 2);
  assert.ok(!shown.releases[0].reviewed && !shown.releases[0].ticked);
  const firstDetail = await detailOf(shown.releases[0].key);
  assert.equal(firstDetail.reviews.find((r) => r.run === 8)?.state, "none");
  assert.match((await site.decide("confirm", { shown })).error, /no finished review/);
  // What one of them has found counts for both, and so does what one of them hasn't read.
  await site.job("/api/v1/reports", review({ findings: [{ severity: "high", text: "Look here" }], packages: [] }), second);
  assert.match((await site.decide("confirm-unreviewed", { shown })).error, /review has changed/);
  shown = await site.look();
  assert.ok(shown.releases[0].reviewed && !shown.releases[0].ticked);
  assert.equal(shown.releases[0].review.findings.length, 1);
  assert.equal(shown.releases[0].doubts.unread, 1);
  const detail = await detailOf(shown.releases[0].key);
  assert.deepEqual(detail.reviews.map((r) => r.from.run), [7, 8]);
  assert.equal(detail.reviews[1].findings[0].text, "Look here");
  const { outcomes } = await site.decide("confirm", { shown });
  assert.deepEqual(outcomes[0].jobs.map(({ state }) => state), ["approved", "approved"]);
  assert.deepEqual(await site.test("sql", ["SELECT * FROM vetted"]), []);
  // The page of a confirmed release still shows what it was confirmed with.
  const after = await detailOf(shown.releases[0].key);
  assert.deepEqual(after.reviews.map((r) => r.from.run), [7, 8]);
  assert.equal(after.reviews[1].findings[0].text, "Look here");
});

test("a review of a run that began to wait after the page was shown stops the confirmation", async () => {
  await state();
  await site.job("/api/v1/reports", review());
  const shown = await site.look();
  await add(run(8));
  const second = { run_id: "8", check_run_id: "80" };
  await state(second);
  await site.webhook(site.asks(8));
  await site.job("/api/v1/reports", review({ findings: [{ severity: "high", text: "Look here" }] }), second);
  assert.match((await site.decide("confirm", { shown })).error, /a newer one/);
  assert.deepEqual(await answers(), []);
});

test("a run without a review that began to wait after the page was shown stops a confirmation with one", async () => {
  const second = { run_id: "8", check_run_id: "80" };
  const arrive = async () => {
    await add(run(8));
    await state(second);
    await site.webhook(site.asks(8));
  };
  await state();
  await site.job("/api/v1/reports", review());
  // During the passkey prompt.
  const shown = await site.look();
  const question = await (await site.start(shown, "confirm")).json();
  await arrive();
  const finished = await site.post("/confirm/finish", { id: question.id, credential: credential(question.options) });
  assert.match((await finished.json()).error, /another run waits without one/);
  // Before it, and also if its review has only begun or failed.
  for (const said of [null, "running", "failed"]) {
    if (said) await site.job("/api/v1/reports", { kind: "review", commit: R, state: said }, second);
    assert.match((await site.decide("confirm", { shown })).error, /no finished review/);
  }
  assert.deepEqual(await answers(), []);
  assert.deepEqual(await site.test("sql", ["SELECT * FROM vetted"]), []);
  // Without a review, both can still go on.
  assert.equal((await site.decide("confirm-unreviewed", { shown })).status, 200);
  assert.deepEqual((await answers()).sort(), ["7 approved", "8 approved"]);
  assert.deepEqual(await site.test("sql", ["SELECT * FROM vetted"]), []);
});

test("reports that an older version of the site has saved are still there", async () => {
  await state();
  const { kind, commit, state: said, ...body } = review({ summary: "From before" });
  const old = (at, run, text) => site.test("sql", ["INSERT OR REPLACE INTO reports VALUES (1, ?, ?, ?, ?, ?, ?)", commit, kind, said,
    JSON.stringify({ run, attempt: 1, job: 70, workflow: "release.yml", program: M }), JSON.stringify({ ...body, summary: text }), at]);
  await old(1000, 7, "From before");
  await site.test("prepare");
  const [{ key, reviewed }] = (await site.look()).releases;
  assert.ok(reviewed);
  assert.equal((await detailOf(key)).reviews[0].summary, "From before");
  // Starting again doesn't bring it back once there is a newer one.
  await site.job("/api/v1/reports", review({ summary: "From now" }));
  await site.test("prepare");
  assert.equal((await detailOf(key)).reviews[0].summary, "From now");
  // One of another run doesn't count here either.
  await site.test("sql", ["DELETE FROM run_reports"]);
  await old(2000, 8, "From another run");
  await site.test("prepare");
  assert.ok(!(await site.look()).releases[0].reviewed);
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
  // The run says that it is about something else by the time that the passkey answers.
  await add(run(8));
  await site.hub((hub) => { hub.repositories[0].runs.shift(); });
  const unknown = await site.look();
  await state({ run_id: "8" });
  const { outcomes } = await site.decide("confirm-unreviewed", { shown: unknown });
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
  assert.match(shown.releases[0].problem, /GitHub doesn't list all files/);
  assert.match((await site.decide("confirm-unreviewed", { shown })).error, /can't be read completely/);
  assert.equal((await site.decide("reject", { shown })).status, 200);
  await site.hub((hub) => { hub.down = true; });
  const down = await site.look();
  assert.match(down.data.error ?? down.data.failed.map((f) => f.why).join(" "), /GitHub answered 503/);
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
  assert.deepEqual(before, { status: 200, name: "1.2.3", commit: R, base: { name: "1.2.2", commit: LAST, kind: "published" },
    complete: true, packages: [{ name: "alpha", version: "1.1.0", checksum: checksum("alpha", "1.1.0") }] });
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
  assert.deepEqual(next.base, { name: "1.2.3", commit: R, kind: "confirmed" });
  assert.deepEqual(next.packages.map(({ name }) => name), ["fresh"]);
  // Taken off, it has to be read again, and the page names the releases with it.
  await site.post("/vetted/take-off", { name: "alpha", version: "1.1.0", checksum: checksum("alpha", "1.1.0") });
  const vetted = (await site.look("/vetted?search=alp")).data;
  assert.deepEqual(vetted.versions[0].releases, [{ repository: "example/widget", name: "1.2.3" }]);
  assert.ok((await site.look()).releases[0].vetted.unknown.some((p) => p.name === "alpha" && p.version === "1.1.0" && p.removed));
  // State filtering happens on the server before LIMIT 300.
  for (let i = 0; i < 305; i++) {
    const name = `aaa-${String(i).padStart(3, "0")}`;
    await site.test("sql", ["INSERT INTO vetted VALUES (?, '1.0.0', ?, 'reviewed', 'example/widget 1.2.3', 1000)", name, checksum(name, "1.0.0")]);
  }
  await site.test("sql", ["INSERT INTO vetted VALUES ('zzz-removed', '0.1.0', ?, 'removed', 'example/widget 1.2.3', 1000)", checksum("zzz-removed", "0.1.0")]);
  const removedOnly = (await site.look("/vetted?state=removed")).data;
  assert.ok(removedOnly.versions.some((v) => v.name === "zzz-removed"));
  assert.ok(removedOnly.versions.every((v) => v.state === "removed"));
});

test("a job learns that a lock file of the release wasn't read", async () => {
  const complete = async (change) => {
    await site.hub((hub) => change(hub.repositories[0].trees));
    // What was read of a commit is kept, because a commit doesn't change.
    await site.test("sql", ["DELETE FROM details"]);
    return (await site.job(`/api/v1/releases/${R}`)).complete;
  };
  await state();
  assert.equal(await complete((trees) => { trees[LAST]["old/Cargo.lock"] = "broken"; }), true);
  assert.equal(await complete((trees) => { trees[R]["hidden/Cargo.lock"] = "broken"; }), false);
  assert.equal(await complete((trees) => { delete trees[R]["hidden/Cargo.lock"]; }), true);
  assert.equal(await complete((trees) => {
    for (let i = 0; i < 30; i++) trees[R][`${i}/Cargo.lock`] = trees[R]["Cargo.lock"];
  }), false);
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
  // The owner changes their mind about the release that published it.
  const key = JSON.stringify([1, R, "1.2.3", M, null]);
  await site.decide("reject", { shown: await site.look("/release?key=" + encodeURIComponent(key)), releases: [key] });
  assert.equal(await vetted(), 0);
  await site.test("ahead", 61 * 60_000);
  await site.look();
  assert.equal(await vetted(), 0);
});

const begin = (commit, repository = 1) => site.post("/confirm/start", { action: "baseline", repository, commit });
const listed = () => site.test("sql", ["SELECT name, state, origin FROM vetted"]);
const install = (id, name) => site.hub((hub) => { hub.repositories.push({ ...structuredClone(hub.repositories[1]), id, name }); });

test("the newest release can be the starting point, with the passkey", async () => {
  const { data } = await site.look("/vetted/start/example/widget");
  assert.equal(data.repository.name, "example/widget");
  assert.equal(data.release.name, "1.2.2");
  assert.equal(data.versions.length, 1);
  assert.deepEqual([data.repository.id, data.release.commit], [1, LAST]);
  const commit = data.release.commit;
  // Neither the link nor the question changes anything.
  const question = await (await begin(commit)).json();
  assert.deepEqual(await listed(), []);
  const done = await site.post("/confirm/finish", { id: question.id, credential: credential(question.options) });
  assert.deepEqual(await done.json(), { added: 1 });
  assert.deepEqual(await listed(), [{ name: "alpha", state: "baseline", origin: "example/widget 1.2.2" }]);
  const vetted = (await site.look("/vetted")).data;
  assert.equal(vetted.versions[0].name, "alpha");
  assert.equal(vetted.versions[0].state, "baseline");
  const again = (await site.look("/vetted/start/example/widget")).data;
  assert.equal(again.versions.length, 0);
  assert.equal(again.count, 1);
  assert.match((await (await begin(commit)).json()).error, /on the list already/);
  // What was taken off stays off.
  await site.post("/vetted/take-off", { name: "alpha", version: "1.0.0", checksum: checksum("alpha", "1.0.0") });
  const afterRemove = (await site.look("/vetted/start/example/widget")).data;
  assert.equal(afterRemove.versions.length, 0);
  assert.equal(afterRemove.removed, 1);
});

test("a starting point is only about the release that the page showed", async () => {
  await site.hub((hub) => Object.assign(hub.repositories[0], { releases: ["v1.2.3", "v1.2.2"], refs: { ...hub.repositories[0].refs, "tags/v1.2.3": R } }));
  for (const commit of [LAST, undefined]) {
    const response = await begin(commit);
    assert.equal(response.status, 422);
    assert.match((await response.json()).error, /newest release is another one now/);
  }
  assert.equal((await begin(R)).status, 200);
});

test("a repository is found by its name, however the address says it", async () => {
  for (const path of ["/vetted/start/Example/WIDGET", "/vetted/start/example%2Fwidget", "/vetted/start?repository=+example/widget"]) {
    const { data } = await site.look(path);
    assert.equal(data.repository?.name, "example/widget", path);
    assert.equal(data.repository?.id, 1, path);
    assert.equal(data.versions.length, 1, path);
  }
  for (const path of ["/vetted/start", "/vetted/start/"]) {
    const { data } = await site.look(path);
    assert.deepEqual(data.names, ["example/gadget", "example/widget"]);
    assert.equal(data.query, "");
  }
  assert.equal((await site.look("/vetted")).status, 200);
  assert.equal((await fetch(origin + "/vetted/started")).status, 404);
  assert.equal((await site.look("/vetted/started")).status, 404);
});

test("a link to something that can't be a starting point says why, and has no button", async () => {
  const show = async (path) => {
    const { data } = await site.look("/vetted/start/" + path);
    assert.ok(!data.versions?.length, path);
    return data;
  };
  for (const name of ["example/nothing", "stranger/thing"]) {
    const res = await show(name);
    assert.equal(res.repository, undefined);
    assert.equal(res.query, name);
  }
  assert.match((await show("example/gadget")).problem, /this repository has no published release yet/);
  assert.equal((await show("%3Cscript%3E/%E2%80%AEx")).query, "<script>/\u202ex");
  assert.equal((await show("%E0%A4%A")).query, "%E0%A4%A");
  await site.hub((hub) => { hub.repositories[0].trees[LAST] = { "Cargo.lock": "version = 4\n" }; });
  assert.match((await show("example/widget")).problem, /has no dependencies in a Cargo\.lock/);
  await site.hub((hub) => { hub.repositories[0].trees[LAST] = { "Cargo.lock": "?" }; });
  assert.match((await show("example/widget")).problem, /unexpected form/);
  assert.deepEqual(await listed(), []);
});

test("a waiting release links to the starting point until there is one, or a confirmed release", async () => {
  await state();
  const [{ key }] = (await site.look()).releases;
  const canStart = async () => {
    const rel = (await site.look("/release?key=" + encodeURIComponent(key))).releases[0];
    return Boolean(rel.found?.base && !rel.begun && rel.vetted.unknown.some(({ checksum }) => checksum));
  };
  assert.ok(await canStart());
  const question = await (await begin(LAST)).json();
  await site.post("/confirm/finish", { id: question.id, credential: credential(question.options) });
  assert.ok(!await canStart());
  await site.test("sql", ["DELETE FROM vetted"]);
  assert.ok(await canStart());
  await confirmed();
  assert.ok(!await canStart());
});

test("the list of repositories is kept, and one that was just added is still found", async () => {
  const asked = async () => (await site.hub()).lists ?? 0;
  await site.look("/vetted/start");
  const first = await asked();
  assert.ok(first > 0);
  await install(9, "example/new");
  // Within a minute, GitHub isn't asked again.
  await site.look("/vetted/start");
  assert.equal(await asked(), first);
  await site.test("ahead", 61_000);
  assert.equal((await site.look("/vetted/start/example/new")).data.repository?.name, "example/new");
  // A new start of the site has only what is stored.
  await install(10, "example/newer");
  await site.test("ahead", 61_000);
  await site.test("forget");
  await site.hub((hub) => { hub.slow = 300; });
  assert.ok((await site.look("/vetted/start")).data.names.includes("example/new"));
  await site.hub((hub) => { hub.slow = 0; });
  await site.test("listed");
  assert.ok((await site.look("/vetted/start")).data.names.includes("example/newer"));
  // With other settings, it doesn't count.
  await site.test("settings", { ACCOUNTS: "stranger" });
  try {
    const { data } = await site.look("/vetted/start");
    assert.ok(data.names.includes("stranger/thing"));
    assert.ok(!data.names.includes("example/widget"));
  } finally {
    await site.test("settings", { ACCOUNTS: "example" });
  }
});

test("a repository that GitHub's webhooks name is looked for once if it isn't there", async () => {
  await site.hub((hub) => { hub.deliveries = [{ event: "deployment_protection_rule", repository_id: 77, status_code: 502 }]; });
  await site.look();
  await site.test("ahead", 61_000);
  await site.look();
  await site.test("listed");
  const { lists } = await site.hub();
  // One read behind the scenes for the second look, and none that it waits for.
  assert.equal(lists, 2);
  // One that was added since is found at once.
  await install(9, "example/new");
  await site.hub((hub) => {
    hub.deliveries = [];
    hub.repositories.at(-1).runs = [run(90, { event: "push" })];
  });
  await site.test("ahead", 61_000);
  assert.ok((await site.look()).releases.some((r) => r.repository.name === "example/new" && r.about.name === "main"));
});

test("the waiting API identifies each run and replaces a previous attempt", async () => {
  await state();
  await add(run(8));
  await state({ run_id: "8", check_run_id: "80" });
  const read = async (attempt) => {
    const response = await fetch(origin + "/api/v1/waiting", { headers: { authorization: `Bearer ${statusKey}` } });
    const { waiting } = await response.json();
    assert.equal(waiting.length, 1);
    assert.equal(waiting[0].jobs, 2);
    assert.deepEqual(waiting[0].waits.sort((a, b) => a.run - b.run), [
      { run: 7, attempt, environment: "release" },
      { run: 8, attempt: 1, environment: "release" },
    ]);
  };
  await read(1);
  await site.hub((hub) => { hub.repositories[0].runs[0].run_attempt = 2; });
  await site.test("ahead", 61_000);
  await read(2);
});

test("another page can read what waits, and nothing else", async () => {
  await state();
  await site.job("/api/v1/reports", review({ summary: "private finding" }));
  const ask = (key, path = "/api/v1/waiting", method = "GET") => fetch(origin + path, { method, headers: { authorization: `Bearer ${key}`, "x-test": "signed-out" } });
  const answer = await (await ask(statusKey)).json();
  const [{ url, since, ...one }] = answer.waiting;
  assert.deepEqual(one, { repository: "example/widget", name: "1.2.3", commit: R, jobs: 1, waits: [{ run: 7, attempt: 1, environment: "release" }], review: "done" });
  assert.ok(url.startsWith(origin + "/release?key=") && Date.parse(since));
  assert.doesNotMatch(JSON.stringify(answer), /private finding/);
  assert.equal((await ask("x".repeat(64))).status, 403);
  for (const path of ["/", "/vetted", "/confirm/start"]) assert.equal((await ask(statusKey, path)).status, 403);
  assert.equal((await ask(statusKey, "/api/v1/reports", "POST")).status, 401);
  // An incomplete look isn't an empty list, also when it is asked again.
  await site.hub((hub) => { hub.repositories[0].broken = true; });
  await site.look();
  for (let i = 0; i < 2; i++) assert.equal((await ask(statusKey)).status, 503);
  await site.hub((hub) => { hub.repositories[0].broken = false; });
  await site.test("ahead", 61_000);
  assert.equal((await ask(statusKey)).status, 200);
  await site.test("overlap");
  assert.equal((await ask(statusKey)).status, 503);
});

test("only the owner and this site itself can use the pages", async () => {
  await state();
  const get = (path, headers) => fetch(origin + path, { headers });
  assert.equal((await get("/", { "x-test": "signed-out" })).status, 403);
  assert.equal((await get("/", { "sec-fetch-site": "cross-site", "sec-fetch-dest": "iframe" })).status, 403);
  assert.equal((await get("/", { "sec-fetch-site": "cross-site", "sec-fetch-dest": "document" })).status, 200);
  // Owner JSON endpoints reject cross-site requests even with document dest, and reject signed-out requests.
  assert.equal((await get("/app/releases", { "x-test": "signed-out" })).status, 403);
  assert.equal((await get("/app/releases", { "sec-fetch-site": "cross-site", "sec-fetch-dest": "document" })).status, 403);
  assert.equal((await get("/app/releases", { "sec-fetch-site": "same-origin" })).status, 200);
  assert.equal((await get("/app/nothing", { "sec-fetch-site": "same-origin" })).status, 404);
  const page = await get("/", {});
  assert.match(page.headers.get("content-security-policy"), /default-src 'none'.*frame-ancestors 'none'/);
  const shellHtml = await page.text();
  assert.match(shellHtml, /src="\/app\.js"/);
  assert.match(shellHtml, /href="\/app\.css"/);
  assert.equal((await get("/app.js", { "sec-fetch-site": "same-origin" })).status, 200);
  assert.equal((await get("/app.css", { "sec-fetch-site": "same-origin" })).status, 200);
  assert.equal((await get("/app.js", { "x-test": "signed-out" })).status, 403);
  for (const headers of [{ origin: "https://other.example.org" }, { "sec-fetch-site": "cross-site" }, { "content-type": "text/plain" }, { "x-test": "signed-out" }]) {
    assert.equal((await site.post("/confirm/start", {}, headers)).status, 403, JSON.stringify(headers));
  }
  assert.equal((await site.post("/confirm/list", {})).status, 403);
  assert.equal((await get("/release?key=[1]", {})).status, 200);
  assert.equal((await get("/app/release?key=[1]", { "sec-fetch-site": "same-origin" })).status, 400);
  assert.equal((await get("/nothing", {})).status, 404);
  assert.equal((await get("/vetted/start/example/widget", { "x-test": "signed-out" })).status, 403);
  assert.equal((await get("/vetted/start/example/widget", { "sec-fetch-site": "cross-site", "sec-fetch-dest": "iframe" })).status, 403);
  assert.equal((await site.post("/vetted/start/example/widget", {})).status, 403);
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
  const base = (await site.look()).releases[0].found.base;
  assert.deepEqual({ name: base.name, kind: base.kind }, { name: "1.2.2", kind: "published" });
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

const reports = async () => {
  await site.test("idle");
  return (await site.hub()).reports ?? [];
};
/** The page that a link on GitHub opens. */
const linked = ({ comment }) => {
  const [, address] = /^\[Confirm or reject this release\]\(([^()\s]+)\)$/.exec(comment);
  assert.ok(address.startsWith(origin + "/release?key="), address);
  return address.slice(origin.length);
};
const repeated = (attempt) => site.hub((hub) =>
  Object.assign(hub.repositories[0].runs[0], { status: "waiting", run_attempt: attempt, environments: ["release"] }));

test("a waiting job links to its page once, and goes on waiting", async () => {
  await state();
  for (let i = 0; i < 3; i++) await site.webhook(site.asks(7));
  await site.look();
  const [report, ...others] = await reports();
  assert.deepEqual(others, []);
  assert.deepEqual(report.fields, ["environment_name", "comment"]);
  assert.deepEqual([report.run, report.environment], [7, "release"]);
  assert.deepEqual(await answers(), []);
  const shown = await site.look(linked(report));
  assert.equal(shown.releases[0].repository.name, "example/widget");
  assert.equal(shown.releases[0].about.name, "1.2.3");
  await site.decide("confirm-unreviewed", { shown });
  assert.deepEqual(await answers(), ["7 approved"]);
  assert.equal((await reports()).length, 1);
});

test("a job that is let through at once gets no link", async () => {
  await state();
  await site.decide();
  const before = (await reports()).length;
  await add(run(8, { event: "release", head_sha: R, head_branch: "v1.2.3" }));
  await site.webhook(site.asks(8));
  assert.deepEqual(await answers(), ["7 approved", "8 approved"]);
  assert.equal((await reports()).length, before);
});

test("only a job that GitHub knows as waiting gets a link, for each environment", async () => {
  await site.test("settings", { ENVIRONMENTS: "release,docs" });
  try {
    await site.hub((hub) => { hub.repositories[0].runs[0].environments = ["docs"]; });
    await site.webhook(site.asks(7, 1, "other"));
    await site.webhook(site.asks(7));
    await site.webhook(site.asks(99));
    assert.deepEqual(await reports(), []);
    await site.hub((hub) => { hub.repositories[0].runs[0].environments = ["docs", "release"]; });
    await site.webhook(site.asks(7));
    await site.webhook(site.asks(7, 1, "docs"));
    assert.deepEqual((await reports()).map(({ environment }) => environment).sort(), ["docs", "release"]);
  } finally {
    await site.test("settings", { ENVIRONMENTS: "release" });
  }
});

test("the link still leads to the right page after the run is repeated", async () => {
  // It hasn't stated anything, so each attempt has a page of its own.
  await site.webhook(site.asks(7));
  const [report] = await reports();
  await site.decide("reject", { shown: await site.look(linked(report)) });
  // The webhook of the second attempt is lost.
  await repeated(2);
  const shown = await site.look(linked(report));
  assert.equal((await reports()).length, 1);
  assert.equal(JSON.parse(shown.releases[0].key)[4], "7/2");
  // Without an answer from GitHub, the page doesn't show an earlier attempt as if it was all.
  await repeated(3);
  await site.hub((hub) => { hub.repositories[0].runs[0].broken = "details"; });
  assert.match((await site.look(linked(report))).data.error, /GitHub can't be read completely now/);
  await site.hub((hub) => { hub.repositories[0].runs[0].broken = true; });
  await site.test("sql", ["DELETE FROM waits"]);
  assert.match((await site.look(linked(report))).data.error, /GitHub answered 503 for run 7/);
  await site.hub((hub) => { hub.repositories[0].runs[0].broken = false; });
  assert.equal(JSON.parse((await site.look(linked(report))).releases[0].key)[4], "7/3");
  // It says later what it publishes.
  await state({ run_attempt: "3" });
  const later = await site.look(linked(report));
  assert.equal(later.releases[0].repository.name, "example/widget");
  assert.equal(later.releases[0].about.name, "1.2.3");
  await site.decide("confirm-unreviewed", { shown: later });
  assert.deepEqual(await answers(), ["7 rejected", "7 approved"]);
  const afterConfirm = await site.look(linked(report));
  assert.equal(afterConfirm.releases[0].about.name, "1.2.3");
  assert.equal(afterConfirm.releases[0].active, true);
});

test("the link shows the confirmation that let a repeated run through", async () => {
  await site.webhook(site.asks(7));
  const [report] = await reports();
  await site.decide("reject", { shown: await site.look(linked(report)) });
  await add(run(9));
  await state({ run_id: "9" });
  await site.webhook(site.asks(9));
  await site.decide();
  await repeated(2);
  await state({ run_attempt: "2" });
  await site.webhook(site.asks(7));
  assert.deepEqual(await answers(), ["7 rejected", "9 approved", "7 approved"]);
  const shown = await site.look(linked(report));
  assert.equal(shown.releases[0].repository.name, "example/widget");
  assert.equal(shown.releases[0].about.name, "1.2.3");
  assert.equal(shown.releases[0].active, true);
});

test("the link of a finished run works if another run can't be read, or it was deleted", async () => {
  await state();
  await add(run(8, { event: "push" }));
  await site.webhook(site.asks(7));
  await site.webhook(site.asks(8));
  const report = (await reports()).find(({ run }) => run === 7);
  await site.decide("confirm-unreviewed", { shown: await site.look(linked(report)) });
  await site.hub((hub) => {
    hub.repositories[0].runs[0].status = "completed";
    hub.repositories[0].runs[1].broken = true;
  });
  const partly = await site.look(linked(report));
  assert.ok(partly.data.failed.some(({ why }) => /GitHub answered 503/.test(why)));
  assert.equal(partly.releases[0].active, true);
  await site.hub((hub) => { hub.repositories[0].runs.shift(); });
  assert.equal((await site.look(linked(report))).releases[0].active, true);
});

test("the link also shows other runs of the release, whose webhook got lost", async () => {
  await state();
  await site.job("/api/v1/reports", review());
  await site.webhook(site.asks(7));
  const [report] = await reports();
  assert.equal((await site.look(linked(report))).releases[0].reviewed, true);
  await add(run(9));
  await state({ run_id: "9" });
  // This one has no review.
  const shown = await site.look(linked(report));
  assert.equal(shown.releases[0].reviewed, false);
  assert.match((await site.decide("confirm", { shown })).error, /no finished review/);
  // Nothing can be confirmed while it can't be read.
  await site.test("sql", ["DELETE FROM waits WHERE run = 9"]);
  await site.hub((hub) => { hub.repositories[0].runs[1].broken = true; });
  const partly = await site.look(linked(report));
  assert.match(partly.data.error, /GitHub can't be read completely now/);
  assert.deepEqual(partly.releases, []);
});

test("the link follows a pushed run that states another name later", async () => {
  await site.hub((hub) => {
    const [widget] = hub.repositories;
    widget.refs["tags/v1.3.0"] = M;
    // Another run goes on waiting for what the first one seemed to publish.
    widget.runs = [run(8, { event: "push" }), run(9, { event: "push" })];
  });
  await site.webhook(site.asks(8));
  const [report] = await reports();
  assert.equal((await state({ run_id: "8", event_name: "push" }, { commit: M, ref: "refs/tags/v1.3.0" })).status, 201);
  const { releases } = await site.look(linked(report));
  assert.equal(JSON.parse(releases[0].key)[2], "1.3.0");
  assert.match((await site.look(linked(report).replace("run=8", "run=x"))).data.error, /This link isn't understood/);
});

test("a refused link is tried three times, and one without a clear answer once", async () => {
  await state();
  for (const [status, tries] of [[403, 3], [500, 1]]) {
    await site.test("sql", ["DELETE FROM links"]);
    await site.hub((hub) => { hub.speechless = status; hub.tried = 0; });
    for (let i = 0; i < 5; i++) await site.webhook(site.asks(7));
    assert.deepEqual(await reports(), []);
    assert.equal((await site.hub()).tried, tries, `${status}`);
  }
  await site.decide();
  assert.deepEqual(await answers(), ["7 approved"]);
});

test("a link that was refused once arrives later", async () => {
  await state();
  await site.hub((hub) => { hub.speechless = 404; });
  await site.webhook(site.asks(7));
  await site.hub((hub) => { hub.speechless = 0; });
  await site.look();
  await site.look();
  assert.equal((await reports()).length, 1);
});

/** Run something while the site sends emails. */
async function mailing(work, settings = {}) {
  await site.test("settings", { MAIL_FROM: "releases@mail.example.org", ...settings });
  try {
    await work(async () => (await site.hub()).mails ?? []);
  } finally {
    await site.test("settings", { MAIL_FROM: "", MAIL_TO: "" });
  }
}

test("an email says once that a release waits, and again if the run is repeated", () => mailing(async (mails) => {
  await state();
  await site.job("/api/v1/reports", review());
  await site.webhook(site.asks(7));
  const [mail] = await mails();
  assert.equal(mail.to, "owner@example.org");
  assert.equal(mail.from.email, "releases@mail.example.org");
  assert.equal(mail.subject, "example/widget 1.2.3 waits for you");
  assert.match(mail.text, new RegExp(`Commit: ${R}\nReview: finished`));
  const [link] = mail.text.match(/^http.*$/m);
  const linkedRelease = (await site.look(link.replace(origin, ""))).releases[0];
  assert.equal(linkedRelease.repository.name, "example/widget");
  assert.equal(linkedRelease.about.name, "1.2.3");
  // Neither another webhook, nor the page, nor the alarm sends one more.
  await site.webhook(site.asks(7));
  await site.look();
  await site.test("alarm");
  await site.test("idle");
  assert.equal((await mails()).length, 1);
  await site.hub((hub) => { hub.repositories[0].runs[0].run_attempt = 2; });
  await site.webhook(site.asks(7));
  assert.equal((await mails()).length, 2);
}));

test("MAIL_TO gets the email instead of the owner", () => mailing(async (mails) => {
  await state();
  await site.webhook(site.asks(7));
  assert.deepEqual((await mails()).map(({ to }) => to), ["phone@example.org"]);
}, { MAIL_TO: "phone@example.org" }));

test("a run with two environments sends one email", () => mailing(async (mails) => {
  await site.test("settings", { ENVIRONMENTS: "release,docs" });
  try {
    await state();
    await site.hub((hub) => { hub.repositories[0].runs[0].environments = ["release", "docs"]; });
    await site.webhook(site.asks(7));
    await site.webhook(site.asks(7, 1, "docs"));
    assert.equal((await mails()).length, 1);
  } finally {
    await site.test("settings", { ENVIRONMENTS: "release" });
  }
}));

test("nothing is sent without MAIL_FROM, or if a job is let through at once", async () => {
  await state();
  await site.webhook(site.asks(7));
  assert.equal((await site.hub()).mails, undefined);
  await site.decide();
  await mailing(async (mails) => {
    await site.hub((hub) => Object.assign(hub.repositories[0].runs[0], { status: "waiting", run_attempt: 2, environments: ["release"] }));
    await site.webhook(site.asks(7));
    assert.deepEqual(await answers(), ["7 approved", "7 approved"]);
    assert.deepEqual(await mails(), []);
  });
});

test("an email that fails is tried three times by the alarm, and the page says so", () => mailing(async (mails) => {
  await state();
  await site.hub((hub) => { hub.noMail = true; });
  await site.webhook(site.asks(7));
  assert.equal((await mails()).length, 1);
  for (const count of [2, 3, 3]) {
    await site.test("alarm");
    await site.test("idle");
    assert.equal((await mails()).length, count);
  }
  const { data, releases } = await site.look();
  assert.ok(data.failed.some(({ name, why }) => name === "Email" && /Cloudflare didn't send one/.test(why)));
  assert.equal(releases.length, 1);
}));

test("an email about a release that was found without its webhook is tried again too", () => mailing(async (mails) => {
  await site.test("unplan");
  await state();
  await site.hub((hub) => { hub.noMail = true; });
  await site.look();
  await site.test("idle");
  assert.equal((await mails()).length, 1);
  assert.ok(await site.test("planned") > Date.now());
}));

test("wrong settings use up no try", () => mailing(async (mails) => {
  await state();
  await site.webhook(site.asks(7));
  for (let i = 0; i < 3; i++) await site.test("alarm");
  await site.test("idle");
  assert.deepEqual(await mails(), []);
  await site.test("settings", { MAIL_TO: "" });
  await site.look();
  await site.test("idle");
  assert.equal((await mails()).length, 1);
}, { MAIL_TO: "nobody" }));

test("the page doesn't call the last try a failure while it runs", () => mailing(async (mails) => {
  await state();
  await site.webhook(site.asks(7));
  await site.test("sql", ["UPDATE mails SET sent = 0, tries = 2"]);
  await site.hub((hub) => { hub.slowMail = 1500; });
  assert.ok(!(await site.look()).data.failed.some(({ name }) => name === "Email"));
  assert.ok(!(await site.look()).data.failed.some(({ name }) => name === "Email"));
  await site.test("idle");
  assert.equal((await mails()).length, 2);
}));

test("an email that failed once arrives later", () => mailing(async (mails) => {
  await state();
  await site.hub((hub) => { hub.noMail = true; });
  await site.webhook(site.asks(7));
  await site.hub((hub) => { hub.noMail = false; });
  await site.test("alarm");
  await site.test("idle");
  await site.test("alarm");
  await site.test("idle");
  assert.equal((await mails()).length, 2);
  assert.ok(!(await site.look()).data.failed.some(({ name }) => name === "Email"));
}));

test("a slow email is sent once, and doesn't delay the decision", () => mailing(async (mails) => {
  await state();
  await site.hub((hub) => { hub.slowMail = 1500; });
  const waits = site.webhook(site.asks(7));
  while (!(await mails()).length) await new Promise((resolve) => setTimeout(resolve, 20));
  const begun = Date.now();
  await site.look();
  await site.decide();
  assert.ok(Date.now() - begun < 1200);
  assert.deepEqual(await answers(), ["7 approved"]);
  await waits;
  assert.equal((await mails()).length, 1);
}));

test("a slow link doesn't delay the decision", async () => {
  await state();
  await site.hub((hub) => { hub.late = 5000; });
  const { outcomes } = await site.decide();
  assert.equal(outcomes[0].jobs[0].state, "approved");
  const { tried, reports: arrived } = await site.hub();
  assert.equal(tried, 1);
  assert.deepEqual(arrived, []);
  await site.test("idle");
});
