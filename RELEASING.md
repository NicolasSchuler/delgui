# Releasing

Releases are cut by pushing a tag. Everything else is done by
`.github/workflows/release.yml`: it builds the three targets (macOS on Apple
silicon and on Intel, and x86_64 Linux) and a source tarball, writes a SHA-256
checksum for each archive plus a combined `sha256.sum`, generates GitHub build
provenance attestations for the target archives, builds the shell
installer `delgui-installer.sh` and Homebrew formula `delgui.rb`, publishes
the release assets as a GitHub Release whose notes come from `CHANGELOG.md`,
and opens a pull request that updates `Formula/delgui.rb` in
`NicolasSchuler/homebrew-tap`. The workflow is **generated** by
[`dist`](https://github.com/axodotdev/cargo-dist) from `dist-workspace.toml`.
The pull request comes from `.github/workflows/homebrew-tap.yml`, which is
written by hand and called by the generated workflow.
Each archive includes the binary, `README.md`, `LICENSE`, `CHANGELOG.md`,
`llm.txt`, `llms.txt` and the `docs/` folder. The README and both model guides
link to the manual and screenshots for that exact version.

## Installers

`installers = ["shell", "homebrew"]`.

- **Shell installer:** The repository is public, so `delgui-installer.sh` can
  download release assets with no credentials, and it installs into
  `$CARGO_HOME/bin` (`~/.cargo/bin` by default) because `install-path =
  "CARGO_HOME"`. `install-updater = false`, so no self-updater is installed
  alongside it.
- **Homebrew formula:** `publish-jobs = ["./homebrew-tap"]` runs
  `homebrew-tap.yml` once the GitHub Release exists. For each stable release it
  renders `Formula/delgui.rb` with `scripts/render_homebrew_formula.py` and
  opens a pull request on
  [`NicolasSchuler/homebrew-tap`](https://github.com/NicolasSchuler/homebrew-tap).
  `brew install NicolasSchuler/tap/delgui` installs the new version after that
  pull request is merged. The formula depends on `git-delta` and `git`, so
  installing via Homebrew supplies both required binaries automatically.

  Make lasting changes to the formula in the script. The next release's pull
  request undoes anything changed only in the tap.

  dist also attaches a `delgui.rb` of its own to the release, with the
  dependencies from `[dist.dependencies.homebrew]`. It warns that its Homebrew
  publish job is disabled. That is expected: the job would push that generated
  formula over the maintained one.
- **Signing & rollout:** The binaries are not signed or notarised. `v0.2.0` was
  released before the shell installer and Homebrew formula were switched on;
  `v0.3.0` is the first release that ships them.

## Homebrew tap credentials

`GITHUB_TOKEN` is scoped to this repository alone, so `homebrew-tap.yml` pushes
its branch and opens the pull request with a fine-grained PAT. On
`NicolasSchuler/homebrew-tap` the PAT needs both `Contents: Read and write` and
`Pull requests: Read and write`. It is stored as a **repository-level Actions
secret** named `HOMEBREW_TAP_TOKEN` on `NicolasSchuler/delgui` (not an
environment-scoped secret, because the job does not attach a GitHub Actions
`environment`).

If the token expires or rotates, update `HOMEBREW_TAP_TOKEN` under
**Settings → Secrets and variables → Actions → Repository secrets**.

## Cutting a release

Before tagging:

- CI is green on **both** macOS and Linux for the exact commit being tagged. The
  Linux job is the one that catches a macOS-only import.
- Check [installation](docs/install.md) against the release assets. Update the version
  notes in the [manual](docs/README.md), [Git setup](docs/git.md) and [model guide](llms.txt).
  Run `just docs-check` and check the README and model links in an unpacked archive.
- If the UI visibly changed, refresh the screenshots
  ([CONTRIBUTING.md](CONTRIBUTING.md#updating-screenshots) says how).

Then, with `X.Y.Z` standing for the new version:

```sh
# 1. Bump the version. It is inherited, so the workspace manifest is the only
#    place it is written.
$EDITOR Cargo.toml                    # [workspace.package] version = "X.Y.Z"
cargo check                           # refresh Cargo.lock

# 2. Move the Unreleased entries into a dated section, and update the link
#    definitions at the bottom: [Unreleased] now compares from vX.Y.Z, and
#    [X.Y.Z] is new.
$EDITOR CHANGELOG.md

# 3. Check what will be built, without building it.
dist plan

# 4. Commit, tag, push.
git commit -am "release X.Y.Z"
git tag vX.Y.Z
git push && git push --tags
```

The tag is what triggers the release; pushing the commit alone does nothing.
The GitHub Release is created only after every target has built, because the
job that creates it is skipped when any build fails, so a failed target does not
leave a half-populated release.

## Changing what is released

Edit `dist-workspace.toml`, then regenerate the workflow — never edit
`.github/workflows/release.yml` by hand:

```sh
dist init --yes      # after a dist version bump
dist generate        # after any config change
```

The generated workflow runs `dist plan` on every pull request (a tag runs
`dist host` instead), and that fails if the committed workflow does not match
the config. A config change pushed straight to `main` is checked by nothing
before the tag, which is why step 3 above runs `dist plan` locally.

## What is deliberately not released

- **Windows.** Panel buffers reach delta as `/dev/fd/N` pipes and subprocess
  teardown kills a process group; both are `#[cfg(unix)]`.
- **A macOS `.app` bundle.** A Finder-launched GUI inherits launchd's `PATH`
  (`/usr/bin:/bin:/usr/sbin:/sbin`), which excludes `/opt/homebrew/bin`, so
  `Delta::discover`'s plain `PATH` lookup would report delta missing for most
  Homebrew users. Teaching `discover` to probe the usual prefixes comes first.
- **crates.io.** Both crates carry the package metadata, but `delgui` cannot be
  packaged yet: the workspace dependency `delgui-core = { path =
  "crates/delgui-core" }` in `Cargo.toml` has no version, and `cargo package -p
  delgui` refuses a dependency without one. Add `version = "X.Y.Z"` beside the
  path, then `cargo publish -p delgui-core` followed by `-p delgui`. crates.io
  is public and irreversible — a published version cannot be unpublished, only
  yanked — so it waits on a deliberate decision.
