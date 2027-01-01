import { many } from "../utils.js";

export function ActionDock({
  mode = "batch", // "batch" | "single"
  selectedReleases,
  hiddenSelectedCount = 0,
  totalCount,
  readyCount,
  most,
  busy,
  status,
  onSelectReady,
  onClearSelection,
  onClearFilter,
  onAction,
}) {
  const count = selectedReleases.length;
  const tooMany = count > most;
  const hasProblem = selectedReleases.some((r) => Boolean(r.problem));
  const missingReview = selectedReleases.filter((r) => r.review?.state !== "done").length;
  const allOver = count > 0 && selectedReleases.every((r) => !r.waits?.length);

  const suffix = mode === "batch" && count > 1 ? ` ${count}` : "";
  const confirmDisabled = busy || count === 0 || tooMany || hasProblem;
  const rejectDisabled = busy || count === 0 || tooMany;

  return (
    <div class="action-dock" role="region" aria-label="Release actions">
      <div class="action-dock-inner">
        <div class="dock-info">
          {status?.text ? (
            <p class={`dock-status${status.bad ? " bad" : ""}`} role="status">{status.text}</p>
          ) : mode === "batch" ? (
            <div class="dock-selection">
              <span class={`dock-count${tooMany ? " bad" : ""}`}>
                {tooMany
                  ? `${count} selected — choose at most ${most}`
                  : `${count} of ${totalCount} selected`}
              </span>
              {hiddenSelectedCount > 0 && (
                <span class="badge badge-warn">
                  {hiddenSelectedCount} hidden by filter
                  {onClearFilter && (
                    <button type="button" class="link-btn" onClick={onClearFilter} disabled={busy}>
                      Show all
                    </button>
                  )}
                </span>
              )}
              {totalCount > 1 && (
                <span class="dock-quick-links">
                  {readyCount > 0 && (
                    <button type="button" class="link-btn" onClick={onSelectReady} disabled={busy}>
                      Select ready ({Math.min(readyCount, most)})
                    </button>
                  )}
                  {count > 0 && (
                    <button type="button" class="link-btn" onClick={onClearSelection} disabled={busy}>
                      Clear
                    </button>
                  )}
                </span>
              )}
            </div>
          ) : (
            <span class="dock-count">
              {allOver
                ? "Confirmation active for 24h"
                : hasProblem
                  ? "This release cannot be confirmed"
                  : missingReview > 0
                    ? "No finished review yet"
                    : "Reviewed and ready to confirm"}
            </span>
          )}
        </div>

        <div class="dock-buttons">
          <button
            type="button"
            class="btn btn-danger-outline"
            disabled={rejectDisabled}
            onClick={() => onAction("reject")}
          >
            {allOver ? "End confirmation" : `Reject${suffix}`}
          </button>

          {!allOver && missingReview > 0 && (
            <button
              type="button"
              class="btn btn-warn"
              disabled={confirmDisabled}
              onClick={() => onAction("confirm-unreviewed")}
            >
              {`Confirm${suffix} without review`}
            </button>
          )}

          {!allOver && missingReview === 0 && (
            <button
              type="button"
              class="btn btn-primary"
              disabled={confirmDisabled}
              onClick={() => onAction("confirm")}
            >
              {`Confirm${suffix}`}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
