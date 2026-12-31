// Stands in for GitHub and crates.io. The tests change what it says.

/** A made-up checksum, which is the same for the same text. */
export function sum(text, length = 40) {
  let out = "";
  for (let i = 0; out.length < length; i++) {
    let hash = 2166136261 ^ i;
    for (const c of text) hash = Math.imul(hash ^ c.codePointAt(0), 16777619);
    out += (hash >>> 0).toString(16).padStart(8, "0");
  }
  return out.slice(0, length);
}

const json = (value, status = 200) => Response.json(value, { status });
const missing = () => json({ message: "Not Found" }, 404);

export async function answer(hub, address, options = {}) {
  const url = new URL(address);
  const path = decodeURIComponent(url.pathname);
  if (url.hostname === "token.actions.githubusercontent.com") return json(hub.jwks);
  if (url.hostname === "crates.io") {
    const found = hub.crates[path.replace("/api/v1/crates/", "")];
    return found ? json({ version: found }) : missing();
  }
  if (url.hostname !== "api.github.com") throw new Error("unexpected request to " + url.hostname);
  if (hub.down) return json({ message: "Unavailable" }, 503);
  const body = options.body && JSON.parse(options.body);
  const token = options.headers.authorization.replace("Bearer ", "");
  const page = (list, wrap = (all) => all) => {
    const size = Number(url.searchParams.get("per_page") ?? 30), at = Number(url.searchParams.get("page") ?? 1);
    return json(wrap(list.slice((at - 1) * size, at * size)));
  };

  if (path === "/app/installations") {
    hub.lists = (hub.lists ?? 0) + 1;
    return page(hub.installations.map(({ id, login, app = 8 }) => ({ id, app_id: app, account: { login } })));
  }
  if (path === "/app/hook/deliveries") {
    // GitHub sends one for each waiting job, whether it arrives or not.
    if (hub.forgetful) return json({ message: "Unavailable" }, 503);
    const all = [...hub.deliveries ?? [], ...hub.repositories.filter(({ runs, silent }) => runs.length && !silent)
      .map(({ id }) => ({ event: "deployment_protection_rule", repository_id: id, status_code: 202 }))];
    return page(url.searchParams.get("status") === "failure" ? all.filter(({ status_code: code }) => code >= 400 && code <= 599) : all);
  }
  let [, id] = /^\/app\/installations\/(\d+)\/access_tokens$/.exec(path) ?? [];
  if (id) {
    const kind = body.permissions.deployments ? "write" : "read";
    if (kind === "write" && body.repository_ids?.length !== 1) return json({}, 422);
    // Somebody repeats this run just before it gets its answer.
    if (kind === "write" && hub.repeat) hub.repositories.flatMap(({ runs }) => runs).find((run) => run.id === hub.repeat).run_attempt = 2;
    return json({ token: `${kind}-${id}-${body.repository_ids ?? ""}` }, 201);
  }
  const [kind, installation, only] = token.split("-");
  if (kind !== "read" && kind !== "write") return json({ message: "Bad credentials" }, 401);
  const allowed = hub.repositories.filter((one) => one.installation === Number(installation) && (!only || one.id === Number(only)));
  if (path === "/installation/repositories") {
    return page(allowed.map((one) => ({ id: one.id, full_name: one.name, default_branch: one.branch ?? "main" })), (repositories) => ({ total_count: allowed.length, repositories }));
  }
  if (path === "/graphql") {
    const { owner, name } = body.variables;
    const repository = allowed.find((one) => one.name === `${owner}/${name}`);
    const data = {};
    for (const [, alias, sha] of body.query.matchAll(/(c\d+): object\(oid: "([0-9a-f]{40})"\)/g)) {
      data[alias] = { associatedPullRequests: { nodes: (repository.pulls[sha] ?? []).map((pull) =>
        ({ merged: true, baseRepository: { databaseId: repository.id }, ...pull })) } };
    }
    return json({ data: { repository: data } });
  }
  const [, owner, name, rest] = /^\/repos\/([^/]+)\/([^/]+)\/(.+)$/.exec(path) ?? [];
  const repository = allowed.find((one) => one.name === `${owner}/${name}`);
  if (!repository || repository.broken) return missing();
  const { runs, refs, trees } = repository;
  const full = (run) => ({ repository: { id: repository.id }, status: "waiting", run_attempt: 1, display_title: "Publish release",
    path: ".github/workflows/release.yml", event: "workflow_dispatch", head_branch: "main", triggering_actor: { login: "example" }, ...run });
  let found;
  if ((found = /^actions\/runs\/(\d+)\/deployment_protection_rule$/.exec(rest))) {
    if (kind !== "write") return json({}, 403);
    const run = runs.find((one) => one.id === Number(found[1]));
    if (body.state === undefined) {
      // A status report. It decides nothing, and the job goes on waiting.
      const reports = (hub.reports ??= []);
      hub.tried = (hub.tried ?? 0) + 1;
      if (hub.late) await new Promise((resolve) => setTimeout(resolve, hub.late));
      if (hub.speechless) return json({}, hub.speechless);
      const same = reports.filter((one) => one.run === run.id && one.environment === body.environment_name);
      if (!body.comment || body.comment.length > 1024 || same.length >= 10) return json({}, 422);
      reports.push({ repository: repository.name, run: run.id, environment: body.environment_name, comment: body.comment, fields: Object.keys(body) });
      return new Response(null, { status: 204 });
    }
    if (!["approved", "rejected"].includes(body.state)) return json({}, 422);
    if (hub.refuse) return json({}, 500);
    hub.answers.push({ repository: repository.name, run: run.id, state: body.state, environment: body.environment_name });
    run.environments = run.environments.filter((one) => one !== body.environment_name);
    if (!run.environments.length) run.status = "in_progress";
    return new Response(null, { status: 204 });
  }
  if (options.method === "POST") return json({}, 405);
  if (rest === "actions/runs") {
    (hub.searched ??= []).push(repository.name);
    return page(runs.map(full).filter(({ status }) => status === "waiting"), (workflow_runs) => ({ workflow_runs }));
  }
  if ((found = /^actions\/runs\/(\d+)(\/(pending_deployments|jobs))?$/.exec(rest))) {
    const run = runs.find((one) => one.id === Number(found[1]));
    if (!run) return missing();
    if (run.broken === true || (run.broken === "details" && !found[3])) return json({}, 503);
    if (!found[3]) return json(full(run));
    if (found[3] === "jobs") return page((run.jobs ?? []).map((status) => ({ status })), (jobs) => ({ jobs }));
    return json(run.hidden ? [] : run.environments.map((name) => ({ environment: { name } })));
  }
  if ((found = /^actions\/jobs\/(\d+)$/.exec(rest))) {
    const status = hub.jobs[found[1]];
    return status ? json({ status }) : missing();
  }
  if ((found = /^git\/ref\/(.+)$/.exec(rest))) {
    const sha = refs[found[1]];
    if (!sha) return missing();
    return json({ object: sha.tag ? { type: "tag", sha: sum(sha.tag) } : { type: "commit", sha } });
  }
  if ((found = /^git\/tags\/(.+)$/.exec(rest))) {
    const tag = Object.values(refs).find((one) => one.tag && sum(one.tag) === found[1]);
    return json({ object: { type: "commit", sha: tag.tag } });
  }
  if ((found = /^git\/trees\/(.+)$/.exec(rest))) {
    const tree = trees[found[1]];
    if (!tree) return missing();
    return json({ truncated: repository.truncated ?? false, tree: Object.entries(tree).map(([path, text]) =>
      ({ path, mode: "100644", type: "blob", sha: sum(text) })) });
  }
  if ((found = /^git\/commits\/(.+)$/.exec(rest))) return trees[found[1]] ? json({ sha: found[1] }) : missing();
  if ((found = /^git\/blobs\/(.+)$/.exec(rest))) {
    const text = Object.values(trees).flatMap((tree) => Object.values(tree)).find((one) => sum(one) === found[1]);
    return json({ encoding: "base64", content: btoa(text).replace(/.{60}/g, "$&\n") });
  }
  if ((found = /^compare\/([0-9a-f]{40})\.\.\.([0-9a-f]{40})$/.exec(rest))) {
    const [, base, head] = found;
    const { commits = [head], status = "ahead", patches = {} } = repository.compare[`${base}...${head}`] ?? {};
    return page(commits, (part) => ({ status, total_commits: commits.length, commits: part.map((sha) => ({ sha })),
      files: Object.entries(patches).map(([filename, patch]) => ({ filename, patch })) }));
  }
  if (rest === "releases") return page(repository.releases.map((tag) => ({ tag_name: tag, draft: false, prerelease: false })));
  throw new Error("unexpected request for " + rest);
}
