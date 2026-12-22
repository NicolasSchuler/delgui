# Changelog

All notable changes to this project are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- Each stable release opens a pull request on the Homebrew tap. It used to push
  a generated formula over the maintained one. `brew` installs the new version
  after the pull request is merged.

## [0.3.1] - 2026-12-19

### Added

- Release archives now publish GitHub build provenance attestations alongside
  their SHA-256 checksums.

### Changed

- Linux x86_64 release builds and release packaging jobs now run on `ubuntu-24.04`
  instead of `ubuntu-22.04` (glibc 2.39).
- Shortened the `delgui` package description to fit Homebrew formula guidelines.
- Hardened CI and Pages workflows with pinned action commits, least-privilege
  permissions, dependency policy checks (`cargo-deny`), workflow security checks
  (`actionlint`, `zizmor`), secret scanning (`betterleaks`), and weekly Dependabot
  updates.

## [0.3.0] - 2026-12-17

### Added

- Release archives include `docs/`, `llm.txt`, and `llms.txt`, so the README's links to the
  user docs, model guides, and screenshots work in an unpacked archive, against the docs of the
  version it ships.
- A [searchable online manual](https://nicolasschuler.github.io/delgui/)
  with a paste-and-merge tutorial, task guides, a shortcut index, and
  [workspace Rust API docs](https://nicolasschuler.github.io/delgui/api/).
  `llms.txt` and `llm.txt` link assistants to the same documentation.
- The README and manual use the new Folded Moth icon. Download the navy tile
  or the transparent PNG and SVG from the [documentation home](docs/README.md).
- Releases include a shell installer (`delgui-installer.sh`) and publish a Homebrew formula
  (`brew install NicolasSchuler/tap/delgui`) that declares `git-delta` and `git` as runtime
  dependencies.
- `delgui --help` names the requirements and links to the documentation.
- `delgui -- FILE...` accepts literal paths starting with a dash. The Git difftool
  setup now uses this separator. All four `--mergetool` arguments are literal paths.
- Find shows which context it searched. After a miss in a limited-context comparison,
  **Search whole file** expands the context and keeps the query.
- File panel headers say **following** while disk changes are followed, beside the paused
  and reload-failed marks they already showed.
- Git difftool shows the filename with **Before** or **After**. Added and deleted files
  show **Absent before** or **Absent after** on the missing side.
- Before quitting a merge unresolved, **Save disk copy…** can keep an earlier save
  or an external edit in a separate file before Git restores its backup.
- Settings can retry failed theme and Git discovery. The language menu checks
  extensions in the background and offers a retry if delta could not list them.

### Changed

- Updated dependencies: egui and eframe 0.36.2, notify 8.2.2, arboard 3.7, rfd 0.18 and
  global-hotkey 0.10. On macOS, global-hotkey 0.10 refuses a capture shortcut that another
  application already holds, so `--hotkey` reports it as unavailable instead of registering
  a shortcut that never fires.
- The README is now a short introduction; the user guide, install, Git and troubleshooting
  pages live in `docs/`.
- `docs/reference.md` is ordered by task, with how delgui runs delta in a closing appendix.
- Large comparisons with many differences spend less time on off-screen
  rows when accessibility is inactive. Screen readers still reach every row.
- Taking a difference now copies the three relevant text slices directly,
  reducing temporary memory use on files with many short lines.
- The 4 MB panel limit also applies to typing, pastes, clipboard captures and
  taking differences. The capture queue holds six presses and reports overflow.
  Git target verification is limited to 16 MB and requires a regular file.
- Worktree seeding checks repository identity. Copying private environment files
  now requires `--copy-env`.

### Fixed

- On macOS, application Quit (including from the Dock, AppleScript, or when delgui is hidden
  or minimised) now uses the same unsaved-work prompt as closing the window, and exits with
  status 1 when a Git merge is not saved so Git leaves the file conflicted instead of staging
  it.
- Startup detects Git versions that compare pipe names and display false
  differences on Linux. Use Git 2.42 or newer with named pipe support.
- A late language lookup warning no longer moves **Detect automatically**
  during a click.
- RGB colours with an empty colour-space field in a colon-separated ANSI
  escape now keep all three components.
- Replacing a panel or restarting a result invalidates the previous document's
  diff and typing history. Undo and Take cannot restore earlier document contents.
- Restarting a merge retains the last verified Git save. Exporting over a different
  entry that links to Git's file cannot retarget Save or mark the conflict resolved.
- A filtered Git patch determines equality. Ambiguous hunk markers preserve file
  text, and changed blank lines remain visible and selectable.
- Navigation, Take and Save respect shortcut order. Tab skips hidden take buttons.
  Switching candidates keeps navigation and pending scroll changes separate.
- Return and Shift+Return move between Find matches. An incomplete ignore expression
  stays out of the comparison until confirmed or the field loses focus.
- Whole-file context covers the panel limit. Inherited Git context settings can no
  longer join independent changes while building a result.
- Feature choices keep their order and survive disabling configuration inheritance
  across restarts. A failed discovery no longer clears saved selections.
- Following files handles rescans and replaced parent directories, with an
  independent reload deadline for each path. Saving identical bytes keeps
  the current diff, Copy diff and Take available.
- With `--hotkey`, clipboard capture responds while delgui is idle in the background.
  delgui reports an unavailable shortcut in the window, including on Wayland.
- Paste into a fresh panel now preserves text selected in the focused editor. It fills an
  empty panel or adds one, and shows the new candidate against the baseline.
- Opening or dropping a file into a candidate panel selects its comparison.
- **Wrap** allows eight continuations per side-by-side line, enough to reveal more changes in
  narrow comparisons. Longer lines are marked as truncated to keep rendering bounded.
- **Copy diff** includes the baseline and candidate labels and marks removed and added lines
  with `-` and `+`, including when copied from a side-by-side view.
- The first result Save dialog opens in the source folder when all file-backed inputs share it.
- After saving a merge, the status tells you when to close the window and return to Git.
  Editing the result or changing the saved target on disk updates that status.
- Following files on Linux no longer reports a watcher failure when a deleted
  directory's watch has already been removed by the filesystem backend.
- The source build requirement now states Rust 1.95, as required by the GUI
  dependencies. CI checks that compiler explicitly instead of using stable.
- A binary file opened from Git difftool keeps its **Before** and **After** labels and says
  that the file is not text and cannot be shown, instead of the first-run screen.
  Its tooltip shows the source path.
- A folder on the command line is reported as a folder. Two folders, which is what
  `git difftool --dir-diff` passes, say to run `git difftool` without `--dir-diff`.
- With more than six files on the command line, the notice names the files that were not
  loaded.
- `--paste` says in the window when the clipboard held no text and the paste was skipped.
- A file that cannot be read is reported with the system's reason. Only a file that is not
  UTF-8 is described as not being text.
- A missing or outdated delta shows the startup dialog only when delgui was not started from
  a terminal. The message is still printed to stderr, and the exit status is still 1.
- The outdated-delta message names the version once: "found delta 0.17.0".
- **Save as…** suggests the result's current file name and folder once it has been saved.
  In a merge, **Export copy…** suggests a name built from Git's file, such as
  `notes.copy.txt`, in that file's folder.
- When Git's file changed on disk after the merge was saved, the quit prompt no longer
  offers a save that would be refused. It says that the file changed and points to
  **Export copy…** and **Quit unresolved**.
- A merge window whose Git inputs did not load closes without asking for confirmation.
  Git still receives the failure status.
- A close request that arrives in the same frame as **Keep working** keeps the prompt open
  instead of being dropped.
- Closing a minimised or fully covered window through the window itself (its close button,
  the window manager, or ⌘Q while covered) no longer discards unsaved text without asking. The
  unsaved-content prompt is shown, and may wait until the window is next on screen. In a Git
  merge, the exit status reflects Git's file at the moment of closing.
- With `--hotkey`, the capture shortcut brings the window forward even when an open dialog,
  such as the unsaved-content prompt, holds the capture back.
- **Remove the result panel** restores the baseline that was in effect before the result
  was started.
- **Combine…** is disabled while all six panels are in use, with the same reason as
  **+ Panel**.
- The disabled **Undo** explains that editing the result cleared the take history, when
  that is why there is nothing to undo.
- Long rows in the keyboard overlay, and the notice about an unavailable capture shortcut,
  wrap inside the overlay.
- When the capture shortcut is already taken, the notice says so in words, and that
  another delgui window may hold it.
- The notice for a drop with more files than free panels reads "1 available panel slot".
- `--paste` also reports a skipped paste when the clipboard was emptied, not only when it
  held something other than text.
- Changing only the interface font no longer leaves the diff drawn with wrong glyphs.
- The "not monospaced" warning under the diff font describes the font just chosen, not
  the one before it.
- The Option key `⌥` is drawn in the keyboard overlay instead of an empty box.
- When context joins several changes into one block, the difference counter also says how
  many changes there are: "3 changes in 1 block" in **Whole file** view, where Git reports
  a single block. **Previous change** and **Next change** still step through blocks, and
  say so when there is only one.
- Turning **Use my [delta] gitconfig** back on sets **Side by side** and **Numbers** to what
  the gitconfig will draw, removes the notice that inheritance was turned off, and restores
  the presets that were ticked before.
- A warning delta prints while rendering successfully, such as an unknown `syntax-theme` in
  the gitconfig, is shown as a notice, once per distinct warning.
- When the folder of a followed file is removed or renamed, the panel shows **Reload
  failed**, the diff is marked out of date, and the message says that the file and its
  folder are gone. This now happens by itself, without the window needing other input.
  A folder further up that disappears is noticed within two seconds.
- A file panel whose text is typed or undone back to exactly what the file holds is no
  longer marked **Edited** or listed as unsaved, even after an external rewrite changes
  the file's length.
- A followed panel that is paused by edits shows **Changed on disk** when the file was
  written to underneath it.
- The startup notice about a saved delta feature that the gitconfig no longer defines names
  the feature.
- Saved text sizes outside the supported range are reported when they are corrected.
- An unreadable preferences file, including invalid UTF-8, is reported and backed up as
  `app.unreadable.ron` before replacement.
- Overlapping preference saves on one profile preserve unrelated changes from both windows.
  A save also keeps fallback font choices when a saved font is missing.
- The language field in a panel's syntax menu checks file extensions, including extensions
  on continuation rows of delta's language list, and warns about unrecognized input.
- The language field of a panel opened from a file keeps every character typed, not only
  the first, and clicking into the field no longer closes its menu.
- `⌘F` with the find bar already open selects the current query.

## [0.2.0] - 2026-10-10

The first tagged release, with prebuilt binaries for macOS and Linux.

### Added

- `--version`, which prints the version and exits, and `-h` listed in the usage
  text as the short form of `--help`.
- **Swap** (`⌘⇧R`) compares the same pair the other way round, so what was
  removed is now added.
- A *Highlight* setting for how much of a changed line is picked out: single
  characters (the new default, so a `<` that became `<=` is not missed), whole
  words (delta's own default), or nothing within the line.
- Keyboard: `⌘⇧Enter` takes the current difference into the result, `⌘⇧L`
  toggles wrapping (`⌘\` still works), and `⌘Q` quits through the same
  unsaved-content check as closing the window — including from the macOS
  application menu.
- Tooltips naming the keyboard chord on the Side by side, Numbers and Wrap
  toggles and throughout the settings drawer.
- A first-run tip and a clickable shortcuts button on the empty screen.
- The window title names the pair on screen and says when a result is unsaved.
- Accessibility: the diff is exposed to screen readers as text while only the
  visible part is drawn, it is a single tab stop that scrolls with the page
  keys, find results are announced, the toolbar's tab order follows its visual
  order, and animations are off.

### Changed

- Long diffs scroll without drawing every line: only the part near the viewport
  is drawn, and a render result that is already stale is no longer laid out at
  all.
- The diff is now laid out only for the rows near the viewport, so large diffs
  no longer freeze the window when they arrive and use far less memory — a
  pair of 1 MB files went from 0.9 s and 1.4 GB to under 10 ms and 7 MB. While
  building a result, take controls that are off screen are no longer drawn.
- An in-flight render is cancelled when its input changes, instead of running
  to completion only to be discarded.
- delta's timeout now scales with the size of the input, and a timed-out render
  suggests a narrower context setting.
- Files given on the command line compare immediately even when one or both are
  empty, up to 1 MB of combined input; a larger pair says it is waiting for
  Compare instead of sitting blank. Compare also retries a render that failed.
- The toolbar's view toggles no longer switch off gitconfig inheritance. They
  override only the setting they control, and announce the one case — side by
  side, or line numbers in the unified view, forced on by your gitconfig — that
  still requires it.
- The settings drawer aligns its fields, and stacks them at narrow widths; panel
  headers keep their actions on one row however long the file name.

### Fixed

- Saving: a plain save refuses to overwrite a result file that changed on disk
  since it was last written, and a result whose file was changed or deleted
  counts as unsaved when the window closes.
- Merge tool: saving a result that is still the unchanged ancestor asks for
  confirmation first; **Export copy…** writes elsewhere without telling Git the
  conflict is resolved; a Git input that failed to load cannot seed or save a
  result; and replacing Git's target file from outside withdraws the resolution.
- Following files on disk works through symlinks, including a link whose target
  changes or whose directory is recreated, and recovers a lost directory watch.
  A failed reload keeps the buffer and marks the diff out of date.
- Opening or dropping a file never replaces the result panel, and a drop that
  includes an oversized file is rejected as a whole.
- Find lands on the right line inside a result, and keeps navigating after the
  query is refined.
- Holding the take chord takes one difference, not several, and Enter shortcuts
  no longer also press a focused toolbar button.
- The Linux CI build, which had failed on an import used only on macOS.

## [0.1.0] - 2026-08-20

The first version, never tagged or published: it is the state of the
repository at the commit linked below.

### Added

- Two to six editable panels, any one of which is the baseline the rest are
  diffed against, one tab per pair.
- Rendering by the real `delta` binary over pipes — no temporary files, and the
  `[delta]` section of your gitconfig applies.
- Building a result: `Combine…` makes a result panel that becomes the baseline,
  and each difference carries a button that takes the candidate's version into
  it. Undo and redo, and Save or Copy when done.
- `--mergetool BASE LOCAL REMOTE MERGED` for `git mergetool`, with the exit
  status `trustExitCode` acts on.
- Difference navigation and a find bar over the rendered diff.
- Diff filters: context width, whitespace, blank lines, CRLF, and a
  lines-matching pattern — always announced beside the difference count.
- File watching that survives atomic-rename saves, drag-and-drop onto panels,
  and an optional system-wide paste hotkey.
- Automatic language detection, biased towards leaving prose unhighlighted.
- Light and dark themes that follow the system and are stated to delta, so the
  diff cannot disagree with the window around it.
- Font selection with a monospace probe, since delta lays out in columns.
- `docs/reference.md`, generated from the source and pinned by a test.

### Requirements

- `delta` 0.18 or newer and `git`, both on `PATH`.
- Rust 1.87 to build (`std::io::pipe`).
- macOS and Linux. Windows is not supported.

[Unreleased]: https://github.com/NicolasSchuler/delgui/compare/v0.3.1...HEAD
[0.3.1]: https://github.com/NicolasSchuler/delgui/releases/tag/v0.3.1
[0.3.0]: https://github.com/NicolasSchuler/delgui/releases/tag/v0.3.0
[0.2.0]: https://github.com/NicolasSchuler/delgui/releases/tag/v0.2.0
[0.1.0]: https://github.com/NicolasSchuler/delgui/tree/d88516d6c9c3afa01e724f5761afff7296131e49
