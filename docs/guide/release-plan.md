# Planning a release

::: warning Not stable yet
This is `format = 0`. The settings, the output and their meaning can change in any
version. So far communiqué only checks these settings and shows what a release
would do. No command builds, packs, signs or publishes anything from them.

It needs a communiqué newer than 1.15.0.
:::

`communique.toml` can say what a release contains: what is built, how it is packed,
and where it goes. `communique release plan` then shows every build, file and
publishing step in order. It changes nothing, works offline and needs no token.

## Try it

A Rust program for three platforms, with shell completions, on GitHub and crates.io:

```toml
[release]
format = 0

[build.mytool]
type = "rust"
targets = ["aarch64-apple-darwin", "x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"]
check = "{{ bin }} --version"

[generate.mytool]
target = "x86_64-unknown-linux-gnu"
files = {
  "mytool.bash" = { run = "{{ bin }} completion bash", resource = "completion/bash" },
}

[publish]
github = {}
crates-io.packages = ["mytool"]
```

```sh
communique release plan 1.2.3
```

```text
mytool 1.2.3 from 0f3c9a1b22, tag v1.2.3
format 0 isn't stable yet and can change in any version

Build (4 jobs)
  mytool  aarch64-apple-darwin      macos-latest    cargo  check runs
  mytool  x86_64-unknown-linux-gnu  ubuntu-latest   cargo  check runs
  mytool  x86_64-pc-windows-msvc    windows-latest  cargo  check runs

Crates (1, in one job)
  mytool  1.2.3

Files (5, 5 on GitHub)
  mytool-aarch64-apple-darwin.tar.gz      mytool
  mytool-x86_64-unknown-linux-gnu.tar.gz  mytool
  mytool-x86_64-pc-windows-msvc.zip       mytool.exe
  mytool.bash                             <out>/mytool completion bash
  packslip.sigstore.json                  for installers; `publish.packslip.enabled = false` turns it off

Order
  1  notes              notes by the model
  2  stage              GitHub draft with 5 files, including the packslip
  3  publish.crates-io  1 crate to crates.io, without the versions it already has; can't be taken back from here on
  4  publish.github     the GitHub release and its tag v1.2.3
  5  finish             merge the release branch back
```

Without a version, the plan is for the release branch that is checked out, such as
`release/1.2.3`, or else for the last tag's version with `-dev`.

A mistake is an error that shows the line and says what to do:

```text
error: `profil` isn't a setting of [build.mytool]
   ╭─[communique.toml:7:1]
   │
 6 │ targets = ["x86_64-unknown-linux-gnu"]
 7 │ profil = "dist"
   │ ▲───── here
   ╰────
  help: Did you mean `profile`?
```

## Compare with an earlier release

```sh
communique release compare v1.2.2
```

This lists the file names that are only in the plan or only in the earlier release,
so that no installer loses the file it looks for. It uses the version you name, so
that names with a version in them match. It only reads, and exits with 0 also when
there are differences. `GITHUB_TOKEN` is optional for a public repository. The
contents of the files aren't compared.

## Use it as a workflow matrix

`--json` prints the same plan for scripts. `matrix` in it fits `strategy.matrix`:

```yaml
jobs:
  plan:
    runs-on: ubuntu-latest
    outputs:
      matrix: ${{ steps.plan.outputs.matrix }}
    steps:
      - uses: actions/checkout@v7
      - uses: jdx/mise-action@v3
      - run: mise use -g communique
      - id: plan
        shell: bash # stops when the plan fails, not only when jq does
        run: |
          matrix=$(communique release plan "$VERSION" --json | jq -c .matrix)
          echo "matrix=$matrix" >> "$GITHUB_OUTPUT"
        env:
          VERSION: 1.2.3
  build:
    needs: plan
    strategy:
      matrix: ${{ fromJSON(needs.plan.outputs.matrix) }}
    name: ${{ matrix.name }}
    runs-on: ${{ matrix.runner }}
    steps:
      - run: echo "build ${{ join(matrix.builds, ' ') }} for ${{ join(matrix.targets, ' ') }}"
```

Each job has `name`, `runner`, `builds`, `targets`, and `tools` such as `cross` that it
needs besides cargo. The job `crates` is there when crates are published.

## How the settings work

- **A name fills in what it can.** `[build.mytool]` builds the program `mytool` from
  the crate `mytool`, and packs it as `mytool-<target>`. Write down only what is
  different.
- **Sections refer to each other by name.** For `[sign.*]` and `[publish.*]`, a built-in
  name such as `github` also sets the `type`. Any other name needs one.
- **The file is TOML 1.1,** so an inline table may have several lines. Some editors
  don't know that yet. `[build.mytool.on.windows]` means the same as `on = { windows = { … } }`.
- **With `format`, an unknown setting is an error in the whole file.** Without it,
  the file works as before, and communiqué only warns about settings it ignores.

### `[release]`

The [settings for release branches](./configuration.md#release) stay, except that `tag`
and `title` are templates: `tag = "v{{ version }}"` instead of `v{version}`.

| Setting | Meaning |
|---------|---------|
| `format` | `0`, the only one so far. Turns on everything on this page |
| `every` | Shortest time between two scheduled releases, such as `"7d"` |
| `types` | A scheduled release needs a commit of one of these types, such as `["feat", "fix"]` |
| `if` | A condition instead of `every` and `types`, with `days`, `commits`, `types` and `breaking` |

The plan shows the last three, but doesn't decide whether a release is due.
[`release start --if-due`](./release-branches.md#release-on-a-schedule) decides by
`every` and `types`. With `if`, it stops with an error so far.

### `[build.<name>]`

| Setting | Default | Meaning |
|---------|---------|---------|
| `type` | Required | `"rust"` or `"command"` |
| `targets` | Required | Rust's names, `os-arch` such as `linux-amd64`, or `any`. A Rust build needs Rust's names |
| `bins` | The section's name | Programs that the build makes, without `.exe` |
| `runner` | `ubuntu-latest`, `macos-latest` or `windows-latest` | GitHub runner, or a list of labels. Required for other systems |
| `before` | None | Command that runs first |
| `env` | None | Variables for the build |
| `check` | None | Command that tries each program, where the runner can run it |
| `glibc` | None | Newest glibc version that a Linux program may need |
| `jobs` | `"target"` | `"runner"` puts all targets with the same runner into one job |
| `on` | None | Differences for some targets, see below |

Only for `rust`: `package` (default: the section's name), `features`,
`no_default_features`, `profile` (default: `release`), and `tool`, which is `cargo`,
`cross` or `zigbuild`. The plan warns when plain cargo can't link a target on its runner.

Only for `command`: `command` builds one target and puts the results into `{{ out }}`.
`files` lists results that aren't programs, such as a library. With `files`, `bins` is
empty by default.

For example, one Go program for several systems, built in one job:

```toml
[build.mytool]
type = "command"
command = "go build -o {{ out }}/mytool{{ exe }} ./cmd/mytool"
jobs = "runner"
runner = "ubuntu-latest"
targets = ["linux-amd64", "darwin-arm64", "windows-amd64"]
env = { CGO_ENABLED = "0", GOOS = "{{ os }}", GOARCH = "{{ arch }}" }
```

### Differences between targets

`on` has a key for `linux`, `macos`, `windows`, `freebsd`, `linux-gnu`, `linux-musl` or
one exact target. The more exact one wins, wherever it is written. `env` and `features`
are added to the general ones, and everything else replaces them.

```toml
[build.mytool.on]
linux-musl = { tool = "cross" }
aarch64-pc-windows-msvc = { runner = "windows-11-arm" }
```

### `[archive.<name>]`

Every build with programs gets an archive by itself. This section changes it.

| Setting | Default | Meaning |
|---------|---------|---------|
| `builds` | The build with the same name | Builds to pack together. They run in one job for each target |
| `name` | `"{{ name }}-{{ target }}"` | File name without the ending |
| `format` | `"tar.gz"`, on Windows `"zip"` | Also `"tar.xz"`, `"tar.zst"`, or `"binary"` for the bare program |
| `files` | None | Extra files and folders. `{ from = "docs/mytool.1", to = "mytool.1" }` renames. No wildcards |
| `dir` | None | Folder in the archive that everything goes into. Not for `binary` |
| `links` | None | More names for a program, such as `{ mt = "mytool" }` |
| `platforms` | None | Your spelling of a target for `{{ platform }}`, such as `{ x86_64-apple-darwin = "macos-x64" }` |
| `variant` | None | Marks a second build of the same program, such as `"lite"` |
| `on` | None | Different `name`, `format`, `files`, `dir` or `links` for some targets |

### `[generate.<name>]`

Files that a built program prints. `archive` (default: the section's name) and `target`
say which one runs. It has to be one for x86_64 Linux. `files` has the command for each
file name. With `{ run, resource }` the packslip lists the file, too.

### `[checksums]`

`file` is the name of one file with the checksums of all others, such as
`"SHA256SUMS"`. `algorithm` is `"sha256"` (default) or `"sha512"`.

### `[sign.<name>]`

`[sign.apple]` signs the macOS programs in archives. `identity` and `identifier` are
required. `entitlements`, `notarize` (default: `true`), `timeout` and `archives` are
optional. With `type = "external"`, a job of your own signs: `on` lists its targets and is
required, `archives` lists its archives.

### `[notes]`

`source` is `"generate"` (default) or `"file"`, which takes the text from `file`.
`footer` is a file that is added at the end. `on_error = "fallback"` keeps a simple text
when the model fails.

### `[publish.<name>]`

| Type | Settings |
|------|----------|
| `github` | `files`: any of `"archives"`, `"generated"`, `"checksums"`, or names of archives, builds with `files`, or single files (default: all but the results of builds). `prerelease` and `latest`: `"auto"`, `true` or `false`. A pre-release is never the latest |
| `packslip` | On by default when archives go to GitHub. `enabled`, `archives`, `resources`, `require`, `manifest`, `attest`, `signer` |
| `crates-io` | `packages`: names, or `{ name, tag }` and `{ names, tag }` for crates with a tag of their own. `generated`: files of the crate that aren't in git. `runner` |
| `github-action` | `actions`: the action files. `major_tag = true` moves `v1`. `checksums`, `examples` |
| `command` | Your own step. `command`, `check`, `when` (`"after"` or `"before"` the GitHub release), `if`, `env`, `files` |

A `command` may be in the file several times, under different names. The other types
may be there once:

```toml
[publish.homebrew]
type = "command"
if = "prerelease == ''"
command = "scripts/homebrew publish {{ version }}"
check = "scripts/homebrew check {{ version }}"
env = ["TAP_TOKEN"]
```

## Templates and conditions

Names, commands and `env` are [Tera](https://keats.github.io/tera/) templates.

| Value | Example |
|-------|---------|
| `version`, `major`, `minor`, `patch`, `prerelease` | `1.2.3`, `1`, `2`, `3`, and empty or `beta.1` |
| `tag`, `commit` | `v1.2.3`, the full hash |
| `name`, `target`, `os`, `arch` | The section's name, `linux-amd64`, `linux`, `amd64` |
| `platform` | Your spelling from `platforms`. Only in archives |
| `exe`, `out` | `.exe` or nothing, the folder for the results. Only in builds |
| `bin`, `bin_name` | The program's path and its name. Only in `check` and `[generate.*]` |
| `package` | The crate's name. Only in tags of crates |

`if` is an [expr](https://expr-lang.org/docs/language-definition) expression that gives
`true` or `false`. The plan shows the result for publishing steps, and only the
expression for `release.if`.

Both see only these values: no environment, files or clock. The same files, commit,
version and repository name always give the same plan. An unknown name is an error, also in a part that doesn't apply.

## What isn't checked

- whether your scripts and commands exist and work
- whether crates.io, GitHub or a channel already has the version
- whether secrets and certificates are there
- what the runners are when they aren't GitHub's own
