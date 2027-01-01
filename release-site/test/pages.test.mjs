import { test } from "node:test";
import assert from "node:assert/strict";
import { MOST } from "../worker/gate.js";
import { enrollPage, setupPage, shellPage } from "../worker/pages.js";
import { wrong } from "../worker/settings.js";
import { collectWarnings, hasRunningWork, initialSelection, parsePatch, queueSignals, reconcileSelection, resolveActionTargets, selectionSnapshot, v } from "../web/utils.js";

test("server-rendered shells escape untrusted content and use no inline scripts", () => {
  const setup = setupPage({}, wrong({}));
  for (const name of ["APP_ID", "APP_KEY", "WEBHOOK_SECRET", "ACCOUNTS", "PASSKEY"]) {
    assert.ok(setup.includes(`>${name}</code>`), name);
  }
  assert.match(setup, /href="\/enroll"/);
  assert.doesNotMatch(setup, /<script>[^<]/);

  const shell = shellPage({ ORIGIN: "https://releases.example.org", BACK_URL: "https://home.example.org" }, "Releases");
  assert.match(shell, /type="module" src="\/app\.js"/);
  assert.match(shell, /href="\/app\.css"/);
  assert.match(shell, new RegExp(`data-most="${MOST}"`));
  assert.match(shell, /data-back-url="https:\/\/home\.example\.org"/);

  const enroll = enrollPage({ ORIGIN: "https://releases.example.org" });
  assert.match(enroll, /src="\/enroll\.js"/);
  assert.match(enroll, /cargo run --release --bin enroll https:\/\/releases\.example\.org/);
});

test("visible helper reveals invisible and bidi characters", () => {
  assert.equal(v("1.2.3\u200b"), "1.2.3⟨U+200B⟩");
  assert.equal(v("<script>\u202egnp.exe"), "<script>⟨U+202E⟩gnp.exe");
});

test("collectWarnings and queueSignals flag risky changes and running reviews", () => {
  const release = {
    key: "[1]",
    about: { name: "1.2.3", commit: "a".repeat(40), program: "b".repeat(40), only: null },
    repository: { id: 1, name: "example/widget" },
    waits: [{ run: 7, at: 1000 }],
    notes: [{ state: "running", run: 7 }],
    reviews: [{ state: "done", run: 7, findings: [{ severity: "high", text: "bad" }], unread: ["a.bin"] }],
    review: { state: "done", done: 1, runs: 1, findings: [{ severity: "high", text: "bad" }], unread: ["a.bin"] },
    doubts: { calls: ["example/shared/.github/workflows/x.yml@v1"], unread: 1 },
    vetted: { known: [], unknown: [{ name: "evil", version: "0.1.0", removed: 1234 }] },
    found: {
      base: { name: "1.2.2", commit: "c".repeat(40), kind: "confirmed" },
      ahead: true,
      commits: 2,
      pulls: [],
      without: ["a".repeat(40)],
      gaps: [],
      files: {
        count: 3,
        workflows: [{ path: ".github/workflows/release.yml", change: "changed", patch: "@@ -1 +1 @@\n-old\n+new" }],
        release: [],
        dependencies: [],
        other: [],
        more: 0,
      },
      setup: { from: "c".repeat(40), files: [{ path: "mise.toml", change: "changed" }] },
      packages: {
        added: [{ name: "left-padding", version: "0.1.0", source: "registry+https://github.com/rust-lang/crates.io-index" }],
        updated: [{ name: "serde", version: "1.0.2", before: ["1.0.1"], moved: true }],
        removed: [],
      },
    },
    closely: true,
    active: false,
  };

  assert.equal(hasRunningWork(release), true);
  const warnings = collectWarnings(release);
  const ids = new Set(warnings.map((w) => w.id));
  for (const id of ["sensitive-files", "setup-files", "new-deps", "moved-deps", "moving-calls", "removed-vetted", "without-pr", "review-findings", "review-unread"]) {
    assert.ok(ids.has(id), `missing warning ${id}`);
  }
  const pills = queueSignals(release).map((p) => p.label);
  assert.ok(pills.includes("1 finding"));
  assert.ok(pills.includes("Source changed"));
  assert.ok(pills.includes("Removed crate"));
});

test("parsePatch computes line numbers and reveals hidden characters in diffs", () => {
  const parsed = parsePatch("@@ -10,2 +10,2 @@\n context\n-old\n+new\u202eline");
  assert.deepEqual(parsed, [
    { kind: "hunk", oldNum: "", newNum: "", text: "@@ -10,2 +10,2 @@" },
    { kind: "ctx", oldNum: 10, newNum: 10, text: " context" },
    { kind: "del", oldNum: 11, newNum: "", text: "-old" },
    { kind: "add", oldNum: "", newNum: 11, text: "+new⟨U+202E⟩line" },
  ]);
});

test("initialSelection only ticks calm non-blocked releases and enforces the MOST cap", () => {
  const releases = [
    { key: "risky", closely: true, problem: null },
    { key: "blocked", closely: false, problem: "truncated" },
    ...Array.from({ length: MOST + 5 }, (_, i) => ({ key: `calm-${i}`, closely: false, problem: null })),
  ];
  const selected = initialSelection(releases, MOST);
  assert.equal(selected.size, MOST);
  assert.equal(selected.has("risky"), false);
  assert.equal(selected.has("blocked"), false);
  assert.equal(selected.has("calm-0"), true);
  assert.equal(selected.has(`calm-${MOST - 1}`), true);
  assert.equal(selected.has(`calm-${MOST}`), false);
});

test("reconcileSelection preserves unchanged selections and unticks newly risky or review-changed releases", () => {
  const before = [
    { key: "calm-stays-calm", closely: false, problem: null, review: { state: "done", done: 2, runs: 2 }, reviews: [{ run: 7, state: "done", at: 100 }, { run: 11, state: "done", at: 120 }] },
    { key: "calm-turns-risky", closely: false, problem: null, review: { state: "done", done: 1, runs: 1 }, reviews: [{ run: 7, state: "done", at: 100 }] },
    { key: "calm-turns-blocked", closely: false, problem: null, review: { state: "done", done: 1, runs: 1 }, reviews: [{ run: 7, state: "done", at: 100 }] },
    { key: "already-blocked", closely: true, problem: "truncated", review: { state: "none", done: 0, runs: 1 }, reviews: [{ run: 8, state: "none" }] },
    { key: "risky-review-changed", closely: true, problem: null, review: { state: "running", done: 0, runs: 1 }, reviews: [{ run: 9, state: "running", at: 200 }] },
    { key: "gone", closely: false, problem: null, review: { state: "done", done: 1, runs: 1 }, reviews: [{ run: 10, state: "done", at: 100 }] },
  ];
  const prevSelected = new Set(before.map((r) => r.key));
  const snapshot = selectionSnapshot(before);
  const after = [
    // Reordered reviews for the same runs must not falsely untick the release.
    { key: "calm-stays-calm", closely: false, problem: null, review: { state: "done", done: 2, runs: 2 }, reviews: [{ run: 11, state: "done", at: 120 }, { run: 7, state: "done", at: 100 }] },
    { key: "calm-turns-risky", closely: true, problem: null, review: { state: "done", done: 1, runs: 1 }, reviews: [{ run: 7, state: "done", at: 100 }] },
    { key: "calm-turns-blocked", closely: false, problem: "failed", review: { state: "done", done: 1, runs: 1 }, reviews: [{ run: 7, state: "done", at: 100 }] },
    { key: "already-blocked", closely: true, problem: "truncated", review: { state: "none", done: 0, runs: 1 }, reviews: [{ run: 8, state: "none" }] },
    { key: "risky-review-changed", closely: true, problem: null, review: { state: "done", done: 1, runs: 1 }, reviews: [{ run: 9, state: "done", at: 300 }] },
  ];
  const kept = reconcileSelection(prevSelected, snapshot, after);
  assert.deepEqual([...kept].sort(), ["already-blocked", "calm-stays-calm"]);
});

test("resolveActionTargets acts on the active or sole release without checkboxes, and uses checkboxes for batch actions", () => {
  const one = { key: "a", closely: true };
  const two = { key: "b", closely: false };
  const three = { key: "c", closely: false };

  // Sole waiting release: acts directly even with no checkbox ticked, on desktop and mobile.
  assert.deepEqual(resolveActionTargets([one], new Set(), "a", { hasInspector: true }), { mode: "active", releases: [one] });
  assert.deepEqual(resolveActionTargets([one], new Set(), "a", { hasInspector: false }), { mode: "active", releases: [one] });
  assert.deepEqual(resolveActionTargets([one], new Set(["a"]), "a", { hasInspector: true }), { mode: "active", releases: [one] });

  // Multiple waiting releases on desktop, no checkboxes ticked: acts on the currently inspected release.
  assert.deepEqual(resolveActionTargets([one, two, three], new Set(), "a", { hasInspector: true }), { mode: "active", releases: [one] });
  assert.deepEqual(resolveActionTargets([one, two, three], new Set(), "b", { hasInspector: true }), { mode: "active", releases: [two] });

  // Multiple waiting releases on mobile, no checkboxes ticked: waits for drill-in or ticks.
  assert.deepEqual(resolveActionTargets([one, two], new Set(), "a", { hasInspector: false }), { mode: "none", releases: [] });

  // Multiple waiting releases with checkboxes ticked: batch mode acts on the checked releases.
  assert.deepEqual(resolveActionTargets([one, two, three], new Set(["b", "c"]), "a", { hasInspector: true }), { mode: "batch", releases: [two, three] });
  assert.deepEqual(resolveActionTargets([one, two, three], new Set(["b"]), "a", { hasInspector: false }), { mode: "batch", releases: [two] });

  // Stale selected key falls back cleanly to active release on desktop.
  assert.deepEqual(resolveActionTargets([one, two], new Set(["gone"]), "a", { hasInspector: true }), { mode: "active", releases: [one] });

  // Empty queue: no targets.
  assert.deepEqual(resolveActionTargets([], new Set(), null, { hasInspector: true }), { mode: "none", releases: [] });
});
