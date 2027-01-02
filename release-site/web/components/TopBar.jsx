import { RefreshIcon } from "../icons.jsx";
import { follow } from "../utils.js";

export function TopBar({ route, navigate, backUrl, loading, onRefresh }) {
  const vetted = route.kind === "vetted" || route.kind === "start";
  return (
    <header class="topbar">
      <div class="topbar-inner">
        <a class="brand" href="/" onClick={follow(navigate, "/")}>
          <span class="brand-mark" aria-hidden="true" />
          <span>Releases</span>
        </a>
        <nav class="topbar-nav" aria-label="Primary">
          {backUrl && <a class="nav-link" href={backUrl}>Back</a>}
          <a class={`nav-link${vetted ? " active" : ""}`} href="/vetted" onClick={follow(navigate, "/vetted")}>Vetted versions</a>
          {onRefresh && (
            <button type="button" class="icon-btn" onClick={onRefresh} disabled={loading} title="Refresh" aria-label="Refresh">
              <RefreshIcon size={16} spin={loading} />
            </button>
          )}
        </nav>
      </div>
    </header>
  );
}
