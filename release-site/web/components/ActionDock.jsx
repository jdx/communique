import { lightOf, many } from "../utils.js";

/** The buttons that decide about `releases`, with one passkey prompt for all of them. */
export function ActionDock({ releases, most, busy, status, onAction, onClear }) {
  const count = releases.length;
  const tooMany = count > most;
  const unreviewed = releases.some(({ review }) => review?.state !== "done");
  const blocked = releases.some(({ problem }) => problem);
  const over = releases.every(({ waits }) => !waits?.length);
  const green = releases.every((release) => lightOf(release).color === "green");
  const number = onClear ? ` ${count}` : "";

  return (
    <div class="dock" role="region" aria-label="Decide">
      <div class="dock-inner">
        <p class={`dock-status${status?.bad || tooMany ? " bad" : ""}`} role="status">
          {status?.text ?? (tooMany ? `Choose at most ${most}` : onClear ? `${many(count, "release")} selected` : "")}
        </p>
        {onClear && <button type="button" class="btn btn-ghost" disabled={busy} onClick={onClear}>Clear</button>}
        <button type="button" class="btn btn-danger" disabled={busy || tooMany} onClick={() => onAction("reject")}>
          {over ? "End confirmation" : `Reject${number}`}
        </button>
        {!over && (
          <button
            type="button"
            class={`btn${unreviewed ? " btn-warn" : green ? " btn-strong" : ""}`}
            disabled={busy || tooMany || blocked}
            onClick={() => onAction(unreviewed ? "confirm-unreviewed" : "confirm")}
          >
            {`Confirm${number}${unreviewed ? " without review" : ""}`}
          </button>
        )}
      </div>
    </div>
  );
}
