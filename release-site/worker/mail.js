// The email that says that a release waits. It is only sent if MAIL_FROM is set.

import { addressOf } from "./gate.js";
import { visible } from "./html.js";

const REVIEWS = {
  done: "finished", running: "still running", failed: "failed", none: "none",
};

/** Names come from branches and tags, so a mail shows them on one line and not in full length. */
const short = (text) => visible(String(text)).replace(/\s+/g, " ").slice(0, 200);

/**
 * What to send. Whoever can push chooses the title of a run, and mail programs turn addresses in a
 * text into links, so the title isn't in here. The page shows it.
 */
export function mailAbout(env, { repository, about, key, run, review }) {
  const name = `${short(repository)} ${short(about.name)}`;
  return {
    from: { name: "Releases", email: env.MAIL_FROM },
    to: env.MAIL_TO || env.OWNER,
    subject: `${name} waits for you`,
    text: [
      `${name} waits until you confirm or reject it:`,
      addressOf(env.ORIGIN, key, run),
      [
        about.only && "It isn't known what this run publishes.",
        `Commit: ${about.commit}`,
        `Review: ${REVIEWS[review]}`,
      ].filter(Boolean).join("\n"),
    ].join("\n\n") + "\n",
  };
}
