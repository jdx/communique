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
  async function confirm(body, agree = async () => {}) {
    say("Asking the site…");
    const { id, options, covers } = await send("/confirm/start", body);
    await agree(covers);
    say("Waiting for your passkey…");
    const key = await navigator.credentials.get({
      publicKey: PublicKeyCredential.parseRequestOptionsFromJSON(options.publicKey),
    });
    say("Telling GitHub…");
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

  const baseline = document.getElementById("baseline");
  baseline?.addEventListener("submit", (event) => {
    event.preventDefault();
    work(async () => {
      const repository = Number(baseline.querySelector("select").value);
      const { added } = await confirm({ action: "baseline", repository }, (covers) => new Promise((resolve, reject) => {
        const yes = make("button", "main", "Add them"), no = make("button", "", "Cancel");
        yes.type = no.type = "button";
        said.replaceChildren(`${covers}. `, make("span", "buttons", yes, no));
        yes.addEventListener("click", resolve);
        no.addEventListener("click", () => reject(new Error("You cancelled it")));
      }));
      say(`${added} versions are on the list now.`);
      setTimeout(() => location.reload(), 1500);
    });
  });
})();
