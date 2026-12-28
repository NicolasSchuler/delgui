# Changelog

All notable changes to this project are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.4.1] - 2026-12-28

### Changed

- When context joins several differences into fewer blocks, navigation labels them **Previous
  block** / **Next block** and offers an inline **Show differences only** action to step through
  individual changes.
- Disabled buttons now publish their explanation as an AccessKit description (not hover-only),
  Find **Previous** / **Next** explain why they are disabled, navigation shortcuts explain no-ops,
  and shortcut notes still announce to assistive technology when the diff viewport is too small to
  paint a pill.
- **No differences** and **Take** actions announce outcomes politely to assistive technology, the
  current difference's Take button displays its shortcut inline, and a reveal-only Take shortcut
  explains that a second press will take it.
- Editor reveal scrolling preserves top padding so rows align cleanly to whole lines without
  clipping the bottom row mid-glyph.
- Find status uses plain language (`No matches in shown context`), unrecognized pasted text is
  labeled `Plain text` instead of `prose`, inactive baseline letter chips show a subtle resting
  outline, **Start over from** is grouped into a submenu in Result options, diff column width
  moved into Settings › Diagnostics, and Help includes a brief overview above the shortcut list.

## [0.4.0] - 2026-12-22

### Added

- A Git merge starts with every change that only one side made. The result says how many changes
  Git merged by itself and how many conflicts are left, and the window opens at the first one.
- delgui asks before it saves an unfinished merge, and names the lines of undecided conflicts and
  of changes that would be lost.
- **Save and return to Git** saves and closes the window in one step. **Take all** takes every
  change that replaces nothing.
- A blue bar marks the current difference, and a blue outline the match that Find has gone to.
- While a result is built, the result and the version beside it scroll to the difference you go to
  and mark its lines. A click on a place such as "line 16" does the same.
- <kbd>⌘D</kbd> or <kbd>Ctrl+D</kbd> goes to the diff. While you build a result, <kbd>Tab</kbd> then
  reaches the button of the current difference.
- **Find in the result** goes on in the result when the diff has no match.
- delgui finds delta and Git where Homebrew, MacPorts and Cargo install them and in
  `~/.local/bin`, so it can start from Finder or the Dock. A program on `PATH` always comes
  first. The one exception: if Apple's own Git is older than 2.42, one from these folders takes
  its place.
- On a Mac, `just app` builds `delgui.app` from a checkout, to start delgui from Finder, the Dock
  or Spotlight. It is meant for the Mac that builds it.
- The font lists in Settings have a search field, show each name in its own font and work with
  the arrow keys, Enter and Esc. The list for the diff begins with the fixed-width fonts.
- A note beside the difference counter says how many changed lines are cut off. **Show in one
  column** shows more of them.
- Settings › Syntax says when the window does not use the theme from your gitconfig or
  `BAT_THEME`, and how to use it anyway.
- The edges that resize the panels, the result and Settings show a line with a short grip. It
  turns blue while you point at it, drag it or reach it with Tab.
- While one of the two panels is empty, the diff area offers **Paste** and **Open…** to fill it.
- A shortcut that can do nothing right now says why, for example <kbd>⌘1</kbd> on the baseline.
- **Reset to defaults…** at the end of Settings lists what would change, asks first, and can be
  undone until you close Settings.
- <kbd>Esc</kbd> closes Settings, and the keyboard goes back to where it was.

### Changed

- While a result is built, a button that only removes a change says **Restore the original
  text**, and a note says when a version replaces somebody's change. The strip above the diff
  counts the changes you can still take.
- **Next difference**, **Previous difference** and the shortcut that takes a difference go by what
  is on screen: when you scroll the current difference out of view, the nearest one in view becomes
  current.
- After a take, also with a click, work goes on with the change that follows.
  <kbd>⌘⇧Enter</kbd> or <kbd>Ctrl+Shift+Enter</kbd> takes only what replaces nothing in the result,
  and shows a difference that is out of view before it takes it.
- <kbd>⌘Z</kbd> or <kbd>Ctrl+Z</kbd> undoes a take also while the cursor is in the result, until you
  type there. Redo works the same way.
- The keyboard starts on the diff when a result is started, not in the result.
- Two panels with text are compared at once, however the text got there. **Compare** is still
  needed for slow pairs, and to see one text against an empty panel.
- Closing the window asks only about work done in delgui: text you typed or edited, or a result
  you changed and neither saved nor copied since. Text you only pasted or opened no longer raises
  a question. A merge for Git, **Clear panel**, **Remove panel** and replacing a panel ask as
  before.
- <kbd>⌘O</kbd> or <kbd>Ctrl+O</kbd> fills the panel you are in if it is empty, then the first
  empty one, before it replaces the candidate.
- Two or more files dropped while A and B are empty always start at A. On Wayland, where files
  cannot be dropped, the window no longer suggests it.
- While a result is built, the diff gets most of the window: the texts above it shrink, in a
  small window to their headers. A dragged split is remembered as a share of the window, and
  separately for comparing and for building a result. Splits dragged in an earlier version start
  over once.
- Side by side with **Wrap** on, a long line continues for as many rows as the longest change
  needs, up to 60 instead of 8. One column shows up to 6,000 characters of a line instead of
  3,000. In changed lines of more than about 3,000 characters, whole words are marked.
- One message is shown above the diff, the most important one, with a button for the next step
  such as **Try again**, **Reload from disk**, **Save as…** or **Close window**. **+2 more** opens
  the others and **Read all** a long one.
- A dialog has at most one blue button, and that one keeps your work. Buttons that throw work
  away have red words. **Cancel**, **Keep working**, **Go back** or **Close** comes last and has the
  keyboard, so Return and Esc never lose anything.
- **Previous change**, **Next change** and **Changes only** are now **Previous difference**,
  **Next difference** and **Differences only**.
- File names use the room there is, and lose their middle rather than their end when it is too
  little. The tooltip has the whole path.
- Line numbers are easier to read. Colours from your gitconfig still come first. With **Side by
  side** and **Numbers** both off, lines keep their `+` or `-`.
- A pair over 1 MB follows your edits and saves by itself after the first **Compare**, as long as
  comparing it takes less than half a second. Slower pairs wait for **Compare**, as before.
- **Compare** draws the diff again even if nothing changed. **Wrap** is disabled in one column,
  where it has no effect, and says why.
- Comparisons no longer follow the Git settings of the repository you start delgui in, such as
  `diff.algorithm`. Your own gitconfig still applies, and so does a repository's `[delta]`
  section.
- Undo while typing goes back up to 100 steps or 64 MB in each panel. Each step is a copy of the
  whole text, so six full panels could take over 2 GB.
- On macOS, labels use the system font's cut for text instead of the one for headlines. On Linux,
  the interface is set in Ubuntu Light instead of a fixed-width font. No label is smaller than
  9 points.
- In Settings, the two themes and the two fonts have names of their own: **App theme**,
  **Syntax theme**, **Interface font** and **Diff font**. The Git and delta command and the
  versions are under **Diagnostics**, which is folded until you open it.
- Settings that have no effect while you build a result are greyed out and say why. Your choices
  come back afterwards.
- The font lists leave out fonts without letters, such as Braille, emoji and symbol fonts. The
  language menu is narrower and in plain words.
- delgui prints nothing in the terminal during normal use, and one line starting with `delgui:`
  when a comparison, an open or a save fails. A mistyped option no longer prints the whole help.
- When delta or Git is too old, the message says which copy was found and what to do.
- `delgui --help` links to the documentation of the installed version instead of the one on
  `main`. The manual describes only the version it comes with; what to know when you come from
  0.2.0 is in the install guide.
- The released program is about 29% smaller.
- Each stable release opens a pull request on the Homebrew tap. It used to push
  a generated formula over the maintained one. `brew` installs the new version
  after the pull request is merged.
- Updated dependencies (`global-hotkey` 0.11, `anstyle-parse` 1.0.1, `memchr` 2.8.4, `serde` 1.0.230).
- (Rust API) Breaking: `Input` is now a byte-buffer newtype (`Input::new`, `Input::as_bytes -> &[u8]`)
  and can no longer name a file; `Delta::syntax_themes`, `Delta::languages` and `config::discover`
  now return `Result<_, DeltaError>` and replace the `try_` functions; `Options::ignore` groups the
  ignore flags into `IgnoreRules` (`IgnoreRules::describe` replaces `Options::ignoring`);
  `WRAP_MAX_LINES` moved to `fit::MIN_WRAP_LINES`; `DeltaError::TooOld` now includes `path`.
- (Rust API) New: the `fit` module (`Fit`, `LineLimits`, `LONG_LINE_TOKENS`, `MIN_WRAP_LINES`,
  `MAX_WRAP_LINES`, `MIN_LINE_LENGTH`, `MAX_LINE_LENGTH`), `Comparison::fit`,
  `comparison::{exact_hunks, text_columns, HunksError, WITHOUT_SYNTAX}`,
  `Options::{limits, inherited, tab_width}`, `Appearance::default_syntax_theme`,
  `Delta::{locate, syntax_themes_at}`, `DeltaConfig::{bat_theme, inherited_by}`,
  `config::is_builtin_feature`, `DeltaError::GitTooOld`, `MINIMUM_GIT_VERSION`, `INSTALL_FOLDERS`,
  `LINE_NUMBER_STYLES`, `UNIFIED_LEFT_FORMAT` and `DEFAULT_TAB_WIDTH`. For merges: `merge::{Changes,
  Effect, Outstanding, Side, as_exact, effect, hunks_containing, independent, replaced, runs,
  shares_lines, take_all, undisputed}` and `Changes::{conflict_at, outstanding}`.

### Fixed

- Confirming **Clear panel**, **Reload**, **Start over** or **Remove panel** while a screen reader,
  or another program that uses the accessibility interface, was attached could end delgui, and
  with it any unsaved text.
- Files dropped from Finder or a Linux file manager are opened instead of refused. On X11, where
  delgui cannot tell which panel you point at, they fill empty panels first, and a line in the
  diff area says where they will go.
- Saving a result to a symbolic link writes the file it leads to and keeps the link. The link used
  to be replaced, and the file kept its old text.
- A change far along a long line could be missing from the diff with no sign of it.
- A syntax theme that delta does not know, or that is made for the other background, no longer
  leaves code almost invisible when it comes from your gitconfig or `BAT_THEME`.
- Chinese, Japanese and Korean text, emoji and accents no longer push the rest of a line out of
  its columns. A tab is as wide in the panels as in the diff.
- A long line with an emoji could make delta crash side by side, and then there was no diff at all.
  A changed emoji is marked whole now, and a letter together with its accents. Where the syntax
  colours alone make delta crash, delgui leaves them out and says so.
- A Hebrew or Arabic word is no longer drawn backwards in a line of other text, and neither is what
  follows one at the beginning of a line.
- Find finds text that goes on in the next row, and text with a tab. In one column it also scrolls
  to the side, to a match far along a long line. When the text is in the part of a line that is
  cut off, Find says so and goes to that difference.
- A match and the next difference no longer end up in the dimmed row at the top of the diff, and
  going to the last difference no longer leaves empty rows below it.
- The handles that resize the parts of the window have names for screen readers.
- In small windows the diff, a take button and a line of the result stay in view, also with a
  message on screen or Find open. A larger window no longer shows less of the diff.
- In a merge, a change that only one side made no longer goes missing from the commit without a
  word.
- **Save as…** onto the file that Git is waiting for counts as a save to it, also when its name is
  typed in another upper or lower case.
- A `.gitattributes`, a damaged `.git/config` or a missing main repository in the folder you start
  delgui in no longer stops it or turns every comparison into "Binary files differ". The same goes
  for a global attributes file and for text with a NUL character.
- On macOS, comparisons no longer fail now and then with "Could not access '/dev/fd/…'" while
  other programs are busy. A comparison that stops unexpectedly no longer blocks all later ones.
- A failed save or open stays on screen until it succeeds or you dismiss it. Before, the next
  comparison removed it. **Save and quit** and **Save result, then continue** say why a save failed
  and stay open.
- With two panels left, <kbd>⌘⇧W</kbd> or <kbd>Ctrl+Shift+W</kbd> clears the candidate. It used to
  ask and then do nothing. A panel emptied by hand no longer shows the diff of its former text.
- After a failed comparison the window gives the reason instead of "Ready to compare". If the
  check at start-up fails, the message quotes Git's reason.
- When your gitconfig turns on **Side by side** or **Numbers**, the buttons say so as soon as the
  window opens. They used to be off, and the end of a long changed line could be missing without a
  note.
- A font in the settings that is gone or cannot be read is replaced by the default font, and a
  message says so.
- Side by side, Whole file and the other view settings work while a followed file is missing.
- Typing at the end of a line in a text with Windows line endings no longer breaks that line
  ending, and new lines get the line endings of the text.
- Text pasted with <kbd>⌘⇧V</kbd>, the capture shortcut or the **Paste** button no longer differs
  from the text beside it in every line only because the clipboard has Windows line endings.
- **Follow changes on disk** also shows a save from right before you turned it on, reloads a file
  that is open in two panels in both, and reloads a file that is written to all the time about
  once a second.
- The diff follows typing after 0.15 or 0.3 seconds and resizing after 0.12 seconds, as
  documented. It could take up to twice as long. A window opened with files compares them at once,
  and it opens sooner.
- With a screen reader attached, moving the pointer and scrolling over large files no longer
  stutter. On macOS, screen readers read messages out.
- Resizing the window stays smooth with long texts.
- A click in the empty part of a panel or of the result puts the cursor into its text, and the
  outline of the focused editor is whole however long the text is.
- One value in the settings file that delgui cannot read, such as one from a newer version or a
  typing mistake, no longer resets all other settings. A message names the setting, and the value
  stays in the file until you choose another. A file that is damaged or cut short gives back every
  setting that can still be read.
- Empty checkboxes and radio buttons, scrollbars and the ring around what has the keyboard can be
  seen in both themes, also in Settings and in menus. A text size can be read while you type it.
- The last column of the diff is no longer cut off when it scrolls. The colours of changed lines
  begin and end exactly at their characters, and lines and tables have no gaps between rows.
- Nothing overlaps in the header of a narrow panel, the parts of the window line up, and buttons
  no longer move while you point at them, while a comparison runs or while the counter grows.
- Files that delta knows by their whole name, such as `Makefile`, `Dockerfile`, `CMakeLists.txt`,
  `Cargo.lock`, `.gitignore` and `go.mod`, get the same colours as in the terminal, also when Git
  opens them for a merge. Pasted prose with words such as "new", "public" and "class" stays plain,
  long JSON is recognised, and Rust that begins with `#![…]` is not taken for a shell script.
- Presets with a dot in their name work, and presets that delta itself cannot see are not offered.
  `GIT_TRACE` in your shell no longer breaks the list of presets. With **Use my `[delta]`
  gitconfig** off, `BAT_THEME` no longer changes the colours.
- The preferences file is written only after a change, not every 30 seconds.
- The first tutorial, the reference and the Git page match what the window shows and what the
  program does.
- Copying another text or a failed clipboard copy no longer marks an unsaved result as safely
  copied; closing prompts now warn when a copied result was overwritten or when a copy failed.
- A followed panel with local edits whose backing file is deleted now displays **Removed on disk**
  instead of **Changed on disk**, and clearing a panel whose disk file was deleted or saved by Git
  asks before discarding it.
- Exporting a merge copy directly over a file that Git's `MERGED` symlink points to, or saving a
  result over a non-text difftool input, is refused.
- `--combine --mergetool` is rejected on the command line, and a failed first file no longer
  auto-starts an empty `--combine` result.
- Horizontal arrow keys scroll wide single-column diffs, side-by-side take buttons remain reachable
  with Tab while scrolled horizontally, and Find highlights wrap cleanly across continuation rows
  without matching punctuation false positives or undrawn lines.
- Closing stdout on `--help` or `--version` exits cleanly instead of panicking on a broken pipe.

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

[Unreleased]: https://github.com/NicolasSchuler/delgui/compare/v0.4.1...HEAD
[0.4.1]: https://github.com/NicolasSchuler/delgui/releases/tag/v0.4.1
[0.4.0]: https://github.com/NicolasSchuler/delgui/releases/tag/v0.4.0
[0.3.1]: https://github.com/NicolasSchuler/delgui/releases/tag/v0.3.1
[0.3.0]: https://github.com/NicolasSchuler/delgui/releases/tag/v0.3.0
[0.2.0]: https://github.com/NicolasSchuler/delgui/releases/tag/v0.2.0
[0.1.0]: https://github.com/NicolasSchuler/delgui/tree/d88516d6c9c3afa01e724f5761afff7296131e49
