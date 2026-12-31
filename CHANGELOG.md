# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## Changed

- Bumped the default model from `claude-opus-4-7` to `claude-opus-4-8`.

## [1.19.0](https://github.com/jdx/communique/compare/v1.18.2...v1.19.0) - 2026-12-31

### Before you upgrade

- The release site puts a link next to each waiting job on GitHub, in the column "Comment" of "Deployment protection rules". It opens the page where you confirm or reject that release. Deploy the release site again. It needs no new settings or permissions. ([#613](https://github.com/jdx/communique/pull/613))

### Added

- The release site has a page for each repository's starting point, such as `/vetted/start/example/widget`. It says what would be added, and has one button. The page of a waiting release links to it if the repository has no starting point and no confirmed release yet. ([#615](https://github.com/jdx/communique/pull/615))

### Changed

- On the release site, you choose the repository for a starting point in a box that completes any part of its name, instead of a drop-down at the end of the vetted versions. ([#615](https://github.com/jdx/communique/pull/615))
- The pages of the release site open faster if the GitHub App is installed in many repositories, because they no longer wait for the list of all of them each time. ([#615](https://github.com/jdx/communique/pull/615))

## [1.18.2](https://github.com/jdx/communique/compare/v1.18.1...v1.18.2) - 2026-12-31

### Fixed

- The action `release-notes` keeps the notes for 35 days instead of 14, so that a release which waited longer for its confirmation can still be published. ([#612](https://github.com/jdx/communique/pull/612))

## [1.18.1](https://github.com/jdx/communique/compare/v1.18.0...v1.18.1) - 2026-12-31

### Fixed

- The release site opens much faster if the GitHub App is installed in many repositories. It asks GitHub only about those that have released something lately, and no longer about each one. ([#610](https://github.com/jdx/communique/pull/610))

## [1.18.0](https://github.com/jdx/communique/compare/v1.17.0...v1.18.0) - 2026-12-31

### Before you upgrade

- The release site works without the setting `REPORTERS`. Workflows of a repository's default branch can state what they publish and send reports if the GitHub App is installed there and a push, a schedule or the button started them. If your site has no `REPORTERS` and should go on refusing all of them, set it to `{}`. ([#602](https://github.com/jdx/communique/pull/602))
- The release site only takes statements and reports from workflows of the default branch, also if `REPORTERS` lists another branch or a tag. Start the workflow that states the release and sends its review on the default branch, with the release branch as an input. ([#602](https://github.com/jdx/communique/pull/602))
- The release site only shows and counts reports of the run that waits, and no longer those of another run for the same commit. Make the review a job of the workflow that publishes. ([#602](https://github.com/jdx/communique/pull/602))

### Added

- Two shared workflows for projects that only publish crates, `shared-start.yml` and `shared-crates.yml`, replace most of the workflow files for release branches. ([#607](https://github.com/jdx/communique/pull/607))
- `version = "cargo"` in `[release]` also sets the version of a workspace whose crates share it. ([#606](https://github.com/jdx/communique/pull/606))
- `version = "tag"` in `[release]` works out the next version from the last tag, for projects without a crate. `version_files` names files such as `package.json` that have the version too, and `after_version` runs a command afterwards. ([#606](https://github.com/jdx/communique/pull/606))
- `moving_tags` in `[release]` lets tags such as `v5` follow the newest release. ([#606](https://github.com/jdx/communique/pull/606))
- `version = "cargo"` under `[release]` lets `communique release start` choose and set the version of a Rust crate and write its changelog, without a script. ([#603](https://github.com/jdx/communique/pull/603))
- The action `release-commit` finds the commit that a release run publishes, and tells your release site about it. ([#604](https://github.com/jdx/communique/pull/604))
- The action `release-crates` compiles the crates of a release without secrets, and gives out their checksums for `release-publish`. ([#604](https://github.com/jdx/communique/pull/604))
- The action `release-notes` can show the notes on your release site with its new input `site`. ([#604](https://github.com/jdx/communique/pull/604))

### Changed

- The release site accepts notes and reviews from a shared workflow of another repository, if that belongs to an account in `ACCOUNTS` and is called by its full commit. ([#607](https://github.com/jdx/communique/pull/607))

### Fixed

- `release-publish` no longer stops when the runner got a newer Rust after `release-crates` had packed the crates. It installs the same version. ([#606](https://github.com/jdx/communique/pull/606))

## [1.17.0](https://github.com/jdx/communique/compare/v1.16.0...v1.17.0) - 2026-12-31

### Added

- `communique review` lets Claude look for obvious malware in everything that changed since the last release. It writes a report with its findings and with what it couldn't read. ([#594](https://github.com/jdx/communique/pull/594), [#595](https://github.com/jdx/communique/pull/595), [#597](https://github.com/jdx/communique/pull/597))
- `communique changelog write` puts the entries of a new release into `CHANGELOG.md` and deletes the files in `changes/` that it used. ([#593](https://github.com/jdx/communique/pull/593))
- A release site that you can run as a Cloudflare Worker in your own account. GitHub jobs that publish wait until you confirm the release with a passkey, for example on your phone. The guide "Release Site" explains how to set it up. ([#589](https://github.com/jdx/communique/pull/589), [#587](https://github.com/jdx/communique/pull/587), [#588](https://github.com/jdx/communique/pull/588), [#590](https://github.com/jdx/communique/pull/590), [#598](https://github.com/jdx/communique/pull/598))
- `communique changelog edit` corrects the changelog entries of a merged pull request with a file in `changes/`. ([#579](https://github.com/jdx/communique/pull/579))
- Changelog entries can stand in files such as `changes/new-installer.md` instead of the pull request description, for projects that merge without squashing. ([#579](https://github.com/jdx/communique/pull/579))
- Prepare the draft and its packslip with release stage ([#568](https://github.com/jdx/communique/pull/568))
- Publish crates and the draft with release publish ([#567](https://github.com/jdx/communique/pull/567))

### Fixed

- Say plainly what stopped publishing ([#586](https://github.com/jdx/communique/pull/586))
- Never replace a release whose crates are going out ([#577](https://github.com/jdx/communique/pull/577))

## [1.16.0](https://github.com/jdx/communique/compare/v1.15.0...v1.16.0) - 2026-12-31

### Added

- *(release)* sign and notarize macOS programs in finished archives ([#570](https://github.com/jdx/communique/pull/570))
- *(release)* write notes, start publishing and wait for checks in the actions ([#566](https://github.com/jdx/communique/pull/566))
- *(changelog)* preview the changelog of the next release ([#576](https://github.com/jdx/communique/pull/576))
- *(release)* plan a release from communique.toml and compare it with an earlier one ([#574](https://github.com/jdx/communique/pull/574))
- *(changelog)* check changelog entries in pull request descriptions ([#564](https://github.com/jdx/communique/pull/564))

### Fixed

- *(release)* find an unmerged release whose tag is on a later commit ([#572](https://github.com/jdx/communique/pull/572))

### Other

- mail when a docs deploy fails ([#575](https://github.com/jdx/communique/pull/575))
- *(agents)* make .claude/skills a link to .agents/skills ([#563](https://github.com/jdx/communique/pull/563))

## [1.15.0](https://github.com/jdx/communique/compare/v1.14.3...v1.15.0) - 2026-12-31

### Added

- *(generate)* use a Claude subscription and switch at usage limits ([#558](https://github.com/jdx/communique/pull/558))
- *(generate)* use the Claude Console login when no API key is configured ([#556](https://github.com/jdx/communique/pull/556))

### Other

- *(release)* publish the crate without compiling it ([#562](https://github.com/jdx/communique/pull/562))
- *(release)* write the notes with a released communique ([#561](https://github.com/jdx/communique/pull/561))

## [1.14.3](https://github.com/jdx/communique/compare/v1.14.2...v1.14.3) - 2026-12-30

### Other

- *(release)* sign in to Claude without a stored API key ([#557](https://github.com/jdx/communique/pull/557))

## [1.14.2](https://github.com/jdx/communique/compare/v1.14.1...v1.14.2) - 2026-12-30

### Fixed

- *(release)* sign releases on main so that mise can install them ([#554](https://github.com/jdx/communique/pull/554))

## [1.14.1](https://github.com/jdx/communique/compare/v1.14.0...v1.14.1) - 2026-12-30

### Other

- *(release)* release from a branch of its own and merge it back ([#551](https://github.com/jdx/communique/pull/551))
- *(deps)* hold breaking updates for review ([#550](https://github.com/jdx/communique/pull/550))

## [1.4.1](https://github.com/jdx/communique/releases/tag/v1.4.1) - 2026-09-17

## Security

- Update `rustls` to 0.23.45 to address RUSTSEC-2026-0285 ([#338](https://github.com/jdx/communique/pull/338))

## Fixed

- Refresh the generated CLI reference and usage spec, which were left at version 1.3.5 in the v1.4.0 release ([#338](https://github.com/jdx/communique/pull/338))

## [1.3.5](https://github.com/jdx/communique/releases/tag/v1.3.5) - 2026-09-05

## Fixed

- *(ci)* Unbroke release-plz version PRs and packslip uploads by reordering mise setup and setting `GH_REPO` ([#319](https://github.com/jdx/communique/pull/319))

### Other

- *(deps)* Bumped `mr-boxington` to 1.8.1 ([#318](https://github.com/jdx/communique/pull/318))

## [1.3.4](https://github.com/jdx/communique/releases/tag/v1.3.4) - 2026-09-01

## Changed

- Release workflow now fails closed when notarization credentials are missing, preventing signed-but-unnotarized macOS binaries from shipping ([#296](https://github.com/jdx/communique/pull/296))
- Tightened the sponsor message appended to GitHub release notes ([#300](https://github.com/jdx/communique/pull/300))

_Otherwise a maintenance release: CI hardening, `mbx`/`mr-boxington` tooling updates, and dependency bumps (`log` 0.4.34, `usage` 6.6.1, `mise-action` 4.3.0)._

## [1.3.2](https://github.com/jdx/communique/releases/tag/v1.3.2) - 2026-08-22

## Changed

- Replaced clap with the typed `usage-rs` CLI; the CLI, usage spec, and docs are now generated from the same derive metadata, with subcommand-required and unknown-flag-error behavior declared explicitly in the spec ([#265](https://github.com/jdx/communique/pull/265))

## Fixed

- Docs: prevent announcement banner layout shifts, honor the banner `expires` field, and enlarge the mobile dismiss target to 44px ([#266](https://github.com/jdx/communique/pull/266))
- Docs: fix sponsor logo sizing so SVGs without intrinsic dimensions no longer collapse ([#263](https://github.com/jdx/communique/pull/263))

## [1.3.1](https://github.com/jdx/communique/releases/tag/v1.3.1) - 2026-08-10

### Changed

- *(deps)* Update `clap_usage`/`usage-lib` to v5 ([#255](https://github.com/jdx/communique/pull/255), [#254](https://github.com/jdx/communique/pull/254))
- *(deps)* Simplify Cargo version requirements; `Cargo.lock` unchanged ([#256](https://github.com/jdx/communique/pull/256))

## [1.3.0](https://github.com/jdx/communique/releases/tag/v1.3.0) - 2026-07-28

## Added

- *(usage)* Declare what each command does to the world — every command and its state-changing flags now carry a `read`/`write`/`destructive` effect in the usage spec ([#240](https://github.com/jdx/communique/pull/240))

## Changed

- Updated `clx` to v3: no cursor escapes in text or quiet mode, and reflowed frames are cleared after a terminal resize ([#248](https://github.com/jdx/communique/pull/248))

## [1.2.4](https://github.com/jdx/communique/releases/tag/v1.2.4) - 2026-07-26

## Fixed

- *(github)* Keep a draft release's tag when rewriting its notes, so it stays attached to its version instead of becoming `untagged-<hash>` ([#241](https://github.com/jdx/communique/pull/241))

## Changed

- Updated `clx` to v2.1.1 for cleaner progress display (synchronized in-place redraws, no duplicated frames) ([#235](https://github.com/jdx/communique/pull/235))

## [1.2.3](https://github.com/jdx/communique/releases/tag/v1.2.3) - 2026-07-14

### Changed

- *(ci)* Update pinned `actions/setup-node` commit (v6.4.0 → v6.5.0) to fix a Zizmor `ref-version-mismatch` audit failure ([#227](https://github.com/jdx/communique/pull/227))

## [1.2.2](https://github.com/jdx/communique/releases/tag/v1.2.2) - 2026-07-14

## Fixed

- Raise the default per-response token ceiling from 4,096 to 16,384; `--max-tokens` and `[defaults].max_tokens` overrides are unchanged ([#224](https://github.com/jdx/communique/pull/224))
- Reject token-truncated output and stop substituting changelog content for a missing `release_body`, failing with actionable guidance instead of publishing malformed notes ([#223](https://github.com/jdx/communique/pull/223))
- Request and validate only the artifacts each output mode needs, letting concise/changelog-only runs submit just a changelog and tailoring retry guidance accordingly ([#225](https://github.com/jdx/communique/pull/225))

## [1.2.1](https://github.com/jdx/communique/releases/tag/v1.2.1) - 2026-07-07

## Added

- MIT `LICENSE` file at the repo root, matching the `license = "MIT"` already declared in `Cargo.toml` ([#207](https://github.com/jdx/communique/pull/207))
- Vaporwave logo and favicon set for the docs site and README ([#215](https://github.com/jdx/communique/pull/215))

## Changed

- Sponsor references now point at jdx.dev, and `entire.io` is listed as a title sponsor alongside 37signals in the `communique sponsors` command, help text, docs, and the appended release blurb ([#208](https://github.com/jdx/communique/pull/208))
- Improved built-in release-note prompt calibration — important features get short command/config examples, and small releases stay compact instead of being padded ([#218](https://github.com/jdx/communique/pull/218))

## [1.2.0](https://github.com/jdx/communique/releases/tag/v1.2.0) - 2026-06-24

## Added

- Added a `communique sponsors` command that lists the companies sponsoring communique and the jdx.dev open source tools ([#174](https://github.com/jdx/communique/pull/174))

## Changed

- Bumped the built-in Anthropic default model from `claude-opus-4-7` to `claude-opus-4-8` ([#197](https://github.com/jdx/communique/pull/197))

## Fixed

- Updated the locked `quinn-proto` dependency (0.11.14 → 0.11.15) to resolve RustSec advisory RUSTSEC-2026-0185 ([#199](https://github.com/jdx/communique/pull/199))
- Granted `contents: write` to the release asset workflow so prebuilt binaries upload correctly ([#200](https://github.com/jdx/communique/pull/200))

## [1.1.3](https://github.com/jdx/communique/releases/tag/v1.1.3) - 2026-05-06

## Fixed

- Restrict the `read_file` tool to git-tracked paths, blocking reads of `.env`, gitignored secrets, build artifacts, and `.git/` internals ([#133](https://github.com/jdx/communique/pull/133))
- Send `max_completion_tokens` instead of `max_tokens` for OpenAI GPT-5+ and o-series reasoning models, which reject the older parameter ([#148](https://github.com/jdx/communique/pull/148))

## Changed

- Rewrite the README as end-user documentation covering installation, configuration, CHANGELOG/Release publishing, and CI usage ([#131](https://github.com/jdx/communique/pull/131))

## [1.1.2](https://github.com/jdx/communique/releases/tag/v1.1.2) - 2026-04-26

## Fixed

- *(generate)* Place tagged release entries deterministically in `CHANGELOG.md` instead of letting the LLM rewrite the file ([#129](https://github.com/jdx/communique/pull/129))
- *(generate)* Preserve section boundaries so preserved release sections no longer get joined onto the previous bullet (e.g. `...))

## [1.0.4]`) ([#126](https://github.com/jdx/communique/pull/126))

## Added

- *(release)* Publish `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` archives alongside the existing GNU Linux, macOS, and Windows assets ([#127](https://github.com/jdx/communique/pull/127))

## [1.1.1](https://github.com/jdx/communique/releases/tag/v1.1.1) - 2026-04-26

## Fixed

- Reduce repetitive Highlights in generated release notes by tightening the system prompt and tool schema ([#124](https://github.com/jdx/communique/pull/124))
- Dedupe the sponsor blurb in communique's own GitHub releases when the workflow re-runs ([#123](https://github.com/jdx/communique/pull/123))

## [1.1.0](https://github.com/jdx/communique/releases/tag/v1.1.0) - 2026-04-26

## Added

- *(generate)* Support `communique generate HEAD --changelog` as an intentional `[Unreleased]` target — replaces the existing `## [Unreleased]` section in place instead of inserting a literal `## [HEAD]` entry, with prompt/title labels switched to "unreleased" wording and an early guard rejecting `HEAD --github-release`. ([#121](https://github.com/jdx/communique/pull/121)) (@ThomasK33)

## [1.14.0](https://github.com/jdx/communique/compare/v1.13.0...v1.14.0) - 2026-12-30

### Added

- *(release)* merge back only the commit that was tested ([#548](https://github.com/jdx/communique/pull/548))

### Fixed

- *(generate)* keep the full changelog link when the tag doesn't exist yet ([#549](https://github.com/jdx/communique/pull/549))

## [1.13.0](https://github.com/jdx/communique/compare/v1.12.0...v1.13.0) - 2026-12-30

### Added

- *(release)* add the actions release-start and release-finish ([#546](https://github.com/jdx/communique/pull/546))
- *(release)* make releases on their own branch with release start and finish ([#545](https://github.com/jdx/communique/pull/545))

### Other

- *(deps)* update usage to v8 ([#544](https://github.com/jdx/communique/pull/544))
- *(deps)* update xx to v3 ([#543](https://github.com/jdx/communique/pull/543))
- *(deps)* update cargo-jdx dependencies ([#542](https://github.com/jdx/communique/pull/542))
- migrate from miette to jdx-err ([#541](https://github.com/jdx/communique/pull/541))
- update jdx's crates daily ([#540](https://github.com/jdx/communique/pull/540))
- redo update pull requests that get merge conflicts ([#539](https://github.com/jdx/communique/pull/539))
- *(deps)* update jdx/mr-boxington-action to v1.10.2 ([#538](https://github.com/jdx/communique/pull/538))
- *(deps)* upgrade 4 tools (mr-boxington, usage, hk, arbitre) ([#536](https://github.com/jdx/communique/pull/536))
- *(deps)* update docs dependencies ([#537](https://github.com/jdx/communique/pull/537))
- update dependencies with mise instead of Renovate ([#534](https://github.com/jdx/communique/pull/534))

## [1.12.0](https://github.com/jdx/communique/compare/v1.11.0...v1.12.0) - 2026-12-25

### Added

- default to Claude Opus 5.6 ([#529](https://github.com/jdx/communique/pull/529))

### Fixed

- *(tools)* limit repository tools to tracked files and plain refs ([#528](https://github.com/jdx/communique/pull/528))

### Other

- *(deps)* lock file maintenance ([#531](https://github.com/jdx/communique/pull/531))
- *(deps)* update taiki-e/setup-cross-toolchain-action digest to be8cad6 ([#530](https://github.com/jdx/communique/pull/530))
- tell agents to end fix replies with a 👍 request ([#527](https://github.com/jdx/communique/pull/527))
- *(deps)* lock file maintenance ([#526](https://github.com/jdx/communique/pull/526))
- *(deps)* update dependency usage to latest ([#525](https://github.com/jdx/communique/pull/525))
- *(deps)* update github actions ([#524](https://github.com/jdx/communique/pull/524))
- ask for a 👍 instead of a comment on other people's reports ([#523](https://github.com/jdx/communique/pull/523))
- ask for a 👍 instead of a write-up in fix comments ([#522](https://github.com/jdx/communique/pull/522))
- *(deps)* update rust crate usage-rs to v7.7.0 ([#521](https://github.com/jdx/communique/pull/521))
- *(deps)* bump mbx to 2.4.0 ([#520](https://github.com/jdx/communique/pull/520))
- set minimum_release_age = "0s" for arbitre ([#519](https://github.com/jdx/communique/pull/519))
- use the hk arbitre builtin ([#518](https://github.com/jdx/communique/pull/518))
- replace jactionlint with arbitre ([#516](https://github.com/jdx/communique/pull/516))
- *(deps)* update rust crate usage-rs to v7.6.1 ([#517](https://github.com/jdx/communique/pull/517))
- *(deps)* lock file maintenance ([#515](https://github.com/jdx/communique/pull/515))
- *(deps)* update rust crate clx to v3.0.7 ([#514](https://github.com/jdx/communique/pull/514))
- *(deps)* update github actions ([#512](https://github.com/jdx/communique/pull/512))
- *(deps)* lock file maintenance ([#513](https://github.com/jdx/communique/pull/513))
- *(deps)* update dependency hk to latest ([#511](https://github.com/jdx/communique/pull/511))
- check daily for a week-old release to follow ([#510](https://github.com/jdx/communique/pull/510))
- *(deps)* bump mbx to 2.2.0 ([#509](https://github.com/jdx/communique/pull/509))
- *(deps)* bump mbx to 2.1.0 ([#508](https://github.com/jdx/communique/pull/508))
- *(deps)* update rust crate xx to v2.7.1 ([#507](https://github.com/jdx/communique/pull/507))
- *(ci)* update mbx action to v1.10.0 so empty cache volumes restore from the GitHub cache ([#505](https://github.com/jdx/communique/pull/505))
- *(deps)* update release-plz/action action to v0.5.149 ([#506](https://github.com/jdx/communique/pull/506))
- *(deps)* lock file maintenance ([#504](https://github.com/jdx/communique/pull/504))
- *(deps)* update mise tools to latest ([#503](https://github.com/jdx/communique/pull/503))
- *(deps)* update github actions ([#502](https://github.com/jdx/communique/pull/502))
- *(deps)* update dependency vue to v3.5.47 ([#501](https://github.com/jdx/communique/pull/501))

## [1.11.0](https://github.com/jdx/communique/compare/v1.10.0...v1.11.0) - 2026-12-07

### Added

- *(openai)* allow selecting the Responses API for custom base URLs ([#484](https://github.com/jdx/communique/pull/484))

### Fixed

- *(ci)* install cargo-audit via mise so CI stops failing on a stale action pin ([#488](https://github.com/jdx/communique/pull/488))
- *(generate)* stop writing empty notes when a shallow clone hides the previous tag ([#482](https://github.com/jdx/communique/pull/482))

### Other

- *(deps)* update rust crate xx to v2.7.0 ([#497](https://github.com/jdx/communique/pull/497))
- cache builds with the mbx action instead of rust-cache ([#496](https://github.com/jdx/communique/pull/496))
- *(deps)* bump mbx to 2.0.0 ([#495](https://github.com/jdx/communique/pull/495))
- link discussions on push to main so merged pull requests update them again ([#493](https://github.com/jdx/communique/pull/493))
- *(deps)* lock file maintenance ([#494](https://github.com/jdx/communique/pull/494))
- *(release)* publish the crate with crates.io trusted publishing ([#492](https://github.com/jdx/communique/pull/492))
- *(deps)* lock file maintenance ([#491](https://github.com/jdx/communique/pull/491))
- *(deps)* update github actions ([#490](https://github.com/jdx/communique/pull/490))
- *(deps)* update dependency vue to v3.5.46 ([#489](https://github.com/jdx/communique/pull/489))
- *(deps)* update rust crate usage-rs to v7.5.0 ([#487](https://github.com/jdx/communique/pull/487))
- *(deps)* update rust crate clx to v3.0.6 ([#486](https://github.com/jdx/communique/pull/486))
- load hk config from hk: modules and bump hk to 2.15.0 ([#485](https://github.com/jdx/communique/pull/485))
- *(deps)* update rust crate xx to v2.6.4 ([#468](https://github.com/jdx/communique/pull/468))

### Security

- *(deps)* update serde_json to fix two RustSec advisories ([#498](https://github.com/jdx/communique/pull/498))

## [1.10.0](https://github.com/jdx/communique/compare/v1.9.0...v1.10.0) - 2026-11-28

### Added

- *(generate)* put pull request descriptions in the first prompt ([#479](https://github.com/jdx/communique/pull/479))
- support GitLab.com and self-managed GitLab releases ([#475](https://github.com/jdx/communique/pull/475))

### Fixed

- *(links)* stop reporting example URLs in release notes as broken links ([#477](https://github.com/jdx/communique/pull/477))

### Other

- *(links)* check links concurrently and skip the release's own pull requests ([#478](https://github.com/jdx/communique/pull/478))
- add GitHub Actions workflow lockfile
- set up Entire graph, brain and search for agents ([#476](https://github.com/jdx/communique/pull/476))
- fix beta clippy lints ([#474](https://github.com/jdx/communique/pull/474))
- add caller concurrency to link-discussions
- use jdx/workflows link-discussions
- *(deps)* update jdx/renovate-config workflows to v1.2.1
- *(deps)* update jdx/mise-action action to v5.2.10 ([#469](https://github.com/jdx/communique/pull/469))
- *(deps)* lock file maintenance ([#472](https://github.com/jdx/communique/pull/472))
- *(deps)* lock file maintenance ([#471](https://github.com/jdx/communique/pull/471))

## [1.9.0](https://github.com/jdx/communique/compare/v1.8.0...v1.9.0) - 2026-11-21

### Added

- *(anthropic)* authenticate with workload identity federation instead of an API key ([#458](https://github.com/jdx/communique/pull/458))

### Fixed

- *(openai)* use the Responses API so current OpenAI models can call tools ([#459](https://github.com/jdx/communique/pull/459))

### Other

- *(deps)* lock file maintenance ([#466](https://github.com/jdx/communique/pull/466))
- *(deps)* update jdx/mise-action action to v5.2.8 ([#465](https://github.com/jdx/communique/pull/465))
- *(deps)* lock file maintenance ([#464](https://github.com/jdx/communique/pull/464))
- *(deps)* update github actions ([#462](https://github.com/jdx/communique/pull/462))
- *(deps)* update rust crate usage-rs to v7.4.0 ([#456](https://github.com/jdx/communique/pull/456))
- *(ci)* migrate lock workflows to GitHub App client IDs ([#454](https://github.com/jdx/communique/pull/454))
- *(deps)* lock file maintenance ([#453](https://github.com/jdx/communique/pull/453))
- count a passing earlier attempt of a rerun docs run ([#452](https://github.com/jdx/communique/pull/452))
- track docs-failure emails for each docs workflow ([#451](https://github.com/jdx/communique/pull/451))
- keep a skipped completion from dropping a pending docs-failure email ([#450](https://github.com/jdx/communique/pull/450))
- count a docs failure as reported only once its email was sent ([#449](https://github.com/jdx/communique/pull/449))
- email when the docs build fails on the default branch ([#447](https://github.com/jdx/communique/pull/447))
- *(deps)* lock file maintenance ([#448](https://github.com/jdx/communique/pull/448))
- *(deps)* update dependency vue to v3.5.45 ([#446](https://github.com/jdx/communique/pull/446))
- *(deps)* lock file maintenance ([#445](https://github.com/jdx/communique/pull/445))
- *(deps)* update github actions ([#443](https://github.com/jdx/communique/pull/443))
- only accept bug reports from real use
- *(deps)* update rust crate usage-rs to v7.3.0 ([#442](https://github.com/jdx/communique/pull/442))
- *(deps)* lock file maintenance ([#441](https://github.com/jdx/communique/pull/441))
- *(deps)* update apple-actions/import-codesign-certs action to v7.2.0 ([#440](https://github.com/jdx/communique/pull/440))
- *(deps)* lock file maintenance ([#439](https://github.com/jdx/communique/pull/439))
- *(deps)* lock file maintenance ([#438](https://github.com/jdx/communique/pull/438))
- *(deps)* update github actions ([#436](https://github.com/jdx/communique/pull/436))
- *(deps)* update rust crate usage-rs to v7.2.0 ([#435](https://github.com/jdx/communique/pull/435))
- release weekly instead of daily ([#434](https://github.com/jdx/communique/pull/434))
- *(deps)* update rust crate usage-rs to v7.1.5 ([#433](https://github.com/jdx/communique/pull/433))
- add Entire's StopFailure hook for Claude Code ([#432](https://github.com/jdx/communique/pull/432))
- *(deps)* update rust crate usage-rs to v7.1.4 ([#431](https://github.com/jdx/communique/pull/431))
- *(deps)* update jdx/packslip action to v1.11.0 ([#430](https://github.com/jdx/communique/pull/430))
- *(deps)* lock file maintenance ([#429](https://github.com/jdx/communique/pull/429))
- *(deps)* lock file maintenance ([#428](https://github.com/jdx/communique/pull/428))
- *(deps)* lock file maintenance ([#427](https://github.com/jdx/communique/pull/427))

## [1.8.0](https://github.com/jdx/communique/compare/v1.7.0...v1.8.0) - 2026-10-29

### Added

- *(openai)* support custom request headers ([#419](https://github.com/jdx/communique/pull/419))

### Other

- *(deps)* lock file maintenance ([#425](https://github.com/jdx/communique/pull/425))
- *(deps)* update dependency node to v26 ([#424](https://github.com/jdx/communique/pull/424))
- *(deps)* update github actions ([#422](https://github.com/jdx/communique/pull/422))
- *(deps)* update rust crate usage-rs to v7.1.3 ([#421](https://github.com/jdx/communique/pull/421))

## [1.7.0](https://github.com/jdx/communique/compare/v1.6.2...v1.7.0) - 2026-10-26

### Added

- support OPENAI_BASE_URL for custom endpoints ([#418](https://github.com/jdx/communique/pull/418))

### Other

- *(deps)* update rust crate usage-rs to v7.1.2 ([#417](https://github.com/jdx/communique/pull/417))
- *(deps)* update rust crate clx to v3.0.5 ([#416](https://github.com/jdx/communique/pull/416))
- *(deps)* lock file maintenance ([#415](https://github.com/jdx/communique/pull/415))
- *(deps)* update jdx/packslip action to v1.8.0 ([#414](https://github.com/jdx/communique/pull/414))
- *(deps)* lock file maintenance ([#413](https://github.com/jdx/communique/pull/413))
- *(deps)* update rust crate usage-rs to v7.1.1 ([#412](https://github.com/jdx/communique/pull/412))
- *(deps)* lock file maintenance ([#410](https://github.com/jdx/communique/pull/410))
- *(deps)* update jdx/workflows action to v1.2.1 ([#409](https://github.com/jdx/communique/pull/409))
- *(deps)* update hk, mr-boxington in mise.lock ([#408](https://github.com/jdx/communique/pull/408))

## [1.6.2](https://github.com/jdx/communique/compare/v1.6.1...v1.6.2) - 2026-10-20

### Fixed

- *(deps)* update webpki-root-certs and rustls-webpki for eMudhra CA revocation ([#406](https://github.com/jdx/communique/pull/406))

### Other

- *(deps)* update mise tools to latest ([#403](https://github.com/jdx/communique/pull/403))
- *(deps)* update dependency vue to v3.5.44 ([#402](https://github.com/jdx/communique/pull/402))
- *(deps)* update rust crate usage-rs to v7.1.0 ([#405](https://github.com/jdx/communique/pull/405))
- *(deps)* update github actions ([#404](https://github.com/jdx/communique/pull/404))

## [1.6.1](https://github.com/jdx/communique/compare/v1.6.0...v1.6.1) - 2026-10-19

### Fixed

- *(docs)* make sponsor logos visible in light mode ([#399](https://github.com/jdx/communique/pull/399))

### Other

- *(deps)* lock file maintenance ([#400](https://github.com/jdx/communique/pull/400))
- *(deps)* update rust crate usage-rs to v7.0.2 ([#398](https://github.com/jdx/communique/pull/398))
- *(deps)* update rust crate xx to v2.6.3 ([#397](https://github.com/jdx/communique/pull/397))
- *(release)* shorten minimum release age to 2 days
- *(deps)* update rust crate usage-rs to v7.0.1 ([#396](https://github.com/jdx/communique/pull/396))
- *(deps)* update rustls to 0.23.46 ([#395](https://github.com/jdx/communique/pull/395))
- stop restoring caches in release jobs ([#394](https://github.com/jdx/communique/pull/394))
- *(deps)* update actions/checkout action to v7 ([#393](https://github.com/jdx/communique/pull/393))
- *(deps)* update github actions ([#392](https://github.com/jdx/communique/pull/392))
- *(deps)* update dependency hk to latest ([#391](https://github.com/jdx/communique/pull/391))
- *(deps)* lock file maintenance ([#390](https://github.com/jdx/communique/pull/390))

## [1.6.0](https://github.com/jdx/communique/compare/v1.5.1...v1.6.0) - 2026-10-10

### Added

- *(generate)* credit commit authors and co-authors in release notes ([#388](https://github.com/jdx/communique/pull/388))

### Other

- *(ci)* switch to jactionlint v2 and drop zizmor ([#387](https://github.com/jdx/communique/pull/387))

## [1.5.1](https://github.com/jdx/communique/compare/v1.5.0...v1.5.1) - 2026-10-09

### Fixed

- *(deps)* update rust crate usage-rs to v7 ([#384](https://github.com/jdx/communique/pull/384))

### Other

- require zizmor in final ([#385](https://github.com/jdx/communique/pull/385))
- add shared release fix notifications ([#382](https://github.com/jdx/communique/pull/382))
- *(ci)* lint workflows with jactionlint ([#381](https://github.com/jdx/communique/pull/381))
- label release PRs with release ([#380](https://github.com/jdx/communique/pull/380))
- *(deps)* update rust crate clx to v3.0.4 ([#379](https://github.com/jdx/communique/pull/379))
- *(deps)* update rust crate usage-rs to v6.12.1 ([#378](https://github.com/jdx/communique/pull/378))
- *(deps)* update jdx/renovate-config action to v1.0.2 ([#377](https://github.com/jdx/communique/pull/377))
- *(deps)* update dependency usage to latest ([#376](https://github.com/jdx/communique/pull/376))
- *(deps)* lock file maintenance ([#375](https://github.com/jdx/communique/pull/375))
- limit each contributor to one open draft PR ([#374](https://github.com/jdx/communique/pull/374))

## [1.5.0](https://github.com/jdx/communique/compare/v1.4.2...v1.5.0) - 2026-09-29

### Added

- *(anthropic)* cache the prompt prefix across agent turns to cut input costs ([#371](https://github.com/jdx/communique/pull/371))
- publish a release-notes agent skill through packslip ([#365](https://github.com/jdx/communique/pull/365))

### Other

- *(deps)* update mise tools to latest ([#370](https://github.com/jdx/communique/pull/370))
- *(deps)* update github actions ([#369](https://github.com/jdx/communique/pull/369))
- *(deps)* update dependency vue to v3.5.43 ([#368](https://github.com/jdx/communique/pull/368))
- *(deps)* update mise-action to v5 ([#367](https://github.com/jdx/communique/pull/367))
- *(entire)* restore lower-cost trail findings
- *(deps)* update rust crate usage-rs to v6.12.0 ([#366](https://github.com/jdx/communique/pull/366))
- *(entire)* commit claude session hooks
- *(entire)* store checkpoints in a private repository
- *(deps)* update jdx/packslip action to v1.4.0 ([#364](https://github.com/jdx/communique/pull/364))
- accept pull request titles whose description starts with an acronym
- float jdx tools on latest without a release-age delay ([#363](https://github.com/jdx/communique/pull/363))
- *(deps)* upgrade mise.lock to lockfile format v2

## [1.4.2](https://github.com/jdx/communique/compare/v1.4.1...v1.4.2) - 2026-09-23

### Fixed

- reduce release note costs and default to Opus 5.5 ([#361](https://github.com/jdx/communique/pull/361))

### Other

- *(deps)* pin jdx/renovate-config workflows to v1.0.0
- *(deps)* bump jdx/renovate-config workflows to 5b46432
- *(deps)* update rust crate usage-rs to v6.11.1 ([#359](https://github.com/jdx/communique/pull/359))
- *(deps)* bump jdx/renovate-config workflows to aa49efc ([#358](https://github.com/jdx/communique/pull/358))
- explain release-note generation and review on the homepage ([#357](https://github.com/jdx/communique/pull/357))
- *(ci)* repin renovate-config reusable workflows to current main ([#356](https://github.com/jdx/communique/pull/356))
- *(deps)* update jdx/packslip action to v1.2.0 ([#354](https://github.com/jdx/communique/pull/354))
- *(deps)* update dependency usage to v6.11.0 ([#353](https://github.com/jdx/communique/pull/353))
- *(deps)* update zizmorcore/zizmor-action action to v0.6.4 ([#352](https://github.com/jdx/communique/pull/352))
- *(deps)* update release-plz/action action to v0.5.137 ([#351](https://github.com/jdx/communique/pull/351))
- add a final gate job matching jdx's other repositories ([#355](https://github.com/jdx/communique/pull/355))
- *(ci)* comment on a discussion when the PR implementing it merges ([#350](https://github.com/jdx/communique/pull/350))
- re-pin renovate-config reusable workflows to current main
- *(deps)* install the locked hk 2.0.1 instead of the stale 1.58.1 binary ([#348](https://github.com/jdx/communique/pull/348))
- drop the codecov coverage job ([#349](https://github.com/jdx/communique/pull/349))
- *(deps)* bump mr-boxington to 1.14.0 and drop the mbx fallback docs ([#347](https://github.com/jdx/communique/pull/347))

## [1.4.0](https://github.com/jdx/communique/compare/v1.3.5...v1.4.0) - 2026-09-11

### Added

- add reviewable drafts and scoped release notes ([#335](https://github.com/jdx/communique/pull/335))
- use Claude Fable 5.1 by default ([#332](https://github.com/jdx/communique/pull/332))
- *(cli)* publish native completions in packslip ([#325](https://github.com/jdx/communique/pull/325))

### Fixed

- keep release notes concise and avoid copying reference boilerplate ([#334](https://github.com/jdx/communique/pull/334))
- preserve Anthropic thinking blocks in tool loops ([#333](https://github.com/jdx/communique/pull/333))

### Other

- *(deps)* update dependency usage to v6.8.0 ([#329](https://github.com/jdx/communique/pull/329))
- write PR titles and descriptions for release notes ([#331](https://github.com/jdx/communique/pull/331))
- *(deps)* update zizmorcore/zizmor-action action to v0.6.3 ([#328](https://github.com/jdx/communique/pull/328))
- *(deps)* update actions/deploy-pages action to v5 ([#330](https://github.com/jdx/communique/pull/330))
- *(deps)* lock file maintenance ([#327](https://github.com/jdx/communique/pull/327))
- *(deps)* bump mr-boxington to 1.8.3 ([#326](https://github.com/jdx/communique/pull/326))
- *(ci)* bump packslip to v1.1.1 ([#324](https://github.com/jdx/communique/pull/324))
- *(release)* bump packslip action to v1.0.0 ([#323](https://github.com/jdx/communique/pull/323))
- enforce conventional commits

## [1.3.3](https://github.com/jdx/communique/compare/v1.3.2...v1.3.3) - 2026-08-26

### Fixed

- *(ci)* preserve clippy warning failures ([#280](https://github.com/jdx/communique/pull/280))
- update mbx to 0.4.0 ([#275](https://github.com/jdx/communique/pull/275))
- use direct mbx command syntax ([#273](https://github.com/jdx/communique/pull/273))

### Other

- notarize the macOS release binary ([#285](https://github.com/jdx/communique/pull/285))
- seed mbx cache for fork PRs ([#284](https://github.com/jdx/communique/pull/284))
- add sponsor logos to readme ([#278](https://github.com/jdx/communique/pull/278))
- *(deps)* update jdx/mise-action action to v4.2.5 ([#274](https://github.com/jdx/communique/pull/274))
- disable caches in release workflows ([#277](https://github.com/jdx/communique/pull/277))
- *(sponsors)* replace 37signals with omacom foundation ([#276](https://github.com/jdx/communique/pull/276))
- *(ci)* adopt mbx for Rust builds ([#272](https://github.com/jdx/communique/pull/272))
- *(deps)* bump usage to 6.4.0 ([#271](https://github.com/jdx/communique/pull/271))
- generate release notes before publishing ([#270](https://github.com/jdx/communique/pull/270))
- manage usage cli with mise ([#269](https://github.com/jdx/communique/pull/269))

### Security

- *(ci)* avoid inheriting workflow secrets ([#283](https://github.com/jdx/communique/pull/283))
- *(ci)* isolate mbx OIDC permissions ([#282](https://github.com/jdx/communique/pull/282))
- *(ci)* restrict trusted mbx runs to jdx ([#281](https://github.com/jdx/communique/pull/281))
- *(ci)* route dependabot through fork-safe path ([#279](https://github.com/jdx/communique/pull/279))

## [1.0.4](https://github.com/jdx/communique/releases/tag/v1.0.4) - 2026-04-24

## Fixed

- **agent**: salvage partial `submit_release_notes` calls and surface better diagnostics instead of hard-failing after 3 malformed attempts ([#120](https://github.com/jdx/communique/pull/120))
- **docs**: stack the announcement banner and pin the close button to the top-right on mobile viewports ([#119](https://github.com/jdx/communique/pull/119))

## [1.0.3](https://github.com/jdx/communique/compare/v1.0.2...v1.0.3) - 2026-04-23

### Fixed

- *(prompt)* truncate recent release bodies on UTF-8 char boundary ([#113](https://github.com/jdx/communique/pull/113))

### Other

- keep banner height in sync via ResizeObserver ([#112](https://github.com/jdx/communique/pull/112))
- banner cache + fallback color tweaks ([#111](https://github.com/jdx/communique/pull/111))
- polish banner + add en.dev footer ([#110](https://github.com/jdx/communique/pull/110))
- add cross-site announcement banner ([#109](https://github.com/jdx/communique/pull/109))
- *(release)* append en.dev sponsor blurb to release notes ([#106](https://github.com/jdx/communique/pull/106))

## [1.0.2](https://github.com/jdx/communique/releases/tag/v1.0.2) - 2026-04-21

## Fixed

- Retry malformed `submit_release_notes` tool calls instead of aborting the run, with a cap of 3 attempts ([#105](https://github.com/jdx/communique/pull/105))

## [1.0.1](https://github.com/jdx/communique/releases/tag/v1.0.1) - 2026-04-20

## Changed

- Bumped the default model from `claude-opus-4-6` to `claude-opus-4-7` ([#101](https://github.com/jdx/communique/pull/101))

## [1.0.0](https://github.com/jdx/communique/compare/v0.1.9...v1.0.0) - 2026-04-19

### Changed

- Updated `clx` dependency to v2 ([#98](https://github.com/jdx/communique/pull/98))
- Updated `toml` dependency from 0.8 → 1.0 ([#65](https://github.com/jdx/communique/pull/65), [#90](https://github.com/jdx/communique/pull/90))
- Refreshed lockfile to resolve `cargo audit` findings for patched transitive dependencies ([#100](https://github.com/jdx/communique/pull/100))

## [0.1.9](https://github.com/jdx/communique/compare/v0.1.8...v0.1.9) - 2026-03-02

### Fixed

- *(deps)* update rust crate strum to 0.28.0 ([#62](https://github.com/jdx/communique/pull/62))
- *(deps)* update rust crate reqwest to 0.13 ([#57](https://github.com/jdx/communique/pull/57))
- normalize release title to "vX.Y.Z: description" format ([#55](https://github.com/jdx/communique/pull/55))

### Other

- *(deps)* lock file maintenance ([#63](https://github.com/jdx/communique/pull/63))
- *(deps)* update dependency vue to v3.5.29 ([#61](https://github.com/jdx/communique/pull/61))
- *(deps)* lock file maintenance ([#60](https://github.com/jdx/communique/pull/60))
- *(deps)* update rust crate clap to v4.5.60 ([#59](https://github.com/jdx/communique/pull/59))
- *(deps)* pin dependencies ([#58](https://github.com/jdx/communique/pull/58))
- *(deps)* update rust crate futures-util to v0.3.32 ([#56](https://github.com/jdx/communique/pull/56))
- run render and lint-fix when creating release PR ([#53](https://github.com/jdx/communique/pull/53))

## [0.1.8](https://github.com/jdx/communique/releases/tag/v0.1.8) - 2026-02-18

### Added

- Extracted communique into a separate `enhance-release` CI job that runs after publish, making it independently re-runnable and removing `continue-on-error` so failures are visible ([#51](https://github.com/jdx/communique/pull/51))

### Fixed

- Propagated errors from the list releases API call in the `get_release_by_tag` fallback instead of silently swallowing them, fixing misleading "No GitHub release found" messages ([#49](https://github.com/jdx/communique/pull/49))

## [0.1.7](https://github.com/jdx/communique/compare/v0.1.6...v0.1.7) - 2026-02-17

### Other

- Fix draft release tag fix failing due to API eventual consistency ([#47](https://github.com/jdx/communique/pull/47))

## [0.1.6](https://github.com/jdx/communique/releases/tag/v0.1.6) - 2026-02-12

### Fixed
- Fixed draft release tags getting an `untagged-*` placeholder, which prevented pre-built binaries from being uploaded to GitHub releases ([#45](https://github.com/jdx/communique/pull/45))

## [0.1.5](https://github.com/jdx/communique/releases/tag/v0.1.5) - 2026-02-12

### Changed
- Regenerated CLI documentation to reflect flags and options added in prior releases ([#43](https://github.com/jdx/communique/pull/43))

## [0.1.4](https://github.com/jdx/communique/releases/tag/v0.1.4) - 2026-02-12

### Changed
- Increased retry resilience for transient API failures — retries now use 10 attempts with a 1s initial delay and 60s max backoff (up from 5 attempts / 500ms / 30s), improving reliability during API outages ([#41](https://github.com/jdx/communique/pull/41))

### Fixed
- Fixed double tag prefix in release PR titles where both the workflow and generate logic prepended the tag ([#41](https://github.com/jdx/communique/pull/41))

## [0.1.3](https://github.com/jdx/communique/releases/tag/v0.1.3) - 2026-02-12

### Fixed
- Fix draft release lookup — `get_release_by_tag` now falls back to listing releases when the `/releases/tags` endpoint returns 404, since that endpoint doesn't return draft releases ([f201231](https://github.com/jdx/communique/commit/f2012318af310105f0a2517b2c6ad03ce684f176))
- Fix double tag prefix in PR titles where the workflow and `generate.rs` both prepended the tag, resulting in `v0.1.3: v0.1.3: ...` ([#39](https://github.com/jdx/communique/pull/39))

### Changed
- Updated GitHub Actions documentation to show `--changelog` usage, the required `git fetch --tags` step, and simplified workflow examples ([f201231](https://github.com/jdx/communique/commit/f2012318af310105f0a2517b2c6ad03ce684f176))

### Removed
- macOS x86_64 pre-built binaries are no longer published; only aarch64 (Apple Silicon) binaries are provided for macOS ([2861482](https://github.com/jdx/communique/commit/28614828b1561ae198943e9f290b4c27be4c8a38))

## [0.1.2](https://github.com/jdx/communique/compare/v0.1.1...v0.1.2) - 2026-02-12

### Other

- Prefix release titles with tag and use draft releases

## [0.1.1](https://github.com/jdx/communique/compare/v0.1.0...v0.1.1) - 2026-02-12

## Added
- Multi-model LLM support with OpenAI-compatible provider — use GPT-4, Groq, Together, Ollama, or any OpenAI-compatible API via `--provider` and `--base-url` flags
- `--dry-run` (`-n`) flag to preview release notes without updating GitHub or verifying links
- `--verbose` (`-v`) and `--quiet` (`-q`) flags for controlling output verbosity
- `--config` (`-c`) flag to specify a custom config file path
- `--output` (`-o`) flag to write output to a file instead of stdout
- Link verification: generated release notes are checked for broken URLs (404s), and the LLM is asked to fix them before finalizing
- Emoji toggle via `emoji` config option (default: true) to suppress emoji in output
- Automatic retry with exponential backoff for transient API failures (429, 500, 502, 503, 529) with Retry-After header support
- New agent tools: `get_issue`, `git_show`, and `get_commits` for richer repository context
- In-memory cache for tool call results to avoid redundant API calls
- Text fallback parsing when the LLM skips the `submit_release_notes` tool call
- Style matching: fetches recent releases to guide the LLM on tone and formatting
- Parallel tool dispatch in the agent loop for faster multi-tool iterations
- Parallel fetching of existing release and recent releases during context gathering
- Progress indication showing detailed tool call info (e.g. `read_file(src/main.rs)`)

## Changed
- Provider is auto-detected from model name (`claude*` → Anthropic, everything else → OpenAI)
- Link verification now runs inside the agent loop so the LLM can fix broken URLs and resubmit
- Release body template updated with structured sections (Highlights, Breaking Changes, New Contributors, Full Changelog)
- Replaced `env_logger` with integrated `clx` ProgressLogger for cleaner log output alongside progress spinners

## Fixed
- `previous_tag` now falls back to the root commit when no tags exist
- `resolve_ref` suppresses stderr output when a ref doesn't exist

## [0.1.0](https://github.com/jdx/communique/releases/tag/v0.1.0) - 2026-02-11

### Other

- Add renovate config
- Add subcommands, communique.toml config, and release-plz
- Initial implementation of communiqué CLI
