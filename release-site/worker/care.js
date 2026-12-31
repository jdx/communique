// Which changed files deserve a closer look. This goes by names only and rather points out
// too much. It can't know every file that matters, and the page says so.

const WORKFLOW_FOLDERS = new Set([".github", ".buildkite", ".circleci", ".gitlab", ".forgejo"]);
const WORKFLOW_FILES = new Set([
  ".gitlab-ci.yml", "action.yml", "action.yaml", "azure-pipelines.yml", "codeowners", "jenkinsfile",
]);
const RELEASE_WORDS = [
  "release", "publish", "deploy", "packaging", "changeset", "codesign", "notariz", "entitlements",
  "dockerfile", "containerfile", "wrangler",
];
const RELEASE_FILES = new Set([
  ".npmrc", "build.rs", "cliff.toml", "communique.toml", "dist-workspace.toml", "install.sh", "install.ps1",
]);
const DEPENDENCY_FILES = new Set([
  ".gitmodules", ".tool-versions", "bun.lockb", "bunfig.toml", "deno.json", "flake.nix", "gemfile",
  "go.mod", "go.sum", "npm-shrinkwrap.json", "package.json", "package.resolved", "package.swift",
  "pipfile", "pnpm-workspace.yaml", "podfile", "pom.xml", "pyproject.toml", "rust-toolchain",
  "rust-toolchain.toml", "setup.cfg", "setup.py",
]);
const LOCK_WORDS = new Set(["lock", "locked", "lockfile", "pylock"]);
const DATA_FORMATS = new Set(["hcl", "json", "nix", "toml", "txt", "xml", "yaml", "yml"]);

/** `Cargo.lock` and `pnpm-lock.yaml`, but not `clock.rs` or `lock.rs`. */
function isLockFile(name) {
  const words = name.split(/[^\p{L}\p{N}]/u);
  return words.some((word) => LOCK_WORDS.has(word)) &&
    (LOCK_WORDS.has(words.at(-1)) || DATA_FORMATS.has(name.split(".").at(-1)));
}

/** What a file is part of: "workflows", "release" or "dependencies". */
export function care(path) {
  const lower = path.toLowerCase();
  const parts = lower.split("/");
  const name = parts.at(-1);
  const found = [];
  if (parts.some((part) => WORKFLOW_FOLDERS.has(part)) || WORKFLOW_FILES.has(name)) found.push("workflows");
  if (RELEASE_WORDS.some((word) => lower.includes(word)) || RELEASE_FILES.has(name)) found.push("release");
  if (DEPENDENCY_FILES.has(name) || isLockFile(name) || name.startsWith("cargo.") ||
      name.startsWith("requirements") || name.includes("gradle") ||
      /^\.?mise\./.test(name) ||
      parts.slice(0, -1).some((part) => [".cargo", "mise", ".mise", "mise-tasks", ".mise-tasks", "vendor"].includes(part))) {
    found.push("dependencies");
  }
  return found;
}
