// Builds pages. Everything that is put into one is text, unless it was built here too.

class Markup {
  constructor(text) {
    this.text = text;
  }
}

// Control characters, and those that can't be seen or turn the direction of text around.
const HIDDEN = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b-\u200f\u2028-\u202e\u2060-\u206f\u3164\ufeff\uffa0\ufff0-\ufffb\u{1d173}-\u{1d17a}\u{e0000}-\u{e0fff}]/gu;
export const visible = (text) => text.replaceAll("\r\n", "\n")
  .replace(HIDDEN, (c) => `⟨U+${c.codePointAt(0).toString(16).toUpperCase().padStart(4, "0")}⟩`);

const ESCAPES = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" };

function put(value) {
  if (value instanceof Markup) return value.text;
  if (Array.isArray(value)) return value.map(put).join("");
  if (value === null || value === undefined || value === false) return "";
  return visible(String(value)).replace(/[&<>"']/g, (c) => ESCAPES[c]);
}

export const html = (parts, ...values) =>
  new Markup(parts.reduce((text, part, i) => text + put(values[i - 1]) + part));

export const textOf = (markup) => put(markup);
