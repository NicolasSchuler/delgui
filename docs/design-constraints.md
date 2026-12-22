# Load-bearing design constraints

This document preserves the measured delta, Git, filesystem, and GUI invariants that look arbitrary in code but are pinned by tests or documented in [docs/research.md](research.md). Do not "simplify" any of these away without reading `docs/research.md` first.

For day-to-day agent rules see [AGENTS.md](../AGENTS.md); for module boundaries and extension axes see [ARCHITECTURE.md](../ARCHITECTURE.md).

## Constraints that look arbitrary but are not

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
- **A Git that could not look at its pipes is started again.** On macOS a program that asks about
  `/dev/fd/N` can be told that it is closed, only because another program asked about the same number
  at that moment. Git then exits 1 with "Could not access '/dev/fd/N'" and no patch, without having
  read anything. `over_two_inputs` recognises exactly that and runs the diff over new pipes, five
  times at most. It repeats no other failure (`research.md` §13).
- **The diff step runs outside every repository.** Two buffers belong to none, so `git_diff_command`
  starts Git in `/`, without the `GIT_DIR` and `GIT_WORK_TREE` that `git difftool` sets for its tools,
  and with `--text` and `-O/dev/null`. In the folder delgui was started in, a `.gitattributes` with
  `* binary` reduced every comparison to "Binary files differ", and a damaged `.git/config` or a
  `diff.orderFile` that Git could not find stopped them all. The user's own gitconfig still shapes a
  plain diff; a repository's does not. `require_git` runs the same command at start-up, so the check
  and the renders cannot disagree about a folder. delta keeps `Options::working_dir`, because a
  repository's `[delta]` section is meant to apply.
- **Presets are listed from the files delta reads.** Git follows `GIT_CONFIG_GLOBAL`,
  `GIT_CONFIG_SYSTEM`, `GIT_CONFIG_NOSYSTEM`, `GIT_CONFIG` and `GIT_DIR` to other files and delta does
  not (`research.md` §4). `config::discover` therefore keeps them from Git. A preset that only Git
  sees could be ticked and would change nothing.
- **delta infers syntax from the right-hand path only.** So `App::resolve_language` consults the
  *shown* panel before the reference, and since the GUI hands every panel over as a `/dev/fd/N`
  buffer (see [Panels](#panels) below), every render needs `--default-language`. In delta it is only a
  fallback that cannot override a real file extension, which is why a buffer, having none, lets
  the panel's language chip decide.
- **delta knows some files by their whole name** — `Makefile`, `Cargo.lock`, `CMakeLists.txt` — and
  looks a name up before its extension. `Panel::language_of_file` does the same with the names from
  `--list-languages`, so such a file gets the colours it has in the terminal. delta leaves a file
  plain if its name is up to four bytes long and has no extension, even one it lists (`make`,
  measured with 0.25.0), and so does delgui. The list comes from a worker once a panel has a file; a
  pair rendered before it arrives is rendered once more if its language turns out differently.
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
  from the same `theme::Tokens`, and ANSI index 4 is a blue that goes with the accent — it is the
  only palette entry delta reaches for by default, and it draws every hunk rule and column divider.
  `LINE_NUMBER_STYLES` adds red, green and bright black for the line numbers, whose own colours in
  delta go down to 1.4:1 on the window's background, and a test in `theme.rs` holds those three
  palette entries to 4.5:1.
- **An inherited syntax theme has to suit the window.** For a name it does not know, delta draws
  with its dark default even under `--light`, and Dracula on the light background is down to
  1.1:1. So `Preferences::inherit` states delta's default for the window's background when the
  theme from gitconfig, a preset or `BAT_THEME` is unknown or made for the other one, and Settings
  names it. A theme picked in Settings is never replaced.
- **An argument beats the user's gitconfig.** delta reads `[delta]` itself, so any default stated
  on its command line silently overrides what the user set. `Options::inherited` holds what delta
  is going to find there, and `to_args` leaves out the line-number styles, the separator and
  `--keep-plus-minus-markers` where the user has a value for them. Another default of that kind
  has to ask `Options::configured` first.
- **Limits on long lines follow the patch.** delta cuts a line after `--wrap-max-lines` rows or
  `--max-line-length` columns, and a change behind the cut is not on screen. `fit` chooses both for
  every patch, within a budget, because delta's time follows the rows it draws (`research.md`
  §22). What is cut even so is counted from the patch by delta's own layout rules, never from the
  `→` in the rendering, which can be file content; `tests/long_lines.rs` compares the two around
  the exact limits. Both follow from the patch and the options, so `RenderKey` does not hold them.
  Lines too long to compare by character get `LONG_LINE_TOKENS`: delta 0.18 fills a table of every
  token against every other, gigabytes of it for one long table row, and newer versions give up on
  too many tokens and mark nothing.
- **What delta compares never ends inside a character.** Side by side, delta breaks a long line once
  by the colours of its syntax and once by its changes, and panics if a boundary inside an emoji
  makes the two disagree. A `--word-diff-regex` of `.` or `\w+` puts boundaries there, so
  `Granularity` and `LONG_LINE_TOKENS` state patterns that do not. The syntax can still do it, as in a
  JavaScript template string. So after a panic `comparison::compare` draws once more without
  syntax colours, and says so in `Comparison::warnings` (`research.md` §19).
- **`ESC[K` (`Line::fill_to_eol`) must be honoured.** It is how a diff background reaches the right
  edge; ignoring it gives ragged backgrounds, the most visible way to get delta wrong.
- **Width is a column count, not pixels.** delta lays out against `--width`, so the UI converts
  available width via glyph width and re-runs delta on change — debounced (`RESIZE_DEBOUNCE`),
  because two 2 MB panels take delta about 1 s when 5% of the lines differ and about 4 s when two
  thirds do (`research.md` §20).
- **`--no-gitconfig` shuts out gitconfig, but not the environment.** delta ignores
  `GIT_CONFIG_GLOBAL`, so every test sets `inherit_gitconfig: false`. Environment variables still
  get through: `DELTA_FEATURES` adds presets even after `--features=`, and `BAT_THEME` picks the
  syntax theme when no argument names one. A variable that delta must not see is removed in
  `Options::apply_env`. delta's output also depends on the working directory, which is why
  `Options::working_dir` is explicit.
- **Watch the parent directory.** Editors may replace a file or its parent by rename.
  `FileWatcher` checks directory identity, rebinds replaced directories and handles rescan
  events. `Following` coalesces notifications per path. `watch_rerender` covers both the
  core rendering the new contents and the GUI reload, buffer snapshot and cache pipeline.
  An event carries the name that the folder has for a file, which on a disk that ignores case need
  not be the one it was opened by, so `event_keys_for` knows both. No event tells of a save between
  reading a file and watching it: `Following::sync` reads every newly followed file again.
- **Rendering is single-flight, debounced, and abandons stale work.** `App::schedule` starts a
  render only when none is running, and `poll` drops what comes back under a stale `RenderKey`, so a
  late answer neither replaces a newer diff nor reports an error for text that has changed since.
  One stale result is shown: that of a large pair that waits for **Compare**, because no newer one
  is on its way.
  A render whose key has gone stale is cancelled (`Cancel` in `process.rs` kills the process group
  the way a timeout does) so the replacement starts at once, but only once it has run for
  `ABANDON_AFTER`: holding ⌘⏎ or ⌘Z changes the key on every key repeat, and killing and
  restarting delta each time is the same twenty-five-processes-a-second problem single-flight
  exists to stop. Six call sites used to spawn freely behind one `bool`, so the visible diff could
  go backwards in time. Typing waits `edit_debounce()` — `SMALL_PAIR_EDIT_DEBOUNCE` under
  `SMALL_PAIR_BYTES`, `EDIT_DEBOUNCE` otherwise — and resizing waits `RESIZE_DEBOUNCE`, but not the
  width a window opens with. `App::tick` measures these waits on egui's frame time and asks to be
  woken after the *rest* of one: other frames are drawn during a wait and egui wakes the window a
  frame early, so asking for the whole wait each time made it up to twice as long.
- **A large pair is compared by itself only while that is quick.** Over `AUTO_RENDER_BYTES` it waits
  to be asked, unless its last comparison took less than `QUICK_COMPARISON`. Nobody learns how long
  an abandoned render would have taken, so abandoning one ends this too. The render that replaces it
  is then left to finish, and its time decides. So a pair that has become slow costs two unasked
  renders at most, and not one at every pause in typing. `Cached::took` is measured by the worker,
  because a covered window looks at a result late. The delta timeout is `ProcessLimits::for_input`, a
  base plus `TIMEOUT_PER_MEGABYTE`, because dense diffs are not "a second per megabyte";
  `research.md` §20 has the measurements.
- **A failed render must be attributable.** `RenderController` keeps the last failure under the
  `RenderKey` it is about. Without that, a failure caches nothing, so the key never matches, so the
  next frame re-spawns — measured at ~7,500 subprocesses a second, forever. Each job answers on a
  channel of its own, and one that closes without an answer is a failure too: a worker that died
  would otherwise leave the window waiting for good.
- **A message belongs to what it is about.** With one slot for all of them, a failed save was gone as
  soon as the next render started. What lasts stays where it happened: a comparison that cannot be
  drawn, a file that cannot be read, what delta said about the diff on screen. `App::standing` reads
  it from there in every frame, so it is shown for as long as it is true. What is over at once, such
  as a save, an open or a paste, goes to `Messages` under its `About`, and only success at the same
  thing takes it back. The diff gives up its height for one strip, never for a stack of them.
- **A file that cannot be read again blocks Take and Copy, not the view.** `Panel::disk_stale` makes
  `is_fresh` false, and `schedule` goes on drawing the text that was read last. Otherwise every view
  control would be dead until the file is back.
- **Keep render identity cheap.** `RenderKey` uses stable document IDs and per-document
  revisions, the display positions, a configuration generation and the option fingerprint.
  Replace the document identity when discarding text. Use `touch_panel` for a content edit
  and `touch` for configuration or topology changes. Only an exact match enables Take or
  Copy. A large manual comparison can retain an older preview of the same documents.
- **Fonts are checked, not trusted.** egui's bundled families have no `⏎`, `⌫`, `✕` or `→` and no
  bold face at all (`RichText::strong()` is a colour, not a weight), so `fonts.rs` puts the system
  UI font in front of them and registers a second instance at `wght` 560 for emphasis. Both ask for
  `opsz` 13, because San Francisco starts out as its cut for headlines. Shortcuts have a family of
  their own that begins with the system UI font: a chosen font may have only some of `⌘⌥⇧⌫`, and a
  shortcut set in two fonts looks broken. Anything the user picks goes through `read_fonts` first —
  epaint *panics* on unparseable data, one pass later, from inside eframe's event loop — and then
  through `fonts::probe`, which measures glyph widths because `Fonts::has_glyph` false-negatives on
  any font that also supplies `◻`.
- **New fonts are in use one pass after they are set.** They come with a new glyph atlas, so what was
  shaped or measured before has to go. `App::sync_appearance` waits with that until the pass in which
  the fonts are in use. Done at once, the diff is shaped with the old fonts again, and every glyph is
  drawn as some other one from then on.
- **The app keeps delta's columns, not the font.** delta pads the left half of a side-by-side diff
  by the columns it counts, two for `中` and none for an accent, and hardly any font draws them that
  wide. So `grid::Cells` moves the characters of a shaped row to their columns, and draws colours,
  underlines and box-drawing lines from column to column. delta measures every span by itself, and a
  syntax can colour the parts of an emoji differently, so whoever looks for a column needs the spans
  as well as the text. A row of plain ASCII is on its columns already, up to a length where epaint's rounding shows,
  and is left alone, which is what keeps shaping cheap. The panels are drawn by egui, with one thing
  in common: a tab is as wide as `Options::tab_width` says. `research.md` §23 has the measurements.
- **A row has one glyph for each of its characters, from left to right.** Selecting, copying and
  pointing go by the boxes of the glyphs, and epaint finds a character by the number of its glyph. A
  font can make more of them or none, and in a word that runs from right to left they stand in the
  opposite order. So what `grid::append` hands to the shaper is cut in such a way that
  `Cells::place` can tell which glyphs are whose, and it makes up what is missing. A stray vowel
  sign, a joiner or a byte order mark is a character like any other there.
- **The core owns the diff step for every render.** delta's two-file mode shells out to
  `git diff --no-index` itself, so `Delta::diff` runs that step and `Delta::render_patch` pipes the
  same bytes back in to be drawn. The two are byte-identical — `research.md` §7 and §15 measured
  it, and `patch_path_matches_two_file_mode` pins it against delta's native two-file invocation
  (normalizing only Git's own header lines under `--color-only` and `--raw`: delta's internal
  `git diff --color=always` colours them, and Git writes an `index` line for files but not for pipes).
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
  delta would have drawn. `--no-ext-diff`, `--no-textconv`, `--no-color`, `--text` and `-O/dev/null`
  are not in that bargain; they are unconditional.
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
- **Differences are counted as runs of changed lines, not as hunks.** Only at zero context are the two
  the same. With the whole file as context Git reports a single hunk, however many places differ. So
  `merge::change_count` goes by the patch, and says the same number in every view.
- **The filtered Git patch determines equality.** A render normally uses `--hunk-label`
  for navigation in both modes. `markers::prepare` removes the label or the whole header
  according to the view, and closes the box around a header it keeps, because delta made that box
  wide enough for the label too. If the patch already contains `␟`, `comparison::compare` asks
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
- **A shortcut takes only what is in view.** `Navigation::drawn` runs after the diff is laid out:
  once scrolling has moved the current hunk out of view, the nearest one in view becomes current.
  A take button at the lower edge does not count as a view of its lines. After a take the next hunk
  is current although it may be below the view (`waits`), so the first ⌘⇧Enter, Next or Previous
  only reveals it. `in_view` is empty until the diff has been drawn, so a take that arrives in the
  same frame as a switch to another panel does nothing.
- **Tab goes from the diff to the current hunk's button.** egui follows the order on screen, where
  that button can come after others or be culled. `tab_into_diff` reveals it and gives it the focus.
  From there on Tab follows the order on screen. The button that has the keyboard makes its hunk
  current, and if only the button is in view, its lines are scrolled into view as well.
  While a comparison is on its way there are no enabled buttons, and Tab waits for them: moving on
  would leave a following Space on another control. A diff that stays out of date does not hold Tab.
- **Ignoring differences is reading, and merge mode is not reading.** `Options::ignore` carries the
  diff step's own ignores as one `IgnoreRules` — whitespace (`-b`/`-w`), blank lines, line endings,
  a pattern — and `Mode::Merge` puts all of it back to the default, alongside `context`.
  `merge::verify` requires the regions between hunks to be identical on both sides, and
  an ignore is precisely what makes that false: left on, building a result would hide its own take
  controls. The core applies these overrides to a copy of the toolbar options. None of these
  reach delta's argv, so `fingerprint` is what keeps the cache honest — and none of them are
  reachable at all through `delta a b`, which reads `-w` as `--width`.
- **An ignore is never invisible.** `IgnoreRules::describe` puts what is being left out beside the
  difference count, and into the "no differences" screen — which is the one that would otherwise
  read as "these files are the same" when it means "the same apart from whitespace". It names every
  field, as the method that builds Git's arguments does, so a new rule does not compile without
  words for it.
- **`Context` is the user's choice; `Options::context` is the argument.** The enum lives in
  `settings.rs` because the persisted format is a GUI concern, and `Whitespace` lives in core with
  a `#[serde(remote)]` mirror beside it, so core keeps no serde dependency. "Whole file" uses
  `MAX_PANEL_BYTES` lines, enough even for a panel filled with newlines.
- **winit does not say where a drag is.** Its macOS and X11 code sends `HoveredFile` and `DroppedFile`
  with a path only, and AppKit sends no pointer events during a drag. Taken for a pointer outside
  the panels, that would refuse every drop. `pointer` asks AppKit for the position. Without one,
  `App::drop_targets` fills panels in a fixed order and the diff area says which. winit has no drag
  and drop on Wayland, so nothing in the window invites to one there (`desktop::takes_drops`).
- **Keep paths literal.** `cli::parse` reads OS strings. Use `--` before difftool paths.
  The four operands after `--mergetool` are literal even when one is named `--version`.
- **Git may launch the app to resolve a conflict.** `--mergetool BASE LOCAL REMOTE MERGED` binds
  the three inputs *by position* — an empty ancestor is an ordinary both-sides-added conflict and
  must not be filled by "first empty panel" — and makes ⌘S write `MERGED`. The exit
  status is the answer git acts on with `trustExitCode`: `publish_resolution` recomputes every
  frame whether `MERGED` currently holds the merge, because a save followed by more typing does
  not, and a successful save publishes immediately because Save and quit can close in that same
  frame. Measured against real git: the four placeholders expand as documented, the temp files
  keep the original extension (so delta still infers the syntax), exit 0 stages the file and exit
  1 leaves it conflicted. `End::status` in `main.rs` gives every way a run can end its number, so a
  start that fails leaves the conflict alone too. Git may also restore a backup over the working file.
  `MergeSession` keeps expected bytes when a result restarts. A disk recovery copy and a
  result export are separate operations. Only replacing Git's destination entry resolves it. On a
  disk that ignores case, `Merged.txt` and `merged.txt` are that one entry (`same_entry`).
  Hard links and symlinks to input files remain protected.
- **Save through a link, except to Git's target.** `atomic_write` replaces the directory entry it is
  given. Given a link, it would put a file in the link's place and leave the file it leads to as it
  is. `save_destination` therefore follows links first, also one whose file does not exist yet, and
  the temporary file is written next to the real one. Git looks at the entry `MERGED` itself, so a
  link there is still replaced. A copy saved to a link that leads to `MERGED` replaces that link and
  never reaches Git's file.
- **A merge starts with everything that needs no decision.** The result begins as the ancestor plus
  every change of one side that the other left alone (`merge::independent`). From the bare ancestor,
  each of them was one more button to press, and what nobody pressed was missing from the commit
  without a word. Git's own half-merged file is no start either, because of the conflict markers in
  it. `Versions::compare` runs both diffs at the same time before the window opens. That took 9 ms for
  versions of 110 KB and 39 ms for 3.6 MB. If one fails, or the merged text is too large for a panel,
  the result starts as the ancestor and a warning says so. Until the user saves, `MERGED` is as Git
  left it and the exit status is 1, even if no conflict is left.
- **A merge is measured against Git's three texts, not against the panels.** `MergeSession` keeps
  them, so panel A can be edited, reloaded or removed, and the buttons still know which lines are the
  ancestor's. A result from **Combine…** is measured against the panel it was started from, as long as
  that has the same text. After that its buttons only say whose version they take.
- **A save to `MERGED` looks for gaps first.** `MergeSession::unfinished` compares the text that is
  about to be written with the ancestor. It runs on the UI thread and takes about as long as the
  start did, because the comparison on screen can be a keystroke behind. The question names the
  conflicts that nobody decided and the changes that are gone again, with their lines. It lists four
  and counts the rest, and **Save anyway** counts for that one text. Anything taken or typed in a
  conflict decides all of it. Where both sides only added something, that takes a new line in the same
  place. A new line right above or below a conflict decides nothing, unless a side adds one there:
  then taking that side looks the same. A line that is neither the ancestor's nor a side's is taken
  for an edit, and nobody is asked about it.
- **A close request is decided in `App::logic`, not only in `ui`.** For a minimized or covered
  window eframe runs `logic` alone (`update_logic_only`), closes unless that sent `CancelClose`,
  and never replays the request to the next drawn frame — so a guard living only in `ui` lost
  unsaved text without a prompt. `hold_close_request` runs in `logic` and is skipped in `ui` when
  `logic` already held the close for that frame (re-checking only if `logic` let it pass, so a
  same-frame edit still counts), and is not gated on visibility because eframe's `LogicOnly`
  passes skip `ui` for a window that never reports being hidden; only raising the window is.
  `a_close_request_while_the_window_is_hidden_is_held_and_brings_it_back` pins it.
- **Closing asks about work, the other questions about text.** `App::unsaved_panels` holds a close
  only for what was made in the window. `Panel::made_here` knows a text that one paste or one file
  brought, also when undo returns to it. A paste of what was cut or copied out of such work brings
  nothing from elsewhere (`App::copied_here`). `ResultState::only_here` is the one place that knows
  whether a result was saved or copied since its last change. Clear, Remove and Replace ask about
  any text without a file (`panel_has_unsaved_content`), because one click loses it and the window
  goes on. A merge for Git keeps that stricter rule for closing as well.
- **egui-winit keeps the keys that copy, cut and paste.** They arrive as events of their own, and a
  paste only if the clipboard holds text, with `\n` for every `\r\n`. So `keys::PanelPastes` claims
  ⌘⇧V by the modifiers at that event, and notices a paste without a text only when the key goes up.
  What reads the clipboard itself gets `\r\n` (`App::with_line_ends_for`). A test presses such a key
  through `window::keystroke`, never as a `Key` event that the app would not get.
- **An editor's text keeps its line ends.** egui takes the `\r` of `\r\n` for a character of its own
  without a width, puts the cursor behind it, and starts a new line with `\n` alone. `editor::Lines`
  is the buffer that egui edits instead of the bare `String`: it never splits a line end, and a new
  line ends like the ones around it.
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
  editor ID. Typing in the result clears the take history. So at most one of the two has entries,
  and `capture_keys` can give ⌘Z to the takes while the cursor is in the result.
- **Typing history has a budget in bytes.** Every step that egui keeps for a text field is a copy of
  the whole text, and it keeps a hundred: 400 MB for one panel of 4 MB. `limit_undo` allows as many
  as fit into `UNDO_BYTES`, at least 10 and at most 100. The number never rises while a history
  lasts, because the copies of a longer text are still in it after most of that was cut. egui also
  never drops a field's state, so `forget_gone_editors` does it once the document is gone.
- **A long text waits for its new width.** Wrapping 440 KB again takes about 50 ms, and dragging the
  window's edge brings another width with every frame. So `wrap_width` keeps the lines of a text
  over `HELD_WRAP_BYTES` as they are until the view has had one width for `RESIZE_DEBOUNCE`. The
  whole field keeps the old width and not only its layout: the caret, the selection and the pointer
  then go by the lines on screen, and egui still makes its own layout job.
- **An editor is as high as its view, and never higher while its text fits.** Otherwise a click under
  a short text reaches nothing. The view ends with a whole row (`whole_rows`), so the margin under
  the last row of a text that just fits is out of view. `App::editor` leaves that margin out of what
  it tells the scroll area, or it would show a scrollbar for nothing. The focus ring goes around the
  view, because the field's own lower edge may be scrolled away.
- **Preserve user choices.** `Preferences` derives effective options without saving
  temporary merge overrides. Its ordered preset list incorporates `DELTA_FEATURES` once.
  Inheritance can be paused across restarts. Failed discovery keeps saved preferences.
- **One value that cannot be read costs one preference.** serde gives up on the whole struct at the
  first word it does not know, and a newer version's file is full of such words for an older one.
  So `settings::Fields` reads one preference at a time, and only what a window changed is written
  over what is there. A value this version cannot read stays until that preference is chosen again,
  and is replaced only once there is a copy of the file. A file that is damaged as a whole is read
  the same way, copied, and written again. A notice uses the labels of the window (`NAMES`).
- **A reset covers what the Settings drawer shows.** `Settings::reset` names every field without
  `..`, so a new one does not compile before it is on one side or the other.
- **A take must not move the diff under the pointer.** `ScrollArea` keeps a pixel offset, and a
  take deletes rows above it. `take_hunk` records the taken hunk's box and puts the offset back,
  or the next difference slides out from under the cursor on every single take.
- **Pointing at a control must not move it, or the diff.** `Button::frame_when_inactive(false)`
  leaves the border's width out at rest, so the button grows under the pointer and its row with it.
  `ui::quiet` draws that frame in no colour instead. A row also starts at the height of a button
  in the interface font (`theme::fit_rows`), because egui centres each item on the height its row
  has so far and would leave the texts before the first button too high.
- **Every dialog opens on the way out.** `dialogs::Card` draws them all: the answers first, then a
  framed button that changes nothing and has the keyboard, so that Return and Esc lose nothing.
  Blue is the answer that keeps the work, red words are the one that throws it away, and a dialog
  without the former has no blue button.
- **`Label` re-wraps a `LayoutJob` to the available width** regardless of `job.wrap.max_width`, so
  a diff laid out to exactly `--width` columns spills its last glyph onto its own line as soon as
  a scrollbar appears. `TextWrapMode::Extend` is not optional.
- **delta lays out to the columns that are in view.** Scrollbars float here, but egui still takes
  6 pt from the content while there is one. `diff_area` takes that off the width at all times, with
  the card's margins and its border. Otherwise the last column is cut off as soon as the diff
  scrolls, or the column count changes and delta runs again.
- **The parts of the window share its height by measure.** `Least` adds up what each needs in the
  fonts in use, from the same margins the views draw with. `source_panel_sizes` and
  `result_panel_sizes` start there and hand out every point a window gains, so a larger window never
  shows less of the diff. While a result is built the source panels give way, in a short window
  down to their headers. At 720×480 that leaves a take button with a row of its difference and a
  line of the result, in every font size.
- **What stands above the diff takes its room from whatever has some left.** `diff_area` measures
  the messages and the row for Find when it draws them, and draws again if that has changed, because
  the height is shared out before. First the diff gives rows it can spare, then the result all but
  its buttons and one line, then the source panels all but their headers, and last the row with
  **Previous difference** and **Next difference** goes. The smallest window has too little even then
  for a message and Find together, or for either in the largest fonts.
- **egui remembers the size a panel was drawn at, not the one somebody chose.** A small window or a
  short text would overwrite a split for good. `show_split` makes egui forget it in every frame and
  keeps the share of the window that a handle was dragged to instead. There is one for comparing,
  one for building and one for each placement of the result.
- **A row that scrolls sideways must not grow.** Its scrollbar hangs into the gap below it
  (`ui::lane`). Taking 6 pt from the window, it would move the diff whenever a name gets too long.
- **A name that does not fit loses its middle.** Its end says which file it is and of what kind.
  `ui::name` gives screen readers the whole name, and the path as the description and the tooltip.
- **The language detector is biased towards `None`.** Prose is a normal thing to paste and delta
  renders it fine unhighlighted; prose sprayed with syntax colour is worse than plain. Ties resolve
  to "don't know". Keywords alone are no evidence, since "new", "public", "class" and "extends" are
  everyday English: except for YAML and SQL, two in a hundred visible characters must be punctuation
  of the kind code is full of (`has_code_punctuation`). Adding needles to `RULES` makes false
  positives more likely — the prose tests are the guardrail.

## Adding a keybinding

Add one `Binding` to `keys::bindings()` — with a `group`, which is how the help overlay sections
itself — and handle its `Action` in `App::handle_keys`. Its label is made from the key and the
modifiers by `keys::chord()`, so it cannot name other keys than the ones that work. Enter is a word
in it, because `⏎` is in none of the fonts egui bundles. Tests enforce no duplicate chords, no bare
keypresses (they would fire while typing into a panel), that `ShowDiff` covers `MAX_PANELS`, and
that nothing steals a standard text-editing chord — ⌘⌫ used to clear a panel outright, which is
"delete to start of line" in every macOS text field, and the panels *are* text fields.

## Building a result

`Combine…` in the pair strip makes a result panel, which becomes the baseline and gets a whole edge
of the window — not a column in the panel row, where the buffer being authored would get a sixth of
a low strip. `ResultPlacement` chooses which edge: bottom costs the diff no width, a side starts
about a third as wide as the window, at most 440 px, and shows more of the result at once. In a
1600 px window that is about 59 of the 204 columns.
Each placement has its own panel id, since a split is remembered by the panel's id and a height
dragged at the bottom is not a width at the side. Each difference gets a control row in place of
delta's hunk header; taking one splices the candidate's lines into the result and schedules a
render, and the controls are live exactly while `is_fresh()` — there is no second notion of "is
what I see current".

Two texts also differ where only the result was changed. Taking the candidate's lines there brings
nothing in and only removes that change, so the button says **Restore the original text**, or
**Restore A's text**, and neither **Take all** nor the shortcut does it. Neither replaces another
change either: pressed again and again, the shortcut would decide the conflicts for one side that
were just decided for the other. The render job works out what each take does (`merge::effect`)
together with the diff. The revision of the original text is part of `RenderKey`, so a button never
speaks about an older one. **Take all** goes by the candidate's changes to the original and not by the
differences on screen: where lines repeat, Git may show one change in two pieces, and a piece is not
something to take unseen. For the same reason the differences go through `merge::as_exact` before they
are compared with those changes.

The keyboard starts on the diff. In the result, the first stray key would go into the text that Git
commits. **Next difference**, a take and a click on a place scroll the result and the candidate there
and tint the lines. They select nothing, because the next key would replace a selection, and an editor
that has the keyboard stays where it is.

Saving a result refuses a path another panel is bound
to, reports a failed write the way `Panel::bind` reports a failed read, and does not bind the path
as `Panel::path` — that would switch on *Reload from disk*, *Discard my edits* and *Follow changes
on disk* in the result's own menu, three one-click ways to destroy the merge.

A save answers with a `SaveOutcome`, and a question that waits for one goes on only after `Saved`.
After `Refused` it stays open and shows the reason. The question covers the window, so a reason
that only appeared behind it would make **Save and quit** look like a dead button.

## Panels

Two by default, up to `MAX_PANELS` (6). delta is two-way: one panel is the **reference** and the
rest are diffed against it, one tab per pair. There is no N-way diff and there is not meant to be.

A panel is a **buffer that may be backed by a file**, and `Panel::edited` is the difference.
The GUI always hands delta a buffer snapshot (`Panel::snapshot()`) and passes the file's name or
extension as `--default-language`: a live path could change between building the render key and delta
opening it, giving output that belongs to neither. Typing sets `edited`, meaning the buffer has
diverged from the file: Compare re-reads an untouched file-backed panel from disk first, and an
edited one offers "reload"/"discard my edits" instead. Without that flag, typing into a
file-backed panel was silently discarded: the file was re-read while the panel showed something
else. Following a file on disk (`Panel::watch`) skips edited panels, so a save cannot destroy
typing, and only file-backed panels offer it — there is nothing for a paste to follow.

## Open items

Listed at the bottom of [docs/research.md](research.md): CJK glyph coverage (the default fonts have
no such glyphs, so these characters are boxes until a font is chosen), whether delta should run in a file
panel's repo directory, and per-line takes (a difference is git's unit, which at zero context is
one contiguous change).

One thing that list used to hold and no longer should:

- **Search in the diff is built.** ⌘F opens a find bar over the *rendered* text — a literal,
  case-sensitive substring scan of the parsed rows (`PreparedLayout::matching_rows`) that counts
  matches, walks them with Previous/Next, and scrolls to the matching line with
  `PreparedLayout::row_top` — arithmetic, so the row need never have been shaped. A row in one
  column can be wider than the view, so a jump also goes to the columns of the match
  (`columns_of_match`). It has no regex or case toggle. Being able to do this at all is half of
  why the architecture parses ANSI rather than embedding a terminal.
- **A match can go on over several rows.** Side by side, delta breaks a long line and ends each
  piece with `↵` or `↴`. A wide character that no longer fits leaves a space after the mark, and a
  short last piece is set to the right behind `…`. `matching_rows` joins the pieces of each half
  and reports every row that a match touches. What stands in front of a piece cannot be recognised:
  the format is the user's, and one with both line numbers has a number there in every row. So the
  columns come from `comparison::text_columns`, which works them out like the room for a line.
- **The patch is searched for what the rows cannot show.** Text behind the `→` of a cut-off line is
  in no row. `merge::hunks_containing` finds its hunk, and the find bar says that the match is in a
  cut-off line. A hunk that already has a match in its rows is not listed again.
- **Marks go around delta's colours.** The current match gets an outline and the current hunk a bar
  in the margin. A tint would change the colours that say what was added and removed. Find leaves up
  to three rows above the match, because the fade at the edge of the view dims the first one.
