# Releasing

Releases are cut by pushing a tag. Everything else is done by
`.github/workflows/release.yml`: it builds the three targets (macOS on Apple
silicon and on Intel, and x86_64 Linux) and a source tarball, writes a SHA-256
checksum for each archive plus a combined `sha256.sum`, builds the shell
installer `delgui-installer.sh`, and publishes all of them as a GitHub Release
whose notes come from `CHANGELOG.md`. The workflow is **generated** by
[`dist`](https://github.com/axodotdev/cargo-dist) from `dist-workspace.toml`.
Each archive includes the binary, `README.md`, `LICENSE`, `CHANGELOG.md`,
`llm.txt`, `llms.txt` and the `docs/` folder. The README and both model guides
link to the manual and screenshots for that exact version.

## Installers

`installers = ["shell"]`. The repository is public, so the installer can
download release assets with no credentials, and it installs into
`$CARGO_HOME/bin` (`~/.cargo/bin` by default) because `install-path =
"CARGO_HOME"`. `install-updater = false`, so no self-updater is installed
alongside it. The binaries are not signed or notarised. v0.2.0 was released
before the installer was switched on, so the first release that has one is the
one after it.

Homebrew is off. A formula is published to a tap, which is a repository of its
own, and the release workflow needs a token that can write to it. Neither exists
yet; the next section is how to add them.

## Turning on the Homebrew formula (not done yet)

The blocker is that there is no tap repository and no token for it. Three steps,
in this order:

1. **Create the tap.** A Homebrew tap is an ordinary GitHub repository whose
   name begins with `homebrew-`; nothing is registered with Homebrew itself.
   `brew install NicolasSchuler/tap/delgui` resolves to `delgui.rb` in
   `github.com/NicolasSchuler/homebrew-tap`, so that repository has to exist and
   be public.

   ```sh
   gh repo create NicolasSchuler/homebrew-tap --public \
     --description "Homebrew formulae for NicolasSchuler's tools"
   ```

2. **Give the release workflow write access to it.** `GITHUB_TOKEN` is scoped to
   this repository alone, so add a PAT with `contents: write` on the tap as a
   repository secret named `HOMEBREW_TAP_TOKEN`.

3. **Add Homebrew to the installers** in `dist-workspace.toml` and regenerate:

   ```toml
   installers = ["shell", "homebrew"]
   tap = "NicolasSchuler/homebrew-tap"
   publish-jobs = ["homebrew"]

   # delta is a hard runtime dependency and git is part of the render pipeline,
   # so the formula says so. This is the best argument for shipping via brew at
   # all: `brew install delgui` then cannot leave you with an app whose first
   # act is to tell you delta is missing.
   [dist.dependencies.homebrew]
   git-delta = { stage = ["run"] }
   git = { stage = ["run"] }
   ```

   ```sh
   dist generate
   ```

   Then add Homebrew to [`docs/install.md`](docs/install.md) and to the install
   line in the README.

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
