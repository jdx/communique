// The real Worker, with `hub.js` as GitHub and a clock that the tests can turn.
import worker, { ReleaseDesk as Desk } from "../worker/index.js";
import { answer } from "./hub.js";

let hub = null;
/** What the tests changed in the settings. */
let settings = {};
globalThis.fetch = async (url, options) => {
  // Signals of the real one would keep the timers of a request alive.
  const response = await answer(hub, url, options);
  if (hub.slow) await new Promise((resolve) => setTimeout(resolve, hub.slow));
  return response;
};

const EMAIL = {
  async send(mail) {
    hub.mails = [...hub.mails ?? [], mail];
    if (hub.slowMail) await new Promise((resolve) => setTimeout(resolve, hub.slowMail));
    if (hub.noMail) throw Object.assign(new Error("made up"), { code: "E_MADE_UP" });
  },
};

export class ReleaseDesk extends Desk {
  ahead = 0;
  links = new Set();
  constructor(ctx, env) {
    super(ctx, { ...env, EMAIL });
  }
  mail(...args) {
    const work = super.mail(...args);
    this.links.add(work);
    return work.finally(() => this.links.delete(work));
  }
  link(...args) {
    const work = super.link(...args);
    this.links.add(work);
    return work.finally(() => this.links.delete(work));
  }
  now() {
    return Date.now() + (this.ahead ?? 0);
  }
  async test(name, value) {
    switch (name) {
      case "hub": {
        const now = hub;
        if (value) hub = value;
        return now;
      }
      case "ahead": this.ahead += value; return null;
      case "alarm": await this.alarm(); return this.ctx.storage.getAlarm();
      case "planned": return this.ctx.storage.getAlarm();
      case "unplan": await this.ctx.storage.deleteAlarm(); return null;
      // Two looks at once, of which the older one takes longer and still finds everything.
      case "overlap": {
        const { github } = this, { waitingRuns } = github;
        let go;
        const held = new Promise((resolve) => { go = resolve; });
        try {
          github.waitingRuns = () => held;
          const older = this.refresh();
          await new Promise((resolve) => setTimeout(resolve, 20));
          github.waitingRuns = async () => { throw new Error("made up"); };
          await this.refresh();
          go([]);
          await older;
        } finally {
          github.waitingRuns = waitingRuns;
        }
        return null;
      }
      case "prepare": this.prepare(); return null;
      case "sql": return this.rows(...value);
      case "settings":
        settings = { ...settings, ...value };
        this.env = { ...this.env, ...value };
        this.github.env = this.env;
        this.github.known = this.github.listing = undefined;
        this.rows("DELETE FROM lists");
        return null;
      // As if this object had just started. Only what is stored is left.
      case "forget": this.github.known = this.github.listing = undefined; return null;
      // Wait until the list of repositories was read behind the scenes.
      case "listed": await this.github.listing; await new Promise((resolve) => setTimeout(resolve, 0)); return null;
      // Wait until what a webhook started is done.
      case "idle": while (this.looks.size || this.links.size) await Promise.allSettled([...this.looks.values(), ...this.links]); return null;
    }
  }
}

export default {
  async fetch(request, env, ctx) {
    const { pathname } = new URL(request.url);
    const [, name] = /^\/test\/(\w+)$/.exec(pathname) ?? [];
    if (name === "ready") return new Response(env.READY);
    if (name) return Response.json(await env.DESK.getByName("owner").test(name, await request.json()) ?? null);
    // As if nobody was signed in.
    if (request.headers.get("x-test") === "signed-out") return worker.fetch(request, env, { waitUntil: (work) => ctx.waitUntil(work) });
    return worker.fetch(request, { ...env, EMAIL, ...settings }, ctx);
  },
};
