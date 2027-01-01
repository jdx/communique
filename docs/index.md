---
layout: home
title: Security-first release toolkit
description: Cut release branches, enforce PR changelogs, review changes and dependencies for malware, confirm releases with a passkey, sign macOS binaries, and generate AI release notes.

hero:
  name: communiqué
  text: Cut, review, and confirm releases
  image:
    src: /logo.svg
    alt: communiqué
  tagline: A security-first release toolkit. Isolate release branches, enforce PR changelogs, review diffs and new dependencies for malware, gate publishing behind a passkey, sign macOS binaries, and draft AI release notes — together or one piece at a time.
  actions:
    - theme: brand
      text: Get started
      link: /guide/getting-started
    - theme: alt
      text: Release pipeline
      link: /guide/release-branches
    - theme: alt
      text: GitHub
      link: https://github.com/jdx/communique
---

<div class="cq-home">

<section class="cq-section">
  <div class="cq-section-head">
    <span class="cq-eyebrow">The release pipeline</span>
    <h2>Five isolated stages from PR to published release</h2>
    <p>Every stage has one job, verifies the handoff from the last one, and never hands publishing secrets to code that builds or runs dependencies.</p>
  </div>

  <div class="cq-pipeline">
    <a class="cq-stage" href="/guide/changelog">
      <span class="cq-stage-num">01 · PR</span>
      <span class="cq-stage-title">Changelog</span>
      <span class="cq-stage-cmd">changelog check</span>
      <p class="cq-stage-desc">Pull requests declare user-facing changes and upgrade steps. CI validates them with no LLM.</p>
    </a>
    <a class="cq-stage" href="/guide/release-branches">
      <span class="cq-stage-num">02 · Cut</span>
      <span class="cq-stage-title">Release Branch</span>
      <span class="cq-stage-cmd">release start</span>
      <p class="cq-stage-desc">Cuts <code>release/x.y.z</code> from the newest passing commit on <code>main</code> so later merges don't reset checks.</p>
    </a>
    <a class="cq-stage" href="/guide/review">
      <span class="cq-stage-num">03 · Inspect</span>
      <span class="cq-stage-title">Review &amp; Notes</span>
      <span class="cq-stage-cmd">review · generate</span>
      <p class="cq-stage-desc">AI checks diffs and new crates.io dependencies for malware, and writes editorialized release notes.</p>
    </a>
    <a class="cq-stage" href="/guide/release-site">
      <span class="cq-stage-num">04 · Gate</span>
      <span class="cq-stage-title">Passkey Confirm</span>
      <span class="cq-stage-cmd">release-site</span>
      <p class="cq-stage-desc">Publishing waits until you approve the exact commit, version, and workflow with a passkey on your phone.</p>
    </a>
    <a class="cq-stage" href="/guide/release-branches#publish-it">
      <span class="cq-stage-num">05 · Ship</span>
      <span class="cq-stage-title">Publish &amp; Finish</span>
      <span class="cq-stage-cmd">stage · publish · finish</span>
      <p class="cq-stage-desc">Signs a packslip, verifies asset and crate checksums, publishes crates and the GitHub Release (safely resumable), and merges the branch back.</p>
    </a>
  </div>
</section>

<section class="cq-section">
  <div class="cq-section-head">
    <span class="cq-eyebrow">Modular by design</span>
    <h2>Adopt the whole pipeline or any single piece</h2>
    <p>Each capability works standalone. Changelogs, release branches, macOS signing, and the passkey release site need no AI model at all.</p>
  </div>

  <div class="cq-grid">
    <a class="cq-card" href="/guide/release-branches">
      <div class="cq-card-top">
        <span class="cq-badge">No LLM</span>
      </div>
      <h3>Release Branches &amp; Publishing</h3>
      <p>Cut releases from a fixed passing commit, bump crate or tag versions, stage checksum-verified drafts with a signed packslip, publish crates without running build scripts near secrets, and merge back cleanly.</p>
      <span class="cq-card-link">Release branches &amp; shared workflows →</span>
    </a>

    <a class="cq-card" href="/guide/release-site">
      <div class="cq-card-top">
        <span class="cq-badge">No LLM</span>
      </div>
      <h3>Passkey Release Site</h3>
      <p>A self-hosted Cloudflare Worker that holds GitHub Actions publishing jobs until you confirm with a passkey. Surfaces changed workflows, new dependencies, direct pushes, notes, and malware findings.</p>
      <span class="cq-card-link">Deploy the release site →</span>
    </a>

    <a class="cq-card" href="/guide/review">
      <div class="cq-card-top">
        <span class="cq-badge ai">Claude</span>
      </div>
      <h3>Pre-Release Malware Review</h3>
      <p>Reads every changed file since the last confirmed release — workflows and release scripts first — plus the full source of new crates.io dependencies. Never runs code or leaks findings to public logs.</p>
      <span class="cq-card-link">Run a pre-release review →</span>
    </a>

    <a class="cq-card" href="/guide/changelog">
      <div class="cq-card-top">
        <span class="cq-badge">No LLM</span>
      </div>
      <h3>Structured PR Changelogs</h3>
      <p>Enforce a concise <code>## Changelog</code> section in pull requests, fix entries after merge with files in <code>changes/</code>, track planned removals, and write clean <code>CHANGELOG.md</code> sections.</p>
      <span class="cq-card-link">Set up changelog entries →</span>
    </a>

    <a class="cq-card" href="/guide/release-notes">
      <div class="cq-card-top">
        <span class="cq-badge ai">Claude / OpenAI</span>
      </div>
      <h3>AI Release Notes</h3>
      <p>Turns git history, pull requests, and source code into readable release notes for GitHub Releases, GitLab Releases, or <code>CHANGELOG.md</code>, with editable JSON drafts, coverage reports, and upgrade guides.</p>
      <span class="cq-card-link">Generate release notes →</span>
    </a>

    <a class="cq-card" href="/guide/signing-macos">
      <div class="cq-card-top">
        <span class="cq-badge">No LLM</span>
      </div>
      <h3>macOS Signing &amp; Notarization</h3>
      <p>Sign and notarize macOS binaries inside finished <code>.tar.gz</code> archives in a separate job, keeping Apple certificates and notary keys away from your build and its dependencies.</p>
      <span class="cq-card-link">Sign macOS archives →</span>
    </a>
  </div>
</section>

<section class="cq-section">
  <div class="cq-section-head">
    <span class="cq-eyebrow">Security model</span>
    <h2>Built for supply-chain paranoia</h2>
    <p>Communiqué assumes build scripts, third-party dependencies, and even a stolen repository token shouldn't be able to quietly ship code to your users.</p>
  </div>

  <div class="cq-security">
    <div class="cq-principle">
      <h3>Build scripts never touch publishing secrets</h3>
      <p><code>release-crates</code> compiles and checksums crates in a job with no secrets. <code>release-publish</code> re-packs with <code>--no-verify</code>, checks every SHA-256 digest, and only then requests a crates.io trusted publishing token.</p>
    </div>
    <div class="cq-principle">
      <h3>A passkey stands between CI and users</h3>
      <p>The release site ties every confirmation to the repository, exact commit, version, and workflow commit. Someone with push access or a stolen GitHub token still cannot approve a release.</p>
    </div>
    <div class="cq-principle">
      <h3>Dependencies are read, never executed</h3>
      <p><code>communique review</code> fetches new crates.io tarballs, verifies them against <code>Cargo.lock</code> checksums, checks for hidden Unicode characters, and reports everything it could not read — privately.</p>
    </div>
    <div class="cq-principle">
      <h3>Artifacts are verified end to end</h3>
      <p><code>release stage</code> validates build checksums, signs a <a href="https://packslip.dev">packslip</a>, checks GitHub's own asset digests after upload, and refuses to publish an incomplete or modified draft.</p>
    </div>
  </div>
</section>

<section class="cq-section">
  <div class="cq-section-head">
    <span class="cq-eyebrow">Quick start</span>
    <h2>Install once, start with the piece you need</h2>
    <p>Available via <a href="https://mise.jdx.dev">mise</a>, Cargo, pre-built GitHub binaries, and pinned GitHub Actions.</p>
  </div>

  <div class="cq-install-grid">
    <div class="cq-install-box">
      <h3>Install the CLI</h3>
      <p>Install with mise (recommended) or Cargo:</p>
      <pre><code>mise use communique
# or
cargo install communique</code></pre>
      <p style="margin-top: 14px;">Sync the bundled agent skills (<code>communique</code> and <code>communique-pr</code>) from packslip releases:</p>
      <pre><code>mise use packslip:github.com/jdx/communique
mise skills sync --dir .agents/skills</code></pre>
    </div>

    <QuickStartTabs />
  </div>
</section>

</div>
