export class AuthExpiredError extends Error {
  constructor() {
    super("Your Cloudflare Access session expired. Reloading to sign in again…");
    this.name = "AuthExpiredError";
    this.authExpired = true;
  }
}

async function parseResponse(response) {
  if (response.type === "opaqueredirect" || response.status === 0 || (response.status >= 300 && response.status < 400)) {
    throw new AuthExpiredError();
  }
  const type = response.headers.get("content-type") ?? "";
  if (!type.includes("application/json")) {
    if (response.status === 401 || response.status === 403 || type.includes("text/html")) {
      throw new AuthExpiredError();
    }
    throw Object.assign(new Error(`the site answered ${response.status}`), { status: response.status, refused: response.status < 500 });
  }
  const answer = await response.json().catch(() => {
    if (response.ok) throw new Error("the site's answer could not be read");
    return {};
  });
  if (response.ok) return answer;
  throw Object.assign(
    new Error(answer.error || `the site answered ${response.status}`),
    { status: response.status, refused: response.status < 500, setup: answer.setup },
  );
}

export async function fetchJson(path, { signal } = {}) {
  let response;
  try {
    response = await fetch(path, {
      method: "GET",
      credentials: "same-origin",
      redirect: "manual",
      headers: { accept: "application/json" },
      signal,
    });
  } catch (error) {
    if (error.name === "AbortError") throw error;
    throw new Error("could not reach the site");
  }
  return parseResponse(response);
}

export async function postJson(path, body) {
  let response;
  try {
    response = await fetch(path, {
      method: "POST",
      credentials: "same-origin",
      redirect: "manual",
      headers: { "content-type": "application/json", accept: "application/json" },
      body: JSON.stringify(body),
    });
  } catch {
    throw new Error("could not reach the site");
  }
  return parseResponse(response);
}

/** Run the WebAuthn passkey ceremony and return the server's confirmation outcome. */
export async function confirmWithPasskey(body, onStatus = () => {}) {
  onStatus("Asking the site…");
  const { id, options } = await postJson("/confirm/start", body);
  onStatus("Waiting for your passkey…");
  if (typeof PublicKeyCredential === "undefined" || !PublicKeyCredential.parseRequestOptionsFromJSON) {
    throw new Error("this browser does not support passkey verification");
  }
  const key = await navigator.credentials.get({
    publicKey: PublicKeyCredential.parseRequestOptionsFromJSON(options.publicKey),
  });
  onStatus("Sending confirmation…");
  try {
    return await postJson("/confirm/finish", { id, credential: key.toJSON() });
  } catch (error) {
    if (!error.refused && !error.authExpired) error.unclear = true;
    throw error;
  }
}

export function whyNot(error) {
  if (error?.authExpired) return error.message;
  if (error?.unclear) return "It isn't known whether this worked. Refresh the page to check.";
  if (error?.name === "NotAllowedError") return "No passkey confirmed it. Nothing was changed.";
  const raw = String(error?.message || "something went wrong").replace(/\W*nothing was changed$/i, "");
  return `${raw[0].toUpperCase()}${raw.slice(1)}. Nothing was changed.`;
}
