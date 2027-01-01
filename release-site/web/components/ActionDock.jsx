import { v } from "../utils.js";

export function ActionDock({
  mode = "batch", // "batch" | "active" | "single" | "none"
  selectedReleases,
  hiddenSelectedCount = 0,
  totalCount,
  readyCount,
  requirePick = false,
  hasInspector = true,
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
              {count === 1 && (
                <span class="dock-target">
                  {v(selectedReleases[0].repository.name)}{" "}
                  <span class="mono-pill">{v(selectedReleases[0].about.name)}</span>
                </span>
              )}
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
                  {readyCount > 1 && (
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
          ) : mode === "active" && count === 1 ? (
            <div class="dock-selection">
              <span class="dock-count">
                {v(selectedReleases[0].repository.name)}{" "}
                <span class="mono-pill">{v(selectedReleases[0].about.name)}</span>
              </span>
              <span class={`dock-note${hasProblem ? " bad" : ""}`}>
                {hasProblem
                  ? "Cannot be confirmed"
                  : missingReview > 0
                    ? "No finished review yet"
                    : "Reviewed and ready"}
              </span>
              {totalCount > 1 && readyCount > 1 && (
                <span class="dock-quick-links">
                  <button type="button" class="link-btn" onClick={onSelectReady} disabled={busy}>
                    Select ready ({Math.min(readyCount, most)})
                  </button>
                </span>
              )}
            </div>
          ) : mode === "none" ? (
            <div class="dock-selection">
              <span class="dock-note">
                {requirePick
                  ? totalCount === 1
                    ? hasInspector
                      ? "Queue updated — select the release to act on it"
                      : "Queue updated — open the release to act on it"
                    : hasInspector
                      ? "Queue updated — select a release or tick checkboxes to act"
                      : "Queue updated — open a release or tick checkboxes to act"
                  : "Open a release to confirm, or tick checkboxes for multiple"}
              </span>
              {readyCount > 1 && (
                <span class="dock-quick-links">
                  <button type="button" class="link-btn" onClick={onSelectReady} disabled={busy}>
                    Select ready ({Math.min(readyCount, most)})
                  </button>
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
