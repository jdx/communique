// Only this module uses the key of the GitHub App. Everything is read with a token that
// can't change anything. Each answer about a job uses its own token for one repository.
// No address from an answer or a webhook is ever called.

import { Problem } from "./problem.js";
import { accounts } from "./settings.js";

const base64url = (bytes) => btoa(String.fromCharCode(...bytes))
  .replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
const encode = (value) => base64url(new TextEncoder().encode(JSON.stringify(value)));

const READ = { actions: "read", contents: "read", metadata: "read", pull_requests: "read" };
const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;

/** GitHub said no, or nothing. `status` is 0 if there was no answer. */
export class GitHubError extends Problem {
  constructor(what, status) {
    super(status ? `GitHub answered ${status} for ${what}` : `GitHub didn't answer for ${what}`, 502);
    this.github = status;
  }
}

async function send(what, path, token, body) {
  let response;
  try {
    response = await fetch("https://api.github.com" + path, {
      method: body ? "POST" : "GET",
      headers: {
        accept: "application/vnd.github+json",
        authorization: "Bearer " + token,
        "content-type": "application/json",
        "user-agent": "communique-release-site",
        "x-github-api-version": "2022-11-28",
      },
      // A renamed repository would answer with the address of the new one.
      redirect: "manual",
      signal: AbortSignal.timeout(20_000),
      body: body && JSON.stringify(body),
    });
  } catch {
    throw new GitHubError(what, 0);
  }
  if (response.status < 200 || response.status >= 300) {
    await response.body?.cancel();
    throw new GitHubError(what, response.status);
  }
  if (response.status === 204) return null;
  try {
    return await response.json();
  } catch {
    throw new GitHubError(what, 0);
  }
}

const isId = (value) => Number.isSafeInteger(value) && value > 0;

export class GitHub {
  /** `store` keeps the list of repositories, because this object is often gone after a minute. */
  constructor(env, now = Date.now, store = { load: () => null, save() {}, later() {} }) {
    this.env = env;
    this.now = now;
    this.store = store;
    this.tokens = new Map();
  }

  async login() {
    let key;
    try {
      key = await crypto.subtle.importKey("pkcs8",
        Uint8Array.from(atob(this.env.APP_KEY), (c) => c.charCodeAt(0)),
        { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" }, false, ["sign"]);
    } catch {
      // The error itself could be about the key.
      throw new Problem("the setting APP_KEY can't be read", 500);
    }
    // GitHub compares the times with its own clock.
    const now = Math.floor(Date.now() / 1000);
    const input = encode({ alg: "RS256", typ: "JWT" }) + "." +
      encode({ iss: this.env.APP_ID, iat: now - 60, exp: now + 300 });
    const signature = await crypto.subtle.sign(key.algorithm.name, key, new TextEncoder().encode(input));
    return input + "." + base64url(new Uint8Array(signature));
  }

  /**
   * The same as `repositories`, but up to a day old, so that a page doesn't wait for it. It is
   * read again behind the scenes, and at once if one of `ids` is missing. This is only for
   * finding a repository: whether the App may still use it, GitHub says with each token.
   */
  async listed(ids = []) {
    this.known ??= this.stored();
    const missing = () => ids.filter((id) => !this.known.repositories.has(id) && !this.known.strangers.has(id));
    if (this.known && this.now() - this.known.at < DAY && !missing().length) {
      if (this.now() - this.known.at >= MINUTE) this.store.later(this.repositories().catch(() => {}));
      return this.known.repositories;
    }
    const asked = this.now();
    const repositories = await this.repositories();
    // Others can install a public App too. Theirs aren't looked for each time, but a list from
    // before the question doesn't say that it is one of theirs.
    const strangers = missing();
    if (strangers.length && this.known.at >= asked) {
      for (const id of strangers) this.known.strangers.add(id);
      this.keep();
    }
    return repositories;
  }

  /** What the stored list depends on. With other settings, it doesn't count. */
  listedFor() {
    return JSON.stringify([this.env.APP_ID, accounts(this.env)]);
  }

  stored() {
    const found = this.store.load(this.listedFor());
    if (!found) return undefined;
    const { at, repositories, strangers } = JSON.parse(found);
    return { at, repositories: new Map(repositories.map((one) => [one.id, one])), strangers: new Set(strangers) };
  }

  keep() {
    const { at, repositories, strangers } = this.known;
    this.store.save(this.listedFor(), JSON.stringify({ at, repositories: [...repositories.values()], strangers: [...strangers] }));
  }

  /**
   * Every repository where the App is installed in one of the listed accounts, by its number.
   * `branch` is its default branch. This is at most a minute old.
   */
  async repositories() {
    if (this.known && this.now() - this.known.at < MINUTE) return this.known.repositories;
    // What is asked for at the same time is only read once.
    const reading = this.listing ??= this.readRepositories();
    try {
      const known = await reading;
      if (this.listing === reading) {
        this.known = known;
        this.keep();
      }
      return known.repositories;
    } finally {
      if (this.listing === reading) this.listing = undefined;
    }
  }

  async readRepositories() {
    // What is installed while this reads may be missing.
    const at = this.now();
    const login = await this.login();
    const listed = accounts(this.env);
    const installations = await this.pages("the installations", "/app/installations", login, (page) => page);
    const repositories = new Map();
    // The App can be public. What strangers install doesn't count.
    await Promise.all(installations.filter((one) => !one.suspended_at &&
      String(one.app_id) === this.env.APP_ID &&
      listed.includes(String(one.account?.login).toLowerCase())).map(async ({ id }) => {
      if (!isId(id)) throw new GitHubError("the installations", 0);
      const token = await this.readToken(id, login);
      const found = await this.pages("the repositories", "/installation/repositories", token,
        (page) => page.repositories);
      for (const one of found) {
        if (!isId(one.id) || !/^[\w-]+\/[\w.-]+$/.test(one.full_name)) {
          throw new GitHubError("the repositories", 0);
        }
        repositories.set(one.id, { id: one.id, name: one.full_name, branch: one.default_branch, installation: id });
      }
    }));
    const strangers = [...this.known?.strangers ?? []].filter((id) => !repositories.has(id));
    return { at, repositories, strangers: new Set(strangers) };
  }

  async pages(what, path, token, read) {
    const get = async (page) => {
      const answer = await send(what, `${path}${path.includes("?") ? "&" : "?"}per_page=100&page=${page}`, token);
      const found = read(answer);
      if (!Array.isArray(found)) throw new GitHubError(what, 0);
      return { found, total: answer.total_count };
    };
    const first = await get(1);
    const all = first.found;
    if (all.length < 100) return all;
    // Most lists say how long they are, so that the rest can be read at once.
    let next = 2;
    const known = Number.isSafeInteger(first.total) ? Math.min(Math.ceil(first.total / 100), 50) : 1;
    const rest = await Promise.all(Array.from({ length: Math.max(known - 1, 0) }, () => get(next++)));
    for (const { found } of rest) all.push(...found);
    // It can have grown since.
    for (let last = rest.at(-1)?.found.length ?? 100; last === 100; next++) {
      if (next > 50) throw new Problem(`GitHub lists too many of ${what}`, 502);
      const { found } = await get(next);
      all.push(...found);
      last = found.length;
    }
    return all;
  }

  /**
   * The numbers of the repositories that asked for a confirmation lately, also if the
   * webhook didn't arrive. The failed ones are read on their own, because the App can be
   * public, and strangers could fill the list of all. GitHub only counts answers from 400
   * to 599 as failed: one that got no answer at all has to be among the newest.
   */
  async asked() {
    const login = await this.login();
    const lists = await Promise.all(["", "&status=failure"].map((only) =>
      send("the webhooks of the App", `/app/hook/deliveries?per_page=100${only}`, login)));
    if (!lists.every(Array.isArray)) throw new GitHubError("the webhooks of the App", 0);
    return new Set(lists.flat().filter(({ event }) => event === "deployment_protection_rule")
      .map(({ repository_id: id }) => id).filter(isId));
  }

  /** Reads of one installation share a token. GitHub's last for an hour. */
  readToken(installation, login) {
    const known = this.tokens.get(installation);
    if (known && this.now() < known.until) return known.token;
    const token = this.newToken(installation, { permissions: READ }, login);
    const entry = { token, until: this.now() + 45 * MINUTE };
    this.tokens.set(installation, entry);
    token.catch(() => {
      if (this.tokens.get(installation) === entry) this.tokens.delete(installation);
    });
    return token;
  }

  async newToken(installation, body, login) {
    const what = "a token of the App";
    const answer = await send(what, `/app/installations/${installation}/access_tokens`,
      login ?? await this.login(), body);
    if (typeof answer?.token !== "string" || !answer.token) throw new GitHubError(what, 0);
    return answer.token;
  }

  async read(repository, path, what) {
    const token = await this.readToken(repository.installation);
    return send(`${what} of ${repository.name}`, `/repos/${repository.name}/${path}`, token);
  }

  /** The same, but null if there is no such thing. */
  async find(repository, path, what) {
    try {
      return await this.read(repository, path, what);
    } catch (error) {
      if (error.github === 404) return null;
      throw error;
    }
  }

  async query(repository, query, variables) {
    const token = await this.readToken(repository.installation);
    const what = `the pull requests of ${repository.name}`;
    const { data, errors } = await send(what, "/graphql", token, { query, variables });
    if (errors || !data) throw new GitHubError(what, 0);
    return data;
  }

  async run(repository, id) {
    const run = await this.read(repository, `actions/runs/${id}`, `run ${id}`);
    if (run.id !== id || run.repository?.id !== repository.id ||
        !/^[0-9a-f]{40}$/.test(run.head_sha) || !isId(run.run_attempt)) {
      throw new GitHubError(`run ${id} of ${repository.name}`, 0);
    }
    return run;
  }

  /** The numbers of the runs that GitHub lists as waiting. */
  async waitingRuns(repository) {
    const token = await this.readToken(repository.installation);
    const runs = await this.pages(`the runs of ${repository.name}`,
      `/repos/${repository.name}/actions/runs?status=waiting`, token, (page) => page.workflow_runs);
    return runs.map(({ id }) => id).filter(isId);
  }

  /** The names of the environments that a run waits for. */
  async pending(repository, run) {
    const found = await this.read(repository, `actions/runs/${run}/pending_deployments`, `run ${run}`);
    return found.map(({ environment }) => environment.name);
  }

  async jobs(repository, run) {
    const token = await this.readToken(repository.installation);
    return this.pages(`the jobs of run ${run} of ${repository.name}`,
      `/repos/${repository.name}/actions/runs/${run}/jobs?filter=latest`, token, (page) => page.jobs);
  }

  /** The commit of a branch or tag such as `refs/tags/v1.2.3`, or null if it doesn't exist. */
  async tip(repository, ref) {
    const path = ref.replace(/^refs\//, "").split("/").map(encodeURIComponent).join("/");
    let object = (await this.find(repository, `git/ref/${path}`, ref))?.object;
    // A tag with a message is an object of its own.
    for (let i = 0; object?.type === "tag" && i < 5; i++) {
      object = (await this.read(repository, `git/tags/${object.sha}`, ref)).object;
    }
    return object?.type === "commit" ? object.sha : null;
  }

  /**
   * Prepare to let the waiting jobs of a run go on, or to refuse them. GitHub's answer has
   * no room for the attempt, so the caller looks once more before it calls the result.
   */
  async answerer(repository, { run, environment }) {
    const token = await this.newToken(repository.installation,
      { repository_ids: [repository.id], permissions: { deployments: "write" } });
    return (state, comment) => send(`run ${run} of ${repository.name}`,
      `/repos/${repository.name}/actions/runs/${run}/deployment_protection_rule`, token,
      { environment_name: environment, state, comment });
  }

  /**
   * Prepare to show a comment next to the waiting job of a run. Without a `state`, GitHub takes
   * it as a status report, which decides nothing. So there must never be one here.
   */
  async commenter(repository, { run, environment }) {
    const token = await this.newToken(repository.installation,
      { repository_ids: [repository.id], permissions: { deployments: "write" } });
    return (comment) => send(`run ${run} of ${repository.name}`,
      `/repos/${repository.name}/actions/runs/${run}/deployment_protection_rule`, token,
      { environment_name: environment, comment });
  }
}
