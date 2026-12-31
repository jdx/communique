// Decides who may ask for what:
//
// - The owner sees the pages, signed in through Cloudflare Access.
// - GitHub sends webhooks, which it signs.
// - Jobs send reports, with a token that GitHub signs for each.
// - Another page may ask what waits, with a key of its own.

import css from "./page.css" with { type: "text" };
import script from "./page-script.js" with { type: "text" };
import enrollScript from "./enroll-script.js" with { type: "text" };
import { isCommit } from "./gate.js";
import { visible } from "./html.js";
import { reporter, verifyToken } from "./oidc.js";
import { enrollPage, frame, listPage, problemPage, releasePage, setupPage, startPage, vettedPage } from "./pages.js";
import { Problem, must } from "./problem.js";
import { MAX_BODY } from "./reports.js";
import { accounts, reporters, wrong } from "./settings.js";

export { ReleaseDesk } from "./desk.js";

const headers = {
  "cache-control": "no-store",
  "content-security-policy": "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; " +
    "frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
  "cross-origin-opener-policy": "same-origin",
  "cross-origin-resource-policy": "same-origin",
  "referrer-policy": "no-referrer",
  "strict-transport-security": "max-age=31536000",
  "x-content-type-options": "nosniff",
};
const reply = (body, type, status = 200) =>
  new Response(body, { status, headers: { ...headers, "content-type": type + ";charset=utf-8" } });
const json = (value, status) => reply(JSON.stringify(value), "application/json", status);
const denied = () => reply("Not available", "text/plain", 403);

async function desk(env, name, ...args) {
  const { value, problem } = await env.DESK.getByName("owner").call(name, ...args);
  if (problem) throw new Problem(problem.message, problem.status);
  return value;
}

/** The body, if it isn't longer than `max` bytes. */
async function read(request, max) {
  const chunks = [];
  let length = 0;
  for await (const chunk of request.body ?? []) {
    length += chunk.byteLength;
    must(length <= max, "the body is too long", 413);
    chunks.push(chunk);
  }
  const all = new Uint8Array(length);
  let at = 0;
  for (const chunk of chunks) {
    all.set(chunk, at);
    at += chunk.byteLength;
  }
  return all;
}

function parse(bytes) {
  let value;
  try {
    value = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
  } catch {}
  must(value && typeof value === "object", "the body has to be JSON", 400);
  return value;
}

const encode = (text) => new TextEncoder().encode(text);

/** Whether GitHub has signed this webhook. */
async function signed(request, body, secret) {
  const [, hex] = /^sha256=([0-9a-f]{64})$/.exec(request.headers.get("x-hub-signature-256") ?? "") ?? [];
  if (!hex || !secret || secret.length < 32) return false;
  const algorithm = { name: "HMAC", hash: "SHA-256" };
  const key = await crypto.subtle.importKey("raw", encode(secret), algorithm, false, ["verify"]);
  return crypto.subtle.verify(algorithm.name, key, Uint8Array.from(hex.match(/../g), (byte) => parseInt(byte, 16)), body);
}

async function webhook(request, env) {
  const body = await read(request, 5_000_000);
  if (!await signed(request, body, env.WEBHOOK_SECRET)) return denied();
  if (request.headers.get("x-github-event") !== "deployment_protection_rule") return json({}, 200);
  const { action, environment, repository, deployment_callback_url: address } = parse(body);
  if (action !== "requested") return json({}, 200);
  // Only the number of the run is used. The address itself is never called.
  const run = Number(/\/actions\/runs\/([1-9]\d{0,15})\/deployment_protection_rule$/.exec(address)?.[1]);
  must(Number.isSafeInteger(run) && Number.isSafeInteger(repository?.id) && typeof environment === "string",
    "the webhook has an unexpected form", 400);
  await desk(env, "hint", { repository: repository.id, run, environment });
  return json({}, 202);
}

function bearer(request) {
  return /^Bearer ([\w.~+/=-]+)$/i.exec(request.headers.get("authorization") ?? "")?.[1];
}

async function sameKey(given, key) {
  if (!given || !key || key.length < 32) return false;
  const [a, b] = await Promise.all([given, key].map((text) => crypto.subtle.digest("SHA-256", encode(text))));
  return crypto.subtle.timingSafeEqual(a, b);
}

/** What jobs and other pages may call. Nothing here can confirm anything. */
async function api(request, env, { pathname }) {
  if (pathname === "/api/v1/waiting" && request.method === "GET") {
    if (!await sameKey(bearer(request), env.STATUS_KEY)) return denied();
    const waiting = await desk(env, "waiting");
    return json({ waiting: waiting.map(({ path, ...one }) => ({ ...one, url: env.ORIGIN + path })) });
  }
  const from = reporter(await verifyToken(bearer(request), env.ORIGIN), accounts(env), reporters(env));
  if (request.method === "POST" && pathname === "/api/v1/releases") {
    return json(await desk(env, "state", from, parse(await read(request, 10_000))), 201);
  }
  if (request.method === "POST" && pathname === "/api/v1/reports") {
    return json(await desk(env, "report", from, parse(await read(request, MAX_BODY))), 201);
  }
  const commit = /^\/api\/v1\/releases\/([^/]+)$/.exec(pathname)?.[1];
  if (request.method === "GET" && isCommit(commit)) return json(await desk(env, "scope", from, commit));
  throw new Problem("there is nothing here", 404);
}

/** A page that says at once what it does, and then shows what it has read. */
function stream(ctx, env, title, reading, load) {
  const { readable, writable } = new TransformStream();
  const writer = writable.getWriter();
  const [before, after] = frame(env, title, reading);
  const write = async () => {
    await writer.write(encode(before));
    let content;
    try {
      content = await load();
    } catch (error) {
      content = problemPage(error instanceof Problem ? error.message : "the site failed");
    }
    await writer.write(encode(content + after));
    await writer.close();
  };
  // Nobody may be there to read it anymore.
  ctx.waitUntil(write().catch(() => {}));
  return reply(readable, "text/html");
}

async function pages(request, env, ctx, url) {
  const { pathname, searchParams } = url;
  switch (pathname) {
    case "/page.css": return reply(css, "text/css");
    case "/page.js": return reply(script, "text/javascript");
    case "/enroll.js": return reply(enrollScript, "text/javascript");
    case "/enroll": return reply(enrollPage(env), "text/html");
  }
  const [start, , named] = /^\/vetted\/start(\/(.*))?$/.exec(pathname) ?? [];
  if (!start && !["/", "/release", "/vetted"].includes(pathname)) return reply("There is nothing here", "text/plain", 404);
  const problems = wrong(env);
  if (problems.length) return reply(setupPage(env, problems), "text/html");
  if (pathname === "/") {
    return stream(ctx, env, "Releases", "Reading from GitHub what waits…", async () => listPage(env, await desk(env, "list")));
  }
  if (pathname === "/release") {
    return stream(ctx, env, "Release", "Reading this release from GitHub…",
      async () => releasePage(env, await desk(env, "release", key(searchParams.get("key")), number(searchParams.get("run")))));
  }
  if (start) {
    // The form sends the name as a parameter if the page's script didn't run.
    const name = (named ? decoded(named) : searchParams.get("repository") ?? "").trim().slice(0, 200);
    return stream(ctx, env, "Starting point", name ? "Reading the newest release from GitHub…" : "Reading the repositories…",
      async () => startPage(await desk(env, "starting", name), name));
  }
  const search = (searchParams.get("search") ?? "").slice(0, 100);
  return stream(ctx, env, "Vetted versions", "Reading the list…", async () => vettedPage(await desk(env, "vettedList", search), search));
}

function decoded(text) {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
}

/** The run that a link on GitHub names. The site's own links have none. */
function number(text) {
  if (text === null) return null;
  must(/^[1-9]\d{0,15}$/.test(text) && Number.isSafeInteger(Number(text)), "This link isn't understood", 400);
  return Number(text);
}

function key(text) {
  let parts;
  try {
    parts = JSON.parse(text);
  } catch {}
  must(Array.isArray(parts) && parts.length === 5 && Number.isSafeInteger(parts[0]) && isCommit(parts[1]) &&
    typeof parts[2] === "string" && isCommit(parts[3]) && (parts[4] === null || typeof parts[4] === "string"),
  "This link isn't understood", 400);
  return text;
}

const ACTIONS = { "/confirm/start": "start", "/confirm/finish": "finish", "/vetted/take-off": "takeOff" };

/** Only the owner gets here, and only from this site or by a link. */
async function owner(request, env, ctx, url) {
  const identity = await ctx.access?.getIdentity();
  if (!env.OWNER || typeof identity?.email !== "string" ||
      identity.email.toLowerCase() !== env.OWNER.toLowerCase()) return denied();
  const site = request.headers.get("sec-fetch-site");
  if (request.method === "GET") {
    // Other sites may link here, but not load anything from here.
    if (site && !["same-origin", "none"].includes(site) &&
        request.headers.get("sec-fetch-dest") !== "document") return denied();
    return pages(request, env, ctx, url);
  }
  if (request.method !== "POST" || !Object.hasOwn(ACTIONS, url.pathname) || site !== "same-origin" ||
      request.headers.get("origin") !== env.ORIGIN ||
      request.headers.get("content-type") !== "application/json") return denied();
  const work = desk(env, ACTIONS[url.pathname], parse(await read(request, 100_000)));
  // A phone that loses its connection doesn't stop it.
  ctx.waitUntil(work.catch(() => {}));
  return json(await work);
}

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    try {
      if (url.origin !== env.ORIGIN || (url.protocol !== "https:" && url.hostname !== "localhost")) return denied();
      if (url.pathname === "/webhook") return request.method === "POST" ? await webhook(request, env) : denied();
      if (url.pathname.startsWith("/api/")) return await api(request, env, url);
      return await owner(request, env, ctx, url);
    } catch (error) {
      if (error instanceof Problem) return json({ error: visible(error.message) }, error.status);
      console.error("failed:", error?.name);
      return json({ error: "the site failed" }, 500);
    }
  },
};
