// The format of what a job sends. It is described in docs/guide/release-site.md.

import { isCommit } from "./gate.js";
import { must } from "./problem.js";

/** Longest body in bytes. */
export const MAX_BODY = 1_000_000;
const MAX_TEXT = 200_000;

function read(value, fields, what) {
  must(value && typeof value === "object" && !Array.isArray(value), `${what} has to be an object`);
  for (const key of Object.keys(value)) must(Object.hasOwn(fields, key), `${what} has an unknown field`);
  const found = {};
  for (const [key, check] of Object.entries(fields)) found[key] = check(value[key], `${what}.${key}`);
  return found;
}

const text = (max, required = false) => (value, what) => {
  if (value === undefined && !required) return null;
  must(typeof value === "string" && value.length <= max && (value.length || !required),
    `${what} has to be text with at most ${max} characters`);
  return value;
};
const one = (...values) => (value, what) => {
  must(values.includes(value), `${what} has to be ${values.map((v) => JSON.stringify(v)).join(" or ")}`);
  return value;
};
const many = (max, fields) => (value = [], what) => {
  must(Array.isArray(value) && value.length <= max, `${what} has to be a list with at most ${max} entries`);
  return value.map((entry) => typeof fields === "function" ? fields(entry, `${what}[]`) : read(entry, fields, `${what}[]`));
};
const commit = (value, what) => {
  must(isCommit(value), `${what} has to be a complete commit`);
  return value;
};
const line = (value, what) => {
  must(value === undefined || (Number.isSafeInteger(value) && value > 0), `${what} has to be a number`);
  return value ?? null;
};
const checksum = (value, what) => {
  must(typeof value === "string" && /^[0-9a-f]{64}$/.test(value), `${what} has to be a SHA-256 checksum`);
  return value;
};

/** "This run publishes this commit of this branch or tag." */
export function statement(body) {
  return read(body, {
    commit,
    ref: (value, what) => {
      must(typeof value === "string" && value.length < 256 && /^refs\/(heads|tags)\/[\w./+-]+$/.test(value) &&
        !value.includes(".."), `${what} has to be a complete ref such as refs/heads/release/1.2.3`);
      return value;
    },
  }, "the body");
}

const LIGHTS = ["red", "yellow", "green"];
const verdict = (value, what) => value === undefined ? null :
  read(value, { light: one(...LIGHTS), text: text(2000, true), model: text(200) }, what);

const STATE = one("running", "done", "failed");

export function report(body) {
  const kind = one("notes", "review")(body?.kind, "kind");
  const found = kind === "notes" ? read(body, {
    kind: () => kind, commit, state: STATE, title: text(500), text: text(MAX_TEXT),
  }, "the body") : read(body, {
    kind: () => kind, commit, state: STATE, summary: text(MAX_TEXT), verdict,
    findings: many(500, {
      severity: one("high", "medium", "low"), text: text(10_000, true), path: text(1000), line,
    }),
    read: many(5000, text(1000, true)),
    unread: many(5000, text(1000, true)),
    packages: many(10_000, { name: text(200, true), version: text(200, true), checksum }),
  }, "the body");
  const said = kind === "notes" ? found.text : found.summary;
  must(found.state !== "done" || said, `${kind === "notes" ? "text" : "summary"} is missing`);
  return found;
}

/** Tells versions of packages apart. */
export const packageId = ({ name, version, checksum }) => JSON.stringify([name, version, checksum]);

/**
 * What the reviews of all runs that wait for one release say together. A confirmation lets
 * all of them go on, so it is only "done" if each run has a finished one of its own. What one
 * of them has found counts, and a version only counts as read if all have read it.
 */
export function together(reviews) {
  const done = reviews.filter(({ state }) => state === "done");
  const state = ["failed", "stopped", "running", "none"].find((one) => reviews.some((review) => review.state === one));
  const [first, ...rest] = done.map(({ packages }) => packages);
  const others = rest.map((packages) => new Set(packages.map(packageId)));
  return {
    state: state ?? (done.length ? "done" : "none"), done: done.length, runs: reviews.length,
    findings: done.flatMap(({ findings }) => findings),
    unread: [...new Set(done.flatMap(({ unread }) => unread))],
    packages: (first ?? []).filter((one) => others.every((packages) => packages.has(packageId(one)))),
  };
}

/**
 * What a review says. Its findings count if it came without a verdict, such as from an older version
 * of communiqué, or if it says green next to a high finding.
 */
function light({ findings, verdict, unread: skipped }, unread) {
  const has = (severity) => findings.some((one) => one.severity === severity);
  if (verdict && !(verdict.light === "green" && has("high"))) return verdict;
  // Nobody has looked at some files or dependencies, so this can't be green.
  return { light: has("high") ? "red" : has("medium") || unread > 0 || skipped.length > 0 ? "yellow" : "green", text: null, model: null };
}

/**
 * The light of a release, or null until every waiting run has a finished review. The worst one
 * counts. `unread` is how many dependencies are neither vetted nor read.
 */
export function overall(reviews, unread) {
  if (together(reviews).state !== "done") return null;
  return reviews.map((one) => light(one, unread))
    .sort((a, b) => LIGHTS.indexOf(a.light) - LIGHTS.indexOf(b.light))[0];
}
