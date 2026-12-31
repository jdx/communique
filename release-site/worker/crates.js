// Asks crates.io which run on GitHub published a version.

/** `{ checksum, repository, run }`, or null if it wasn't published by a run on GitHub. */
export async function publishedBy(name, version) {
  const path = [name, version].map(encodeURIComponent).join("/");
  const response = await fetch("https://crates.io/api/v1/crates/" + path, {
    headers: { "user-agent": "communique-release-site" },
    redirect: "manual",
    signal: AbortSignal.timeout(10_000),
  });
  if (response.status !== 200) return null;
  const { version: found } = await response.json();
  const by = found?.trustpub_data;
  if (found?.num !== version || by?.provider !== "github" || typeof by.repository !== "string") return null;
  return { checksum: found.checksum, repository: by.repository, run: Number(by.run_id) };
}
