# Architecture and correctness plan

> **A finished record, not a list of open work.** This plan followed the review of `7659442`
> and was finished on 12 December 2026. Release 0.3.0 contains the result. Open items are in
> the [design research](research.md#open-items) and in the
> [checks for the next desktop pass](qa/README.md#open-items-from-the-last-review). Module
> boundaries are in [ARCHITECTURE.md](../ARCHITECTURE.md).
>
> Test counts, versions and timings below are those of that day. Two checks covered less than
> their text says. The one for the render controller looked at late completions, not at an error
> that disappears when the next render starts. The one for hostile Git settings left out
> attributes files, `diff.orderFile` and the folder delgui is started in.

The review of `7659442` found that a displayed difference, the document it edits and
the file Git expects can each outlive the state used to identify them. The first
goal is to make wrong edits, false equality and silent overwrites impossible on
the reproduced paths. The second is to give each rule one owner.

Keep the two crates. Preserve the single Git patch used for display, copying
and hunk arithmetic, immutable worker inputs, bounded subprocesses, cancellation,
large-input scheduling, viewport shaping, shared shortcut documentation and
locked, field-wise preference merging. Keep existing public core operations
available while migrating the GUI to a higher-level comparison API.

Checked items have implementation and local regression evidence. See
[verification](#verification-and-delivery) for the original checks and
[native validation](coverage-and-performance-plan.md#native-validation)
for the follow-up on macOS and Linux.

## First protect the bytes users read, edit and save

- [x] **Git invocation.** Parse OS arguments once into a launch mode. Treat the
  four operands after `--mergetool` as paths, support `--` for ordinary paths,
  keep help and version usable without delta and update the difftool recipe.
  Exercise flag-like and non-UTF-8 names, bad arity and the actual executable.
  In a disposable conflict check exit status, working bytes and unmerged index
  entries together, including a file named `--version`.
- [x] **Document replacement.** Give each document stable identity across
  reordering. Change its version on every edit and replace its identity or
  generation on clear, load, reload, paste and reseed. Derive the comparison
  key and editor ID from these lifetimes. Centralize mutations and snapshot
  creation. Reject stale actions at Take and late worker results at acceptance.
  Test identical pastes followed by a changed baseline, cached deletion followed
  by fresh paste, late completion and copied patch contents.
- [x] **Editor history.** Keep typing undo local to a document, including when
  panel positions change. Reset it on replacement and programmatic result edits.
  Exercise focused Undo after reseeding, opening, reloading and removing a panel.
- [x] **Git destination.** Give a merge session sole ownership of the target,
  expected bytes, verified saves and resolution decision. Retain the expected
  bytes across result restarts. Distinguish the entry replaced by rename from
  inode aliases protected as inputs. Use separate save, save-as and export
  operations. Test save then reseed, an intervening external edit, hard-link
  export followed by a plain save, symlinks, missing files and write failure.
- [x] **Unresolved exit.** Warn that Git may restore its backup on failure.
  Offer to preserve the current disk version separately from the result.
  Confirm with a disposable Git invocation that the preserved copy survives
  rollback, failure leaves the conflict unresolved and success stages the
  intended result. Update Git help and recovery instructions.
- [x] **Native termination.** Route macOS application Quit through the same close
  decision as window close, including hidden windows. Preserve normal eframe
  teardown and final Git status. Exercise external Quit, menu Quit and cancelled
  termination with unsaved edits and resolved and unresolved merges on macOS.
- [x] **Comparison truth.** Determine equality from the filtered patch. Preserve
  content on ambiguous marker mapping, explain unavailable actions and disallow
  unsafe takes. Align blank-row checks for drawing, navigation, Copy and Find.
  Test `␟foo` versus `␟bar` with numbers and headers hidden, fill-only blank
  additions, deliberately ignored differences and an unmappable render.
- [x] **Ordered actions.** Translate key events in arrival order, preserving
  aliases, repeat guards, editor-first processing and modal boundaries.
  Resolve navigation before applying a dependent Take. Test Next then Take
  and Take then Save in both orders within one frame. Assert exact saved bytes.
- [x] **Visible keyboard target.** Keep virtualized controls outside the viewport
  out of the tab order or reveal them before activation. Preserve accessibility
  and selection. Exercise Tab, Space and Enter with the real controls after
  scrolling a 300-hunk comparison, then switch candidates.

## Make each state transition belong to one component

The [application modules](../crates/delgui/src/app/) own the state below.
`App` still coordinates the frame, UI, native dialogs, focus and close requests.
Its [test fixtures](../crates/delgui/src/app/tests.rs) are shared by suites grouped
[by responsibility](../crates/delgui/src/app/tests/). Core remains free of UI types.

| Owner | Interface and invariants | Acceptance check |
| --- | --- | --- |
| GUI documents | Open, replace, edit, clear and snapshot. Position only controls display order. | Reordering retains identity and unrelated edits leave the current pair valid. |
| GUI result | Start, reseed, take, undo and redo. Own the seed, generation, dirty state and history budget. | Old takes cannot affect a restarted result. Leaving take mode retains the result. |
| GUI merge session and file operations | Bounded reads, entry and alias comparisons, atomic replacement, save, export and final resolution. | Starting over preserves disk expectations. Export to a separate entry cannot resolve or retarget Git. Choosing Git's exact destination confirms replacement. |
| Core comparison | Return equal or changed with patch, rows, warnings and explicit hunk availability. Keep failures distinct. Separate Git range arithmetic from delta marker interpretation. | A frontend needs no duplicate parsing or verification. Compare real delta output with existing fidelity fixtures. |
| Core process runner | Isolate pipe handling, cancellation, timeouts, limits and diagnostics. Reuse for configuration discovery. | Bound failed and hanging commands. Retain descriptor, cancellation and concurrent render tests. |
| GUI render controller | Request and poll jobs. Store key, cancel token and start time together. Separate last displayable comparison from current actionable comparison. | Out-of-order completion cannot enable stale editing, obscure errors or trigger retry loops. Large manual comparisons remain usable. |
| GUI following | Own registrations, changed paths, deadlines and reload decisions. | Unrelated changes leave the displayed pair alone. Unsaved edits survive reloads. |
| GUI navigation and renderer | Scope hunk, Find and scroll state to the comparison. Keep geometry, shaping, selection and accessibility in the renderer. | Switching pairs restores or clamps navigation. Test selection across culled chunks and document changes. |
| GUI commands and lifecycle | Use named actions for saving, seeding and confirmations. Keep focus restoration and native input in the adapter. | A modal stops later destructive actions. Hidden and visible close requests reach the same decision. |
| GUI preferences | Own committed settings, draft values and derivation of effective options. | A temporary mode or a failed discovery cannot silently rewrite the saved configuration. |

## Harden the remaining interfaces

- [x] **Filesystem events.** Handle rescan before filtering event kinds. Detect and
  rebind replaced parent directories. Debounce per path without starving other
  files. Test synthetic lost events, a second write after directory recreation,
  and the full notification, buffer reload, cache and rerender sequence.
- [x] **Git options.** Pin inter-hunk context for zero-context operations and
  remove conflicting `GIT_DIFF_OPTS`. Check two separated edits under hostile
  inherited settings. Derive whole-file context from the admitted size and
  search for a sentinel beyond a million blank lines.
- [x] **Feature precedence.** Preserve ordered selections through discovery,
  display, persistence and restart. Apply `DELTA_FEATURES` once. Preserve
  selections when inheritance is disabled. Compare conflicting presets,
  explicit empty selection and an inheritance toggle across restart.
- [x] **Discovery failures.** Distinguish unavailable and empty catalogs.
  Preserve preferences on errors, surface actionable diagnostics and retry.
  Check transient theme, language and Git discovery failures.
- [x] **Input bounds and responsiveness.** Bound merge snapshots and verification
  reads, reject special files and check lengths early. Apply size limits to
  file, editor, clipboard and hotkey ingress before committing content. Test
  oversize input, replaced destinations and queued captures. Measure same-size
  edit checks, reloads and language discovery before moving slow work off the UI
  thread. Record the workload and frame impact.
- [x] **Editing and Find.** Commit ignore expressions only on confirmation or
  focus loss. Verify that typing an incomplete expression changes neither the
  current key nor saved preferences. Handle Return in Find before focus is lost
  and verify forward and backward navigation with key events.
- [x] **Core contracts.** Validate reversed and out-of-bounds hunk ranges before
  slicing, check header arithmetic and include the working directory in render
  identity. Test malformed public values and differing configuration roots.
- [x] **Links.** Advertise opening only when supported and the destination is
  meaningful. Test temporary descriptor links and actual document provenance.
- [x] **Worktree setup.** Verify shared Git identity and require explicit opt-in
  for private environment files. Test with unrelated disposable repositories,
  linked worktrees and existing overrides using dummy data.
- [x] **Maintenance.** Correct stale comments about merge mode, mapping, editor
  history, watch coverage and input snapshots. Update contributor guidance,
  user documentation, generated reference and changelog as behavior changes.
  Review the five generated release workflow diagnostics through the dist
  configuration or generator. Keep generated files reproducible.

## Verification and delivery

### Original local results

The locked macOS workspace suite initially ran 412 tests across six binaries. All passed.
Nextest skipped the two image generators and two manual timing probes. The
panel timing probe was run separately. Three doctests, strict Clippy and
rustdoc, the generated reference, ShellCheck, the disposable worktree tests
and linting the hand-written CI workflow passed. The toolchain was Rust
1.100.1 with Git 2.56.1 and delta 0.23.0. That initial pass needed no
dependency or profile format changes; the follow-up in
[coverage-and-performance-plan.md](coverage-and-performance-plan.md) later
added `memchr` to `delgui-core`, adjusted the macOS `objc2-app-kit` features
for native Quit and added two more timing probes.

- [GUI transitions](../crates/delgui/src/app/tests/transitions.rs) cover stale
  completions, editing, exact saved bytes, switching a focused take button
  between candidates and actual filesystem notifications through to Copy diff.
  These tests use headless egui. The watcher tests used native macOS events.
- [Git integration](../crates/delgui/tests/cli.rs) drives the executable for
  help and usage errors, including the flag-like filename in a disposable
  conflict with an extra operand. The parser tests cover exactly four operands.
  Separate stand-in tools exercise Git's rollback, retained copies, unmerged
  entries and successful staging. The application recovery tests check the
  actual copy operation. They do not operate a native save dialog.
- [Comparison tests](../crates/delgui-core/tests/fidelity.rs) use real Git and
  delta plus controlled failing processes. The whole-file test in
  [GUI transitions](../crates/delgui/src/app/tests/transitions.rs) checks the
  filtered patch for a sentinel 1,000,005 blank lines away from a change.
  It avoids rendering a million rows. The [merge tests](../crates/delgui-core/tests/merge.rs)
  exercise the action ranges separately. One concurrent in-process Git test
  reported a transient `/dev/fd` error during development. Ten focused retries
  and the isolated workspace suite passed. The cause was found later: macOS can
  answer `EBADF` when two processes look up `/dev/fd/N` at the same moment.

### UI timing and limits

`cargo test --locked -p delgui panel_update_frame_cost -- --ignored --nocapture`
runs one warmup and nine timed passes per case. On this Mac in the test profile,
the median headless egui pass with no work took 0.005 ms. The same pass making
a same-length edit to a file-backed panel took 8.98 ms at 50 KB and 12.64 ms
at 4 MB. A reload took 8.63 ms and 11.54 ms respectively. The inputs had 100-byte
lines on warm local storage. These measurements include language detection and
line counting. They exclude editor shaping, painting and worker latency.

A synchronous language listing took 15.87 ms in that probe. Language lookup
and retries now use workers. Initial Git and theme discovery and file reads
remain synchronous. Before moving reloads to a worker, measure a release build
with several watched files and slower storage. Any asynchronous reload must
check document identity, edit revision and current binding before applying bytes.

The clipboard API returns an allocated string. The 4 MB limit applies before
retaining or inserting a capture, after that one native read. A full capture
queue skips further reads. The 16 MB Git target check allows three panel-sized
inputs plus conflict markers. Save checks cannot lock out another process that
writes between verification and atomic replacement.

### What was left

1. **Desktop checks.** [The native results](coverage-and-performance-plan.md#native-validation)
   cover application termination, saving, Git status, filesystem events,
   shortcut delivery under X11 and the Rust 1.95 builds. Direct Dock selection,
   physical shortcuts on a desktop and OS logout became
   [manual checks](qa/README.md#open-items-from-the-last-review).
2. **Generated release workflow.** `actionlint` reported three `SC2086` and two
   `SC2129` messages in the generated workflow. They come from the template, and
   dist 0.34.0, pinned since, produces the same five. CI lints only the workflows
   written by hand, so nothing is left to do here.
