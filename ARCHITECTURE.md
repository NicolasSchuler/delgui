# Architecture

`delgui` is a two-crate Rust workspace: a frontend-agnostic diff/merge core (`delgui-core`) and an `egui`/`eframe` desktop GUI (`delgui`). Every rendered line comes from running `git diff --no-index` and piping that patch through the real `delta` binary.

## Module Map & Allowed Dependencies

```text
crates/delgui-core  (zero GUI, serde, or CLI dependencies)
  Pure domain (no I/O, no subprocesses):
    ansi         ANSI byte stream -> styled Line / Span / Color
    merge        unified diff Hunk parsing, verification and splicing; what two sides changed in
                 one ancestor, what a result lacks of it, and what taking a hunk does
    markers      (private; re-exported via merge) maps --hunk-label rows -> hunks [-> ansi]
    language     prose-biased syntax heuristic
    fit          rows and columns for long lines, chosen from the patch [-> merge]
  Subprocess & OS adapters:
    process      (private) bounded child runner, /dev/fd pipes, Cancel, timeouts
    programs     (private) finds delta and git on PATH, then in INSTALL_FOLDERS
    delta        Git/delta discovery, Options, fingerprint, diff/render [-> process, programs, merge, fit]
    config       local Git/delta config and ordered presets [-> delta, process]
    watch        parent-directory FileWatcher with rename rebinding (notify)
  Core facade:
    comparison   compare() -> Comparison, the entry point for everything drawn; exact_hunks() ->
                 verified Hunks without a rendering [-> delta, config, ansi, markers, merge, fit]

crates/delgui  (depends on delgui-core + egui/eframe + OS crates)
  Composition root & CLI:
    main         CLI dispatch, delta/git startup checks, exit status, settings/fonts/theme/hotkey/menu wiring
    cli          OS-string argument parser (literal paths, --, --mergetool)
  Application state & coordination:
    app          frame loop, UI composition, scheduling, focus, close guards (delegates state and views)
    app/document         Panel buffers, DocumentId, revisions, snapshots, the input editor [-> delgui-core, files]
    app/result           ResultState, seed, bounded take undo/redo [-> delgui-core::merge]
    app/merge_session    Git MERGED destination, expected bytes, exit resolution [-> files]
    app/files            bounded reads, inode/entry checks, atomic writes
    app/follow           watcher subscriptions and per-path reload deadlines [-> delgui-core::watch]
    app/render_controller single-flight worker, Cancel, RenderKey cache and last failure [-> delgui-core::comparison]
    app/messages         what went wrong or is left to do, and the button for it [-> desktop, render, ui::Tone]
    app/navigation       per-pair hunk, Find, and scroll positions
    app/preferences      committed settings, drafts, discovery, effective Options [-> settings, core]
    app/reader_tree      frames that go without an accessibility tree
  Application views (impl App; draw one area of the window and turn clicks into App calls):
    app/panel_view       input panels, their headers and menus, the comparison strip
    app/diff_view        diff, navigation row, Find bar, take controls, empty states [-> render]
    app/result_view      the band the result is edited in
    app/settings_view    settings drawer [-> settings, fonts]
    app/dialogs          help and the questions before discarding, quitting or saving [-> keys]
  Presentation & platform leaves:
    theme        colour/spacing/type Tokens -> egui Visuals (no app deps) [-> fonts]
    ui           reusable styled controls [-> theme]
    render       arithmetic row layout, viewport-only shaping, AccessKit [-> delgui-core::ansi, theme, ui]
    keys         single keymap table and platform chord formatting
    fonts        system font discovery, read-fonts validation, monospace probing
    settings     RON persistence + #[serde(remote)] mirrors [-> delgui-core::delta, fonts, app constants]
    hotkey       global capture shortcut + hotkey/linux.rs X11 adapter [-> app constants, keys]
    menu         (macOS) NSApplication subclass routing Quit to window close guard
    desktop      system file dialogs and clipboard text; tests queue the answers
  Test-only harnesses:
    docs         (#[cfg(test)]) generates & enforces docs/reference.md, <kbd> chords, GIT_SETUP
    app/showcase offscreen egui_kittest screenshot generator
    app/tests/window   whole headless window, driven by accessible names (journeys, look, random_use)
    app/tests/painter  CPU painter for the tests that look at pixels
```

**Dependency rules:** `delgui` → `delgui-core` (never reversed). Pure modules in `delgui-core` (`ansi`, `merge`, `markers`, `language`, `fit`) never import `process`, `delta`, `config`, or `watch`. Leaf UI modules (`theme`, `ui`, `render`, `keys`, `fonts`, `cli`) never depend on `app` state. Drawing happens in `app.rs`, in the application views, and in `ui` and `render`; the other `app/*` modules own state and draw nothing. The one exception is `Panel::edit` in `app/document`, which builds the input editor.

## Declared Axes of Change

Extend along these seams without modifying unrelated core logic:
1. **Additional frontends** (e.g., terminal/ratatui) consuming `delgui-core`'s public API (`comparison::compare`, `Delta`, `ansi`, `merge`, `watch`, `config`).
2. **Diff/view options & `delta` flags** via `settings::Settings` → `app/preferences` → `delgui_core::delta::Options` (+ `fingerprint()` and exhaustive `docs.rs` guards).
3. **Keyboard actions** declared once in `keys::bindings()`, handled in `App::handle_keys`, guarded exhaustively in `docs.rs` and `keys` tests.
4. **Syntax-detection rules** via `RULES` in `delgui_core::language`, gated by prose false-positive tests.
5. **Platform adapters** behind `#[cfg(...)]` in `menu.rs`, `hotkey/linux.rs`, and Unix helpers in `process.rs`.
6. **Extracting cohesive UI/state pieces out of `app.rs`** into focused `app/*` submodules.

## Non-Extension Points (Keep Concrete)

- **Diff/render backend:** `git diff --no-index` + real `delta` are hard dependencies; do not add a fallback renderer or mock `DiffEngine` trait.
- **Comparison arity:** Always two-way (one reference vs. up to `MAX_PANELS = 6` candidates); no N-way diff abstraction.
- **Take granularity:** Zero-context contiguous Git hunks; no speculative line-level or AST merge traits.
- **Concurrency & layout:** Concrete `std::thread` + `mpsc` + `Cancel` workers and arithmetic `PreparedLayout`; no async runtime (Tokio) or generic layout plugin layer.

## Core Invariants

- **Single patch truth:** Core runs `git diff --no-index` once and outside every repository, pipes that exact patch to `delta`, and derives equality, Copy diff, and verified merge hunks from it. Merge mode pins zero context, exact matching, and Myers without indent heuristic on a copy of preferences.
- **Immutable snapshots & cheap keys:** GUI sends `Panel::snapshot()` via `/dev/fd/N` pipes; `RenderKey` tracks `(DocumentId, revision)` + `Options::fingerprint()`. Only an exact fresh match authorizes Take or Copy; cancelled/late worker results never overwrite newer state.
- **Sync UI vs. background workers:** Each comparison runs Git and delta on a worker with `Cancel` and bounded limits. The language list, a retry of the theme and gitconfig lists, and the font scan have workers without `Cancel`, and file events arrive on the watcher's thread. The rest runs on the UI thread and can hold it up: every file read, reload and save. Before the window opens, `main` checks delta and Git and reads the theme and gitconfig lists, all four at the same time, and waits for them. `render` keeps drawing cheap by shaping only the 192-row chunks near the viewport.
- **Validation & safety boundaries:** Enforce `MAX_PANEL_BYTES` / `MAX_TARGET_BYTES` at ingress, validate user fonts with `read-fonts` before `epaint`, write files atomically, protect Git `MERGED` targets in `MergeSession`, and run close/Quit guards in `App::logic` (handling hidden windows and macOS `terminate:`).

Measured justifications and test-pinned edge cases live in [docs/design-constraints.md](docs/design-constraints.md) and [docs/research.md](docs/research.md).
