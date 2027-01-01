import { AlertTriangleIcon, CheckCircleIcon, XCircleIcon } from "../icons.jsx";
import { many, shortSha, v } from "../utils.js";

const JOB_STATE = {
  approved: { label: "Approved — job continues", tone: "ok" },
  rejected: { label: "Rejected — job refused", tone: "warn" },
  gone: { label: "No longer waiting", tone: "neutral" },
  failed: { label: "GitHub did not answer", tone: "bad" },
};

export function OutcomeView({ action, outcomes, onBack }) {
  const isReject = action === "reject";
  const anyFailed = outcomes.some(({ jobs }) => jobs.some(({ state }) => state === "failed"));

  return (
    <div class="page-narrow">
      <div class="card outcome-card">
        <div class="outcome-head">
          <span class={`outcome-icon tone-${isReject ? "warn" : "ok"}`}>
            {isReject ? <XCircleIcon size={22} /> : <CheckCircleIcon size={22} />}
          </span>
          <div>
            <h1>{isReject ? "Rejected" : "Confirmed"} {many(outcomes.length, "release")}</h1>
            <p class="muted">
              {isReject
                ? "Waiting jobs were refused and any earlier confirmation ended. A repeated job will wait for you again."
                : "Further jobs for these exact commits will proceed automatically for 24 hours. Any other commit waits again."}
            </p>
          </div>
        </div>

        {anyFailed && (
          <div class="banner banner-warn" role="status">
            <AlertTriangleIcon size={16} />
            <div>
              <strong>Your decision is saved.</strong>
              <p>Some jobs could not be answered immediately; the site retries automatically every few minutes.</p>
            </div>
          </div>
        )}

        <ul class="outcome-list">
          {outcomes.map(({ repository, name, commit, jobs }, i) => (
            <li key={i} class="outcome-item">
              <div class="outcome-item-head">
                <span class="outcome-title">{v(repository)} <span class="mono-pill">{v(name)}</span></span>
                <span class="mono muted">{shortSha(commit)}</span>
              </div>
              {jobs.length > 0 ? (
                <ul class="outcome-jobs">
                  {jobs.map(({ run, environment, state, why }, j) => {
                    const meta = JOB_STATE[state] ?? JOB_STATE.failed;
                    return (
                      <li key={j} class="outcome-job">
                        <span class="mono">Run {run}{environment ? ` · ${v(environment)}` : ""}</span>
                        <span class={`badge badge-${meta.tone}`}>
                          {state === "failed" && why ? `${meta.label}: ${v(why)}` : meta.label}
                        </span>
                      </li>
                    );
                  })}
                </ul>
              ) : (
                <p class="muted small">No jobs were waiting right now.</p>
              )}
            </li>
          ))}
        </ul>

        <div class="action-row">
          <button type="button" class="btn btn-primary" onClick={onBack}>Back to release queue</button>
        </div>
      </div>
    </div>
  );
}
