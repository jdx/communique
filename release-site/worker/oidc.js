// Checks the token that GitHub signs for a job, and whether this job may send something.

import { must } from "./problem.js";
import { isCommit } from "./gate.js";
import { WORKFLOW } from "./settings.js";

const ISSUER = "https://token.actions.githubusercontent.com";
const HOUR = 60 * 60 * 1000;
let known = { at: -Infinity, keys: [] };

const bytes = (text) => Uint8Array.from(atob(text.replaceAll("-", "+").replaceAll("_", "/")),
  (c) => c.charCodeAt(0));
const json = (text) => JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes(text)));

/** GitHub's public keys. A new one is looked for at most once a minute. */
async function keyFor(id) {
  const find = () => known.keys.find(({ kid, kty }) => kid === id && kty === "RSA");
  const age = Date.now() - known.at;
  if (age < HOUR && find()) return find();
  if (age > 60_000) {
    let keys;
    try {
      const response = await fetch(ISSUER + "/.well-known/jwks",
        { redirect: "manual", signal: AbortSignal.timeout(10_000) });
      if (response.status === 200) ({ keys } = await response.json());
    } catch {}
    must(Array.isArray(keys), "GitHub's keys can't be read now. Try again", 503);
    known = { at: Date.now(), keys };
  }
  return find();
}

/** The claims of a valid token for this site. */
export async function verifyToken(token, audience, now = Date.now()) {
  const refused = "the token isn't valid for this site";
  const parts = String(token ?? "").split(".");
  let header, claims, signature;
  try {
    must(parts.length === 3 && token.length < 10_000, refused, 401);
    [header, claims, signature] = [json(parts[0]), json(parts[1]), bytes(parts[2])];
  } catch {
    must(false, refused, 401);
  }
  must(header?.alg === "RS256" && typeof header.kid === "string" && claims, refused, 401);
  const found = await keyFor(header.kid);
  must(found, refused, 401);
  const algorithm = { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" };
  const key = await crypto.subtle.importKey("jwk", { kty: "RSA", n: found.n, e: found.e },
    algorithm, false, ["verify"]);
  must(await crypto.subtle.verify(algorithm.name, key, signature,
    new TextEncoder().encode(parts[0] + "." + parts[1])), refused, 401);
  must(claims.iss === ISSUER && claims.aud === audience, refused, 401);
  const seconds = now / 1000;
  must(Number.isFinite(claims.exp) && claims.exp > seconds, "the token has expired", 401);
  must(Number.isFinite(claims.nbf) && claims.nbf <= seconds + 60 &&
    Number.isFinite(claims.iat) && claims.iat <= seconds + 60, refused, 401);
  return claims;
}

const matches = (pattern, ref) => pattern.endsWith("/*")
  ? ref.startsWith(pattern.slice(0, -1)) && ref.length > pattern.length - 1
  : ref === pattern;

/**
 * Events that only somebody with write access can cause, and that can have a workflow of the
 * default branch. `pull_request_target`, `issue_comment` and `workflow_run` have one too, but
 * a stranger can cause them, and such a run may work with what the stranger wrote.
 */
const EVENTS = new Set(["push", "schedule", "workflow_dispatch"]);

/**
 * A workflow that is called from another repository of the same accounts by its full commit.
 * The calling file then says exactly what runs, and it is checked like any other.
 */
function shared(claims, accounts) {
  const [, owner, name, file, commit] =
    /^([\w-]+)\/([\w.-]+)\/\.github\/workflows\/([^/@]+)@([0-9a-f]{40})$/.exec(claims.job_workflow_ref) ?? [];
  return commit && commit === claims.job_workflow_sha && accounts.includes(owner.toLowerCase()) && WORKFLOW.test(file) &&
    `${owner}/${name}` !== claims.repository ? { name: `${owner}/${name}`, file, commit } : null;
}

/**
 * What a token proves about its job, if it may send something. `accounts` are those whose
 * repositories count, and `rules` is the setting REPORTERS or null. Only GitHub knows the
 * rest: whether the App is installed there, and which branch is the default one.
 */
export function reporter(claims, accounts, rules) {
  const no = (what) => `${what} isn't listed in the settings of this site`;
  const { repository, ref, event_name: event } = claims;
  must(typeof repository === "string" && accounts.includes(repository.split("/")[0].toLowerCase()),
    no("the account of this repository"), 403);
  must(typeof ref === "string" && ref.startsWith("refs/heads/"), "only a workflow of the default branch can send this", 403);
  must(EVENTS.has(event), `a run that was started by ${event} can't send this`, 403);
  const file = (value) => {
    const before = `${repository}/.github/workflows/`, after = `@${ref}`;
    const name = typeof value === "string" && value.startsWith(before) && value.endsWith(after)
      ? value.slice(before.length, -after.length) : "";
    must(WORKFLOW.test(name), "the workflow isn't from this branch of this repository", 403);
    return name;
  };
  const workflow = file(claims.workflow_ref);
  // The file with the job itself, if another one calls it.
  const other = shared(claims, accounts);
  const called = other ? `${other.name}/${other.file}` : (claims.job_workflow_ref === undefined ? workflow : file(claims.job_workflow_ref));
  must(isCommit(claims.sha) && claims.workflow_sha === claims.sha &&
    (other !== null || [undefined, claims.sha].includes(claims.job_workflow_sha)), "the workflow is from another commit", 403);
  if (rules) {
    must(Object.hasOwn(rules, repository), no("this repository"), 403);
    const { workflows, refs } = rules[repository];
    must(refs.some((one) => matches(one, ref)), no("this branch"), 403);
    // The listed file names the shared workflow with its commit.
    must(workflows.includes(workflow) && (other !== null || workflows.includes(called)), no("this workflow"), 403);
  }
  const number = (value) => {
    must(/^[1-9]\d{0,15}$/.test(String(value)), "the token has an unexpected form", 403);
    return Number(value);
  };
  return {
    repository: number(claims.repository_id), name: repository, ref, event, workflow, called, shared: other,
    program: claims.sha, run: number(claims.run_id), attempt: number(claims.run_attempt),
    job: claims.check_run_id === undefined ? null : number(claims.check_run_id),
  };
}

/** Compare the run on GitHub with what the token says about it. */
export function sameRun(run, from) {
  return run.id === from.run && run.repository?.id === from.repository && run.head_sha === from.program &&
    run.run_attempt === from.attempt && run.status !== "completed" && run.event === from.event &&
    String(run.path).split("@")[0] === ".github/workflows/" + from.workflow;
}
