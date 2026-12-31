import { test } from "node:test";
import assert from "node:assert/strict";
import { MOST } from "../worker/gate.js";
import { listPage, setupPage } from "../worker/pages.js";
import { wrong } from "../worker/settings.js";

test("the pages say what is missing, and show names only as text", () => {
  const setup = setupPage({}, wrong({}));
  for (const name of ["APP_ID", "APP_KEY", "WEBHOOK_SECRET", "ACCOUNTS", "PASSKEY"]) assert.ok(setup.includes(`<code>${name}</code>`), name);
  const empty = { page: "1", releases: [], confirmed: [], repositories: ["<b>example/widget"], failed: [{ name: "a", why: "\u200bb" }] };
  const page = listPage({}, empty);
  assert.match(page, /&lt;b&gt;example\/widget/);
  assert.match(page, /⟨U\+200B⟩b/);
  assert.match(page, /Something may be missing here/);
});

test("no more releases are ticked than one passkey prompt can be about", () => {
  const releases = Array.from({ length: MOST + 5 }, (_, i) => ({
    key: String(i), about: { name: "1.0.0", commit: "a".repeat(40), program: "a".repeat(40), only: null },
    repository: { id: i, name: `example/widget${i}` }, waits: [{ run: i, at: 0 }], notes: [], reviews: [],
    review: { state: "none", done: 0, runs: 1, findings: [], unread: [] }, closely: false, problem: "made up", found: null, doubts: { calls: [] }, vetted: { unknown: [] },
  }));
  const page = listPage({}, { page: "1", releases, confirmed: [], repositories: [], failed: [] });
  assert.equal(page.match(/type="checkbox"/g).length, MOST + 5);
  assert.equal(page.match(/ checked/g).length, MOST);
});
