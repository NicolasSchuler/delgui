# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

`delgui` — a GUI frontend for [`delta`](https://github.com/dandavison/delta). Two or more
editable panels are handed to the **real delta binary** over pipes and its ANSI output is parsed
back into styled spans for egui. delta is a hard dependency, not a fallback: if it is missing the
app prints why and exits. Never add a substitute renderer.

## Commands

```sh
cargo build --release
cargo run -- examples/config_before.rs examples/config_after.rs   # try it by hand
cargo run -- --help                                               # incl. the git difftool recipe
cargo nextest run --workspace                                     # fast process-per-test runner
cargo test --workspace --doc                                      # doctests (not run by nextest)
cargo test                                                        # fallback whole-workspace runner
cargo test -p delgui-core --test fidelity                     # delta-output regressions
cargo test -p delgui-core --test merge                        # the take arithmetic
cargo test -p delgui-core --test fidelity parser_understands   # one test by name substring
cargo test -p delgui-core watch::tests                         # unit tests inside a module
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps        # intra-doc links, crate docs
DELGUI_BLESS=1 cargo test -p delgui docs::                # regenerate docs/reference.md
lychee --offline --include-fragments --no-progress --exclude-path '^target/' './**/*.md'   # links and heading anchors, as CI checks
```

The code is hand-formatted in a deliberately compact style with no `rustfmt.toml`, so
`cargo fmt --check` does not pass. Do **not** run `cargo fmt` across the tree — it would reflow
files unrelated to your change. Match the surrounding layout by hand instead.

Tests run against **your installed delta** (`brew install git-delta`), not a fixture. They will
fail without it, and a delta upgrade that changes its output is *meant* to fail
`parser_understands_every_escape_delta_emits` rather than mis-render silently. Watch tests run
against real filesystem events (`FSEvents` on macOS, serialized via `.config/nextest.toml`'s
`fsevents` group), using causal probe writes rather than fixed sleeps.

### Subagents and worktrees

Never point concurrent subagents or git worktrees at a shared `CARGO_TARGET_DIR`: Cargo's build
lock serializes them and cross-worktree mtimes can skip rebuilding edited workspace crates
(`rust-lang/cargo#17312`). Instead, seed each worktree's `./target` via Copy-on-Write (`cp -cpR`
on macOS APFS) with `scripts/worktree-seed.sh` — which cleans workspace crate artifacts so the
worktree always compiles its own source while keeping dependencies warm — and source
`scripts/agent-env.sh` to cap Cargo/test concurrency (and enable optional `sccache` when no warm
`target/` exists). The script checks that source and destination share a Git common
directory. To copy `.env` and `.env.local`, pass `--copy-env` after `create` or `seed`.
Existing private overrides stay in place. Remove the worktree when finished.

## Architecture

```
crates/delgui-core   frontend-independent comparison
  comparison.rs          patch, rows, warnings, equality and hunk availability
  delta.rs               Git and delta options, discovery and commands
  process.rs             bounded child execution, cancellation, pipes and timeouts
  ansi.rs                styled rows and terminal colours
  merge.rs               Git hunk parsing, verification and splicing
  markers.rs             mapping Git hunks to delta rows
  config.rs              local Git configuration and ordered presets
  language.rs            language detection
  watch.rs               directory registrations, rebinding and event delivery
crates/delgui        egui/eframe frontend
  cli.rs                 native arguments and launch modes
  app.rs                 frame loop, controls, dialogs and command coordination
  app/document.rs        panel contents, editor identity and snapshots
  app/result.rs          seed, takes and bounded result history
  app/merge_session.rs   Git destination, expected contents and resolution
  app/files.rs           bounded reads, file identity and atomic writes
  app/follow.rs          watcher subscriptions and reload deadlines
  app/render_controller.rs  worker, cancellation, cache and completion policy
  app/navigation.rs      per-comparison positions and pending moves
  app/preferences.rs     preferences, drafts, discovery and effective options
  app/tests.rs           shared fixtures for the suites under app/tests/
  render.rs              parsed lines -> a layout placed by arithmetic, shaped where it is seen
  theme.rs               colour/spacing/type tokens -> egui Visuals and Style
  fonts.rs               font discovery, installation, and monospace probing
  ui.rs                  the styled controls app.rs is assembled from
  settings.rs            what survives a restart (~/Library/Application Support/delgui)
  keys.rs                the single keymap table
  hotkey.rs
.github/workflows/       ci.yml is hand-written; release.yml is generated by dist
dist-workspace.toml      what a tagged release builds and publishes
docs/README.md           index of the user documentation
docs/guide.md            the user guide
docs/install.md          installers, prebuilt binaries, delta, building from source
docs/git.md              difftool and mergetool setup
docs/troubleshooting.md  problems, their fixes, and frequently asked questions
docs/reference.md        generated: every option, chord, flag and limit
docs/research.md         measured findings; every non-obvious decision below traces here
docs/qa/                 GUI scenario scripts, run by hand against the native window
```

The GUI takes a pair of `Panel::snapshot()` buffers. `RenderController` sends those
immutable inputs to `comparison::compare` on a worker. Git creates one filtered patch.
The core feeds the patch to delta, parses its output and, in merge mode, verifies the
hunks against the two snapshots. `RenderController` accepts results over a channel and
keeps one comparison per candidate. `render::prepare_layout` places rows by arithmetic
and egui shapes only those near the viewport. The core also supports direct `Input::Path`
callers outside the GUI. See the [architecture plan](docs/architecture-plan.md).

### Constraints that look arbitrary but are not

Each of these is load-bearing and pinned by a test or documented in `docs/research.md`. Do not
"simplify" them away without reading that file.

- **Comparison buffers stay in memory.** They reach Git as `/dev/fd/N` pipes. `Input::as_argument` clears
  close-on-exec so the fd survives into the child; the write ends are pumped on threads because a
  pipe holds only ~64 KiB and sequential writes would deadlock. **The read ends are held until the
  child exits, then dropped** — both halves matter. Dropping them right after `spawn` frees the
  number while `git diff` still has to resolve `/dev/fd/N` *by
  name*, so a concurrent render gets handed that number and the first one fails with "could not
  access /dev/fd/3"; `concurrent_renders_do_not_race_over_dev_fd_numbers` is that regression.
  Leaking them instead — which this used to do — costs two descriptors per render, and the GUI
  renders per keystroke, so a few minutes of typing hit the 256-descriptor ceiling a
  Finder-launched process gets and broke the session;
  `rendering_repeatedly_does_not_leak_descriptors` is that one.
- **delta infers syntax from the right-hand path only.** So `App::resolve_language` consults the
  *shown* panel before the reference, and since the GUI hands every panel over as a `/dev/fd/N`
  buffer (see Panels below), every render needs `--default-language`. In delta it is only a
  fallback that cannot override a real file extension, which is why a buffer, having none, lets
  the panel's language chip decide.
- **`COLORTERM=truecolor` is injected** in `Options::apply_env`. A GUI process has none, and
  without it delta silently drops to 256 colours — invisible until someone compares with their
  terminal.
- **Side-by-side forces line numbers on, and delta has no flag to say no.**
  `--line-numbers=false` exits 2 and `--no-line-numbers` does not exist, so `Options::to_args`
  empties `--line-numbers-left-format` and `--line-numbers-right-format` instead. Without that the
  toolbar's line-number toggle is dead in the app's own default mode, which is how it shipped.
- **The app's theme has to be stated to delta.** delta picks its plus/minus backgrounds by querying
  the terminal, which a GUI has none of, and it flips them for a light *syntax theme* too. So
  `Options::appearance` passes `--dark`/`--light` from `ctx.theme()`, `render::Palette` is built
  from the same `theme::Tokens`, and ANSI index 4 *is* the chrome accent — it is the only palette
  entry delta reaches for by default, and it draws every hunk rule and column divider.
- **`ESC[K` (`Line::fill_to_eol`) must be honoured.** It is how a diff background reaches the right
  edge; ignoring it gives ragged backgrounds, the most visible way to get delta wrong.
- **Width is a column count, not pixels.** delta lays out against `--width`, so the UI converts
  available width via glyph width and re-runs delta on change — debounced (`RESIZE_DEBOUNCE`),
  because delta takes ~0.8 s at 2 MB and amplifies input ~7x.
- **`--no-gitconfig` is the only sandbox.** delta ignores `GIT_CONFIG_GLOBAL`, so every test sets
  `inherit_gitconfig: false`. delta's output also depends on the working directory, which is why
  `Options::working_dir` is explicit.
- **Watch the parent directory.** Editors may replace a file or its parent by rename.
  `FileWatcher` checks directory identity, rebinds replaced directories and handles rescan
  events. `Following` coalesces notifications per path. `watch_rerender` covers both the
  direct path API and the GUI reload, buffer snapshot and cache pipeline.
- **Rendering is single-flight, debounced, and abandons stale work.** `App::schedule` starts a
  render only when none is running, and `poll` drops a result or failure whose `RenderKey` no
  longer matches *before* laying it out — laying out a 1 MB result costs ~0.2 s on the UI thread,
  and during continuous typing every stale result used to pay that freeze before being discarded.
  A render whose key has gone stale is cancelled (`Cancel` in `process.rs` kills the process group
  the way a timeout does) so the replacement starts at once, but only once it has run for
  `ABANDON_AFTER`: holding ⌘⏎ or ⌘Z changes the key on every key repeat, and killing and
  restarting delta each time is the same twenty-five-processes-a-second problem single-flight
  exists to stop. Six call sites used to spawn freely behind one `bool`, so the visible diff could
  go backwards in time. Typing waits `edit_debounce()` — `SMALL_PAIR_EDIT_DEBOUNCE` under
  `SMALL_PAIR_BYTES`, `EDIT_DEBOUNCE` otherwise — resizing waits `RESIZE_DEBOUNCE`, and a pair
  over `AUTO_RENDER_BYTES` waits to be asked. The delta timeout is `ProcessLimits::for_input`, a
  base plus `TIMEOUT_PER_MEGABYTE`, because dense diffs are not "a second per megabyte";
  `research.md` §20 has the measurements.
- **A failed render must be attributable.** `Job::Failed` carries the `RenderKey` and `RenderController::failed`
  remembers it. Without that, a failure caches nothing, so the key never matches, so the next frame
  re-spawns — measured at ~7,500 subprocesses a second, forever.
- **Keep render identity cheap.** `RenderKey` uses stable document IDs and per-document
  revisions, the display positions, a configuration generation and the option fingerprint.
  Replace the document identity when discarding text. Use `touch_panel` for a content edit
  and `touch` for configuration or topology changes. Only an exact match enables Take or
  Copy. A large manual comparison can retain an older preview of the same documents.
- **Fonts are checked, not trusted.** egui's bundled families have no `⏎`, `⌫`, `✕` or `→` and no
  bold face at all (`RichText::strong()` is a colour, not a weight), so `fonts.rs` puts the system
  UI font in front of them and registers a second instance at `wght` 560 for emphasis. Anything the
  user picks goes through `read_fonts` first — epaint *panics* on unparseable data, one pass later,
  from inside eframe's event loop — and then through `fonts::probe`, which measures glyph widths
  because `Fonts::has_glyph` false-negatives on any font that also supplies `◻`.
- **The core owns the diff step for every render.** delta's two-file mode shells out to
  `git diff --no-index` itself, so `Delta::diff` runs that step and `Delta::render_patch` pipes the
  same bytes back in to be drawn. The two are byte-identical — `research.md` §7 and §15 measured
  it, and `patch_path_matches_two_file_mode` pins it against delta's native two-file invocation
  (normalizing only `--color-only` and `--raw`'s Git header/hunk-header colours from delta's
  internal `git diff --color=always`).
  What it buys is that the app knows the diff it is showing: the context width and the hunk ranges
  are decided before delta sees a patch, never reach delta's argv, and cannot be read back out of
  the rendering. Do not "simplify" it back to `Delta::render` for the non-merge case, and do not
  parse `@@` out of delta's output: `--hunk-header-style`
  cannot be passed twice and `to_args` already emits it, a `[delta]` section that empties the
  line-number columns makes a line of file content indistinguishable from a header, and
  `[diff] context` silently redefines what a hunk is. In a unified diff every body line is
  prefixed, so only a real header starts with `@@`.
- **Only merge mode pins the diff's shape.** `Options::pin_hunk_structure` adds
  `--diff-algorithm=myers --no-indent-heuristic`, and `effective_options` sets it exactly while
  merging, because a take is a pair of line ranges into buffers and it owns the structure it
  splices from. A plain render must leave those alone: `diff.indentHeuristic` is on by default and
  decides whether an added function arrives whole or split mid-comment, and delta's own two-file
  mode honours it — forcing it off everywhere would make every ordinary diff worse than the one
  delta would have drawn. `--no-ext-diff`, `--no-textconv` and `--no-color` are not in that
  bargain; they are unconditional.
- **`Options::fingerprint` includes both argument lists and the working directory.** The cache key is built from
  it, and a setting that shapes the diff without reaching delta's argv — the context width, an
  ignore flag — would otherwise leave the cache serving the previous render forever. Spelling the
  diff-only settings out again there is how that bug gets reintroduced.
- **Merge mode diffs at zero context, and that is the feature.** At git's default of three,
  `examples/config_before.rs` vs `config_after.rs` — thirteen lines, four independent changes —
  is a *single* hunk, i.e. one button for the whole file. `merge::locate` also trims the blank row
  delta prints between hunks, because merge mode draws its own separator.
- **The only thing read out of the rendering is where each hunk was drawn**, and only as a
  count: `--hunk-label` marks one row per hunk. `locate` returns nothing at all if the marks do
  not number exactly the hunks git reported. Merge mode then runs `verify`, which checks that the
  regions between hunks are identical on both sides — if that holds, every individual take is
  correct by construction. A failure hides the controls and says so; it never splices anyway.
- **The filtered Git patch determines equality.** A render normally uses `--hunk-label`
  for navigation in both modes. `markers::prepare` removes the label or the whole header
  according to the view. If the patch already contains `␟`, `comparison::compare` asks
  delta for unmarked output. A failed mapping preserves the rows and disables actions.
  A blank changed line with an erase fill still counts as a visible row.
- **Nothing in the diff is shaped until it is near the screen.** `render::prepare_layout` is
  arithmetic only. One rendered line is one laid-out row — delta does the wrapping and an
  unbounded wrap width stops egui redoing it — and every row is `render::row_height` tall: the line
  height snapped to the physical pixel grid, because epaint rounds each row there and a height off
  the grid drifts from what is drawn (0.18 px a row at 12 pt and 2×). So where every chunk, hunk
  and find match sits is known without shaping a glyph, and each frame shapes only the 192-row
  chunks within one viewport height of the screen and drops galleys more than four away. Shaping
  the whole diff up front cost the UI thread 0.87 s at 41,200 rows and 3.5 s at 163,000, and held
  1.4 GB for a pair of 1 MB files; the first frame is now ~8 ms and +7 MB at either size
  (`research.md` §21). Find and the AccessKit value of an undrawn chunk read the parsed
  rows shared by the layout. *Copy diff* reads the fresh comparison's cached Git patch and
  labels the baseline and candidate, so panel identity and line signs survive either layout.
  Merge mode is the same layout cut into one section per hunk, each below a control row
  whose height is measured (`hunk_control_height`), and only the control rows near the viewport
  are drawn: at 4,208 hunks a frame went from 11.7 ms to 0.3 ms. `hunk_boxes`, the "n of m"
  counter and Previous/Next still cover every hunk, by arithmetic; a culled control is simply
  absent from the AccessKit tree until ⌘⌥↓ brings it near. A selection end in a chunk *or* a
  control row keeps that one drawn wherever it is, and ⌘C mounts everything between the two ends —
  which relies on nothing selectable being drawn after the diff; the stale pill opts out for that.
- **Preserve shortcut order.** A navigation command changes the current hunk immediately
  so a subsequent Take uses it. `diff_area` scrolls after layout. The Find field consumes
  Return before egui can surrender focus. `Navigation` restores positions per document pair
  and discards a pending move on a switch. Only visible Take controls join the tab order.
- **Ignoring differences is reading, and merge mode is not reading.** `Options` carries the diff
  step's own ignores — `whitespace` (`-b`/`-w`), `ignore_blank_lines`, `ignore_cr_at_eol`,
  `ignore_matching` — and `effective_options` forces every one of them off while merging, alongside
  `context`. `merge::verify` requires the regions between hunks to be identical on both sides, and
  an ignore is precisely what makes that false: left on, building a result would hide its own take
  controls. The core applies these overrides to a copy of the toolbar options. None of these
  reach delta's argv, so `fingerprint` is what keeps the cache honest — and none of them are
  reachable at all through `delta a b`, which reads `-w` as `--width`.
- **An ignore is never invisible.** `Options::ignoring` puts what is being left out beside the
  difference count, and into the "no differences" screen — which is the one that would otherwise
  read as "these files are the same" when it means "the same apart from whitespace".
- **`Context` is the user's choice; `Options::context` is the argument.** The enum lives in
  `settings.rs` because the persisted format is a GUI concern, and `Whitespace` lives in core with
  a `#[serde(remote)]` mirror beside it, so core keeps no serde dependency. "Whole file" uses
  `MAX_PANEL_BYTES` lines, enough even for a panel filled with newlines.
- **Keep paths literal.** `cli::parse` reads OS strings. Use `--` before difftool paths.
  The four operands after `--mergetool` are literal even when one is named `--version`.
- **Git may launch the app to resolve a conflict.** `--mergetool BASE LOCAL REMOTE MERGED` binds
  the three inputs *by position* — an empty ancestor is an ordinary both-sides-added conflict and
  must not be filled by "first empty panel" — seeds the result from the ancestor, and makes ⌘S
  write `MERGED`. Seeding from the ancestor is what turns each side into differences to take;
  seeding from git's own half-merged file would mean diffing against its conflict markers. The exit
  status is the answer git acts on with `trustExitCode`: `publish_resolution` recomputes every
  frame whether `MERGED` currently holds the merge, because a save followed by more typing does
  not, and a successful save publishes immediately because Save and quit can close in that same
  frame. Measured against real git: the four placeholders expand as documented, the temp files
  keep the original extension (so delta still infers the syntax), exit 0 stages the file and exit
  1 leaves it conflicted. Git may also restore a backup over the working file.
  `MergeSession` keeps expected bytes when a result restarts. A disk recovery copy and a
  result export are separate operations. Only replacing Git's destination entry resolves it.
  Hard links and symlinks to input files remain protected.
- **A close request is decided in `App::logic`, not only in `ui`.** For a minimized or covered
  window eframe runs `logic` alone (`update_logic_only`), closes unless that sent `CancelClose`,
  and never replays the request to the next drawn frame — so a guard living only in `ui` lost
  unsaved text without a prompt. `hold_close_request` runs in `logic` and is skipped in `ui` when
  `logic` already held the close for that frame (re-checking only if `logic` let it pass, so a
  same-frame edit still counts), and is not gated on visibility because eframe's `LogicOnly`
  passes skip `ui` for a window that never reports being hidden; only raising the window is.
  `a_close_request_while_the_window_is_hidden_is_held_and_brings_it_back` pins it.
- **Keep macOS Quit on the window close path.** `menu::install` creates the
  `NSApplication` subclass before clipboard or window setup. It intercepts
  `terminate:` and leaves the delegate to winit. `raw_input_hook` consumes
  pending requests as one root close event before eframe decides whether to
  close. This lets a hidden window show the same prompt and lets `main`
  return Git's status after teardown. `on_exit` rechecks Git's file and
  arms `ExitOnDrop` only for a macOS failure without an accepted window close.
  The fallback runs after the painter and window storage finish. Tests call
  `drop_exit_status_for_git` directly to avoid exiting the test process.
- **Keep the result when leaving Take mode.** `Panel::result` identifies the document.
  `ResultState::building` enables taking changes while that document is the baseline.
  `Panel::clear` preserves the result role, and a paste or file drop cannot claim it.
  `dirty` describes unsaved result work. `edited` describes divergence from an input file.
- **Keep result history separate from typing history.** `ResultState` binds each take
  to a document ID and checks its before and after text. Programmatic result writes clear
  the editor undo stack. Opening a document, discarding edits or reseeding changes the
  editor ID. Typing in the result clears the take history.
- **Preserve user choices.** `Preferences` derives effective options without saving
  temporary merge overrides. Its ordered preset list incorporates `DELTA_FEATURES` once.
  Inheritance can be paused across restarts. Failed discovery keeps saved preferences.
- **A take must not move the diff under the pointer.** `ScrollArea` keeps a pixel offset, and a
  take deletes rows above it. `take_hunk` records the taken hunk's box and puts the offset back,
  or the next difference slides out from under the cursor on every single take.
- **`Label` re-wraps a `LayoutJob` to the available width** regardless of `job.wrap.max_width`, so
  a diff laid out to exactly `--width` columns spills its last glyph onto its own line as soon as
  a scrollbar appears. `TextWrapMode::Extend` is not optional.
- **The language detector is biased towards `None`.** Prose is a normal thing to paste and delta
  renders it fine unhighlighted; prose sprayed with syntax colour is worse than plain. Ties resolve
  to "don't know". Adding needles to `RULES` makes false positives more likely — the prose tests
  are the guardrail.

### Adding a keybinding

Add one `Binding` to `keys::bindings()` — with a `group`, which is how the help overlay sections
itself — and handle its `Action` in `App::handle_keys`. Write the label through `keys::chord()`:
`⏎` exists in macOS's system font and in none of the fonts egui bundles, so a hardcoded one is a
tofu box on Linux. Tests enforce no duplicate chords, no bare keypresses (they would fire while
typing into a panel), that `ShowDiff` covers `MAX_PANELS`, and that nothing steals a standard
text-editing chord — ⌘⌫ used to clear a panel outright, which is "delete to start of line" in every
macOS text field, and the panels *are* text fields.

### Building a result

`Combine…` in the pair strip makes a result panel, which becomes the baseline and gets a whole edge
of the window — not a column in the panel row, where the buffer being authored would get a sixth of
a 260 px strip. `ResultPlacement` chooses which edge: bottom costs the diff no width, a side costs
about 11 columns of 157 at a 1600 px window and shows the whole result at once. Each placement has
its own panel id, since egui remembers a panel's size against its id and a height dragged at the
bottom is not a width at the side. Each difference gets a control row in place of delta's hunk header;
taking one splices the candidate's lines into the result and schedules a render, and the controls
are live exactly while `is_fresh()` — there is no second notion of "is what I see current".

Saving a result refuses a path another panel is bound
to, reports a failed write the way `Panel::bind` reports a failed read, and does not bind the path
as `Panel::path` — that would switch on *Reload from disk*, *Discard my edits* and *Follow changes
on disk* in the result's own menu, three one-click ways to destroy the merge.

### Panels

Two by default, up to `MAX_PANELS` (6). delta is two-way: one panel is the **reference** and the
rest are diffed against it, one tab per pair. There is no N-way diff and there is not meant to be.

A panel is a **buffer that may be backed by a file**, and `Panel::edited` is the difference.
The GUI always hands delta a buffer snapshot (`Panel::snapshot()`) and passes the path's extension
as `--default-language`: a live path could change between building the render key and delta
opening it, giving output that belongs to neither. Typing sets `edited`, meaning the buffer has
diverged from the file: Compare re-reads an untouched file-backed panel from disk first, and an
edited one offers "reload"/"discard my edits" instead. Without that flag, typing into a
file-backed panel was silently discarded: the file was re-read while the panel showed something
else. Following a file on disk (`Panel::watch`) skips edited panels, so a save cannot destroy
typing, and only file-backed panels offer it — there is nothing for a paste to follow.

## Style

`.github/workflows/release.yml` is **generated** by `dist` from
`dist-workspace.toml` — change the config and run `dist generate`, never the YAML.
Releases are cut by pushing a `v*` tag; `RELEASING.md` is the runbook. `installers`
holds only the shell installer, which downloads release assets anonymously from the
public repository. Homebrew is off only because no tap repository, and no token that
can write to one, exists yet. The release matrix deliberately omits Windows, because
`/dev/fd/N` and the process-group kill are `#[cfg(unix)]`, and omits a macOS `.app`,
because a Finder-launched GUI inherits launchd's `PATH` and `Delta::discover` would
not find a Homebrew delta.

`docs/reference.md` is **generated** — edit `crates/delgui/src/docs.rs` and re-bless it,
never the Markdown. The generator is compiled only under `cfg(test)`, and its guards are the
point of it: each `describe_*` is an exhaustive `match` with no wildcard arm, and the default
`Settings` and the `Options` the app builds from them
(`app::render_options(&app::preferred_options(..))`, not `Options::default()`, so the appendix
prints the pipeline a fresh window runs) are destructured field by field, so adding an `Action`,
an enum variant or a persisted field fails to compile until it has been documented. It must never
read the environment — discovering the local delta version or gitconfig would bake this machine
into the golden file — and chords are stored as both spellings for the same reason. The
hand-written pages are guarded too: `hand_written_docs_name_real_chords` holds every `<kbd>` in
`README.md` and `docs/*.md` to a `keys::bindings()` spelling, the capture chord or Esc, and
`GIT_SETUP` in `main.rs` is the one Git recipe `--help` and the reference print; `docs/git.md`
copies it by hand, and `the_git_recipe_is_the_same_in_help_and_reference` holds that copy to
it.

Comments explain *why*, especially where a line encodes a measured finding about delta or the
platform; the existing code is dense with these and matching that density is the house style.
Commit messages follow the same rule — a short imperative subject, then prose explaining the
reasoning and what a test now pins down.

Doc comments follow the standard Rust convention (RFC 1574 and the API Guidelines), and the
workspace `[lints]` table in `Cargo.toml` enforces it: every public item, field and variant has a
`///` comment whose first line is a standalone summary sentence; a `pub fn` returning `Result`
has an `# Errors` section, one that can panic has `# Panics`, an `unsafe fn` has `# Safety`;
identifiers in prose are backticked; intra-doc links resolve and public docs do not link to
private items. CI runs clippy and `cargo doc` with warnings denied, so an undocumented item fails
the build. A field doc that restates the field name is worse than none; say what the value means
and when it arises. `# Examples` are welcome only where the doctest needs no delta binary.

## Open items

Listed at the bottom of `docs/research.md`: CJK glyph coverage (measured — no stock macOS CJK font
is double-width, so `fonts::probe` warns rather than fixes), whether delta should run in a file
panel's repo directory, and per-line takes (a difference is git's unit, which at zero context is
one contiguous change).

One thing that list used to hold and no longer should:

- **Search in the diff is built.** ⌘F opens a find bar over the *rendered* text — a literal,
  case-sensitive substring scan of the parsed rows (`PreparedLayout::matching_rows`) that counts
  matches, walks them with Previous/Next, and scrolls to the matching line with
  `PreparedLayout::row_top` — arithmetic, so the row need never have been shaped. It
  does not highlight the match, and it has no regex or case toggle. Being able to do this at all is
  half of why the architecture parses ANSI rather than embedding a terminal.
