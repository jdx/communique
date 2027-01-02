import { useEffect, useRef, useState } from "preact/hooks";
import { CheckIcon, CopyIcon } from "../icons.jsx";
import { promptFor } from "../prompt.js";

/** Copies the prompt for a release. `onFail` can show it instead, if the browser doesn't allow that. */
export function CopyPrompt({ release, class: className = "btn", label = "Copy prompt", onFail }) {
  const [state, setState] = useState(null);
  const timer = useRef(null);
  useEffect(() => () => clearTimeout(timer.current), []);

  const copy = async () => {
    clearTimeout(timer.current);
    try {
      await navigator.clipboard.writeText(promptFor(release));
      setState("copied");
    } catch {
      setState("failed");
      onFail?.();
    }
    timer.current = setTimeout(() => setState(null), 2500);
  };

  return (
    <button type="button" class={className} onClick={copy}>
      {state === "copied" ? <CheckIcon size={16} /> : <CopyIcon size={16} />}
      <span aria-live="polite">{state === "copied" ? "Copied" : state === "failed" ? "Couldn't copy" : label}</span>
    </button>
  );
}
