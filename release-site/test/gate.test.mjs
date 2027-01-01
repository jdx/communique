import { test } from "node:test";
import assert from "node:assert/strict";
import { DAY, answerFor, covers, keyOf, linkText, releaseName, subject } from "../worker/gate.js";
import { mailAbout } from "../worker/mail.js";

const R = "a".repeat(40), M = "b".repeat(40), OTHER = "c".repeat(40);
const run = (changes) => ({ id: 7, run_attempt: 1, head_sha: M, head_branch: "main", event: "workflow_dispatch", ...changes });
const stated = { commit: R, ref: "refs/heads/release/1.2.3" };
const wait = { run: 7, attempt: 1, environment: "release" };
const confirmed = (about, changes) => ({ state: "confirmed", at: 1000, waits: [], ...about, ...changes });

test("a branch, a tag and a version name the same release", () => {
  for (const ref of ["refs/heads/release/1.2.3", "refs/tags/v1.2.3", "release/1.2.3", "v1.2.3", "1.2.3"]) {
    assert.equal(releaseName(ref), "1.2.3", ref);
  }
  assert.equal(releaseName("main"), "main");
  assert.equal(releaseName("version"), "version");
  assert.equal(releaseName("widget-v1.2.3"), "widget-v1.2.3");
  assert.equal(releaseName(null), "");
});

test("a run is about what it stated, and otherwise about its own commit", () => {
  assert.deepEqual(subject(run(), stated), { commit: R, name: "1.2.3", program: M, only: null });
  for (const event of ["push", "release", "schedule"]) {
    assert.deepEqual(subject(run({ event })), { commit: M, name: "main", program: M, only: null });
  }
});

test("a run that can have inputs and stated nothing only counts for this attempt", () => {
  for (const event of ["workflow_dispatch", "repository_dispatch", "workflow_run", "pull_request", "pull_request_target"]) {
    const about = subject(run({ event }));
    assert.equal(about.only, "7/1", event);
    assert.ok(covers(confirmed(about), about, 1000));
    assert.ok(!covers(confirmed(about), subject(run({ event, run_attempt: 2 })), 1000));
    assert.ok(!covers(confirmed(about), subject(run({ event, id: 8 })), 1000));
    // Nor does a confirmation of the whole commit count for it, or the other way round.
    assert.ok(!covers(confirmed(subject(run({ event: "push" }))), about, 1000));
    assert.ok(!covers(confirmed(about), subject(run({ event: "push" })), 1000));
  }
  assert.equal(subject(run({ event: "push", head_branch: null })).only, "7/1");
});

test("a confirmation covers later jobs of the same release", () => {
  const decision = confirmed(subject(run(), stated));
  assert.ok(covers(decision, subject(run(), stated), 1000));
  assert.ok(covers(decision, subject(run({ id: 9, run_attempt: 3 }), stated), 1000 + DAY - 1));
  // What starts with the published release runs on the released commit itself.
  const published = run({ event: "release", head_sha: R, head_branch: "v1.2.3" });
  assert.ok(covers(decision, subject(published), 2000));
});

test("a confirmation covers no other commit, workflow, version or time", () => {
  const decision = confirmed(subject(run(), stated));
  assert.ok(!covers(decision, subject(run(), { ...stated, commit: OTHER }), 1000), "another commit");
  assert.ok(!covers(decision, subject(run({ head_sha: OTHER }), stated), 1000), "a changed workflow");
  assert.ok(!covers(decision, subject(run(), { ...stated, ref: "refs/heads/release/1.2.4" }), 1000), "another version");
  assert.ok(!covers(decision, subject(run({ event: "push", head_sha: R, head_branch: "v9.9.9" })), 1000), "another tag");
  assert.ok(!covers(decision, subject(run({ event: "push" })), 1000), "the workflow's commit isn't the release");
  assert.ok(!covers(decision, subject(run(), stated), 1000 + DAY), "expired");
  assert.ok(!covers(decision, subject(run(), stated), 999), "from the future");
});

test("a rejection refuses what waited and ends an earlier confirmation", () => {
  const about = subject(run(), stated);
  const rejected = { ...about, state: "rejected", at: 2000, waits: [wait] };
  const decisions = [rejected, confirmed(about)];
  assert.equal(answerFor(decisions, about, wait, 3000).state, "rejected");
  assert.equal(answerFor(decisions, about, { ...wait, attempt: 2 }, 3000), null);
  assert.equal(answerFor([confirmed(about, { at: 2500 }), ...decisions], about, wait, 3000).state, "approved");
  assert.equal(answerFor([], about, wait, 3000), null);
  // Rejecting something else changes nothing.
  assert.equal(answerFor([{ ...rejected, commit: OTHER }, confirmed(about)], about, wait, 3000).state, "approved");
});

test("releases that differ in anything are listed apart", () => {
  const about = subject(run(), stated);
  const keys = [keyOf(1, about), keyOf(2, about), keyOf(1, { ...about, program: OTHER }), keyOf(1, { ...about, only: "7/1" })];
  assert.equal(new Set(keys).size, 4);
});

test("the link on GitHub can't be broken by the name of a branch", () => {
  const origin = "https://releases.example.org";
  const about = { commit: R, program: M, only: null };
  for (const name of ["1.2.3", "x](https://other.example.org) [y", "a_b_*c*~~d~~!e'f`g<h>", "字\u202e\n# x"]) {
    const key = keyOf(1, { ...about, name });
    const [, address] = /^\[Confirm or reject this release\]\((https:\/\/releases\.example\.org\/release\?key=[\w.%-]+&run=7)\)$/.exec(linkText(origin, key, 7));
    assert.doesNotMatch(address, /_/);
    assert.equal(new URL(address).searchParams.get("key"), key);
  }
  // It doesn't fit, so it leads to the list.
  assert.equal(linkText(origin, keyOf(1, { ...about, name: "字".repeat(200) }), 7), `[Confirm or reject this release](${origin}/)`);
});

test("an email stays on its lines, whatever a branch is called", () => {
  const env = { ORIGIN: "https://releases.example.org", OWNER: "owner@example.org", MAIL_FROM: "releases@mail.example.org" };
  const mail = (name, change = {}) => {
    const about = { commit: R, name, program: M, only: null, ...change };
    return mailAbout(env, { repository: "example/widget", about, key: keyOf(1, about), run: 7, review: "none" });
  };
  const { subject: line, text } = mail("1.2.3\r\nBcc: other@example.org\u202e" + "x".repeat(5000));
  assert.doesNotMatch(line, /[\r\n\u202e]/);
  assert.ok(line.length < 300);
  // The address would be too long, so it leads to the list.
  assert.equal(text, `${line.replace(" waits for you", "")} waits until you confirm or reject it:\n\n${env.ORIGIN}/\n\nCommit: ${R}\nReview: none\n`);
  assert.match(mail("main", { only: "7/1" }).text, /It isn't known what this run publishes\./);
});
