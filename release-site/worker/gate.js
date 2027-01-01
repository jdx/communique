// The rules: what a waiting job publishes, and which confirmation covers it.
// Nothing here reads or saves anything.

/** How long a confirmation lets further jobs through. */
export const DAY = 24 * 60 * 60 * 1000;

/** How many releases one passkey prompt can be about. */
export const MOST = 50;

export const isCommit = (value) => typeof value === "string" && /^[0-9a-f]{40}$/.test(value);

/** `release/1.2.3`, `v1.2.3` and `1.2.3` name the same release. */
export function releaseName(ref) {
  return String(ref ?? "")
    .replace(/^refs\/(heads|tags)\//, "")
    .replace(/^release\//, "")
    .replace(/^v(?=\d)/, "");
}

/** Events without inputs. The commit and the ref of such a run decide everything it does. */
export const FIXED = new Set(["push", "release", "schedule"]);

/**
 * What a run publishes. `run` is GitHub's answer, and `stated` is what a job of this run
 * has said with its OIDC token: `{ commit, ref }`.
 *
 * - `commit` and `name` are the release.
 * - `program` is the commit that the workflow itself comes from.
 * - `only` is set if it isn't known what the run publishes. Then a confirmation covers
 *   nothing but this attempt of this run.
 */
export function subject(run, stated) {
  const program = run.head_sha;
  if (stated) return { commit: stated.commit, name: releaseName(stated.ref), program, only: null };
  const name = releaseName(run.head_branch);
  if (FIXED.has(run.event) && name) return { commit: program, name, program, only: null };
  return { commit: program, name: name || "unknown", program, only: `${run.id}/${run.run_attempt}` };
}

/** The same release from the same workflow has the same key. */
export const keyOf = (repository, { commit, name, program, only }) =>
  JSON.stringify([repository, commit, name, program, only]);

/** The page about a release. */
export const pathOf = (key) => "/release?key=" + encodeURIComponent(key);

/** The most characters that GitHub takes for a status report. */
const LONGEST_REPORT = 1024;

const asLink = (address) => `[Confirm or reject this release](${address})`;

/**
 * The address of the page about a release, for a link in Markdown or in an email. The key
 * contains the name of a branch, and `encodeURIComponent` leaves some characters as they are
 * that mean something there, such as the bracket that ends a link. The number of the run stays the same if the key changes,
 * because the run is repeated or states later what it publishes.
 */
export function addressOf(origin, key, run) {
  const address = origin + pathOf(key).replace(/[!'()*_~]/g, (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase()) + `&run=${run}`;
  // The first page lists everything that waits.
  return asLink(address).length <= LONGEST_REPORT ? address : origin + "/";
}

/** What GitHub shows next to a waiting job, as Markdown. */
export const linkText = (origin, key, run) => asLink(addressOf(origin, key, run));

/** Whether a confirmation is about this subject and still counts. */
export function covers(decision, subject, now) {
  return decision.state === "confirmed" &&
    decision.commit === subject.commit && decision.name === subject.name &&
    decision.only === subject.only &&
    // The workflow is the confirmed one, or a part of the release itself.
    (subject.program === decision.program || subject.program === decision.commit) &&
    now >= decision.at && now - decision.at < DAY;
}

/**
 * What to tell GitHub about a waiting job, or null if it waits for the owner.
 * `decisions` are all about this repository, newest first.
 */
export function answerFor(decisions, subject, wait, now) {
  for (const decision of decisions) {
    if (decision.commit !== subject.commit || decision.name !== subject.name ||
        decision.only !== subject.only) continue;
    if (decision.state === "rejected") {
      // It refuses what waited then, and ends what was confirmed before.
      const refused = decision.waits.some((one) => one.run === wait.run &&
        one.attempt === wait.attempt && one.environment === wait.environment);
      return refused ? { state: "rejected", decision } : null;
    }
    if (covers(decision, subject, now)) return { state: "approved", decision };
  }
  return null;
}
