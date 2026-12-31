import { test } from "node:test";
import assert from "node:assert/strict";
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
