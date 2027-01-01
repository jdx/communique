import { useMemo } from "preact/hooks";
import { ChevronIcon } from "../icons.jsx";
import { parsePatch, v } from "../utils.js";

const CHANGE_BADGE = {
  added: { label: "added", tone: "ok" },
  changed: { label: "modified", tone: "warn" },
  removed: { label: "removed", tone: "bad" },
};

export function DiffFile({ file, expanded, onToggle }) {
  const lines = useMemo(() => (file.patch ? parsePatch(file.patch) : null), [file.patch]);
  const stats = useMemo(() => {
    if (!lines) return null;
    let added = 0, removed = 0;
    for (const l of lines) {
      if (l.kind === "add") added++;
      else if (l.kind === "del") removed++;
    }
    return { added, removed };
  }, [lines]);

  const badge = CHANGE_BADGE[file.change] ?? { label: file.change, tone: "neutral" };

  if (!lines) {
    return (
      <div class="diff-file diff-file-flat">
        <div class="diff-file-head">
          <span class="mono diff-path">{v(file.path)}</span>
          <span class={`badge badge-${badge.tone}`}>{badge.label}</span>
        </div>
      </div>
    );
  }

  return (
    <div class={`diff-file${expanded ? " expanded" : ""}`}>
      <button type="button" class="diff-file-head diff-file-toggle" onClick={onToggle} aria-expanded={expanded}>
        <span class="diff-file-title">
          <ChevronIcon size={14} open={expanded} />
          <span class="mono diff-path">{v(file.path)}</span>
        </span>
        <span class="diff-file-meta">
          {stats && stats.added > 0 && <span class="diff-stat-add">+{stats.added}</span>}
          {stats && stats.removed > 0 && <span class="diff-stat-del">-{stats.removed}</span>}
          <span class={`badge badge-${badge.tone}`}>{badge.label}</span>
        </span>
      </button>
      {expanded && (
        <div class="diff-body" role="region" aria-label={`Diff for ${v(file.path)}`}>
          <table class="diff-table">
            <tbody>
              {lines.map((line, idx) => (
                <tr key={idx} class={`diff-line diff-${line.kind}`}>
                  <td class="diff-num">{line.oldNum}</td>
                  <td class="diff-num">{line.newNum}</td>
                  <td class="diff-code"><code>{line.text}</code></td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
