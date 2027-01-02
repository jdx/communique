import { lightOf, many, v } from "../utils.js";

/** The buttons that decide about `releases`, with one passkey prompt for all of them. */
export function ActionDock({ releases, most, busy, status, onAction, onClear }) {
  const count = releases.length;
  const tooMany = count > most;
  const unreviewed = releases.some(({ review }) => review?.state !== "done");
  const blocked = releases.some(({ problem }) => problem);
  const over = releases.every(({ waits }) => !waits?.length);
  const green = releases.every((release) => lightOf(release).color === "green");
  const number = count > 1 ? ` ${count}` : "";

  return (
    <div class="action-dock" role="region" aria-label="Decide">
      <div class="action-dock-inner">
        <div class="dock-info">
          {status?.text || tooMany ? (
            <p class={`dock-status${status?.bad || tooMany ? " bad" : ""}`} role="status">{status?.text ?? `Choose at most ${most}`}</p>
          ) : (
            <span class="dock-count">
              {count > 1 ? `${many(count, "release")} selected` : (
                <>{v(releases[0].repository.name)} <span class="mono-pill">{v(releases[0].about.name)}</span></>
              )}
            </span>
          )}
          {onClear && <button type="button" class="link-btn" disabled={busy} onClick={onClear}>Clear selection</button>}
        </div>
        <div class="dock-buttons">
          <button type="button" class="btn btn-danger-outline" disabled={busy || tooMany} onClick={() => onAction("reject")}>
            {over ? "End confirmation" : `Reject${number}`}
          </button>
          {!over && (
            <button
              type="button"
              class={`btn${unreviewed ? " btn-warn" : green ? " btn-primary" : ""}`}
              disabled={busy || tooMany || blocked}
              onClick={() => onAction(unreviewed ? "confirm-unreviewed" : "confirm")}
            >
              {`Confirm${number}${unreviewed ? " without review" : ""}`}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
