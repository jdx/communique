// Starts the Worker on this computer, and does what the owner, GitHub and jobs do.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHash, createHmac, generateKeyPairSync, randomBytes, sign as signature } from "node:crypto";
import { once } from "node:events";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { claims, jwks, sign } from "./token.mjs";

const port = Number(process.env.SITE_TEST_PORT || 8896);
export const origin = `http://localhost:${port}`;
const secret = randomBytes(32).toString("hex");
export const statusKey = randomBytes(32).toString("hex");
const root = resolve(import.meta.dirname, "..");
const hash = (data) => createHash("sha256").update(data).digest();
const text = (data) => data.toString("base64url");

const { publicKey, privateKey } = generateKeyPairSync("ec", { namedCurve: "P-256" });
const key = publicKey.export({ format: "jwk" });
const id = randomBytes(32);

/** What a browser returns for the software passkey. `flags` 5 means that it checked the person. */
export function credential(options, { create = false, flags = 5, from = origin, counter = 0, client = {} } = {}) {
  const data = Buffer.from(JSON.stringify({
    origin: from, challenge: options.publicKey.challenge, type: create ? "webauthn.create" : "webauthn.get", ...client,
  }));
  const count = Buffer.alloc(4);
  count.writeUInt32BE(counter);
  const auth = Buffer.concat([hash("localhost"), Buffer.from([flags | (create ? 64 : 0)]), count]);
  const response = { clientDataJSON: text(data) };
  if (create) {
    // No attestation, and a public key as COSE.
    const all = Buffer.concat([auth, Buffer.alloc(17), Buffer.from([32]), id,
      Buffer.from("a5010203262001215820", "hex"), Buffer.from(key.x, "base64url"),
      Buffer.from("225820", "hex"), Buffer.from(key.y, "base64url")]);
    response.attestationObject = text(Buffer.concat([
      Buffer.from("a363666d74646e6f6e656761747453746d74a068617574684461746158", "hex"), Buffer.from([all.length]), all]));
  } else {
    response.authenticatorData = text(auth);
    response.signature = text(signature("sha256", Buffer.concat([auth, hash(data)]), privateKey));
  }
  return { id: text(id), rawId: text(id), type: "public-key", response };
}

/** Run the enroll program. `answer` does what the browser does. */
export async function enroll(answer = (options) => credential(options, { create: true })) {
  const child = spawn(join(resolve(root, process.env.CARGO_TARGET_DIR || "target"), "debug/enroll"), [origin]);
  const done = once(child, "close");
  let result = "", link;
  child.stdout.on("data", (chunk) => (result += chunk));
  createInterface({ input: child.stderr }).on("line", async (line) => {
    if (!line.startsWith(origin + "/enroll#")) return;
    link = new URL(line);
    child.stdin.end(JSON.stringify(await answer(JSON.parse(new URLSearchParams(link.hash.slice(1)).get("options")), line)) + "\n");
  });
  const [code] = await done;
  return { code, passkey: result.trim(), link };
}

export async function serve(hub, { settings = {}, passkey } = {}) {
  passkey ??= (await enroll()).passkey;
  const dir = mkdtempSync(join(tmpdir(), "release-site-"));
  const remove = () => rmSync(dir, { recursive: true, force: true });
  try {
    return await start(dir, remove, hub, settings, passkey);
  } catch (error) {
    remove();
    throw error;
  }
}

async function start(dir, remove, hub, settings, passkey) {
  for (const folder of ["worker", "build", "test"]) cpSync(join(root, folder), join(dir, folder), { recursive: true });
  const config = JSON.parse(readFileSync(join(root, "wrangler.jsonc"), "utf8").replace(/^\s*\/\/.*$/gm, ""));
  config.main = "test/main.js";
  config.access = { dev: { aud: "test", identity: { email: "owner@example.org" } } };
  writeFileSync(join(dir, "wrangler.jsonc"), JSON.stringify(config));
  const app = generateKeyPairSync("rsa", { modulusLength: 2048 });
  // Another site could already use this port, such as the demo.
  const ready = randomBytes(16).toString("hex");
  const vars = {
    READY: ready,
    ORIGIN: origin, OWNER: "owner@example.org", ACCOUNTS: "example", APP_ID: "8",
    APP_KEY: app.privateKey.export({ type: "pkcs8", format: "der" }).toString("base64"),
    WEBHOOK_SECRET: secret, STATUS_KEY: statusKey, PASSKEY: passkey,
    ...settings,
  };
  writeFileSync(join(dir, ".dev.vars"), Object.entries(vars).map(([name, value]) => `${name}='${value}'`).join("\n"));
  const child = spawn("wrangler", ["dev", "--local", "--port", String(port), "--inspector-port", String(port + 1000)],
    { cwd: dir, stdio: ["ignore", "pipe", "pipe"], env: { ...process.env, WRANGLER_SEND_METRICS: "false" } });
  let log = "";
  // It fails if there is no Wrangler.
  const closed = once(child, "close").catch((error) => { log += error.message; });
  for (const stream of [child.stdout, child.stderr]) stream.on("data", (chunk) => (log += chunk));
  const site = { ...client(), log: () => log, stop: async () => {
    child.kill();
    await closed;
    remove();
  } };
  try {
    for (let i = 0, others = 0; ; i++) {
      const said = await fetch(origin + "/test/ready").then((response) => response.text()).catch(() => null);
      if (said === ready) break;
      if (said !== null) others++;
      if (others > 10) throw new Error(`something else already uses ${origin}`);
      if (child.exitCode !== null || i === 250) throw new Error("wrangler didn't start: " + log);
      await delay(300);
    }
    await site.test("hub", { jwks, ...hub });
  } catch (error) {
    await site.stop();
    throw error;
  }
  return site;
}

function apiPathFor(path) {
  if (path === "/") return "/app/releases";
  if (path.startsWith("/app/")) return path;
  return "/app" + path;
}

function client() {
  const post = (path, body, headers = {}) => fetch(origin + path, {
    method: "POST", body: typeof body === "string" ? body : JSON.stringify(body),
    headers: { origin, "sec-fetch-site": "same-origin", "content-type": "application/json", ...headers },
  });
  const test = async (name, value = null) => {
    const response = await post("/test/" + name, value);
    assert.equal(response.status, 200, name);
    return response.json();
  };

  /** Change what GitHub says. Returns what it said last. */
  async function hub(change) {
    const now = await test("hub");
    if (change) {
      change(now);
      await test("hub", now);
    }
    return now;
  }

  /** Fetch the owner JSON data that the SPA loads for a page path. */
  async function look(path = "/") {
    const response = await fetch(origin + apiPathFor(path), {
      headers: { "sec-fetch-site": "same-origin", accept: "application/json" },
    });
    const data = await response.json().catch(() => null);
    const list = data?.releases ?? (data?.release ? [data.release] : []);
    return {
      status: response.status,
      data,
      page: data?.page,
      releases: list.map((r) => ({
        ...r,
        reviewed: r.review?.state === "done",
        ticked: !r.closely && !r.problem,
      })),
    };
  }

  const start = (shown, action, releases = shown.releases.map(({ key }) => key)) =>
    post("/confirm/start", { action, page: shown.page, releases });

  /** Press a button and use the passkey. */
  async function decide(action = "confirm-unreviewed", { shown, releases, passkey } = {}) {
    const response = await start(shown ?? await look(), action, releases);
    const question = await response.json();
    if (response.status !== 200) return { status: response.status, ...question };
    const answer = { id: question.id, credential: credential(question.options, passkey) };
    const finished = await post("/confirm/finish", answer);
    return { status: finished.status, sent: answer, ...await finished.json() };
  }

  async function webhook(payload, { event = "deployment_protection_rule", key = secret, signed } = {}) {
    const body = JSON.stringify(payload);
    const response = await fetch(origin + "/webhook", { method: "POST", body, headers: {
      "x-github-event": event, "x-github-delivery": "same-every-time",
      ...(key && { "x-hub-signature-256": signed ?? "sha256=" + createHmac("sha256", key).update(body).digest("hex") }),
    } });
    await test("idle");
    return response.status;
  }

  /** What GitHub sends when a job reaches the environment. */
  const asks = (run, repository = 1, environment = "release") => ({
    action: "requested", environment, repository: { id: repository }, installation: { id: 5 },
    deployment_callback_url: `https://api.github.com/repos/example/widget/actions/runs/${run}/deployment_protection_rule`,
  });

  /** A job sends something. */
  async function job(path, body, change = {}, options) {
    const token = sign(claims(origin, change), options);
    const response = await fetch(origin + path, {
      method: body ? "POST" : "GET", body: body && JSON.stringify(body), headers: { authorization: "Bearer " + token },
    });
    return { status: response.status, ...await response.json() };
  }
  return { post, test, hub, look, start, decide, webhook, asks, job };
}
