import { useState } from "preact/hooks";
import { ExternalLinkIcon } from "../icons.jsx";
import { promptFor } from "../prompt.js";
import { GITHUB, canBeginStartingPoint, follow, lightOf, linkToStart, notices, shortSha, v } from "../utils.js";
import { CopyPrompt } from "./CopyPrompt.jsx";
import { Notes } from "./Notes.jsx";

export function RepoName({ name, class: className }) {
  const [owner, ...rest] = v(name).split("/");
  return (
    <span class={className}>
      {rest.length > 0 && <span class="repo-owner">{owner}/</span>}
      <span class="repo-name">{rest.length ? rest.join("/") : owner}</span>
    </span>
  );
}

const Out = ({ href, children }) => (
  <a class="meta-link" href={href} target="_blank" rel="noreferrer">{children}<ExternalLinkIcon size={12} /></a>
);

function Links({ release, navigate }) {
  const { repository, about, found, waits } = release;
  const repo = GITHUB + repository.name;
  const runs = [...new Set(waits.map(({ run }) => run))];
  return (
    <p class="inspector-meta-row">
      <span class="meta-item">Commit <a class="mono link-inline" href={`${repo}/commit/${about.commit}`} target="_blank" rel="noreferrer">{shortSha(about.commit)}</a></span>
      {found?.base && <Out href={`${repo}/compare/${found.base.commit}...${about.commit}`}>Changes since {v(found.base.name)}</Out>}
      {runs.map((run) => <Out key={run} href={`${repo}/actions/runs/${run}`}>{runs.length > 1 ? `Waiting run ${run}` : "Waiting run"}</Out>)}
      {canBeginStartingPoint(release) && (
        <a href={linkToStart(repository.name)} onClick={follow(navigate, linkToStart(repository.name))}>Add a starting point</a>
      )}
    </p>
  );
}

/** One release: its light, the prompt for an agent and the release notes. */
export function ReleaseCard({ release, navigate }) {
  const [promptOpen, setPromptOpen] = useState(false);
  const light = lightOf(release);
  return (
    <div class="release">
      <section class="inspector">
        <header class="inspector-header">
          <div class="inspector-repo-row">
            <h1><RepoName name={release.repository.name} /></h1>
            <span class="version-chip">{v(release.about.name)}</span>
          </div>
          <Links release={release} navigate={navigate} />
        </header>

        <div class="inspector-body">
          {notices(release).map(({ tone, text }) => <p key={text} class={`banner banner-${tone}`}>{text}</p>)}

          <div class={`verdict light-${light.color}`}>
            <span class="lamp" aria-hidden="true" />
            <div>
              <h2>{light.title}</h2>
              {light.text && <p class="verdict-text">{light.text}</p>}
              {light.source && <p class="verdict-source">{light.source}.</p>}
            </div>
          </div>

          <div class="prompt">
            <CopyPrompt release={release} class="btn btn-primary btn-large" label="Copy prompt for your agent" onFail={() => setPromptOpen(true)} />
            <button type="button" class="btn btn-ghost" aria-expanded={promptOpen} onClick={() => setPromptOpen((open) => !open)}>
              {promptOpen ? "Hide prompt" : "Show prompt"}
            </button>
            {promptOpen && <pre class="prompt-text" tabIndex={0}>{promptFor(release)}</pre>}
          </div>
        </div>
      </section>

      <Notes notes={release.notes} />
    </div>
  );
}
