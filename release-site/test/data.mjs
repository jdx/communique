// Made-up repositories. Run 7 publishes release/1.2.3 of example/widget from main.
import { sum } from "./hub.js";
import { M } from "./token.mjs";

export { M };
/** The release, the one before it, another one, and a newer commit of main. */
export const R = "a".repeat(40), LAST = "1".repeat(40), OTHER = "c".repeat(40), M2 = "d".repeat(40);

export const lock = (packages) => "version = 4\n" + Object.entries(packages).map(([name, version]) =>
  `\n[[package]]\nname = "${name}"\nversion = "${version}"\n` + (name.startsWith("widget") ? "" :
    `source = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "${checksum(name, version)}"\n`)).join("");
export const checksum = (name, version) => sum(`${name} ${version}`, 64);

const files = (packages, more = {}) => ({
  "Cargo.lock": lock(packages), "src/main.rs": "fn main() {}\n", ".github/workflows/release.yml": "name: release\n", ...more,
});

export const example = () => ({
  installations: [{ id: 5, login: "Example" }, { id: 6, login: "stranger" }],
  crates: {}, jobs: {}, answers: [],
  repositories: [
    {
      id: 1, installation: 5, name: "example/widget", releases: ["v1.2.2"],
      refs: { "heads/main": M, "heads/release/1.2.3": R, "tags/v1.2.2": { tag: LAST } },
      trees: {
        [LAST]: files({ widget: "1.2.2", alpha: "1.0.0" }),
        [R]: files({ widget: "1.2.3", alpha: "1.1.0" }, { "src/main.rs": "fn main() { run() }\n" }),
        [OTHER]: files({ widget: "1.2.4", alpha: "1.1.0", fresh: "0.1.0" }),
        [M]: files({ widget: "1.2.2", alpha: "1.1.0" }),
        [M2]: files({ widget: "1.2.2", alpha: "1.1.0" }, { ".github/workflows/release.yml": "name: changed\n" }),
      },
      compare: { [`${LAST}...${R}`]: { commits: ["2".repeat(40), R] } },
      pulls: { ["2".repeat(40)]: [{ number: 41, title: "feat: run it" }] },
      runs: [{ id: 7, head_sha: M, environments: ["release"] }],
    },
    {
      id: 2, installation: 5, name: "example/gadget", releases: [], refs: { "heads/main": M },
      trees: { [M]: files({ widget: "0.1.0" }) }, compare: {}, pulls: {}, runs: [],
    },
    {
      id: 3, installation: 6, name: "stranger/thing", releases: [], refs: { "heads/main": M },
      trees: { [M]: {} }, compare: {}, pulls: {}, runs: [{ id: 30, event: "push", head_sha: M, environments: ["release"] }],
    },
  ],
});

export const statement = { commit: R, ref: "refs/heads/release/1.2.3" };
export const review = (change) => ({ kind: "review", commit: R, state: "done", summary: "Read everything.", findings: [],
  packages: [{ name: "alpha", version: "1.1.0", checksum: checksum("alpha", "1.1.0") }], ...change });
