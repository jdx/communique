<template>
  <div class="cq-tabs">
    <div class="cq-tab-list" role="tablist" aria-label="Quick start workflows">
      <button
        v-for="(tab, idx) in tabs"
        :key="tab.id"
        type="button"
        role="tab"
        :id="`cq-tab-${tab.id}`"
        :aria-selected="active === idx"
        :aria-controls="`cq-panel-${tab.id}`"
        :class="['cq-tab-btn', { active: active === idx }]"
        @click="active = idx"
      >
        {{ tab.label }}
      </button>
    </div>

    <div
      :id="`cq-panel-${current.id}`"
      class="cq-tab-panel"
      role="tabpanel"
      :aria-labelledby="`cq-tab-${current.id}`"
    >
      <p class="cq-tab-summary">{{ current.summary }}</p>
      <pre class="cq-tab-code"><code>{{ current.code }}</code></pre>
      <div class="cq-tab-foot">
        <span class="cq-tab-note">{{ current.note }}</span>
        <a class="cq-tab-link" :href="current.link">{{ current.linkText }} →</a>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";

interface Tab {
  id: string;
  label: string;
  summary: string;
  code: string;
  note: string;
  link: string;
  linkText: string;
}

const tabs: Tab[] = [
  {
    id: "release",
    label: "Release branch",
    summary:
      "Cut a release from the newest commit on main whose checks passed, publish crates and assets with checksum verification, then merge back.",
    code: `# communique.toml
[release]
version = "cargo"
every = "7d"
types = ["feat", "fix"]

# Cut the release branch and open its PR
communique release start --dry-run
communique release start

# After publishing, merge the release PR back
communique release finish --wait`,
    note: "No LLM needed. Also available as GitHub Actions and shared workflows.",
    link: "/guide/release-branches",
    linkText: "Release branches guide",
  },
  {
    id: "changelog",
    label: "PR changelog",
    summary:
      "Require pull requests to explain user-facing impact in a ## Changelog section, edit entries before release, and write CHANGELOG.md.",
    code: `# Check a PR description locally or in CI
communique changelog check description.md --title "feat(cli): add --json"

# Fix a merged PR's entry before release
communique changelog edit 123

# Preview and write CHANGELOG.md
communique changelog preview
communique changelog write 1.5.0`,
    note: "No LLM or API token needed.",
    link: "/guide/changelog",
    linkText: "Changelog entries guide",
  },
  {
    id: "review",
    label: "Malware review",
    summary:
      "Inspect every changed file and every new crates.io dependency's source before a release ships, without running any code.",
    code: `# Preview scope and estimated API cost
communique review v1.5.0 --dry-run

# Write findings privately to a local report (never printed to stdout)
communique review v1.5.0 --output review.md`,
    note: "Uses Claude (API, workload identity federation, or subscription). Integrates with the release site.",
    link: "/guide/review",
    linkText: "Release review guide",
  },
  {
    id: "notes",
    label: "AI release notes",
    summary:
      "Draft editorialized release notes from git history, pull requests, and source context. Review locally or publish straight to GitHub or GitLab.",
    code: `# Save an editable draft, coverage report, and upgrade guide
communique generate v1.5.0 --draft release.json \\
  --review-report review.md --migration-guide upgrade.md

# Preview and publish the reviewed draft without calling the model again
communique publish release.json --dry-run
communique publish release.json`,
    note: "Supports Anthropic (API, WIF, Console, subscription) and OpenAI-compatible models.",
    link: "/guide/release-notes",
    linkText: "AI release notes guide",
  },
];

const active = ref(0);
const current = computed(() => tabs[active.value]);
</script>

<style scoped>
.cq-tabs {
  border-radius: 14px;
  background: var(--vapor-surface);
  border: 1px solid var(--vapor-border);
  overflow: hidden;
}

.cq-tab-list {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  padding: 12px 14px;
  background: rgba(12, 3, 29, 0.72);
  border-bottom: 1px solid rgba(185, 103, 255, 0.18);
}

.cq-tab-btn {
  appearance: none;
  border: 1px solid transparent;
  background: transparent;
  color: var(--vp-c-text-2);
  font-family: "Orbitron", sans-serif;
  font-size: 0.74rem;
  font-weight: 700;
  letter-spacing: 0.04em;
  text-transform: uppercase;
  padding: 8px 12px;
  border-radius: 8px;
  cursor: pointer;
  transition: color 0.18s ease, background-color 0.18s ease, border-color 0.18s ease;
}

.cq-tab-btn:hover {
  color: var(--vp-c-text-1);
  background: rgba(185, 103, 255, 0.12);
}

.cq-tab-btn.active {
  color: #fff;
  background: linear-gradient(135deg, rgba(255, 113, 206, 0.28), rgba(185, 103, 255, 0.28));
  border-color: rgba(255, 113, 206, 0.55);
  box-shadow: 0 0 14px rgba(255, 113, 206, 0.2);
}

.cq-tab-panel {
  padding: 20px 22px 22px;
}

.cq-tab-summary {
  margin: 0 0 14px;
  font-size: 0.94rem;
  line-height: 1.6;
  color: var(--vp-c-text-2);
}

.cq-tab-code {
  margin: 0;
  padding: 16px 18px;
  border-radius: 10px;
  background: var(--vp-code-block-bg);
  border: 1px solid rgba(185, 103, 255, 0.22);
  font-family: var(--vp-font-family-mono);
  font-size: 0.84rem;
  line-height: 1.65;
  color: var(--vp-c-text-1);
  overflow-x: auto;
}

.cq-tab-foot {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  margin-top: 14px;
  font-size: 0.86rem;
}

.cq-tab-note {
  color: var(--vp-c-text-3);
}

.cq-tab-link {
  font-weight: 600;
  color: var(--vapor-cyan);
  text-decoration: none;
}

.cq-tab-link:hover {
  color: var(--vapor-pink);
}
</style>
