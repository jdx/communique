// Server-rendered HTML shells: the SPA entry, the initial setup checklist, and the isolated
// passkey enrollment page. Everything rendered here is escaped text.

import { MOST } from "./gate.js";
import { html, textOf } from "./html.js";

const head = (title, script, isModule = false) => html`<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>${title} · Releases</title><link rel="stylesheet" href="/app.css">${
  script && (isModule ? html`<script type="module" src="${script}"></script>` : html`<script src="${script}" defer></script>`)
}</head>`;

const staticFrame = (env, title, content, script = null) => textOf(html`${head(title, script)}
<body><div class="static-shell"><header class="topbar"><div class="topbar-inner">
  <a class="brand" href="/"><span class="brand-mark" aria-hidden="true"></span><span>Releases</span></a>
  <nav class="topbar-nav">${env.BACK_URL && html`<a class="nav-link" href="${env.BACK_URL}">Back</a>`}<a class="nav-link" href="/vetted">Vetted versions</a></nav>
</div></header><main class="static-main">${content}</main></div></body></html>`);

/** Minimal SPA entry shell. Safe non-secret config is passed as data attributes (no inline script). */
export const shellPage = (env, title) => textOf(html`${head(title, "/app.js", true)}
<body><div id="app" data-most="${String(MOST)}"${env.BACK_URL && html` data-back-url="${env.BACK_URL}"`} data-origin="${env.ORIGIN ?? ""}">
  <div class="boot-shell"><div class="boot-card"><div class="spinner" aria-hidden="true"></div><p class="boot-title">Loading Releases…</p>
  <noscript><p class="boot-note">JavaScript is required to review and confirm releases with a passkey.</p></noscript></div></div>
</div></body></html>`);

export const setupPage = (env, problems) => staticFrame(env, "Set up", html`<div class="card static-card">
  <span class="badge badge-warn">Setup required</span>
  <h1>This site isn't set up yet</h1>
  <p class="muted">Until every setting below is configured, every job waiting for the release environment stays paused.</p>
  <ul class="setup-list">${problems.map(({ name, what }) => html`<li class="setup-row"><code class="mono-pill">${name}</code><span>${what}</span></li>`)}</ul>
  ${problems.some(({ name }) => name === "PASSKEY") && html`<div class="action-row"><a class="btn btn-primary" href="/enroll">Add a passkey</a></div>`}
</div>`);

export const enrollPage = (env) => staticFrame(env, "Add a passkey", html`<div id="enroll" class="card static-card">
  <span class="badge badge-info">Passkey enrollment</span>
  <h1>Add a passkey</h1>
  <p class="muted">Enrollment runs from a terminal on a computer you trust. The site itself cannot add a passkey.</p>
  <ol class="enroll-steps">
    <li><h2>Start in your terminal</h2>
      <p>In the <code>release-site</code> folder, run this command and open the link it prints:</p>
      <pre class="code-block">cargo run --release --bin enroll ${env.ORIGIN}</pre></li>
    <li><h2>Create the passkey</h2>
      <p id="hint" class="muted">Open the link from your terminal first.</p>
      <div class="action-row"><button class="btn btn-primary" id="create" disabled>Create passkey</button></div></li>
    <li><h2>Go back to your terminal</h2>
      <p>Paste the answer there within two minutes. It verifies the passkey and prints the <code>PASSKEY</code> secret.</p>
      <div id="answer" class="enroll-answer" hidden>
        <div class="action-row"><button class="btn btn-primary" id="copy">Copy answer</button></div>
        <label class="field-label">Answer<textarea class="input mono" rows="3" readonly spellcheck="false"></textarea></label>
      </div></li>
  </ol>
  <p class="status-text" id="said" role="status"></p>
</div>`, "/enroll.js");
