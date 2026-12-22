# Contributing to delgui

Issues and pull requests are welcome. This file covers building, testing and the house rules.
User documentation lives in [`docs/`](docs/README.md), and [README.md](README.md) is the short
introduction. [RELEASING.md](RELEASING.md) is the runbook for cutting a release.

## Layout

| path | role |
| --- | --- |
| `crates/delgui-core` | delta and git invocation, ANSI→span parsing, hunk arithmetic, file watching — no GUI dependencies |
| `crates/delgui` | egui frontend: state, rendering, theme, fonts, keymap, hotkey |
| `docs/README.md` | index of the user documentation |
| `docs/guide.md` | first comparison and selective merge, with two pasteable examples |
| `docs/comparing.md` and `docs/combining.md` | working with panels, diffs and results |
| `docs/clipboard.md` and `docs/watching.md` | clipboard capture and following files |
| `docs/appearance.md` and `docs/privacy.md` | delta configuration and local storage |
| `docs/install.md` | installing delgui and delta, and building from source |
| `docs/git.md` | using delgui as Git's difftool and mergetool |
| `docs/troubleshooting.md` | problems and their fixes, and frequently asked questions |
| `docs/reference.md` | generated reference: every option, chord, flag and limit |
| `docs/SUMMARY.md` and `book.toml` | chapters and configuration for the searchable manual |
| `theme/` | custom CSS, screenshot theme script, and favicon for the mdBook manual |
| `llms.txt` and `llm.txt` | product guidance for assistants and its short entry point |
| `ARCHITECTURE.md` and `docs/design-constraints.md` | module boundaries, extension axes, and load-bearing delta/platform invariants |
| `AGENTS.md` and `CLAUDE.md` | agent workflow rules and repo non-negotiables |
| `docs/research.md` | the measurements the design rests on |
| `docs/qa/` | the GUI scenario suite, run by hand against the native window |
| `justfile` and `scripts/` | verification/docs/coverage recipes, offscreen screenshots, the macOS app bundle, and worktree helpers |
| `dist-workspace.toml` | what a tagged release builds and publishes |

`delgui-core` is deliberately frontend-agnostic, so a terminal (ratatui) frontend stays a real
option rather than an aspiration.

## Build and test

You need Rust 1.95 or newer, Git 2.42 or newer, and delta 0.18 or newer on `PATH`. On Linux, also install
the GUI build dependencies listed in [docs/install.md](docs/install.md#build-from-source). The
test commands use [cargo-nextest](https://nexte.st/) 0.9.98 or newer (the minimum
`.config/nextest.toml` requires): install it with `cargo install cargo-nextest --locked`, or use
plain `cargo test`, which runs the same tests.

```sh
just check                                                        # full pre-merge gate (clippy, rustdoc, build, nextest, doctests, lychee)
just check-fast                                                   # faster inner-loop gate (clippy + nextest)
just deps                                                         # unused deps, cargo-deny, outdated roots
just clippy-pedantic                                              # opt-in pedantic Clippy audit
just app                                                          # target/delgui.app, on macOS
cargo build --release
cargo run -- examples/config_before.rs examples/config_after.rs   # try it by hand
cargo nextest run --workspace                                     # process-per-test runner (or `cargo test`)
cargo test --workspace --doc                                      # doctests
cargo test -p delgui-core --test fidelity                         # delta-output regressions
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps        # doc comments and intra-doc links
DELGUI_BLESS=1 cargo test -p delgui docs::                        # regenerate docs/reference.md
lychee --offline --include-fragments --no-progress --exclude-path '^target/' './**/*.md'   # links and heading anchors, as CI checks
```

The suite runs against **your installed delta**, not a fixture, and asserts among other things
that the parser understands every escape sequence delta emits. A delta upgrade that changes its
output is *meant* to fail a test rather than mis-render silently. The watch tests run against real
filesystem events, synchronized with readiness probes and `.config/nextest.toml`'s `fsevents`
group on macOS.

The `just` recipes run without `BAT_THEME`, which delta would otherwise use for its syntax theme,
so the results don't depend on your shell.

For a quick check during development, choose the relevant cases. The last four
commands (also bundled as `just bench-probes`) are opt-in measurements. Run them on
an idle machine after the release build finishes.

```sh
cargo test --locked -p delgui-core --lib merge::
cargo test --locked -p delgui --bin delgui render::tests::
cargo test --locked -p delgui-core --test fidelity -- parser_understands_every_escape_delta_emits parsing_preserves_visible_text_exactly
cargo test --release --locked -p delgui --bin delgui many_hunks_frame_cost -- --ignored --nocapture
cargo test --release --locked -p delgui --bin delgui editor_frame_cost -- --ignored --nocapture
cargo test --release --locked -p delgui --bin delgui panel_update_frame_cost -- --ignored --nocapture
cargo test --release --locked -p delgui --bin delgui large_diff_frame_cost -- --ignored --nocapture
```

With `cargo-llvm-cov`, `llvm-tools-preview` and nextest installed, run `just cov`
(`cargo llvm-cov nextest --locked --workspace --all-targets --html`) for line
coverage. Run doctests separately. The raw report includes test helpers.

CI builds and tests on macOS and Linux against a real delta, with `-D warnings`, and also runs
weekly, so that a delta release which changes its output shows up as a failing test rather than
as a mis-render. One more job runs the `delgui-core` tests with the oldest delta and Git that
[the install guide](docs/install.md#requirements) promises. [`examples/`](examples/README.md)
holds small inputs for trying the app by hand.

## House rules

- **Do not run `cargo fmt`.** The code is hand-formatted in a deliberately compact style with no
  `rustfmt.toml`, so `cargo fmt --check` does not pass and a blanket reformat would reflow files
  unrelated to your change. Match the surrounding layout by hand.
- **Do not hand-edit generated files.** `docs/reference.md` is generated from
  `crates/delgui/src/docs.rs`: change that and re-bless with
  `DELGUI_BLESS=1 cargo test -p delgui docs::`, or a test fails. `.github/workflows/release.yml`
  is generated by [`dist`](https://github.com/axodotdev/cargo-dist) from `dist-workspace.toml`:
  change the config and run `dist generate`.
- **Document every public item.** CI denies warnings from the `[workspace.lints]` table in
  `Cargo.toml`: every public item, field and variant has a `///` comment whose first line is a
  standalone summary sentence, a `pub fn` returning `Result` has an `# Errors` section and one
  that can panic has `# Panics`, identifiers in prose are backticked, and intra-doc links resolve
  without pointing at private items.
- **Some dependencies are held back on purpose.** At the last update egui and eframe stayed on
  0.36, because 0.37 needs a porting pass of about thirty sites and changes how everything is
  drawn; notify stayed on 8, because notify 9 opens about eleven file descriptors per watched
  directory on macOS, against the descriptor ceiling [docs/design-constraints.md](docs/design-constraints.md) describes; and
  `read-fonts` stays on the version egui's text layout uses, so the check that rejects a font
  file before egui sees it parses fonts the same way. Bumping any of them is a decision, not
  routine maintenance.
- **Explain why.** Comments explain *why*, especially where a line encodes a measured finding
  about delta or the platform. Commit messages follow the same rule: a short imperative subject,
  then prose explaining the reasoning and what a test now pins down. User-visible changes go
  under `[Unreleased]` in [CHANGELOG.md](CHANGELOG.md). User-visible docs changes go under
  `[Unreleased]` too.

## Before changing the design

Read [`docs/research.md`](docs/research.md). It records the measurements behind every decision
that looks arbitrary — and several that are worth knowing even outside this project. For
example, **delta infers syntax from the right-hand path only**, so `delta file.rs <(pbpaste)`
silently loses highlighting where `delta <(pbpaste) file.rs` keeps it. The load-bearing design
constraints themselves, and the test that pins each one, are explained in
[docs/design-constraints.md](docs/design-constraints.md#constraints-that-look-arbitrary-but-are-not).
Module boundaries, declared axes of change, and core invariants live in [ARCHITECTURE.md](ARCHITECTURE.md).

Open work is listed in two places: the [open items](docs/research.md#open-items) of the design
research, and the [checks for the next desktop pass](docs/qa/README.md#open-items-from-the-last-review)
beside the GUI scenarios. The [architecture plan](docs/architecture-plan.md) and the
[coverage and performance plan](docs/coverage-and-performance-plan.md) are finished. They record
what was done and measured for 0.3.0.

## Updating the manual

The [documentation home](docs/README.md) and [chapter list](docs/SUMMARY.md) use the
same Markdown files. Keep task links relative so the manual works on GitHub and in
release archives. Add a new chapter to both lists and to [llms.txt](llms.txt) when
it helps answer a product question. [llm.txt](llm.txt) points to the full guide.

Use [mdBook](https://rust-lang.github.io/mdBook/guide/installation.html) 0.5
(tested with 0.5.4) for the HTML manual. From the repository root, run `just docs`
and open `target/manual/index.html` (or `target/manual/api/index.html` for workspace
`rustdoc`). The book, search index, workspace `rustdoc` (`api/`), and Markdown copies
for assistants live under `target/manual/`. To preview live edits, run `mdbook serve`.

The [online manual](https://nicolasschuler.github.io/delgui/) and
[Rust API docs](https://nicolasschuler.github.io/delgui/api/) follow `main`.
When the manual, workspace crates, or docs build files change,
[Publish manual](.github/workflows/pages.yml) runs `just docs-check` and deploys
`target/manual/` to GitHub Pages. To republish manually, run **Publish manual**
from the Actions tab on `main`.

- Use `just bless-docs` after changing the reference generator. Check the resulting diff.
- Run `just docs-check` to rebuild and check HTML links, fragments and model guide links.
  `just check` covers the Markdown sources, keyboard shortcuts, Git recipe and the
  tutorial’s selective merge. It does not require mdBook.
- Check the manual on a narrow phone and a desktop in light and dark themes. Try the
  two code blocks in [the tutorial](docs/guide.md). They also supply the inputs to
  the screenshot and two tests, `tutorial_takes_only_the_timeout` and
  `the_first_comparison_page_describes_what_the_window_shows`.

## Updating screenshots

The images in the README and the user guide (`docs/images/`) are drawn by the app itself,
offscreen, by one script:

```sh
scripts/showcase.sh
```

It runs the ignored scenes in
[`crates/delgui/src/app/showcase.rs`](crates/delgui/src/app/showcase.rs). Each builds the real
app with an empty gitconfig and default preferences, then renders at 2× through
`egui_kittest` and wgpu. No window opens, focus stays on your desktop and the clipboard
is untouched. Each scene has a dark PNG and a `-light.png` variant.

- `delgui` shows `examples/config_before.rs` beside `examples/config_after.rs`.
- `merge` starts from A and clicks the first **Use B's version**. Three differences remain.
- `tutorial` takes the proposed timeout from the guide and keeps the original retry limit.
  Check that all four input lines are visible and one difference remains.

The scenes write only into the directory named by `DELGUI_SHOWCASE_DIR`, and skip when it is
unset, so running the suite with `--ignored` never touches `docs/images/`. The script points it at
a temporary directory and fails, leaving `docs/images/` as it was, unless all six images are
drawn. Only then does it compress each into `docs/images/` with `magick IN -strip PNG8:OUT` and
print its dimensions and size, which should stay under 250 KB.

- It runs only on macOS: the chord labels and the interface font follow the platform the scenes
  run on, and the images show the Mac app.
- It needs delta and git on your `PATH`, and ImageMagick's `magick`.
- It runs the scenes without `BAT_THEME`, which delta would otherwise use for its syntax theme,
  and with an empty `XDG_CONFIG_HOME` and `GIT_ATTR_NOSYSTEM=1`, because a Git attributes file
  can change the hunk headers. Pointed at a directory by hand, a scene still refuses to start
  with `BAT_THEME` set.
- The output depends on the installed delta and on the system's interface font. Run the script
  deliberately, when the app's look or the example pair changes. It is not part of the test
  suite and never runs in CI.
- Each scene checks what its image needs before it writes anything: no wrapped diff line, no
  banner, the *4 differences in 1 block* note on screen in the hero, and in the merge scene three
  **Use B's version** rows inside the diff above the result, and the result editor shown whole.
- Review every image before committing it anyway: no tofu boxes, a complete diff, the *1 of 1*
  counter and its note in the hero, the *3 differences from B* count and the three take rows in
  the merge scene, and nothing from your own machine.
- To change a scene, edit `showcase.rs`. The reasons for the window sizes are recorded there.

Never update the images by capturing the screen or opening a window.
