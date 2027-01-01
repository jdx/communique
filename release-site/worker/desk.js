// The only place with a memory: what waits, what was stated, reported and confirmed, and
// the open question to the passkey. There is one of these, so nothing is decided twice.

import { DurableObject } from "cloudflare:workers";
import wasm from "../build/communique_release_site_bg.wasm";
import { Challenge, initSync } from "../build/communique_release_site.js";
import { publishedBy } from "./crates.js";
import { DAY, FIXED, MOST, answerFor, keyOf, linkText, pathOf, releaseName, subject } from "./gate.js";
import { GitHub } from "./github.js";
import { visible } from "./html.js";
import { CRATES_IO } from "./lockfile.js";
import { sameRun } from "./oidc.js";
import { Problem, must } from "./problem.js";
import { mailAbout } from "./mail.js";
import { closely, details, lockedAt, published } from "./release.js";
import { packageId, report as readReport, statement, together } from "./reports.js";
import { environments, mails } from "./settings.js";

initSync({ module: wasm });

const MINUTE = 60_000;
/** How often the site tries to put its link next to a job, if GitHub refuses it. */
const LINK_TRIES = 3;
/** How often it tries to send the email about a run. */
const MAIL_TRIES = 3;
/** GitHub ends a run after this time, whatever it waits for. */
const LONGEST_RUN = 35 * DAY;
/** The largest value that a row can have is 2 MB. */
const MAX_ROW = 1_800_000;
/** The database counts bytes, and many characters take more than one. */
const fits = (text) => new TextEncoder().encode(text).length <= MAX_ROW;

/**
 * Workflows that this one calls by a branch or a tag. Such a call can run something else
 * the next time, while the commit of the run stays the same.
 */
function movingCalls(repository, run) {
  return (Array.isArray(run.referenced_workflows) ? run.referenced_workflows : [])
    .map(({ path, sha }) => ({ path: String(path), sha }))
    .filter(({ path, sha }) => !/@[0-9a-f]{40}$/.test(path) &&
      !(path.startsWith(repository.name + "/") && sha === run.head_sha))
    .map(({ path }) => path);
}

const TABLES = `
  CREATE TABLE IF NOT EXISTS waits (repository INTEGER, run INTEGER, environment TEXT, attempt INTEGER,
    about TEXT, shown TEXT, at INTEGER NOT NULL, PRIMARY KEY (repository, run, environment));
  CREATE TABLE IF NOT EXISTS statements (repository INTEGER, run INTEGER, attempt INTEGER, sha TEXT NOT NULL,
    ref TEXT NOT NULL, workflow TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (repository, run, attempt));
  CREATE TABLE IF NOT EXISTS reports (repository INTEGER, sha TEXT, kind TEXT, state TEXT NOT NULL,
    origin TEXT NOT NULL, body TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (repository, sha, kind));
  CREATE TABLE IF NOT EXISTS run_reports (repository INTEGER, run INTEGER, sha TEXT, kind TEXT, state TEXT NOT NULL,
    origin TEXT NOT NULL, body TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (repository, run, sha, kind));
  CREATE TABLE IF NOT EXISTS decisions (id INTEGER PRIMARY KEY AUTOINCREMENT, confirmation TEXT NOT NULL,
    state TEXT NOT NULL, repository INTEGER NOT NULL, repository_name TEXT NOT NULL, sha TEXT NOT NULL,
    name TEXT NOT NULL, program TEXT NOT NULL, only TEXT, reviewed INTEGER NOT NULL, waits TEXT NOT NULL,
    at INTEGER NOT NULL);
  CREATE INDEX IF NOT EXISTS decisions_repository ON decisions (repository, sha);
  CREATE TABLE IF NOT EXISTS answers (id INTEGER PRIMARY KEY AUTOINCREMENT, decision INTEGER NOT NULL,
    repository INTEGER NOT NULL, run INTEGER NOT NULL, attempt INTEGER NOT NULL, environment TEXT NOT NULL,
    state TEXT NOT NULL, at INTEGER NOT NULL);
  CREATE INDEX IF NOT EXISTS answers_run ON answers (repository, run);
  CREATE TABLE IF NOT EXISTS links (repository INTEGER, run INTEGER, environment TEXT, tries INTEGER NOT NULL,
    refused INTEGER NOT NULL, PRIMARY KEY (repository, run, environment));
  CREATE TABLE IF NOT EXISTS mails (repository INTEGER, run INTEGER, attempt INTEGER, tries INTEGER NOT NULL,
    sent INTEGER NOT NULL, PRIMARY KEY (repository, run, attempt));
  CREATE TABLE IF NOT EXISTS vetted (name TEXT, version TEXT, checksum TEXT, state TEXT NOT NULL,
    origin TEXT NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (name, version, checksum));
  CREATE TABLE IF NOT EXISTS contents (name TEXT, version TEXT, checksum TEXT, decision INTEGER,
    PRIMARY KEY (name, version, checksum, decision)) WITHOUT ROWID;
  CREATE TABLE IF NOT EXISTS own_crates (name TEXT, version TEXT, repository INTEGER, sha TEXT, looked INTEGER,
    PRIMARY KEY (name, version, repository, sha));
  CREATE TABLE IF NOT EXISTS details (id TEXT PRIMARY KEY, at INTEGER NOT NULL, text TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS pages (id TEXT PRIMARY KEY, at INTEGER NOT NULL, text TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS results (id TEXT PRIMARY KEY, at INTEGER NOT NULL, text TEXT);
  CREATE TABLE IF NOT EXISTS lists (id TEXT PRIMARY KEY, text TEXT NOT NULL);
  CREATE TABLE IF NOT EXISTS counters (credential TEXT PRIMARY KEY, value INTEGER NOT NULL);
`;

/**
 * Up to version 1.17, `reports` had one for each commit, whichever run sent it. Nothing writes
 * there anymore. It stays, so that the older version still works with this database.
 */
const COPY = `
  INSERT INTO run_reports SELECT repository, json_extract(origin, '$.run'), sha, kind, state, origin, body, at
    FROM reports WHERE true
    ON CONFLICT DO UPDATE SET state = excluded.state, origin = excluded.origin, body = excluded.body, at = excluded.at
    WHERE excluded.at > run_reports.at;
`;

/** What the Worker may call. */
const CALLS = new Set([
  "hint", "state", "scope", "report", "waiting", "list", "release", "vettedList", "starting", "start", "finish", "takeOff",
]);

export class ReleaseDesk extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.prepare();
    this.github = new GitHub(env, () => this.now(), {
      load: (id) => this.rows("SELECT text FROM lists WHERE id = ?", id)[0]?.text ?? null,
      save: (id, text) => ctx.storage.transactionSync(() => {
        this.sql.exec("DELETE FROM lists");
        if (fits(text)) this.sql.exec("INSERT INTO lists VALUES (?, ?)", id, text);
      }),
      later: (work) => ctx.waitUntil(work),
    });
    this.looks = new Map();
    this.reading = new Map();
    this.mailing = new Set();
    this.refreshed = -Infinity;
    this.incomplete = false;
    this.begun = this.ended = 0;
  }

  prepare() {
    this.sql.exec(TABLES);
    this.sql.exec(COPY);
  }

  now() {
    return Date.now();
  }

  /** Errors lose their class on the way to the Worker, so they are part of the answer. */
  async call(name, ...args) {
    if (!CALLS.has(name)) throw new Error("unknown call");
    try {
      return { value: await this[name](...args) };
    } catch (error) {
      if (error instanceof Problem) return { problem: { message: error.message, status: error.status } };
      // It could quote a setting.
      console.error("failed:", name, error?.name);
      return { problem: { message: "the site failed", status: 500 } };
    }
  }

  rows(query, ...values) {
    return this.sql.exec(query, ...values).toArray();
  }

  // What waits

  /** GitHub says that a job waits. Everything else about it is read from GitHub. */
  async hint(wait) {
    if (!environments(this.env).includes(wait.environment)) return;
    this.remember(wait);
    // Saved, so that it is tried again if this doesn't work.
    await this.wake(MINUTE);
    this.ctx.waitUntil(this.look(wait, true).catch(() => {}).finally(() => this.plan()));
  }

  remember({ repository, run, environment }) {
    this.sql.exec("INSERT OR IGNORE INTO waits (repository, run, environment, at) VALUES (?, ?, ?, ?)",
      repository, run, environment, this.now());
  }

  forget({ repository, run, environment }) {
    this.sql.exec("DELETE FROM waits WHERE repository = ? AND run = ? AND environment = ?",
      repository, run, environment);
  }

  waits() {
    return this.rows("SELECT * FROM waits ORDER BY at, run").map(({ about, shown, ...row }) =>
      ({ ...row, about: JSON.parse(about), shown: JSON.parse(shown) }));
  }

  /** Read whether a job still waits, and answer GitHub if that is decided. */
  async look(wait, hinted = false) {
    const id = `${wait.repository}/${wait.run}/${wait.environment}`;
    // Two at once could both answer.
    const work = (this.looks.get(id) ?? Promise.resolve()).catch(() => {}).then(() => this.lookNow(wait, hinted));
    this.looks.set(id, work);
    try {
      return await work;
    } finally {
      if (this.looks.get(id) === work) this.looks.delete(id);
    }
  }

  async lookNow(wait, hinted) {
    const { environment } = wait;
    const repository = (await this.github.listed([wait.repository])).get(wait.repository);
    if (!repository) {
      // The App can have been installed after the list was read.
      const [row] = this.rows("SELECT at FROM waits WHERE repository = ? AND run = ? AND environment = ?",
        wait.repository, wait.run, environment);
      return row && this.github.known.at < row.at ? null : this.forget(wait);
    }
    let run;
    try {
      run = await this.github.run(repository, wait.run);
    } catch (error) {
      if (error.github === 404) return this.forget(wait);
      throw error;
    }
    if (run.status === "completed") return this.forget(wait);
    if (!await this.isWaiting(repository, run, environment)) {
      // The webhook can be faster than GitHub's own list, so a new one is tried again.
      const [row] = this.rows("SELECT about, at FROM waits WHERE repository = ? AND run = ? AND environment = ?",
        repository.id, run.id, environment);
      return row && !row.about && this.now() - row.at < 3 * MINUTE ? null : this.forget(wait);
    }
    const at = { run: run.id, attempt: run.run_attempt, environment };
    const about = subject(run, this.stated(repository.id, run.id, run.run_attempt));
    const shown = {
      workflow: String(run.path).split("@")[0].split("/").at(-1), event: run.event, branch: run.head_branch,
      title: run.display_title, actor: run.triggering_actor?.login ?? null, calls: movingCalls(repository, run),
    };
    this.remember(wait);
    this.sql.exec("UPDATE waits SET attempt = ?, about = ?, shown = ? WHERE repository = ? AND run = ? AND environment = ?",
      run.run_attempt, JSON.stringify(about), JSON.stringify(shown), repository.id, run.id, environment);
    const answer = answerFor(this.decisions(repository.id), about, at, this.now());
    if (!answer) {
      // Nothing waits for this, so that it can't delay a decision.
      this.ctx.waitUntil(this.link(repository, at, keyOf(repository.id, about)));
      this.ctx.waitUntil(this.mail(repository, at, about));
      return null;
    }
    // GitHub can take a moment to notice. A new request always gets its answer, and this one
    // stays, because it can also be another job: the alarm looks at it again.
    if (!hinted && this.justSaid({ ...at, repository: repository.id }, answer.state)) return answer.state;
    const send = await this.github.answerer(repository, at);
    // The run can have been repeated in the meantime, and the owner can have decided again.
    const again = await this.github.run(repository, run.id);
    if (again.run_attempt !== run.run_attempt || again.status === "completed") return null;
    const { state, decision } = answerFor(this.decisions(repository.id),
      subject(again, this.stated(repository.id, run.id, run.run_attempt)), at, this.now()) ?? {};
    if (state !== answer.state) return null;
    await send(state, state === "approved" ? `Confirmed ${about.name} at ${about.commit} with a passkey.` : "Rejected with a passkey.");
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("INSERT INTO answers (decision, repository, run, attempt, environment, state, at) VALUES (?, ?, ?, ?, ?, ?, ?)",
        decision.id, repository.id, at.run, at.attempt, environment, answer.state, this.now());
      this.forget(wait);
    });
    return answer.state;
  }

  /**
   * Show the link to the page of a release next to its waiting job on GitHub. This happens once
   * for each run and environment. GitHub takes at most 10 comments.
   */
  async link(repository, { run, environment }, key) {
    // Written down first. If it isn't known whether GitHub got it, it isn't sent again.
    const [row] = this.rows("INSERT INTO links VALUES (?, ?, ?, 1, 0) ON CONFLICT DO UPDATE " +
      "SET tries = tries + 1, refused = 0 WHERE refused = 1 AND tries < ? RETURNING tries",
    repository.id, run, environment, LINK_TRIES);
    if (!row) return;
    let sent = false;
    try {
      const comment = await this.github.commenter(repository, { run, environment });
      sent = true;
      await comment(linkText(this.env.ORIGIN, key, run));
    } catch (error) {
      // The next look at this job tries it again.
      if (!sent || (error.github >= 400 && error.github < 500)) {
        this.sql.exec("UPDATE links SET refused = 1 WHERE repository = ? AND run = ? AND environment = ?",
          repository.id, run, environment);
      }
    }
  }

  /** Whether an email about this attempt of a run is still to be sent. */
  owesMail({ repository, run, attempt }) {
    // Settings that are wrong use up no try.
    if (!mails(this.env)) return false;
    const [row] = this.rows("SELECT tries, sent FROM mails WHERE repository = ? AND run = ? AND attempt = ?",
      repository, run, attempt);
    return !row || (!row.sent && row.tries < MAIL_TRIES);
  }

  /**
   * Tell the owner that a release waits. This happens once for each attempt of a run, however
   * many environments it waits for. If it isn't known whether an email went out, it is sent
   * again: two are better than none.
   */
  async mail({ id: repository, name }, { run, attempt }, about) {
    const id = `${repository}/${run}/${attempt}`;
    if (this.mailing.has(id) || !this.owesMail({ repository, run, attempt })) return;
    this.mailing.add(id);
    try {
      this.sql.exec("INSERT INTO mails VALUES (?, ?, ?, 1, 0) ON CONFLICT DO UPDATE SET tries = tries + 1",
        repository, run, attempt);
      // Not every look comes from a webhook or the alarm, and this object can be stopped meanwhile.
      await this.wake(MINUTE);
      const review = this.reviewState(repository, about.commit, [{ run }]);
      await this.env.EMAIL.send(mailAbout(this.env, { repository: name, about, key: keyOf(repository, about), run, review }));
      this.sql.exec("UPDATE mails SET sent = 1 WHERE repository = ? AND run = ? AND attempt = ?", repository, run, attempt);
    } catch (error) {
      // The alarm tries it again. Cloudflare's message can name the address.
      console.error("failed: mail", error?.code ?? error?.name);
    } finally {
      this.mailing.delete(id);
    }
  }

  /** Whether an email about something that still waits couldn't be sent. */
  lacksMail() {
    return this.rows("SELECT repository, run, attempt FROM mails JOIN waits USING (repository, run, attempt) " +
      "WHERE sent = 0 AND tries >= ?", MAIL_TRIES)
      .some(({ repository, run, attempt }) => !this.mailing.has(`${repository}/${run}/${attempt}`));
  }

  /** Whether GitHub got this answer less than a minute ago. */
  justSaid({ repository, run, attempt, environment }, state) {
    const [last] = this.rows("SELECT state, at FROM answers WHERE repository = ? AND run = ? AND attempt = ? " +
      "AND environment = ? ORDER BY id DESC LIMIT 1", repository, run, attempt, environment);
    return last?.state === state && this.now() - last.at < MINUTE;
  }

  async isWaiting(repository, run, environment) {
    const pending = await this.github.pending(repository, run.id);
    if (pending.length) return pending.includes(environment);
    // GitHub doesn't document whether that list has rules of Apps. A waiting job is enough.
    const known = this.rows("SELECT 1 FROM waits WHERE repository = ? AND run = ? AND environment = ?",
      repository.id, run.id, environment).length;
    return known > 0 && (await this.github.jobs(repository, run.id)).some(({ status }) => status === "waiting");
  }

  /**
   * The repositories where a job could wait. The App can be installed in hundreds, and
   * GitHub has to be asked about each on its own.
   */
  async busy(failed) {
    const known = this.rows("SELECT repository FROM waits UNION SELECT repository FROM statements WHERE at > ?",
      this.now() - LONGEST_RUN).map(({ repository }) => repository);
    try {
      return new Set([...known, ...await this.github.asked()]);
    } catch (error) {
      failed.push({ name: "Lost webhooks", why: error instanceof Problem ? error.message : "they can't be read" });
      return new Set(known);
    }
  }

  /** Find waiting jobs whose webhook got lost, and look at all of them. */
  async refresh(only) {
    const names = environments(this.env);
    const turn = only ? 0 : ++this.begun;
    const failed = [];
    const [, some] = await Promise.all([this.github.listed(), only ?? this.busy(failed)]);
    const all = await this.github.listed([...some]);
    const repositories = [...all.values()].filter(({ id }) => some.has(id));
    await Promise.all(repositories.map(async (repository) => {
      try {
        for (const run of await this.github.waitingRuns(repository)) {
          for (const environment of await this.github.pending(repository, run)) {
            if (names.includes(environment)) this.remember({ repository: repository.id, run, environment });
          }
        }
      } catch (error) {
        failed.push({ name: repository.name, why: error instanceof Problem ? error.message : "it can't be read" });
      }
    }));
    await Promise.all(this.waits().filter(({ repository }) => !only || only.has(repository)).map(async (wait) => {
      try {
        await this.look(wait);
      } catch (error) {
        const name = repositories.find(({ id }) => id === wait.repository)?.name ?? "A repository";
        failed.push({ name, why: error instanceof Problem ? error.message : `run ${wait.run} can't be read` });
      }
    }));
    // Two can overlap. What the newer one has found counts.
    if (turn > this.ended) {
      this.ended = turn;
      this.refreshed = this.now();
      this.incomplete = failed.length > 0;
    }
    return failed;
  }

  /** What still has to be done without the owner. */
  open() {
    const now = this.now();
    const decided = this.waits().filter(({ repository, run, attempt, environment, about }) =>
      !about || this.owesMail({ repository, run, attempt }) ||
      answerFor(this.decisions(repository), about, { run, attempt, environment }, now));
    const confirmed = this.rows("SELECT DISTINCT repository FROM decisions WHERE state = 'confirmed' AND at > ?", now - DAY);
    return { decided, confirmed: new Set(confirmed.map(({ repository }) => repository)) };
  }

  async plan() {
    const { decided, confirmed } = this.open();
    if (decided.length) await this.wake(MINUTE);
    else if (confirmed.size) await this.wake(5 * MINUTE);
  }

  /** Look again after `time`, or earlier if that is planned already. */
  async wake(time) {
    const planned = await this.ctx.storage.getAlarm();
    const at = Date.now() + time;
    if (planned === null || planned > at) await this.ctx.storage.setAlarm(at);
  }

  async alarm() {
    // First, so that it goes on whatever happens.
    const { decided, confirmed } = this.open();
    if (!decided.length && !confirmed.size) return;
    await this.ctx.storage.setAlarm(Date.now() + 5 * MINUTE);
    await Promise.all(decided.map((wait) => this.look(wait).catch(() => {})));
    if (confirmed.size) await this.refresh(confirmed).catch(() => {});
    await this.plan();
  }

  // What jobs say

  stated(repository, run, attempt) {
    const [found] = this.rows("SELECT * FROM statements WHERE repository = ? AND run = ? ORDER BY attempt DESC LIMIT 1",
      repository, run);
    // GitHub's answer about the run was older than the statement.
    must(!found || found.attempt <= attempt, "the run has just been repeated. Try again", 503);
    return found && { commit: found.sha, ref: found.ref };
  }

  /** The repository and the run of a token, compared with GitHub. */
  async origin(from) {
    const repository = (await this.github.repositories()).get(from.repository);
    must(repository && repository.name === from.name, "the App isn't installed in this repository", 403);
    must(repository.branch && from.ref === "refs/heads/" + repository.branch, "only a workflow of the default branch can send this", 403);
    const run = await this.github.run(repository, from.run);
    must(sameRun(run, from), "GitHub knows this run differently", 403);
    if (from.shared) {
      // The token only names the last file. One between the two could change without a commit here.
      must(!movingCalls(repository, run).length, "this run calls a workflow by a branch or a tag", 403);
      const { name, file, commit } = from.shared;
      must(run.referenced_workflows?.some(({ path }) => path === `${name}/.github/workflows/${file}@${commit}`),
        "GitHub doesn't know that this run calls the shared workflow", 403);
    }
    return { repository, run };
  }

  async state(from, body) {
    const { commit, ref } = statement(body);
    const { repository, run } = await this.origin(from);
    must(!FIXED.has(run.event) || commit === run.head_sha, "a run of this kind publishes its own commit", 409);
    // This also refuses a commit that is only in a fork.
    must(await this.github.tip(repository, ref) === commit, "this branch or tag isn't at this commit", 409);
    // Also not in a later attempt: GitHub can repeat some jobs only, and those go on with
    // what the others have found out in an earlier one.
    must(this.rows("SELECT sha, ref FROM statements WHERE repository = ? AND run = ?", repository.id, from.run)
      .every((said) => said.sha === commit && said.ref === ref), "this run has already stated something else. Start a new one", 409);
    this.sql.exec("INSERT OR IGNORE INTO statements VALUES (?, ?, ?, ?, ?, ?, ?)",
      repository.id, from.run, from.attempt, commit, ref, from.called, this.now());
    return { name: releaseName(ref), commit };
  }

  /** Refuse a commit that isn't what this run is about. */
  bound(from, commit) {
    const stated = this.stated(from.repository, from.run, from.attempt);
    must(commit === (stated ? stated.commit : from.program), "this run isn't about this commit", 403);
    return { commit, name: releaseName(stated?.ref ?? from.ref), program: from.program, only: null };
  }

  async scope(from, commit) {
    const { repository } = await this.origin(from);
    const about = this.bound(from, commit);
    const { found } = await this.read(repository, about);
    const { unknown } = await this.sort(found.packages.all);
    return {
      name: about.name, commit, base: found.base && { name: found.base.name, commit: found.base.commit, kind: found.base.kind },
      // What was saved by an older version of this site doesn't say it.
      complete: found.packages.complete === true,
      packages: unknown.filter(({ checksum }) => checksum).map(({ name, version, checksum }) => ({ name, version, checksum })),
    };
  }

  async report(from, body) {
    const { commit, kind, state, ...rest } = readReport(body);
    const { repository } = await this.origin(from);
    this.bound(from, commit);
    const text = JSON.stringify(rest);
    must(fits(text), "the report is too long", 413);
    const { run, attempt, job, workflow, called, shared, program } = from;
    // The time also tells reports apart.
    const [last] = this.rows("SELECT at FROM run_reports WHERE repository = ? AND run = ? AND sha = ? AND kind = ?",
      repository.id, run, commit, kind);
    const at = Math.max(this.now(), (last?.at ?? 0) + 1);
    this.sql.exec("INSERT OR REPLACE INTO run_reports VALUES (?, ?, ?, ?, ?, ?, ?, ?)", repository.id, run, commit, kind, state,
      JSON.stringify({ run, attempt, job, workflow: shared ? workflow : called ?? workflow, program, shared: shared ?? undefined }), text, at);
    return { kind, state };
  }

  /** The newest notes or review that a run has sent about a commit. `state` is "none" without any. */
  async reported(repository, run, commit, kind) {
    const [row] = this.rows("SELECT * FROM run_reports WHERE repository = ? AND run = ? AND sha = ? AND kind = ?",
      repository.id, run, commit, kind);
    if (!row) return { state: "none", run };
    const found = { ...JSON.parse(row.body), state: row.state, run, at: row.at, from: JSON.parse(row.origin) };
    if (row.state !== "running") return found;
    try {
      const { attempt, job } = found.from;
      const over = job
        ? (await this.github.find(repository, `actions/jobs/${job}`, `job ${job}`))?.status ?? "completed"
        : await this.github.run(repository, run).then((now) => now.run_attempt === attempt ? now.status : "completed");
      if (over === "completed") found.state = "stopped";
    } catch {
      // It isn't done either way.
    }
    return found;
  }

  // What the owner sees

  /** Everything decided about a repository, newest first. */
  decisions(repository) {
    return this.rows("SELECT * FROM decisions WHERE repository = ? ORDER BY id DESC", repository)
      .map(({ sha, waits, ...row }) => ({ ...row, commit: sha, waits: JSON.parse(waits) }));
  }

  /** Where the look at a release begins. */
  async base(repository, about) {
    const ended = new Set();
    const last = this.decisions(repository.id).find(({ state, name, only, commit }) => {
      const id = JSON.stringify([commit, name, only]);
      // What was rejected after its confirmation isn't something to build on.
      if (state === "rejected") ended.add(id);
      return state === "confirmed" && !ended.has(id) && (only === null || about.only !== null) && commit !== about.commit;
    });
    // A branch that was never published can be gone, and its commit with it.
    if (!last || !await this.exists(repository, last.commit)) return published(this.github, repository, about);
    return { commit: last.commit, name: last.name, program: last.program, kind: "confirmed" };
  }

  async exists(repository, commit) {
    return Boolean(await this.github.find(repository, `git/commits/${commit}`, "a commit"));
  }

  /** Whether further jobs of this release are let through now. */
  passes(repository, about) {
    const any = { run: 0, attempt: 0, environment: "" };
    return answerFor(this.decisions(repository), about, any, this.now())?.state === "approved";
  }

  /** What a release changes. The commits are fixed, so it only has to be read once. */
  async read(repository, about) {
    const base = await this.base(repository, about);
    const id = JSON.stringify([repository.id, about.commit, about.program, base]);
    const [saved] = this.rows("SELECT text FROM details WHERE id = ?", id);
    if (saved) {
      this.sql.exec("UPDATE details SET at = ? WHERE id = ?", this.now(), id);
      return { id, found: JSON.parse(saved.text) };
    }
    if (!this.reading.has(id)) {
      this.reading.set(id, details(this.github, repository, about, base).finally(() => this.reading.delete(id)));
    }
    const found = await this.reading.get(id);
    // A confirmation needs this again. GitHub shows the changes of each file too.
    if (!fits(JSON.stringify(found))) {
      for (const file of [found.files.workflows, found.files.release, found.files.dependencies].flat()) file.patch = null;
    }
    const text = JSON.stringify(found);
    must(fits(text), "it is too large");
    this.sql.exec("INSERT OR REPLACE INTO details VALUES (?, ?, ?)", id, this.now(), text);
    return { id, found };
  }

  /** Which packages are vetted, and which aren't. */
  async sort(all) {
    const known = [], unknown = [];
    for (const one of all) {
      let row = one.checksum && this.vetted(one);
      if (!row && one.checksum && one.source === CRATES_IO && await this.isOwn(one)) row = this.vetted(one);
      if (row && row.state !== "removed") known.push({ ...one, state: row.state, at: row.at });
      else unknown.push({ ...one, removed: row?.at ?? null });
    }
    return { known, unknown };
  }

  vetted({ name, version, checksum }) {
    return this.rows("SELECT * FROM vetted WHERE name = ? AND version = ? AND checksum = ?", name, version, checksum)[0];
  }

  vet({ name, version, checksum }, state, origin) {
    // A review counts for more than the starting point, and undoes a removal.
    this.sql.exec("INSERT INTO vetted VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT DO " +
      (state === "reviewed" ? "UPDATE SET state = excluded.state, origin = excluded.origin, at = excluded.at WHERE state != 'reviewed'" : "NOTHING"),
    name, version, checksum, state, origin, this.now());
  }

  /** Whether a run that the owner let through after a review has published this version. */
  async isOwn({ name, version, checksum }) {
    const releases = this.rows("SELECT * FROM own_crates WHERE name = ? AND version = ?", name, version);
    if (!releases.length || releases.every(({ looked }) => looked && this.now() - looked < 60 * MINUTE)) return false;
    let by;
    try {
      by = await publishedBy(name, version);
    } catch {
      return false;
    }
    this.sql.exec("UPDATE own_crates SET looked = ? WHERE name = ? AND version = ?", this.now(), name, version);
    if (!by || by.checksum !== checksum || !Number.isSafeInteger(by.run)) return false;
    for (const { repository, sha } of releases) {
      const [passed] = this.rows("SELECT d.repository_name AS repository, d.name FROM answers a JOIN decisions d ON d.id = a.decision " +
        "WHERE a.state = 'approved' AND a.repository = ? AND a.run = ? AND d.sha = ? AND d.reviewed = 1 " +
        "AND NOT EXISTS (SELECT 1 FROM decisions r WHERE r.id > d.id AND r.state = 'rejected' AND r.repository = d.repository " +
        "AND r.sha = d.sha AND r.name = d.name)", repository, by.run, sha);
      if (passed && passed.repository.toLowerCase() === by.repository.toLowerCase()) {
        this.vet({ name, version, checksum }, "reviewed", `${passed.repository} ${passed.name}`);
        return true;
      }
    }
    return false;
  }

  /** Everything that a page shows about one release. */
  async view(repository, about, waits) {
    const decisions = this.decisions(repository.id)
      .filter(({ commit, name, only }) => commit === about.commit && name === about.name && only === about.only);
    const active = this.passes(repository.id, about);
    // Only what the waiting runs sent themselves counts. Any other run could have stated the
    // same commit. If nothing waits, it is what waited when the owner decided.
    const runs = [...new Set((waits.length ? waits : decisions[0]?.waits ?? []).map(({ run }) => run))];
    const [reviews, notes] = await Promise.all(["review", "notes"].map((kind) =>
      Promise.all(runs.map((run) => this.reported(repository, run, about.commit, kind)))));
    const review = together(reviews);
    const one = {
      key: keyOf(repository.id, about), repository, about, waits, review, reviews, notes, active,
      earlier: decisions[0] ? { state: decisions[0].state, at: decisions[0].at } : null,
    };
    try {
      const { id, found } = await this.read(repository, about);
      const { known, unknown } = await this.sort(found.packages.all);
      const named = new Set(review.packages.map(packageId));
      const doubts = {
        calls: [...new Set(waits.flatMap(({ calls }) => calls ?? []))],
        unread: review.state === "done" ? unknown.filter((version) => !named.has(packageId(version))).length : 0,
      };
      return {
        ...one, id, found, vetted: { known, unknown }, doubts, begun: this.hasBegun(repository),
        closely: closely(found) || about.only !== null || review.state !== "done" ||
          review.findings.length > 0 || review.unread.length > 0 || unknown.some(({ removed }) => removed) ||
          doubts.calls.length > 0 || doubts.unread > 0,
      };
    } catch (error) {
      return { ...one, closely: true, problem: error instanceof Problem ? error.message : "it can't be read" };
    }
  }

  /** Remember what a page shows. Nothing else can be confirmed from it. */
  save(releases) {
    const id = crypto.randomUUID();
    const now = this.now();
    this.sql.exec("DELETE FROM pages WHERE at < ?", now - DAY);
    this.sql.exec("DELETE FROM results WHERE at < ?", now - DAY);
    this.sql.exec("DELETE FROM details WHERE at < ?", now - 30 * DAY);
    this.sql.exec("INSERT INTO pages VALUES (?, ?, ?)", id, now, JSON.stringify(releases.map((one) => ({
      key: one.key, repository: one.repository.id, name: one.repository.name, about: one.about,
      details: one.id ?? null, complete: !one.problem,
      // A newer report wasn't on the page.
      reviewed: one.review.state === "done",
      reviews: one.reviews.filter(({ state }) => state === "done").map(({ run, at }) => ({ run, at })),
      waits: one.waits.map(({ run, attempt, environment }) => ({ run, attempt, environment })),
    }))));
    return id;
  }

  /** The waiting jobs of each release. */
  groups(repositories) {
    const groups = new Map();
    for (const { repository, about, shown, at, run, attempt, environment } of this.waits()) {
      const known = repositories.get(repository);
      if (!about || !known) continue;
      const answer = answerFor(this.decisions(repository), about, { run, attempt, environment }, this.now());
      if (answer && this.justSaid({ repository, run, attempt, environment }, answer.state)) continue;
      const key = keyOf(repository, about);
      if (!groups.has(key)) groups.set(key, { repository: known, about, waits: [] });
      groups.get(key).waits.push({ ...shown, at, run, attempt, environment });
    }
    return groups;
  }

  async list() {
    const failed = await this.refresh();
    if (this.lacksMail()) failed.push({ name: "Email", why: "Cloudflare didn't send one. Look at MAIL_FROM and MAIL_TO" });
    const repositories = await this.github.listed();
    const releases = await Promise.all([...this.groups(repositories).values()].map(({ repository, about, waits }) =>
      this.view(repository, about, waits)));
    const now = this.now();
    const confirmed = this.rows("SELECT * FROM decisions WHERE state = 'confirmed' AND at > ? ORDER BY id DESC", now - DAY)
      .map((row) => ({
        repository: { id: row.repository, name: row.repository_name }, at: row.at,
        about: { commit: row.sha, name: row.name, program: row.program, only: row.only },
        jobs: this.rows("SELECT COUNT(*) AS count FROM answers WHERE decision = ?", row.id)[0].count,
      }))
      .filter(({ repository, about }) => this.passes(repository.id, about));
    return {
      page: this.save(releases), releases, failed, confirmed, passkey: this.credential(),
      repositories: [...repositories.values()].map(({ name }) => name).sort(),
    };
  }

  /** Whether nothing of a run can wait anymore. */
  async isOver(repository, run) {
    try {
      return (await this.github.run(repository, run)).status === "completed";
    } catch (error) {
      if (error.github === 404) return true;
      throw error;
    }
  }

  /** With `run`, it is what this run waits for now, or what was decided about it last. */
  async release(key, run = null) {
    const [id, commit, name, program, only] = JSON.parse(key);
    let about = { commit, name, program, only };
    const repositories = await this.github.listed([id]);
    const repository = repositories.get(id);
    must(repository && keyOf(id, about) === key, "There is no such release", 404);
    let failed = [];
    // Someone who comes from GitHub hasn't seen the first page, which finds jobs whose webhook got
    // lost. The review of another run of this release has to be on the page too.
    if (run) failed = await this.refresh(new Set([id]));
    else await Promise.all(this.waits().filter((wait) => wait.repository === id).map((wait) => this.look(wait).catch(() => {})));
    const groups = this.groups(repositories);
    if (run) {
      const isIts = ({ waits }) => waits.some((wait) => wait.run === run);
      // An earlier confirmation can have let it through, which only the answer says.
      const [said] = this.rows("SELECT decision FROM answers WHERE repository = ? AND run = ? ORDER BY id DESC LIMIT 1", id, run);
      const now = [...groups.values()].find((one) => one.repository.id === id && isIts(one))?.about ??
        this.decisions(id).find((one) => said ? one.id === said.decision : isIts(one));
      if (now) about = { commit: now.commit, name: now.name, program: now.program, only: now.only };
    }
    const waits = groups.get(keyOf(id, about))?.waits ?? [];
    // What is missing could be a later attempt, or another run. If this one is over and nothing is
    // left to confirm, the page only says that something may be missing.
    must(!failed.length || (!waits.length && await this.isOver(repository, run)),
      "GitHub can't be read completely now. Load the page again, or open the first page", 503);
    must(waits.length || this.decisions(id).some((one) => keyOf(id, one) === keyOf(id, about)), "This release doesn't wait anymore", 404);
    const release = await this.view(repository, about, waits);
    return { page: this.save([release]), release, failed };
  }

  /** For another page. It has no reports. */
  async waiting() {
    if (this.now() - this.refreshed > MINUTE) await this.refresh();
    // Also if the last look is still new: it was as incomplete then.
    must(!this.incomplete, "GitHub can't be read completely now", 503);
    const repositories = await this.github.listed();
    return [...this.groups(repositories)].map(([key, { repository, about, waits }]) => ({
      repository: repository.name, name: about.name, commit: about.commit,
      since: new Date(Math.min(...waits.map(({ at }) => at))).toISOString(), jobs: waits.length,
      waits: waits.map(({ run, attempt, environment }) => ({ run, attempt, environment })),
      review: this.reviewState(repository.id, about.commit, waits),
      path: pathOf(key),
    }));
  }

  /** What the reviews of the waiting runs say together, without asking GitHub about their jobs. */
  reviewState(repository, commit, waits) {
    const states = [...new Set(waits.map(({ run }) => run))].map((run) =>
      this.rows("SELECT state FROM run_reports WHERE repository = ? AND run = ? AND sha = ? AND kind = 'review'",
        repository, run, commit)[0]?.state ?? "none");
    return ["failed", "running", "none"].find((one) => states.includes(one)) ?? "done";
  }

  vettedList(search, state = "") {
    const pattern = "%" + String(search ?? "").replace(/[\\%_]/g, "\\$&") + "%";
    const filter = ["reviewed", "baseline", "removed"].includes(state) ? state : null;
    const rows = filter
      ? this.rows("SELECT * FROM vetted WHERE name LIKE ? ESCAPE '\\' AND state = ? ORDER BY name, version LIMIT 300", pattern, filter)
      : this.rows("SELECT * FROM vetted WHERE name LIKE ? ESCAPE '\\' ORDER BY name, version LIMIT 300", pattern);
    const versions = rows
      .map((one) => ({
        ...one,
        releases: one.state !== "removed" ? [] : this.rows("SELECT DISTINCT d.repository_name AS repository, d.name FROM contents c " +
          "JOIN decisions d ON d.id = c.decision WHERE c.name = ? AND c.version = ? AND c.checksum = ? ORDER BY d.id DESC",
        one.name, one.version, one.checksum),
      }));
    const [{ count }] = this.rows("SELECT COUNT(*) AS count FROM vetted WHERE state != 'removed'");
    return { versions, count };
  }

  /** Whether a confirmed release or a starting point of this repository says what is known. */
  hasBegun({ id, name }) {
    const from = name + " ";
    return this.rows("SELECT 1 FROM decisions WHERE repository = ? AND state = 'confirmed' LIMIT 1", id).length > 0 ||
      this.rows("SELECT 1 FROM vetted WHERE state = 'baseline' AND substr(origin, 1, ?) = ? LIMIT 1", from.length, from).length > 0;
  }

  /**
   * What the starting point of a repository would be. `name` comes from a link that anybody
   * can have made, so this changes nothing. Without such a repository, it is all names.
   */
  async starting(name) {
    const find = (all) => [...all.values()].find((one) => one.name.toLowerCase() === name.toLowerCase());
    const all = await this.github.listed();
    // It can have been added just now.
    const repository = name && (find(all) ?? find(await this.github.repositories()));
    if (!repository) return { names: [...(await this.github.listed()).values()].map((one) => one.name).sort() };
    try {
      return { repository, ...await this.beginning(repository) };
    } catch (error) {
      if (error instanceof Problem) return { repository, problem: error.message };
      throw error;
    }
  }

  /** The newest release of a repository, and which of its versions aren't on the list yet. */
  async beginning(repository) {
    const newest = await published(this.github, repository, { name: null, commit: null });
    must(newest, "this repository has no published release yet. Drafts and prereleases don't count");
    const all = (await lockedAt(this.github, repository, newest.commit)).filter(({ checksum }) => checksum);
    must(all.length, `the newest release, ${newest.name}, has no dependencies in a Cargo.lock`);
    const rows = all.map((one) => this.vetted(one));
    return {
      release: { name: newest.name, commit: newest.commit }, count: all.length,
      versions: all.filter((_, i) => !rows[i]), removed: rows.filter((row) => row?.state === "removed").length,
    };
  }

  /** This only makes the next review read more, so it needs no passkey. */
  takeOff({ name, version, checksum }) {
    must([name, version, checksum].every((part) => typeof part === "string"), "this version isn't on the list");
    must(this.vetted({ name, version, checksum }), "this version isn't on the list");
    this.sql.exec("UPDATE vetted SET state = 'removed', at = ? WHERE name = ? AND version = ? AND checksum = ?",
      this.now(), name, version, checksum);
    return {};
  }

  // The passkey

  credential() {
    let id;
    try {
      id = JSON.parse(this.env.PASSKEY).cred.cred_id;
    } catch {}
    must(typeof id === "string" && id, "the setting PASSKEY can't be read", 500);
    return id;
  }

  /** Ask for the passkey. What it is about stays here and is never sent back by the browser. */
  async start({ action, page, releases, repository, commit }) {
    if (action === "baseline") return this.startBaseline(repository, commit);
    must(["confirm", "confirm-unreviewed", "reject"].includes(action), "this isn't possible");
    const [saved] = this.rows("SELECT text FROM pages WHERE id = ? AND at > ?", String(page), this.now() - DAY);
    must(saved, "this page is too old. Load it again");
    must(!(releases?.length > MOST), `select at most ${MOST} releases`);
    must(Array.isArray(releases) && releases.length > 0 && new Set(releases).size === releases.length, "select at least one release");
    const shown = JSON.parse(saved.text);
    const targets = releases.map((key) => {
      const target = shown.find((one) => one.key === key);
      must(target, "this page didn't show that release. Load it again");
      if (action !== "reject") {
        must(target.waits.length, "nothing waits for this anymore");
        must(target.complete, "this release can't be read completely, so it can't be confirmed");
        must(this.rows("SELECT 1 FROM details WHERE id = ?", target.details).length, "this page is too old. Load it again");
      }
      if (action === "confirm") {
        must(target.reviewed && this.isNewest(target, true), "a release has no finished review, or a newer one. Load the page again");
      } else if (action !== "reject") {
        this.sameReview(target);
      }
      return target;
    });
    return this.ask({ action, targets });
  }

  /**
   * Whether the finished reviews that the page showed are still all there are. Runs that began
   * to wait since then count too, because a confirmation lets them go on. With `every`, each
   * of all these runs has to have one.
   */
  isNewest({ repository, about, waits, reviews }, every = false) {
    // An older version of this site has saved the page.
    must(Array.isArray(reviews), "this page is too old. Load it again");
    const runs = new Set([...waits, ...this.waitsOf(repository, about)].map(({ run }) => run));
    const now = [...runs].flatMap((run) => this.rows("SELECT run, at FROM run_reports WHERE repository = ? AND run = ? " +
      "AND sha = ? AND kind = 'review' AND state = 'done'", repository, run, about.commit));
    return now.length === reviews.length && (!every || now.length === runs.size) &&
      reviews.every((shown) => now.some(({ run, at }) => run === shown.run && at === shown.at));
  }

  /** Refuse if a review has arrived, or changed, since the page was shown. */
  sameReview(target, every) {
    must(this.isNewest(target, every), "the review has changed, or another run waits without one. Load the page again");
  }

  /** `commit` is the release that the page showed. */
  async startBaseline(id, commit) {
    const repository = (await this.github.listed([id])).get(id);
    must(repository, "this repository isn't known");
    const { release, versions } = await this.beginning(repository);
    must(release.commit === commit, "the newest release is another one now. Load the page again");
    must(versions.length, "all of these versions are on the list already");
    return this.ask({ action: "baseline", versions, origin: `${repository.name} ${release.name}` });
  }

  ask(details) {
    const challenge = new Challenge(this.env.ORIGIN, this.env.PASSKEY);
    const id = crypto.randomUUID();
    const lifetime = challenge.lifetime() * 1000;
    this.take()?.challenge.free();
    // The timer also keeps this object in memory while the owner looks at the question.
    const timer = setTimeout(() => {
      if (this.question?.id === id) this.take().challenge.free();
    }, lifetime);
    this.question = { id, ...details, challenge, timer, until: this.now() + lifetime };
    return { id, options: JSON.parse(challenge.options()) };
  }

  /** Remove the open question, and return it. */
  take() {
    const { question } = this;
    clearTimeout(question?.timer);
    this.question = null;
    return question;
  }

  async finish({ id, credential }) {
    // The browser may send it again if it lost the connection. Nothing is done twice.
    const [earlier] = this.rows("SELECT text FROM results WHERE id = ?", String(id));
    if (earlier) {
      must(earlier.text, "this was confirmed, and is still being carried out. Load the page again", 409);
      return JSON.parse(earlier.text);
    }
    const over = "this question is over. Load the page again";
    must(this.question && this.question.id === id, over);
    // It is gone before anything is checked, so there is only one try.
    const question = this.take();
    if (this.now() >= question.until) {
      question.challenge.free();
      throw new Problem(over);
    }
    let counter;
    try {
      counter = question.challenge.finish(JSON.stringify(credential ?? null));
    } catch (error) {
      throw new Problem(`${error.message}. Nothing was changed`);
    }
    // The owner could have read something else by now.
    if (["confirm", "confirm-unreviewed"].includes(question.action)) {
      question.targets.forEach((target) => this.sameReview(target, question.action === "confirm"));
    }
    const key = this.credential();
    const [last] = this.rows("SELECT value FROM counters WHERE credential = ?", key);
    // A synced passkey always says 0. One that counts has to go on counting.
    must(!last || counter > last.value, "the passkey's counter didn't advance. Nothing was changed");
    this.ctx.storage.transactionSync(() => {
      if (counter) this.sql.exec("INSERT OR REPLACE INTO counters VALUES (?, ?)", key, counter);
      this.sql.exec("INSERT INTO results VALUES (?, ?, NULL)", id, this.now());
      if (question.action === "baseline") {
        for (const one of question.versions) this.vet(one, "baseline", question.origin);
      } else {
        for (const target of question.targets) target.decision = this.decide(id, question.action, target);
      }
    });
    // It goes on from the alarm if this object ends here.
    await this.wake(MINUTE);
    await this.ctx.storage.sync();
    const result = question.action === "baseline" ? { added: question.versions.length } : {
      outcomes: await Promise.all(question.targets.map((target) => this.carryOut(question.action, target))),
    };
    this.sql.exec("UPDATE results SET text = ? WHERE id = ?", JSON.stringify(result), id);
    await this.plan();
    return result;
  }

  /** Write a decision down. It counts from here on, also if GitHub can't be reached now. */
  decide(confirmation, action, target) {
    const { repository, name, about, waits, details } = target;
    const now = this.now();
    const reviewed = action === "confirm";
    const all = new Map([...waits, ...this.waitsOf(repository, about)].map(({ run, attempt, environment }) =>
      [`${run}/${attempt}/${environment}`, { run, attempt, environment }]));
    const { id } = this.sql.exec("INSERT INTO decisions (confirmation, state, repository, repository_name, sha, name, program, only, " +
      "reviewed, waits, at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id", confirmation,
    action === "reject" ? "rejected" : "confirmed", repository, name, about.commit, about.name, about.program, about.only,
    Number(reviewed), JSON.stringify([...all.values()]), now).one();
    if (action === "reject") {
      // What this release published counts as reviewed only as long as the release does.
      this.sql.exec("DELETE FROM vetted WHERE state = 'reviewed' AND origin = ? AND EXISTS (SELECT 1 FROM own_crates o " +
        "WHERE o.name = vetted.name AND o.version = vetted.version AND o.repository = ? AND o.sha = ?)",
      `${name} ${about.name}`, repository, about.commit);
      return id;
    }
    const [saved] = this.rows("SELECT text FROM details WHERE id = ?", details);
    must(saved, "this page is too old. Load it again");
    const { packages } = JSON.parse(saved.text);
    const read = new Set(reviewed ? together(target.reviews.map(({ run }) => {
      const [row] = this.rows("SELECT state, body FROM run_reports WHERE repository = ? AND run = ? AND sha = ? AND kind = 'review'",
        repository, run, about.commit);
      return { ...JSON.parse(row.body), state: row.state };
    })).packages.map(packageId) : []);
    for (const one of packages.all) {
      if (!one.checksum) continue;
      this.sql.exec("INSERT OR IGNORE INTO contents VALUES (?, ?, ?, ?)", one.name, one.version, one.checksum, id);
      if (read.has(packageId(one))) this.vet(one, "reviewed", `${name} ${about.name}`);
    }
    if (reviewed) {
      for (const one of packages.own) {
        this.sql.exec("INSERT OR IGNORE INTO own_crates VALUES (?, ?, ?, ?, NULL)", one.name, one.version, repository, about.commit);
      }
    }
    return id;
  }

  waitsOf(repository, about) {
    const key = keyOf(repository, about);
    return this.waits().filter((wait) => wait.repository === repository && wait.about && keyOf(repository, wait.about) === key);
  }

  /** Tell GitHub about every job that waits for this release. */
  async carryOut(action, { key, repository, name, about, waits, decision }) {
    const all = new Map([...waits.map((wait) => ({ ...wait, repository })), ...this.waitsOf(repository, about)]
      .map((wait) => [`${wait.run}/${wait.environment}`, wait]));
    const jobs = await Promise.all([...all.values()].map(async ({ run, attempt, environment }) => {
      try {
        const state = await this.look({ repository, run, environment }) ??
          // A webhook can have been faster.
          this.rows("SELECT state FROM answers WHERE decision = ? AND run = ? AND attempt = ? AND environment = ?",
            decision, run, attempt, environment)[0]?.state;
        // Without an answer, the job has ended, or it is about another commit by now.
        return { run, environment, state: state ?? "gone" };
      } catch (error) {
        return { run, environment, state: "failed", why: error instanceof Problem ? error.message : "the site failed" };
      }
    }));
    return { key, repository: name, name: visible(about.name), commit: about.commit, jobs };
  }
}
