import { v } from "../utils.js";
import { Markdown } from "./Markdown.jsx";

const MISSING = {
  running: "The release notes are still being written.",
  failed: "Writing the release notes failed.",
  stopped: "The job stopped without sending release notes.",
  none: "This run sent no release notes.",
};

/** The release notes as people will read them. Several runs can have sent the same ones. */
export function Notes({ notes }) {
  const shown = [...new Map((notes ?? []).map((one) => [JSON.stringify([one.state, one.title, one.text]), one])).values()];
  if (!shown.length) return null;
  return (
    <section class="notes card" aria-label="Release notes">
      <p class="metric-label">Release notes</p>
      {shown.map((one, i) => (
        <article key={i}>
          {one.state !== "done" && <p class="muted">{MISSING[one.state] ?? MISSING.none}</p>}
          {one.title && <h2 class="notes-title">{v(one.title)}</h2>}
          {one.text && <Markdown text={one.text} />}
        </article>
      ))}
    </section>
  );
}
