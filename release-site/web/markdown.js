// How release notes are read. They are text that a job sent, so nothing here trusts them.

import { lexer } from "marked";
import { v } from "./utils.js";

const NAMED = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: "\u00a0" };

const decoded = (text) => text.replace(/&(?:#(\d{1,7})|#x([\da-f]{1,6})|(amp|lt|gt|quot|apos|nbsp));/gi, (all, decimal, hex, name) => {
  if (name) return NAMED[name.toLowerCase()];
  const code = decimal ? Number(decimal) : parseInt(hex, 16);
  return code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : all;
});

/** Text with its character references resolved. They can't hide anything that plain text couldn't. */
export const plain = (text) => v(decoded(text));

/** The address of a link, if it is one that leads to a web page. */
export function addressOf(href) {
  try {
    const url = new URL(decoded(href));
    return ["https:", "http:"].includes(url.protocol) ? url.href : null;
  } catch {
    return null;
  }
}

const DEEPEST = 40;
const fits = (token, depth = 0) => depth < DEEPEST &&
  // The header of a table is a list, and that of a cell says whether it is in there.
  [token.tokens, token.items, token.header, ...(token.rows ?? [])].filter(Array.isArray).every((inner) => inner.every((one) => fits(one, depth + 1)));

/** The parts of some Markdown, or null if it is nested too deeply to be shown that way. */
export function parsed(text) {
  try {
    const tokens = lexer(v(text), { gfm: true });
    return tokens.every((token) => fits(token)) ? tokens : null;
  } catch {
    return null;
  }
}
