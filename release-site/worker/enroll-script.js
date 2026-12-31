// Makes a passkey for the enroll program. Nothing is sent to the site.
(() => {
  const find = (selector) => document.querySelector(selector);
  const hint = find("#hint"), create = find("#create"), answer = find("#answer textarea"), said = find("#said");
  // A new link in the same tab only changes what comes after the #.
  window.addEventListener("hashchange", () => location.reload());
  const text = new URLSearchParams(location.hash.slice(1)).get("options");
  if (!text) return;
  history.replaceState(null, "", "/enroll");
  let publicKey;
  try {
    publicKey = PublicKeyCredential.parseCreationOptionsFromJSON(JSON.parse(text).publicKey);
  } catch {
    hint.textContent = "This link can't be used. Start again, with a current browser.";
    return;
  }
  hint.textContent = "Go on only if you have just started this in your own terminal.";
  create.disabled = false;
  create.addEventListener("click", async () => {
    create.disabled = true;
    try {
      const key = await navigator.credentials.create({ publicKey });
      answer.value = JSON.stringify(key.toJSON());
      hint.textContent = "The passkey is there.";
      find("#answer").hidden = false;
      find("#copy").focus();
    } catch {
      create.disabled = false;
      hint.textContent = "No passkey was made. Try again, or start again if two minutes are over.";
    }
  });
  find("#copy").addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(answer.value);
      said.textContent = "Copied.";
    } catch {
      answer.select();
      said.textContent = "Copy the selected text.";
    }
  });
})();
