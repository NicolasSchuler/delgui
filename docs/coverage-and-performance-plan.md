# Test coverage and performance plan

> **A finished record, not a list of open work.** This plan followed the
> [architecture plan](architecture-plan.md) and was finished on 12 December 2026. Release
> 0.3.0 contains the result. Open items are in the [design research](research.md#open-items)
> and in the [checks for the next desktop pass](qa/README.md#open-items-from-the-last-review),
> which also took over the one check that is not ticked below. Test counts, versions and
> timings are those of that day.

Keep a comparison usable while its inputs are unchanged. Protect the text people
edit, save and return to Git. Measure each speedup on the path it changes.

**Status on 12 December 2026.** The workspace passes 431 tests on macOS,
up from 412. Production line coverage rose from 89.2% to 90.3%. Application
Quit now reaches the [unsaved-work prompt](#native-validation). A faster
[long-line prototype](#long-line-prototype) changed wrapping and cursor
positions, so both editors keep the standard text layout.

## Starting point

The 11 December 2026 audit used the working tree based on `7659442`, including
the [architecture changes](architecture-plan.md), on Apple silicon with Rust
1.100.1, Git 2.56.1 and delta 0.23.0. All 412 enabled tests and three doctests
passed. The two screenshot generators and two timing probes were outside the
normal run. Native macOS filesystem events were available.

LLVM reported 90.85% line coverage. Counting unique mapped lines in the macOS
build after removing test modules, fixtures, screenshot and documentation
generators gave 8,117 of 9,101 lines (89.2%). Core reached 92.8% and the GUI
88.4%. Of the 984 missed lines, 646 were in `app.rs`. These counts do not measure
branch coverage or prove native behaviour. Choose tests by the consequences
of a failure, especially where a helper is covered but its caller is not.

## Implementation and acceptance checks

### Following files

- [x] Keep the current comparison after an automatic reload of identical
  bytes. Still read the file and update its stamp, including after replacement
  by rename. Check that the key, Copy diff and Take remain available and no
  worker starts. Exercise a same-length edit, a failed read, recovery with the
  original bytes, paused following and explicit Compare.
- [x] Avoid detecting the language and counting lines twice when opening a
  file. Check file, paste, empty, binary and Git inputs.

The release prototype used two 45 KB panels with 50 changes. Across five
identical rewrites, the median time from the reload deadline to a usable
comparison fell from 41.6 ms to 0.31 ms. This excludes the debounce interval.

### Regressions that can lose work or misrepresent it

- [x] Deliver an already queued completion with its original, cancelled token
  after a replacement starts. Even a matching key must leave the new worker,
  cached patch and error state intact.
- [x] Cover both Take history limits (100 entries and 64 MB), undo, redo,
  diverged redo and a take exceeding the 4 MB panel limit. Check exact bytes,
  dirty state and retained history.
- [x] Exercise collisions with existing sibling files and a failed atomic
  replacement. Check the original destination, untouched colliding files and
  removal of only the temporary file owned by the failed save.
- [x] Test the drawn states for equal inputs, ignored differences, changed
  inputs with no displayable rows, and a stale empty preview. Verify what
  users can read, copy and take.
- [x] Parse RGB subparameters without treating the empty colour-space field
  as red. Compare foreground and background styles for both syntaxes, resets,
  indexed colours and malformed input. Keep the real delta fidelity matrix.
- [x] Verify that Git reads both panel buffers before opening a window. Reject
  comparisons of pipe names, empty output and failed processes. Keep the first
  diagnostic when Git supplies one.
- [x] Finish a background language lookup during a click on **Detect
  automatically**. This reproduced a failure from the full suite. Placing the
  button above the warning kept the pointer over the button until release.

### Rendering and text editing

- [x] Avoid registering invisible chunks when AccessKit is inactive. Preserve
  selection anchors, copying, keyboard focus, scroll targets and the complete
  accessibility tree. Compare 100, 1,000 and 10,000 hunks with AccessKit off
  and on.
- [x] Remove the per-escape parameter allocation in the ANSI parser. Compare
  styles, links, visible text, erase fills and diagnostics.
- [x] Benchmark Take with byte slices against the original line vectors.
  Include middle and end edits, ordinary lines and a million blank lines,
  missing final newlines, CRLF, Unicode and malformed ranges. Keep the
  simpler implementation if ordinary files regress.
- [x] Measure complete editor frames separately from the existing metadata
  and diff probes. Compare 100-byte lines and a single long line, 500 KB
  and 1 MB, before and after typing, with AccessKit both off and on.
- [x] Isolate text layout to find where a one-character edit costs time.
- [x] Prototype reuse of unchanged text within a long line. Compare it with
  the current editors using the same probe. Keep exact cursor positions and
  test selection, undo, IME input, copying and accessibility in both editors
  before adopting a change.

Delta dominated a comparison of two 450 KB Rust inputs at 160 columns.
With 5% of lines changed, choosing **Differences only** reduced median comparison
time from 277 to 124 ms. With two thirds changed it had little effect.
Preserve the user's chosen context and avoid redundant jobs first. Report
component savings separately from end-to-end results.

### Test feedback

- [x] Correct the three unmatched exact names in
  [nextest.toml](../.config/nextest.toml). Verify which tests each rule
  selects. Keep the filesystem group and process isolation. A trial that
  also added three long tests to the priority rule took 5.69 s against
  5.32 s for the existing warm run (four runs each). Leave that expansion out.
- [x] Document focused test commands and the coverage command. Compare
  warm times separately from compilation. A focused merge run took 0.12 s,
  renderer tests 0.28 s and the two parser fidelity tests 0.32 s.

On macOS, `cargo nextest list` found 24, 4, 1, 1 and 3 tests for the five
filters in file order. The last filter matched zero before qualification.
The measurements above describe earlier trials. No suite speedup is assumed.

### Native validation

- [x] Route macOS application Quit through the window close guard. Check
  unsaved panels, hidden windows, cancellation, saving and unresolved merges
  on a disposable conflict. Inspect process status, working bytes and Git index.
- [x] Type-check the locked workspace and all targets with Rust 1.95.0 on
  macOS and Linux arm64. The earlier audit also cross-checked Linux x86-64
  on stable Rust.
- [x] Run native save dialogs, Linux filesystem events, X11 registration and
  delivery, the disconnected worker and the Wayland fallback.
- [ ] Check the [desktop scenarios](qa/README.md) with physical keys on the
  target desktops. Direct selection of Quit in the macOS Dock and an OS logout
  remain unverified. Use a disposable login session for logout.

On macOS, [the application subclass](../crates/delgui/src/menu.rs) receives
`terminate:` before the event loop can end. It keeps winit's delegate and
queues one close request for eframe, including on frames without drawing.
The existing guard handles cancellation and saving. Normal teardown returns
the final Git decision to `main`.

An external `NSRunningApplication` termination request brought a hidden
window back and left the process alive. In a disposable app bundle, ⌘Q
showed the unsaved-work prompt. **Keep working** retained the text. Cancelling
the native Save dialog and then choosing **Save and quit** produced exactly
the selected bytes. A minimised Git session also showed the prompt.

| Action in a disposable Git conflict | Tool and Git status | Working file and index |
| --- | ---: | --- |
| macOS · Quit unresolved | 1 | Original conflict restored, all three stages unchanged |
| macOS · Save to Git target and quit | 0 | Working file and staged bytes matched the chosen input, no unmerged entries |
| Linux X11 · Save disk copy, then quit unresolved | 1 | External edit preserved separately, original conflict and three stages restored |

Debian 12 ran the locked suite on Rust 1.95.0 with Git 2.52.0 and delta 0.23.0.
All 430 enabled tests and three doctests passed. Both additional X11 tests
passed, one on a private Xvfb display and one with `DISPLAY` unset. With
Openbox and another client focused, sending Super+Shift+D raised delgui.
After replacing the clipboard, copying the new panel back recovered the
original bytes. The native Save dialog wrote the selected bytes in the input
folder. Three replacements by rename reached the editor. A fourth with
identical bytes left the completed render count at four, including startup.
Headless Weston rendered the comparison and reported the X11 requirement
and Ctrl+Shift+V fallback. These checks used virtual displays and software input.

Debian's Git 2.39.5 compared the names of two pipes even for identical
inputs. The new startup check compares two different short strings and
verifies both patch lines. It rejected that Git and passed on 2.52.0 and
2.56.1. See [Git requirements](install.md#requirements) for backports. In
31 paired runs with alternating order on this Mac, the median cost of the
startup check rose from 5.10 ms for `git --version` to 5.96 ms for the probe.
This is paid once per launch.

## What changed in the measured paths

The [release probes](../CONTRIBUTING.md#build-and-test) measure headless
frames. Each entry below is the median of ten process runs in alternating
order, each measuring 31 frames after three warm-ups. Values are milliseconds.

| Differences | AccessKit off, before | Off, after | AccessKit on, before | On, after |
| ---: | ---: | ---: | ---: | ---: |
| 100 | 0.066 | 0.062 | 0.098 | 0.100 |
| 1,000 | 0.113 | 0.073 | 0.159 | 0.161 |
| 10,000 | 0.606 | 0.178 | 0.816 | 0.830 |

With AccessKit active, off-screen rows still receive the responses needed for
scroll requests. The small timing differences in that column do not establish
a speedup. With it inactive, registration is now limited to rows needed for
painting, selection and copying.

The ANSI parser consumes parameter groups directly. On a 16.1 MB side-by-side
Rust diff at 160 columns, the median of 15 alternating runs fell from 148 to
108 ms. The two parsers agreed on all 24,981 rows and reported no unknown
escapes. Dedicated tests cover the colon form that this delta run did not emit.

Take locates newline boundaries with `memchr`, already in the lockfile. A
temporary differential check against the old implementation agreed on all
75,625 cases. Timings below cover the splice alone and exclude undo history
and re-rendering. Ordinary rows used 41 samples, blank rows 11.

| Input | Middle edit, before → after | Last edit, before → after |
| --- | ---: | ---: |
| 5,000 × 100 bytes | 0.117 → 0.039 ms | 0.115 → 0.071 ms |
| 39,999 × 100 bytes | 0.881 → 0.343 ms | 0.893 → 0.615 ms |
| 1,000,000 blank lines | 12.11 → 0.61 ms | 11.99 → 1.21 ms |

The ordinary-file checks also included 40- and 500-byte lines. Streaming
verification had mixed results on those inputs, so `merge::verify` stays
unchanged.

### Where editing time goes

These are median times for seven one-character edits in the headless app,
with the other panel empty and no comparison worker. Each input has the
same number of bytes as its neighbour. The timings exclude GPU presentation.

| Input | 100-byte lines, AccessKit off | One line, off | 100-byte lines, on | One line, on |
| --- | ---: | ---: | ---: | ---: |
| 500 KB | 3.4 ms | 37.4 ms | 9.5 ms | 36.5 ms |
| 1 MB | 6.1 ms | 72.6 ms | 20.6 ms | 184.6 ms |

A separate release probe timed only `Fonts::layout_job` with 1 MB of text,
12.5-point monospace and a 540-point wrap width. After appending one
character, the median of nine layouts was 1.42 ms for short lines and
62.70 ms for one line. Unchanged text took under 0.07 ms in both cases.
The installed epaint 0.36.2 caches paragraphs at newline boundaries in
`text/fonts.rs`. Editing the only paragraph invalidates the entire layout.
The two probes time different work, so their results cannot be subtracted
to estimate other frame costs.

### Long-line prototype

The experiment split a long ASCII line into pieces of up to 8,192 bytes at
soft wraps. It reused epaint's cached layouts and joined them after clearing
the artificial newline flags. The release `editor_frame_cost` probe ran
four times per build in alternating order. Each entry is the median of those
four edit medians in milliseconds. The repeated letter input favours reuse.
Compare only within this trial, since timings varied between runs.

| One line | AccessKit off, standard → prototype | AccessKit on, standard → prototype |
| --- | ---: | ---: |
| 500 KB | 52.15 → 4.09 | 63.65 → 7.24 |
| 1 MB | 106.05 → 5.67 | 112.45 → 11.60 |

**Rejected.** At a width of 600 points and a 12.5-point font, the 1 MB
case wrapped into 12,659 rows instead of 12,512. Cursor index 8,138 moved
from x = 8 to x = 7. The 500 KB case differed too, and mixed punctuation
shifted glyphs even when row counts matched. Splitting also changed the
reported unwrapped size. The Unicode control used the original layout and
matched exactly.

The [editor regression](../crates/delgui/src/app/tests/transitions.rs)
passed on both builds. It checks cross-row selection, clipboard bytes,
AccessKit text runs, undo, IME composition and the final character index
in a source panel and the result. Comparing glyph positions separately
caught the visual change those checks missed. Any future attempt should
preserve the layout engine's positioning across the entire paragraph.

## Verification

The [locked workspace checks](../CONTRIBUTING.md#build-and-test) passed on
macOS with native file notifications. Nextest ran 431 tests across six binaries
in 3.83 seconds after compilation. The four timing probes and two screenshot
generators are opt-in. The application build, three doctests, strict Clippy,
rustdoc and the generated reference check passed. The coverage run also
passed all 431 tests. A single suite timing cannot establish a speedup.

| Line coverage | Starting point | After these changes |
| --- | ---: | ---: |
| Raw LLVM report | 90.85% | 91.65% |
| Production code | 8,117 / 9,101 (89.2%) | 8,264 / 9,148 (90.3%) |
| Core | 92.8% | 94.2% |
| GUI | 88.4% | 89.5% |

Use the same exclusions as the [starting point](#starting-point) when
comparing reports. Of the 884 production lines still missed, 588 are in
`app.rs`. Both the render controller and result history now reach every
mapped production line.
