import { MoonIcon, RefreshIcon, ShieldKeyIcon, SunIcon } from "../icons.jsx";

export function TopBar({
  route,
  navigate,
  backUrl,
  waitingCount,
  polling,
  pollPaused,
  onTogglePoll,
  loading,
  onRefresh,
  theme,
  onToggleTheme,
}) {
  const isQueue = route.kind === "queue" || route.kind === "release";
  const isVetted = route.kind === "vetted";
  const isStart = route.kind === "start";

  const go = (path) => (event) => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return;
    event.preventDefault();
    navigate(path);
  };

  return (
    <header class="topbar">
      <div class="topbar-inner">
        <div class="topbar-left">
          <a class="brand" href="/" onClick={go("/")}>
            <span class="brand-icon"><ShieldKeyIcon size={17} /></span>
            <span>Releases</span>
            {typeof waitingCount === "number" && waitingCount > 0 && (
              <span class="count-pill count-pill-live" aria-label={`${waitingCount} waiting`}>{waitingCount}</span>
            )}
          </a>
          <nav class="topbar-nav" aria-label="Primary">
            <a class={`nav-link${isQueue ? " active" : ""}`} href="/" onClick={go("/")}>Queue</a>
            <a class={`nav-link${isVetted ? " active" : ""}`} href="/vetted" onClick={go("/vetted")}>Vetted versions</a>
            <a class={`nav-link${isStart ? " active" : ""}`} href="/vetted/start" onClick={go("/vetted/start")}>Starting point</a>
            {backUrl && <a class="nav-link nav-external" href={backUrl}>Back</a>}
          </nav>
        </div>

        <div class="topbar-right">
          {polling && (
            <button
              type="button"
              class={`poll-pill${pollPaused ? " paused" : ""}`}
              onClick={onTogglePoll}
              title={pollPaused ? "Auto-refresh paused. Click to resume." : "Auto-refreshing while a review runs. Click to pause."}
            >
              <span class={`pulse-dot${pollPaused ? " paused" : ""}`} aria-hidden="true" />
              <span>{pollPaused ? "Auto-refresh paused" : "Live · review running"}</span>
            </button>
          )}
          {onRefresh && (
            <button
              type="button"
              class="icon-btn"
              onClick={onRefresh}
              disabled={loading}
              title="Refresh from GitHub"
              aria-label="Refresh from GitHub"
            >
              <RefreshIcon size={15} spin={loading} />
            </button>
          )}
          <button
            type="button"
            class="icon-btn"
            onClick={onToggleTheme}
            title={`Theme: ${theme}. Click to switch.`}
            aria-label={`Switch color theme (current: ${theme})`}
          >
            {theme === "dark" ? <SunIcon size={15} /> : <MoonIcon size={15} />}
          </button>
        </div>
      </div>
    </header>
  );
}
