// Reads the packages of a Cargo.lock, and compares two of them.

import { must } from "./problem.js";

export const CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index";

/**
 * Cargo writes this file itself, always in the same form. Anything else is an error, so
 * that nothing is left out silently.
 */
export function packages(text) {
  const all = [];
  let current = null;
  let list = false, version = false;
  for (const line of text.split(/\r?\n/)) {
    if (list) {
      if (line === "]") list = false;
      else must(/^ "[^"\\]+",$/.test(line), "Cargo.lock has an unexpected form");
      continue;
    }
    if (line === "" || line.startsWith("#")) continue;
    if (line === "[[package]]") {
      all.push(current = {});
    } else if (line === "[metadata]" || line === "[[patch.unused]]") {
      // They contain nothing that is built.
      current = {};
    } else if (/^[\w-]+ = \[$/.test(line)) {
      list = true;
    } else {
      const [, key, value] = /^("[^"\\]+"|[\w-]+) = ("[^"\\]*"|\d+|\[\])$/.exec(line) ?? [];
      must(key && (current || key === "version"), "Cargo.lock has an unexpected form");
      if (current) {
        must(!Object.hasOwn(current, key), "Cargo.lock has an unexpected form");
        current[key] = value.replace(/^"|"$/g, "");
      } else {
        version = true;
      }
    }
  }
  must(!list, "Cargo.lock ends too early");
  must(version || all.length, "Cargo.lock is empty");
  return all.map(({ name, version, source = null, checksum = null }) => {
    must(name && version, "Cargo.lock has a package without a name or a version");
    must(checksum === null || /^[0-9a-f]{64}$/.test(checksum), "Cargo.lock has an unexpected checksum");
    return { name, version, source, checksum };
  });
}

const idOf = ({ name, version, source, checksum }) => JSON.stringify([name, version, source, checksum]);

/** Each package once, in the order of its name. */
export function unique(all) {
  const found = new Map(all.map((one) => [idOf(one), one]));
  return [...found.values()].sort((a, b) =>
    a.name < b.name ? -1 : a.name > b.name ? 1 : a.version < b.version ? -1 : a.version > b.version ? 1 : 0);
}

/** A source without the part that names a revision. */
const place = (source) => source.replace(/[?#].*$/, "");

/**
 * What `after` has that `before` hasn't. Packages of the repository itself don't count.
 * `moved` marks an updated one that may come from somewhere else now, or has other contents
 * under the same version.
 */
export function changed(before, after) {
  const foreign = (all) => all.filter(({ source }) => source);
  const ids = new Set(foreign(before).map(idOf));
  const still = new Set(foreign(after).map(idOf));
  const names = new Map();
  for (const one of foreign(before)) names.set(one.name, [...names.get(one.name) ?? [], one]);
  const added = [], updated = [];
  for (const one of foreign(after)) {
    if (ids.has(idOf(one))) continue;
    const old = names.get(one.name);
    if (old) {
      const same = old.filter(({ source }) => place(source) === place(one.source));
      // One from another place is gone, so this can be what replaced it.
      const left = old.some((other) => !same.includes(other) && !still.has(idOf(other)));
      updated.push({ ...one, before: old.map(({ version }) => version),
        moved: !same.length || left || same.some(({ version }) => version === one.version) });
    }
    else added.push(one);
  }
  const kept = new Set(foreign(after).map(({ name }) => name));
  return { added, updated, removed: [...names.keys()].filter((name) => !kept.has(name)) };
}
