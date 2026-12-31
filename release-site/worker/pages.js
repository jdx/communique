// What the owner sees. Names, titles, notes and reviews come from GitHub or from jobs, so
// they are only ever text.

import { MOST } from "./gate.js";
import { html, textOf } from "./html.js";
import { unlisted } from "./release.js";

const many = (n, one, more = one + "s") => `${n.toLocaleString("en")} ${n === 1 ? one : more}`;
const short = (commit) => commit.slice(0, 10);
const github = "https://github.com/";
const time = (at) => html`<time datetime="${new Date(at).toISOString()}">${new Date(at).toISOString().slice(0, 16).replace("T", " ")} UTC</time>`;
/** For attributes that the page's script sends back. Hidden characters have to survive. */
const encoded = encodeURIComponent;
const linkTo = (key) => "/release?key=" + encoded(key);
const startOf = (name) => "/vetted/start/" + name.split("/").map(encoded).join("/");
const ownWorkflow = ({ about }) => about.program === about.commit;
const nameOf = (one) => html`${one.repository.name} ${one.about.name}`;
const commitLink = (repository, commit) =>
  html`<a class="path" href="${github}${repository.name}/commit/${commit}">${short(commit)}</a>`;

/** What comes before and after the content. What is being read disappears with it. */
export function frame(env, title, reading, script = "/page.js") {
  const before = html`<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>${title}</title><link rel="stylesheet" href="/page.css"><script src="${script}" defer></script></head>
<body><div class="wrap"><header class="top"><a href="/"><b>Releases</b></a><nav>${env.BACK_URL &&
  html`<a href="${env.BACK_URL}">Back</a>`}<a href="/vetted">Vetted versions</a></nav></header>
<main>${reading && html`<div id="reading"><h1>${reading}</h1><p>This page only trusts what it reads itself, so it takes a few seconds.</p></div>`}`;
  return [textOf(before), "</main></div></body></html>"];
}

const whole = (env, title, content, script) => frame(env, title, null, script).join(textOf(content));

export const problemPage = (why) => textOf(html`<div><h1>This can't be shown now</h1>
  <p>${why}.</p><p class="note">Nothing can be confirmed from here. What you have already confirmed still counts.</p>
  <p class="buttons"><a class="button main" href="">Try again</a></p></div>`);

export const setupPage = (env, problems) => whole(env, "Set up", html`<h1>This site isn't set up yet</h1>
  <p>Until then, every job that asks for the environment goes on waiting.</p>
  <ul class="rows">${problems.map(({ name, what }) => html`<li><b><code>${name}</code></b> ${what}</li>`)}</ul>
  ${problems.some(({ name }) => name === "PASSKEY") && html`<p class="buttons"><a class="button" href="/enroll">Add a passkey</a></p>`}`);

const fileList = (files) => html`<ul class="files">${files.map(({ path, change, patch }) => html`<li>
  ${patch ? html`<details><summary><span class="path">${path}</span> <span class="meta">${change}</span></summary>
    <pre class="said">${patch}</pre></details>` : html`<span class="path">${path}</span> <span class="meta">${change}</span>`}</li>`)}</ul>`;

const packageList = (list) => html`<ul class="files">${list.map(({ name, version, before, source }) => html`<li>
  <span class="path">${name}</span> <span class="meta">${before && `${before.join(", ")} → `}${version}${
  !source.startsWith("registry+https://github.com/rust-lang/crates.io-index") && `, from ${source}`}</span></li>`)}</ul>`;

const REVIEW = {
  none: "No review",
  running: "Review running",
  failed: "The review failed",
  stopped: "The review stopped without a report",
};

/** Every waiting run needs a review of its own, and some can have one while others don't. */
const reviewState = ({ state, done, runs }) =>
  done > 0 ? `Only ${done} of ${runs} waiting runs have a finished review` : REVIEW[state];

function reviewLine({ review, doubts }) {
  const n = review.findings.length;
  if (review.state !== "done") {
    return html`<p class="careful">${reviewState(review)}${n > 0 && `, with ${many(n, "finding")}`}</p>`;
  }
  const missing = [
    review.unread.length && many(review.unread.length, "file or folder", "files or folders"),
    doubts?.unread && many(doubts.unread, "dependency", "dependencies"),
  ].filter(Boolean);
  return html`<p class="${n ? "careful" : "meta"}">Review: ${n ? many(n, "finding") : "no findings"}</p>
    ${missing.length > 0 && html`<p class="careful">The review didn't read ${missing.join(" and ")}</p>`}`;
}

const some = (all) => all.slice(0, 8).join(", ") + (all.length > 8 ? ` and ${all.length - 8} more` : "");

/** What deserves a look, in one line each. */
function warnings({ found, about, vetted, problem, earlier, active, doubts }) {
  const lines = [];
  const say = (text) => lines.push(html`<p class="careful">${text}</p>`);
  if (problem) return [html`<p class="bad">It can't be confirmed: ${problem}.</p>`];
  if (about.only) say("It isn't known what this run publishes. It can have inputs that GitHub doesn't show, and it hasn't said anything. A confirmation only covers this attempt.");
  if (earlier?.state === "rejected") say(html`You rejected this on ${time(earlier.at)}.`);
  if (earlier?.state === "confirmed" && !active) say(html`Your confirmation of ${time(earlier.at)} doesn't cover this job.`);
  if (!found.base) say("There is no earlier release to compare with, so everything is new.");
  else if (found.base.kind !== "confirmed") say(html`You haven't confirmed a release here yet. This only shows what changed since the published ${found.base.name}`);
  if (found.base && !found.ahead) say(html`It isn't built on top of ${found.base.name}. Something from there can be missing.`);
  const { files, setup, packages } = found;
  const changes = [
    files.workflows.length && many(files.workflows.length, "workflow file"),
    files.release.length && many(files.release.length, "file for releases", "files for releases"),
  ].filter(Boolean);
  if (changes.length) say(html`Changes <b>${changes.join(" and ")}</b>`);
  if (setup?.files.length) say(html`The workflow itself comes from ${ownWorkflow({ about }) ? "the release now" : "another commit"}, and changed <b>${many(setup.files.length, "file")}</b>`);
  if (packages.added.length) say(html`New dependencies: <b>${some(packages.added.map(({ name }) => name))}</b>`);
  const moved = packages.updated.filter((one) => one.moved);
  if (moved.length) say(html`From another source, or with other contents: <b>${some(moved.map(({ name }) => name))}</b>`);
  const more = unlisted(found);
  if (more.length) say(html`Can change dependencies that aren't listed here: <b>${some(more.map(({ path }) => path))}</b>`);
  if (doubts.calls.length) say(html`Calls <b>${some(doubts.calls)}</b>, which can be something else each time`);
  const removed = vetted.unknown.filter((one) => one.removed);
  if (removed.length) say(html`Contains <b>${removed.map(({ name, version }) => `${name} ${version}`).join(", ")}</b>, which you took off the list of vetted versions`);
  if (found.without.length) say(`${many(found.without.length, "commit")} came without a merged pull request`);
  for (const gap of found.gaps) say(gap);
  return lines;
}

const size = ({ found }) => found && html`<span class="meta">${found.base
  ? `${many(found.commits, "commit")} and ${many(found.pulls.length, "pull request")} since ${found.base.name}, ${
    found.base.kind === "confirmed" ? "which you confirmed last" : "the newest release"}`
  : many(found.files.count, "file")}</span>`;

function entry(one, i, ticked) {
  const { key, about, repository, waits, found } = one;
  const id = `release-${i}`;
  return html`<li class="pull pick"><input type="checkbox" id="${id}" value="${encoded(key)}" data-reviewed="${String(one.review.state === "done")}"${
    one.problem && html` data-problem`}${ticked && html` checked`}><div>
    <label for="${id}"><span class="what">${nameOf(one)}</span><br>${size(one)}</label>
    ${warnings(one)}
    ${reviewLine(one)}
    <p class="meta">Commit ${commitLink(repository, about.commit)}, waits since ${time(Math.min(...waits.map(({ at }) => at)))}</p>
    <p class="links"><a href="${linkTo(key)}">Look at it</a>${compareLink(repository, found, about)}</p></div></li>`;
}

const compareLink = (repository, found, about) => found?.base &&
  html`<a href="${github}${repository.name}/compare/${found.base.commit}...${about.commit}">Changes on GitHub</a>`;

const names = html`<p class="why">Warnings go by file names, so other files can still do harm. Titles, notes and reviews are what others wrote.</p>`;

const dock = (page) => html`<div class="dock" data-page="${page}" data-most="${String(MOST)}"><p class="meta" id="said" role="status"></p><div class="buttons">
  <button data-action="reject">Reject</button>
  <button data-action="confirm-unreviewed">Confirm without review</button>
  <button class="main" data-action="confirm">Confirm</button></div></div>`;

/** What couldn't be read from GitHub. */
const incomplete = (failed) => failed.length > 0 && html`<div class="doubt" role="status"><b>Something may be missing here</b>
  ${failed.map(({ name, why }) => html`<p>${name}: ${why}</p>`)}<p><a href="/">Try again</a></p></div>`;

export function listPage(env, { page, releases, failed, confirmed, repositories }) {
  const look = releases.filter(({ closely }) => closely), rest = releases.filter(({ closely }) => !closely);
  let i = 0, ticked = 0;
  const section = (title, why, list) => list.length > 0 && html`<section><h2>${title}</h2>${why && html`<p class="why">${why}</p>`}
    <ul>${list.map((one) => entry(one, i++, !one.closely && ticked++ < MOST))}</ul></section>`;
  return textOf(html`<div><h1>${releases.length ? `${many(releases.length, "release waits", "releases wait")} for you` : "Nothing waits for you"}</h1>
    ${incomplete(failed)}
    ${section("Look closely", "Not included until you tick them.", look)}
    ${section("Reviewed, and nothing that stands out", null, rest)}
    ${releases.length > 0 && names}
    ${confirmed.length > 0 && html`<section><h2>Confirmed in the last 24 hours</h2><p class="why">Further jobs of these go on by themselves.</p><ul class="rows">${
      confirmed.map((one) => html`<li><a href="${linkTo(JSON.stringify([one.repository.id, one.about.commit, one.about.name, one.about.program, one.about.only]))}">${nameOf(one)}</a>
        <span class="meta">${many(one.jobs, "answer")} to GitHub, confirmed ${time(one.at)}</span></li>`)}</ul></section>`}
    <details class="fold"><summary>${many(repositories.length, "repository", "repositories")}</summary>
      <ul class="rows">${repositories.map((name) => html`<li>${name}</li>`)}</ul></details>
    ${releases.length > 0 && dock(page)}</div>`);
}

const SEVERITY = { high: "bad", medium: "careful", low: "" };

/** Which job sent something, so that a report from an unexpected one stands out. */
const origin = ({ repository }, { from, at }) => html`<p class="meta">Sent by <a href="${github}${repository.name}/actions/runs/${from.run}">run ${from.run}</a>,
  ${from.workflow} at ${commitLink(repository, from.program)}${from.shared && html`,
  which calls ${from.shared.name}/${from.shared.file} at ${commitLink(from.shared, from.shared.commit)}`}, ${time(at)}</p>`;

/** One of several runs that has sent nothing. */
const silent = ({ repository, waits }, { run }) => {
  const workflow = waits.find((wait) => wait.run === run)?.workflow;
  return html`<p class="careful"><a href="${github}${repository.name}/actions/runs/${run}">Run ${run}</a>${workflow && `, ${workflow},`} has sent none.</p>`;
};

const reviewOf = (one, review) => review.state === "none" ? silent(one, review) : html`<div>
    ${review.state !== "done" && html`<p class="careful">${REVIEW[review.state]}.</p>`}
    ${review.summary && html`<pre class="said">${review.summary}</pre>`}
    ${review.findings?.length > 0 && html`<ul class="rows">${review.findings.map(({ severity, text, path, line }) => html`<li>
      <b class="${SEVERITY[severity]}">${severity}</b> ${path && html`<span class="path">${path}${line && `:${line}`}</span>`}<pre class="said">${text}</pre></li>`)}</ul>`}
    ${review.unread?.length > 0 && html`<details class="fold" open><summary>Not read</summary><ul class="files">${review.unread.map((what) => html`<li>${what}</li>`)}</ul></details>`}
    ${review.read?.length > 0 && html`<details class="fold"><summary>Read</summary><ul class="files">${review.read.map((what) => html`<li>${what}</li>`)}</ul></details>`}
    ${origin(one, review)}</div>`;

const allSilent = (reports) => reports.every(({ state }) => state === "none");

function reviewSection(one) {
  const { review, reviews } = one;
  if (allSilent(reviews)) return html`<section><h2>Review</h2><p>No waiting run has sent one.</p></section>`;
  return html`<section><h2>Review</h2>${review.state !== "done" && review.done > 0 && html`<p class="careful">${reviewState(review)}.</p>`}
    ${one.doubts?.unread > 0 && html`<p class="careful">It didn't read ${many(one.doubts.unread, "dependency", "dependencies")} that aren't on your list of vetted versions.</p>`}
    ${reviews.map((each) => reviewOf(one, each))}</section>`;
}

const NOTES = { running: "They are being written", failed: "Writing them failed", stopped: "The job stopped without sending them" };

const notesOf = (one, notes) => notes.state === "none" ? silent(one, notes) : html`<div>
    ${notes.state !== "done" && html`<p class="careful">${NOTES[notes.state]}.</p>`}
    ${(notes.title || notes.text) && html`<pre class="said">${notes.title && html`<b>${notes.title}</b>
`}${notes.text}</pre>`}${origin(one, notes)}</div>`;

const notesSection = (one) => html`<section><h2>Release notes</h2>${allSilent(one.notes)
  ? html`<p>No waiting run has sent any.</p>` : one.notes.map((each) => notesOf(one, each))}</section>`;

const fold = (title, content, open = false) => html`<details class="fold"${open && html` open`}><summary>${title}</summary>${content}</details>`;

function changes({ found, about, repository }) {
  const { files, setup, packages, pulls, without } = found;
  const other = files.other.length + files.more;
  return html`${files.workflows.length > 0 && html`<section><h2>Workflows</h2>${fileList(files.workflows)}</section>`}
    ${setup && html`<section><h2>The workflow itself</h2><p>It runs from commit ${commitLink(repository, about.program)}, ${ownWorkflow({ about }) ? "which is the release. Last time, it was another one" : "not from the release"}. ${setup.files.length
      ? html`Since ${setup.from ? commitLink(repository, setup.from) : "the beginning"}, these files changed there:` : "No workflow, release or tool file changed there since the last time."}</p>${fileList(setup.files)}
      ${setup.from && setup.files.length > 0 && html`<p><a href="${github}${repository.name}/compare/${setup.from}...${about.program}">Changes on GitHub</a></p>`}</section>`}
    ${files.release.length > 0 && html`<section><h2>Files for releases</h2>${fileList(files.release)}</section>`}
    <section><h2>Dependencies</h2>${packages.added.length > 0 && html`<h3>New</h3>${packageList(packages.added)}`}
      ${packages.updated.length > 0 && html`<h3>Updated</h3>${packageList(packages.updated)}`}
      ${packages.removed.length > 0 && fold(`${packages.removed.length} removed`, html`<p class="path">${packages.removed.join(", ")}</p>`)}
      ${packages.added.length + packages.updated.length === 0 && html`<p>No new or updated version in a Cargo.lock.</p>`}
      ${files.dependencies.length > 0 && fold(`${many(files.dependencies.length, "file")} about dependencies`, fileList(files.dependencies))}</section>
    <section><h2>Pull requests</h2>${without.length > 0 && html`<p class="careful">Without a merged pull request: ${without.slice(0, 50).map((commit, i) =>
      html`${i > 0 && ", "}${commitLink(repository, commit)}`)}${without.length > 50 && ` and ${without.length - 50} more`}</p>`}
      ${fold(many(pulls.length, "pull request"), html`<ul class="files">${pulls.map(({ number, title }) => html`<li><a href="${github}${repository.name}/pull/${number}">#${number}</a> <bdi>${title}</bdi></li>`)}</ul>`)}
      ${other > 0 && fold(`${many(other, "other file")} changed`, html`${fileList(files.other)}${files.more > 0 && html`<p>And ${files.more} more.</p>`}`)}</section>`;
}

function vettedSection({ vetted: { known, unknown } }) {
  if (!known.length && !unknown.length) return null;
  const unreviewed = known.filter(({ state }) => state === "baseline").length;
  return html`<section><h2>Vetted versions</h2><p>${known.length} of ${known.length + unknown.length} dependencies are on your list${
    unreviewed > 0 && `, ${unreviewed} of them as a starting point without a review`}.</p>
    ${unknown.length > 0 && fold(`${unknown.length} aren't`, html`<ul class="files">${unknown.map(({ name, version, checksum, removed }) => html`<li>
      <span class="path">${name} ${version}</span> <span class="${removed ? "careful" : "meta"}">${removed ? html`taken off ${time(removed)}` : !checksum && "no checksum, so it can't be on it"}</span></li>`)}</ul>`)}</section>`;
}

/** Whether a starting point would spare a review anything. */
const canBegin = ({ found, vetted, begun }) => found?.base && !begun && vetted.unknown.some(({ checksum }) => checksum);

export function releasePage(env, { page, release: one, failed }) {
  const { about, repository, waits, active, found } = one;
  return textOf(html`<div><h1>${nameOf(one)}</h1>
    <p class="meta">Commit <a class="path" href="${github}${repository.name}/commit/${about.commit}">${about.commit}</a></p>
    <p>${size(one)}</p>
    ${incomplete(failed)}
    ${active && html`<p>You have confirmed this. Further jobs go on by themselves until 24 hours after that.</p>`}
    <div class="warnings">${warnings(one)}</div>
    ${canBegin(one) && html`<p class="note">This repository has no starting point yet, so a review reads all of its dependencies.
      <a href="${startOf(repository.name)}">Mark those of its newest release as known</a>, and later reviews skip them.</p>`}
    <p class="links">${compareLink(repository, found, about)}</p>
    ${reviewSection(one)}
    ${found && changes(one)}
    ${found && vettedSection(one)}
    ${notesSection(one)}
    <section><h2>Jobs</h2><ul class="rows">${waits.map(({ run, attempt, environment, workflow, event, branch, title, actor }) => html`<li>
      <a href="${github}${repository.name}/actions/runs/${run}">${workflow}</a> <span class="meta">waits for ${environment}, attempt ${attempt},
      started by ${event}${actor && ` of ${actor}`} on ${branch}</span><br><span class="meta">Its title says: <bdi>${title}</bdi></span></li>`)}</ul>
      ${!waits.length && html`<p>None waits now.</p>`}</section>
    ${names}
    <input type="checkbox" value="${encoded(one.key)}" data-reviewed="${String(one.review.state === "done")}"${one.problem && html` data-problem`}${!waits.length && html` data-over`} checked hidden>
    ${(waits.length > 0 || active) && dock(page)}</div>`);
}

const STATES = { reviewed: "reviewed", baseline: "starting point, not reviewed", removed: "taken off" };

export function vettedPage({ versions, count }, search) {
  return textOf(html`<div><h1>${many(count, "vetted version")}</h1>
    <p>A review doesn't read these again. A version gets here when you confirm a release whose review has read it.</p>
    <p class="buttons"><a class="button" href="/vetted/start">Add a starting point</a></p>
    <form class="search" action="/vetted"><label>Name<input type="search" name="search" value="${search}"></label><button>Search</button></form>
    <ul class="rows">${versions.map(({ name, version, checksum, state, origin, at, releases }) => html`<li class="vetted"><div>
      <span class="path">${name} ${version}</span> <span class="${state === "removed" ? "careful" : "meta"}">${STATES[state]} ${time(at)}, ${origin}</span>
      ${state === "removed" && html`<p>${releases.length ? html`Releases that you confirmed with it: <b>${releases.map((one) => `${one.repository} ${one.name}`).join(", ")}</b>` : "No release that you confirmed contains it."}</p>`}</div>
      ${state !== "removed" && html`<button data-take-off="${encoded(JSON.stringify({ name, version, checksum }))}">Take off</button>`}</li>`)}</ul>
    ${versions.length === 300 && html`<p class="note">Only the first 300 are shown. Search for a name.</p>`}
    ${!versions.length && html`<p>There is none${search && " with this name"}.</p>`}
    <p class="meta" id="said" role="status"></p></div>`);
}

const starting = html`<p>A starting point adds what the newest release of a repository contains to your vetted versions, so that
  the first review doesn't read everything. These versions are marked as not reviewed.</p>`;

/** The browser completes names from the list itself if the page's script doesn't run. */
const chooser = (names, value = "") => html`<form id="choose" action="/vetted/start"><div class="choice"><label for="repository">Repository</label>
    <input type="search" id="repository" name="repository" list="names" value="${value}" placeholder="Any part of owner/name" required
      autocomplete="off" autocapitalize="none" spellcheck="false" autofocus></div><button>Open</button></form>
  <p class="meta" id="said" role="status">${many(names.length, "repository", "repositories")}</p>
  <ul id="matches" role="listbox" aria-label="Repositories" hidden></ul>
  <datalist id="names">${names.map((name) => html`<option value="${name}"></option>`)}</datalist>`;

/** `name` is what a link or the form says. It is only shown if there is no such repository. */
export function startPage({ names, repository, release, count, versions, removed, problem }, name) {
  if (!repository) {
    return textOf(html`<div><h1>Starting point</h1>${name ? html`<div class="doubt"><b>There is no repository “<bdi>${name}</bdi>” here</b>
      <p>Either the App isn't installed in it, or its account isn't in <code>ACCOUNTS</code>. If you have just installed it, try again in a minute. Nothing was changed.</p></div>` : starting}
      ${chooser(names, name)}</div>`);
  }
  const other = html`<p class="links"><a href="/vetted/start">Choose another repository</a></p>`;
  const title = html`<h1>Starting point for <a href="${github}${repository.name}">${repository.name}</a></h1>`;
  if (problem) return textOf(html`<div>${title}<p class="careful">There can't be one: ${problem}.</p>${other}</div>`);
  const known = count - versions.length - removed;
  return textOf(html`<div>${title}
    <p>Newest release: <b>${release.name}</b>, commit ${commitLink(repository, release.commit)}</p>
    ${versions.length ? html`<p>This adds <b>${many(versions.length, "version")}</b> to your vetted versions.</p>`
      : html`<p>There is nothing to add.</p>`}
    ${known > 0 && html`<p class="meta">${many(known, "version is", "versions are")} on your list already.</p>`}
    ${removed > 0 && html`<p class="careful">You took off ${many(removed, "version")} of this release. That stays so.</p>`}
    ${versions.length > 0 && html`<p class="note">The next reviews skip them, although no review has read them. They are marked as not reviewed.</p>`}
    ${versions.length > 0 && html`<p class="buttons"><button class="main" data-start="${String(repository.id)}" data-name="${repository.name}" data-commit="${release.commit}">Add ${many(versions.length, "version")}</button></p>`}
    <p class="meta" id="said" role="status"></p>${other}</div>`);
}

export const enrollPage = (env) => whole(env, "Add a passkey", html`<div id="enroll"><h1>Add a passkey</h1>
  <p>This takes a terminal on a computer that you trust. The site itself can't add a passkey.</p>
  <ol><li><h2>Start in your terminal</h2><p>In the folder <code>release-site</code>, run this and open the link that it prints:</p>
    <p><code>cargo run --release --bin enroll ${env.ORIGIN}</code></p></li>
  <li><h2>Create the passkey</h2><p id="hint">Open the link from your terminal first.</p>
    <p class="buttons"><button class="main" id="create" disabled>Create passkey</button></p></li>
  <li><h2>Go back to your terminal</h2><p>Paste the answer there within two minutes. It checks the passkey and prints the setting <code>PASSKEY</code>.</p>
    <div id="answer" hidden><p class="buttons"><button class="main" id="copy">Copy answer</button></p>
    <label>Answer<textarea rows="3" readonly spellcheck="false"></textarea></label></div></li></ol>
  <p class="meta" id="said" role="status"></p></div>`, "/enroll.js");
