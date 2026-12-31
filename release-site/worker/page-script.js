(() => {
  const all = (selector) => [...document.querySelectorAll(selector)];
  const said = document.getElementById("said");
  const say = (text, bad = false) => {
    said.className = bad ? "bad" : "meta";
    said.textContent = text;
  };

  // The server writes the time in UTC.
  for (const element of all("time")) {
    element.textContent = new Date(element.dateTime).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });
  }

  async function send(path, body) {
    const response = await fetch(path, {
      method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body),
    });
    const answer = await response.json().catch(() => ({}));
    if (response.ok) return answer;
    throw Object.assign(new Error(answer.error || `the site answered ${response.status}`), { refused: response.status < 500 });
  }

  /** Ask for the passkey. Returns what the site did. */
  async function confirm(body) {
    say("Asking the site…");
    const { id, options } = await send("/confirm/start", body);
    say("Waiting for your passkey…");
    const key = await navigator.credentials.get({
      publicKey: PublicKeyCredential.parseRequestOptionsFromJSON(options.publicKey),
    });
    say("Telling the site…");
    try {
      return await send("/confirm/finish", { id, credential: key.toJSON() });
    } catch (error) {
      if (!error.refused) error.unclear = true;
      throw error;
    }
  }

  function whyNot(error) {
    if (error.unclear) return "It isn't known whether this worked. Load the page again to see it.";
    if (error.name === "NotAllowedError") return "No passkey confirmed it. Nothing was changed.";
    const why = error.message.replace(/\W*nothing was changed$/i, "");
    return `${why[0].toUpperCase()}${why.slice(1)}. Nothing was changed.`;
  }

  function make(name, className, ...content) {
    const element = document.createElement(name);
    if (className) element.className = className;
    element.append(...content);
    return element;
  }

  const boxes = all("input[type=checkbox][value]");
  const buttons = all("button");
  const dock = document.querySelector(".dock");

  function count() {
    const ticked = boxes.filter((box) => box.checked);
    const has = (name) => ticked.some((box) => name in box.dataset);
    const missing = ticked.filter((box) => box.dataset.reviewed !== "true").length;
    const most = Number(dock.dataset.most), many = ticked.length > most;
    const n = ticked.length > 1 ? ` ${ticked.length}` : "";
    for (const button of dock.querySelectorAll("button")) {
      const { action } = button.dataset;
      const over = has("over");
      button.disabled = !ticked.length || many || (action !== "reject" && has("problem"));
      if (action === "confirm") button.hidden = missing > 0 || over;
      if (action === "confirm-unreviewed") button.hidden = missing === 0 || over;
      button.textContent = {
        confirm: `Confirm${n}`,
        "confirm-unreviewed": `Confirm${n} without review`,
        reject: over ? "End the confirmation" : `Reject${n}`,
      }[action];
    }
    if (boxes.some((box) => !box.hidden)) say(`${ticked.length} of ${boxes.length} selected${many ? `. Select at most ${most}` : ""}`, many);
  }

  const JOBS = { approved: "goes on", rejected: "is refused", gone: "doesn't wait for this anymore" };

  function show(action, outcomes) {
    const failed = outcomes.some(({ jobs }) => jobs.some(({ state }) => state === "failed"));
    const done = action === "reject" ? "Rejected" : "Confirmed";
    const rows = outcomes.map(({ repository, name, commit, jobs }) => make("li", "",
      make("span", "what", `${repository} ${name}`), " ", make("span", "meta", `commit ${commit.slice(0, 10)}`),
      ...jobs.map(({ run, state, why }) => make("p", state === "failed" ? "bad" : "meta",
        `Run ${run} ${JOBS[state] ?? `didn't get an answer: ${why}`}`))));
    const back = make("a", "button main", "Back to the list");
    back.href = "/";
    document.querySelector("main").replaceChildren(
      make("h1", "", `${done} ${outcomes.length} release${outcomes.length === 1 ? "" : "s"}`),
      make("p", "", action === "reject" ? "A repeated job waits for you again."
        : "Further jobs of these commits go on by themselves for 24 hours. Another commit waits again."),
      ...(failed ? [make("p", "careful", "Your decision is saved. The site tries again every few minutes.")] : []),
      make("ul", "rows", ...rows), make("p", "buttons", back));
    scrollTo(0, 0);
  }

  async function work(run) {
    const elements = [...boxes, ...buttons];
    const before = elements.map((element) => element.disabled);
    for (const element of elements) element.disabled = true;
    try {
      await run();
    } catch (error) {
      elements.forEach((element, i) => (element.disabled = before[i]));
      say(whyNot(error), true);
    }
  }

  if (dock) {
    for (const box of boxes) box.addEventListener("change", count);
    for (const button of dock.querySelectorAll("button")) {
      button.addEventListener("click", () => work(async () => {
        const { action } = button.dataset;
        const releases = boxes.filter((box) => box.checked).map((box) => decodeURIComponent(box.value));
        const { outcomes } = await confirm({ action, page: dock.dataset.page, releases });
        show(action, outcomes);
      }));
    }
    count();
  }

  for (const button of all("[data-take-off]")) {
    button.addEventListener("click", () => work(async () => {
      await send("/vetted/take-off", JSON.parse(decodeURIComponent(button.dataset.takeOff)));
      location.reload();
    }));
  }

  const number = (n) => n.toLocaleString("en");
  const go = (name) => { location.href = "/vetted/start/" + name.split("/").map(encodeURIComponent).join("/"); };

  for (const button of all("[data-start]")) {
    button.addEventListener("click", () => work(async () => {
      const { start, name, commit } = button.dataset;
      const { added } = await confirm({ action: "baseline", repository: Number(start), commit });
      const next = make("a", "button main", "Choose another repository"), list = make("a", "button", "See the vetted versions");
      next.href = "/vetted/start";
      list.href = "/vetted";
      document.querySelector("main").replaceChildren(
        make("h1", "", "Starting point added"),
        make("p", "", `${number(added)} version${added === 1 ? "" : "s"} from `, make("b", "", name), ` ${added === 1 ? "is" : "are"} on your list now, marked as not reviewed.`),
        make("p", "buttons", next, list));
      scrollTo(0, 0);
    }));
  }

  const choose = document.getElementById("choose");
  if (choose) {
    const MOST = 50, FULL = /^[\w-]+\/[\w.-]+$/;
    const box = choose.querySelector("input"), list = document.getElementById("matches");
    const names = all("#names option").map((option) => option.value);
    const text = said.textContent;
    let active = -1;
    // The browser's own list looks for names in its own way, and not at all on some phones.
    box.removeAttribute("list");
    for (const [name, value] of Object.entries({ role: "combobox", "aria-controls": "matches", "aria-autocomplete": "list" })) box.setAttribute(name, value);

    /** The best ones first: the whole name, then the beginning of the repository's or owner's. */
    const rank = (name, part) => name === part || name.endsWith("/" + part) ? 0 : name.includes("/" + part) ? 1 : name.startsWith(part) ? 2 : 3;

    function mark(i) {
      active = i;
      [...list.children].forEach((option, j) => option.setAttribute("aria-selected", String(i === j)));
      box.setAttribute("aria-expanded", String(!list.hidden));
      if (i < 0) return box.removeAttribute("aria-activedescendant");
      box.setAttribute("aria-activedescendant", list.children[i].id);
      list.children[i].scrollIntoView({ block: "nearest" });
    }

    function complete() {
      const part = box.value.trim().toLowerCase();
      const found = part ? names.filter((name) => name.toLowerCase().includes(part)) : [];
      // The order stays the same otherwise.
      found.sort((a, b) => rank(a.toLowerCase(), part) - rank(b.toLowerCase(), part));
      const options = found.slice(0, MOST).map((name) => {
        const at = name.toLowerCase().indexOf(part);
        return [name, name.slice(0, at), make("mark", "", name.slice(at, at + part.length)), name.slice(at + part.length)];
      });
      // A complete name can be one that was added since. The site has just looked for the one
      // that it filled in itself.
      const typed = box.value.trim();
      const look = FULL.test(typed) && typed !== box.defaultValue && !names.some((name) => name.toLowerCase() === part);
      if (look) options.unshift([typed, "Look for ", make("mark", "", typed), " on GitHub"]);
      list.replaceChildren(...options.map(([name, ...content], i) => {
        const option = make("li", "path", ...content);
        option.id = `match-${i}`;
        option.dataset.name = name;
        option.setAttribute("role", "option");
        option.addEventListener("click", () => go(name));
        return option;
      }));
      list.hidden = !options.length;
      list.scrollTop = 0;
      // It can also be the beginning of a name, so a match comes before looking for it.
      mark(look && found.length ? 1 : options.length ? 0 : -1);
      if (!part || (!found.length && box.value === box.defaultValue)) say(text);
      else if (!found.length) say("No repository has this in its name.", true);
      else say(`${number(found.length)} of ${number(names.length)} repositories${found.length > MOST ? `. The first ${MOST} are shown` : ""}`);
    }

    box.addEventListener("input", complete);
    box.addEventListener("keydown", (event) => {
      if (list.hidden || event.isComposing) return;
      const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
      if (step) mark((active + step + list.children.length) % list.children.length);
      else if (event.key === "Escape") {
        list.hidden = true;
        mark(-1);
      } else return;
      event.preventDefault();
    });
    choose.addEventListener("submit", (event) => {
      event.preventDefault();
      const typed = box.value.trim();
      if (active >= 0) go(list.children[active].dataset.name);
      // The list was closed, or the site has looked for this name before.
      else if (FULL.test(typed)) go(typed);
      else say("No repository has this in its name. Nothing was changed.", true);
    });
    // Going back can bring a name along.
    addEventListener("pageshow", complete);
    complete();
  }
})();
