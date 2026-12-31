// Stands in for GitHub's token service. The keys are made for each run of the tests.
import { generateKeyPairSync, sign as signature } from "node:crypto";

export const M = "b".repeat(40);
const pair = generateKeyPairSync("rsa", { modulusLength: 2048 });
export const other = generateKeyPairSync("rsa", { modulusLength: 2048 }).privateKey;
export const jwks = { keys: [{ ...pair.publicKey.export({ format: "jwk" }), kid: "test", alg: "RS256", use: "sig" }] };

/** The claims of a job of run 7 in example/widget, which has the number 1. */
export function claims(audience, changes) {
  const now = Math.floor(Date.now() / 1000);
  const file = "example/widget/.github/workflows/release.yml@refs/heads/main";
  return {
    iss: "https://token.actions.githubusercontent.com", aud: audience, iat: now, nbf: now - 300, exp: now + 300,
    repository: "example/widget", repository_id: "1", ref: "refs/heads/main", sha: M, event_name: "workflow_dispatch",
    workflow_ref: file, workflow_sha: M, job_workflow_ref: file, job_workflow_sha: M,
    run_id: "7", run_attempt: "1", check_run_id: "70", ...changes,
  };
}

export function sign(payload, { key = pair.privateKey, header } = {}) {
  const part = (value) => Buffer.from(JSON.stringify(value)).toString("base64url");
  const input = part({ alg: "RS256", typ: "JWT", kid: "test", ...header }) + "." + part(payload);
  return input + "." + signature("sha256", Buffer.from(input), key).toString("base64url");
}
