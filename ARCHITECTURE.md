# Architecture

`delgui` is a two-crate Rust workspace: a frontend-agnostic diff/merge core (`delgui-core`) and an `egui`/`eframe` desktop GUI (`delgui`). Every rendered line comes from running `git diff --no-index` and piping that patch through the real `delta` binary.

## Module Map & Allowed Dependencies

```text
crates/delgui-core  (no GUI, serde or CLI crate)
  Pure domain (no I/O, no subprocesses):
    ansi         ANSI byte stream -> styled Line / Span / Color
    merge        unified diff Hunk parsing, verification and splicing; what two sides changed in
                 one ancestor, what a result lacks of it, and what taking a hunk does [-> markers]
    markers      (private; re-exported via merge) maps --hunk-label rows -> hunks [-> ansi]
    language     prose-biased syntax heuristic
    fit          rows and columns for long lines, chosen from the patch [-> ansi, merge]
  Subprocess & OS adapters:
    process      (private) bounded child runner, /dev/fd pipes, Cancel, timeouts
    programs     (private) finds delta and git on PATH, then in INSTALL_FOLDERS
    delta        Git/delta discovery, Options, fingerprint, diff/render [-> ansi, fit, merge, process, programs]
    config       local Git/delta config and ordered presets [-> delta, process]
    watch        parent-directory FileWatcher with rename rebinding (notify)
  Core facade:
    comparison   compare() -> Comparison, the entry point for everything drawn; exact_hunks() ->
                 verified Hunks without a rendering; text_columns() -> where a hunk's text stands side
                 by side [-> ansi, config, delta, fit, markers, merge]

crates/delgui  (depends on delgui-core + egui/eframe + OS crates)
  Composition root & CLI:
    main         CLI dispatch, delta/git startup checks, exit status, settings/fonts/theme/hotkey/menu wiring
    cli          OS-string argument parser (literal paths, --, --mergetool)
  Application state & coordination:
    app          frame loop, UI composition, scheduling, focus, close guards (delegates state and views)
    app/document         Panel buffers, their header tags, DocumentId, revisions, snapshots [-> files,
                         delgui-core::{delta, language}]
    app/result           ResultState, what it was started from, bounded take undo/redo, saved or
                         copied since [-> document, delgui-core::merge]
    app/versions         the three versions Git hands over for a merge: what of them goes together by
                         itself, and what a result lacks [-> document,
                         delgui-core::{comparison, delta, merge}]
    app/merge_session    Git MERGED destination, expected bytes, exit resolution, and why a save needs
                         a second look [-> document, files, versions, delgui-core::{delta, merge}]
    app/effects          what taking each difference does, seen from the text a result was started
                         from [-> versions, delgui-core::{comparison, delta, merge}]
    app/files            bounded reads, inode/entry checks, where a link leads, atomic writes
    app/follow           watcher subscriptions and per-path reload deadlines [-> document, files,
                         delgui-core::watch]
    app/render_controller single-flight worker, Cancel, RenderKey cache and last failure [-> document,
                         effects, settings, versions, delgui-core::{ansi, comparison, delta, fit, merge}]
    app/messages         what went wrong or is left to do, and the button for it [-> desktop, document, merge_session, ui]
    app/navigation       per-pair hunk, Find, and scroll positions [-> document]
    app/preferences      committed settings, drafts, reset, discovery, effective Options [-> render_controller,
                         settings, delgui-core::{config, delta}]
    app/reader_tree      frames that go without an accessibility tree
  Application views (impl App; draw one area of the window and turn clicks into App calls):
    app/panel_view       input panels, their headers and menus, the comparison strip [-> desktop, document,
                         keys, messages, preferences, theme, ui]
    app/diff_view        diff, navigation row, Find bar, take controls, empty states [-> desktop, dialogs,
                         document, effects, keys, messages, navigation, render, render_controller, settings,
                         theme, ui, versions, delgui-core::{ansi, comparison, delta, merge}]
    app/result_view      the band the result is edited in [-> keys, merge_session, settings, theme, ui,
                         versions]
    app/editor           the text editor of the input panels and of the result, its line width, focus
                         ring, undo history and marked place [-> document, navigation, theme, ui]
    app/settings_view    settings drawer, and where the keyboard goes when it closes [-> dialogs, font_list,
                         fonts, preferences, settings, theme, ui, delgui-core::{config, delta}]
    app/font_list        the open list a font is chosen from, and the thread that draws its names
                         [-> fonts, theme, ui]
    app/dialogs          help and the questions before discarding, resetting, quitting or saving [-> desktop,
                         document, files, hotkey, keys, merge_session, messages, theme, ui, versions,
                         delgui-core::merge]
  Presentation & platform leaves:
    theme        colour/spacing/type Tokens -> egui Visuals [-> fonts]
    ui           reusable styled controls [-> theme]
    render       arithmetic row layout, viewport-only shaping, AccessKit [-> grid, theme, ui, delgui-core::ansi]
    grid         delta's columns: where characters, colours and box-drawing lines go in a row [-> fonts]
    keys         single keymap table; chord labels are made from the keys
    fonts        system font discovery, read-fonts validation, the installed set, monospace probing
    settings     RON persistence + #[serde(remote)] mirrors [-> app constants, fonts, delgui-core::delta]
    hotkey       global capture shortcut + hotkey/linux.rs X11 adapter [-> app constants, desktop, keys]
    menu         (macOS) NSApplication subclass routing Quit to window close guard
    desktop      system file dialogs, clipboard text and drags; tests queue the answers [-> pointer]
    pointer      (macOS) where files are being dragged over the window, asked of AppKit
  Test-only harnesses:
    docs         (#[cfg(test)]) generates & enforces docs/reference.md, <kbd> chords, GIT_SETUP
    docs/imports what each module takes from the others, for the rules below
    app/showcase offscreen egui_kittest screenshot generator
    app/tests/window   whole headless window, driven by accessible names (journeys, inputs, closing,
                       look, random_use)
    app/tests/painter  CPU painter for the tests that look at pixels
```

**Dependency rules**, checked against the sources by `docs::tests::the_modules_keep_to_the_dependency_rules`:

- `delgui` depends on `delgui-core`, never the other way round. The only crates that `delgui-core` depends on are `anstyle-parse`, `libc`, `memchr`, `notify` and `unicode-width`.
- An arrow in the map names every other module that a module uses. `main` and `app` have none: they put the rest together. What `app` itself declares is there for every `app/*` module, and other modules take only constants from it.
- Pure modules in `delgui-core` (`ansi`, `merge`, `markers`, `language`, `fit`) never use `process`, `programs`, `delta`, `config`, `watch`, `comparison`, `libc`, `notify`, `std::env`, `std::fs`, `std::io`, `std::net`, `std::os`, `std::process` or `std::thread`.
- Leaf UI modules (`theme`, `ui`, `render`, `grid`, `keys`, `fonts`, `cli`) never use `app`.
- Application state other than `app` itself draws nothing. It never uses `theme`, `render` or `ui`, except for `ui::Tone`, which says how much a message matters.
- Widgets and painting are for `app`, the application views, `theme`, `ui`, `render`, `grid` and `fonts`. All that other modules use of `egui` is `Context`, `Event`, `Id`, `InputState`, `Key`, `Modifiers`, `Pos2`, `pos2`, `RawInput`, `ThemePreference`, `ViewportBuilder`, `ViewportCommand`, `ViewportEvent` and `ViewportId`.

## Declared Axes of Change

Extend along these seams without modifying unrelated core logic:
1. **Additional frontends** (e.g., terminal/ratatui) consuming `delgui-core`'s public API (`comparison::compare`, `Delta`, `ansi`, `merge`, `watch`, `config`).
2. **Diff/view options & `delta` flags** via `settings::Settings` → `app/preferences` → `delgui_core::delta::Options` (+ `fingerprint()` and exhaustive `docs.rs` guards).
3. **Keyboard actions** declared once in `keys::bindings()`, handled in `App::handle_keys`, guarded exhaustively in `docs.rs` and `keys` tests.
4. **Syntax-detection rules** via `RULES` in `delgui_core::language`, gated by prose false-positive tests.
5. **Platform adapters** behind `#[cfg(...)]` in `menu.rs`, `pointer.rs`, `hotkey/linux.rs`, and Unix helpers in `process.rs`.
6. **Extracting cohesive UI/state pieces out of `app.rs`** into focused `app/*` submodules.

## Non-Extension Points (Keep Concrete)

- **Diff/render backend:** `git diff --no-index` + real `delta` are hard dependencies; do not add a fallback renderer or mock `DiffEngine` trait.
- **Comparison arity:** Always two-way (one reference vs. up to `MAX_PANELS = 6` candidates); no N-way diff abstraction.
- **Take granularity:** Zero-context contiguous Git hunks; no speculative line-level or AST merge traits.
- **Concurrency & layout:** Concrete `std::thread` + `mpsc` + `Cancel` workers and arithmetic `PreparedLayout`; no async runtime (Tokio) or generic layout plugin layer.

## Core Invariants

- **Single patch truth:** Core runs `git diff --no-index` once and outside every repository, pipes that exact patch to `delta`, and derives equality, Copy diff, and verified merge hunks from it. What a take does is worked out from two more exact diffs, against the text the result was started from. Merge mode pins zero context, exact matching, and Myers without indent heuristic on a copy of preferences.
- **Immutable snapshots & cheap keys:** GUI sends `Panel::snapshot()` via `/dev/fd/N` pipes; `RenderKey` tracks `(DocumentId, revision)` + `Options::fingerprint()`. Only an exact fresh match authorizes Take or Copy; cancelled/late worker results never overwrite newer state.
- **Sync UI vs. background workers:** Each comparison runs Git and delta on a worker with `Cancel` and bounded limits. The language list, a retry of the theme and gitconfig lists, the font scan and the names in an open font list have workers without `Cancel`, and file events arrive on the watcher's thread. The rest runs on the UI thread and can hold it up: every file read, reload and save, and a save for Git compares the result with Git's versions first. Before the window opens, `main` checks delta and Git and reads the theme and gitconfig lists, all four at the same time, and waits for them. With `--mergetool` it then waits for two diffs, which show what goes together without a decision. `render` keeps drawing cheap by shaping only the 192-row chunks near the viewport.
- **Validation & safety boundaries:** Enforce `MAX_PANEL_BYTES` / `MAX_TARGET_BYTES` at ingress, validate user fonts with `read-fonts` before `epaint`, write files atomically, protect Git `MERGED` targets in `MergeSession`, and run close/Quit guards in `App::logic` (handling hidden windows and macOS `terminate:`).

Measured justifications and test-pinned edge cases live in [docs/design-constraints.md](docs/design-constraints.md) and [docs/research.md](docs/research.md).
