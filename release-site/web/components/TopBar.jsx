import { MoonIcon, RefreshIcon, ShieldKeyIcon, SunIcon } from "../icons.jsx";
import { follow } from "../utils.js";

const PAGES = [
  { path: "/", label: "Queue", kinds: ["queue", "release"] },
  { path: "/vetted", label: "Vetted versions", kinds: ["vetted"] },
  { path: "/vetted/start", label: "Starting point", kinds: ["start"] },
];

export function TopBar({ route, navigate, backUrl, waitingCount, loading, onRefresh, theme, onToggleTheme }) {
  return (
    <header class="topbar">
      <div class="topbar-inner">
        <div class="topbar-left">
          <a class="brand" href="/" aria-label="Releases" onClick={follow(navigate, "/")}>
            <span class="brand-icon"><ShieldKeyIcon size={17} /></span>
            <span class="brand-name">Releases</span>
            {waitingCount > 0 && <span class="count-pill count-pill-live" aria-label={`${waitingCount} waiting`}>{waitingCount}</span>}
          </a>
          <nav class="topbar-nav" aria-label="Primary">
            {PAGES.map(({ path, label, kinds }) => {
              const here = kinds.includes(route.kind);
              return (
                <a key={path} class={`nav-link nav-${kinds[0]}${here ? " active" : ""}`} href={path} aria-current={here ? "page" : undefined} onClick={follow(navigate, path)}>
                  {label}
                </a>
              );
            })}
            {backUrl && <a class="nav-link" href={backUrl}>Back</a>}
          </nav>
        </div>
        <div class="topbar-right">
          {onRefresh && (
            <button type="button" class="icon-btn" onClick={onRefresh} disabled={loading} title="Refresh" aria-label="Refresh">
              <RefreshIcon size={15} spin={loading} />
            </button>
          )}
          <button type="button" class="icon-btn" onClick={onToggleTheme} title="Switch between light and dark" aria-label="Switch between light and dark">
            {theme === "dark" ? <SunIcon size={15} /> : <MoonIcon size={15} />}
          </button>
        </div>
      </div>
    </header>
  );
}
