// The settings of the Worker. An error names the setting and never quotes it.

import { Problem, must } from "./problem.js";

const REPOSITORY = /^[\w-]+\/(?!\.{1,2}$)[\w.-]+$/;
export const WORKFLOW = /^[\w.-]+\.ya?ml$/;
const REF = /^refs\/(heads|tags)\/[\w./+-]+(\/\*)?$/;

const list = (text) => String(text ?? "").split(",").map((part) => part.trim()).filter(Boolean);

/** The GitHub accounts whose installations count, in lower case. */
export const accounts = (env) => list(env.ACCOUNTS).map((name) => name.toLowerCase());

/** The environments that wait for the owner. */
export const environments = (env) => {
  const names = list(env.ENVIRONMENTS);
  return names.length ? names : ["release"];
};

/**
 * The setting REPORTERS, which can only limit further who may state what is published, and
 * send notes and reviews. Without it, this is null, and the rules in oidc.js are all.
 */
export function reporters(env) {
  if (!env.REPORTERS) return null;
  let value;
  try {
    value = JSON.parse(env.REPORTERS);
  } catch {}
  const strings = (all, pattern) => Array.isArray(all) && all.length > 0 &&
    all.every((one) => typeof one === "string" && pattern.test(one));
  must(value && typeof value === "object" && !Array.isArray(value) &&
    Object.entries(value).every(([name, rule]) => REPOSITORY.test(name) && rule &&
      Object.keys(rule).every((key) => key === "workflows" || key === "refs") &&
      strings(rule.workflows, WORKFLOW) && strings(rule.refs, REF)),
    "REPORTERS has an unexpected form", 500);
  return value;
}

/** Returns a function that adds a setting to `problems` if it is missing or doesn't work. */
const needs = (env, problems) => (name, works, what) => {
  let good = false;
  try {
    good = Boolean(env[name] && works(env[name]));
  } catch {}
  if (!good) problems.push({ name, what: env[name] ? `can't be read. ${what}` : `isn't set. ${what}` });
};

/** Whether the owner wants emails. */
const wantsMail = (env) => Boolean(env.MAIL_FROM || env.MAIL_TO);

function wrongForMail(env) {
  const problems = [];
  const need = needs(env, problems);
  const isAddress = (text) => /^[^\s@]+@[^\s@]+$/.test(text);
  need("MAIL_FROM", isAddress, "It is the address that emails come from.");
  if (env.MAIL_TO) need("MAIL_TO", isAddress, "It is the one address that gets the emails.");
  need("EMAIL", (binding) => typeof binding.send === "function", "It is the binding in `send_email`.");
  return problems;
}

/** Whether the site can send emails. */
export const mails = (env) => wantsMail(env) && !wrongForMail(env).length;

/** What is missing or wrong, for the setup page. */
export function wrong(env) {
  const problems = [];
  const need = needs(env, problems);
  need("APP_ID", (id) => /^\d+$/.test(id), "It is the number of your GitHub App.");
  need("APP_KEY", (key) => atob(key).length > 500, "It is the App's private key as PKCS#8 in base64.");
  need("WEBHOOK_SECRET", (secret) => secret.length >= 32, "It is the App's webhook secret, with at least 32 characters.");
  need("ACCOUNTS", () => accounts(env).length, "It names the GitHub accounts whose repositories count.");
  need("PASSKEY", (key) => typeof JSON.parse(key).cred.cred_id === "string", "It is the line that the enroll program prints.");
  if (wantsMail(env)) problems.push(...wrongForMail(env));
  try {
    reporters(env);
  } catch (error) {
    if (!(error instanceof Problem)) throw error;
    problems.push({ name: "REPORTERS", what: "can't be read. The guide has an example." });
  }
  return problems;
}
