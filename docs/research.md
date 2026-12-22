# Design research: what was measured, and the decisions it drove

The first measurements were taken against **delta 0.19.2**, git 2.55.0, macOS
26.5, on 2026-08-19. Later sections note their own measurements, and CI
re-checks the output-grammar claims weekly against the latest delta.
Every claim here came from running the binary, not from reading its docs.
The `delgui-core` test suite encodes the load-bearing ones as regressions.

## 1. delta's ANSI output is a closed, tiny grammar

Parsing delta's stdout across every rendering mode it offers — unified,
side-by-side, line numbers, `--hyperlinks`, `--navigate`, wrapped, truncated,
`--color-only`, `--light`, `--syntax-theme=none`, `--raw` — turns up exactly
three constructs:

| construct | meaning |
| --- | --- |
| `ESC[…m` (SGR) | 4-bit, 256-colour and 24-bit styling |
| `ESC[K` (EL) | extend the current background to the end of the line |
| `ESC]8;;URI ST` (OSC 8) | hyperlink, only under `--hyperlinks` |

There is **no cursor motion, no scroll region, no alternate screen**. Nothing
that needs a terminal's state machine.

**Consequence.** Of the three rendering strategies in the proposal, strategy 1
(parse to styled spans) wins on evidence rather than taste: embedding a terminal
emulator would buy fidelity for a grammar that contains none of the hard parts,
while giving up control of selection and search — the two things a diff reviewer
actually does. The parser is `crates/delgui-core/src/ansi.rs`, ~230 lines.
Supporting evidence: `egui_term` is v0.1.0 with ~2k downloads and untouched since
April 2025, so strategy 2 also has no maintained implementation on this stack.

`parse_reporting_unknown` returns every escape the parser did not recognise, and
`parser_understands_every_escape_delta_emits` asserts that list is empty in all
modes. A delta upgrade that adds a construct fails that test instead of silently
mis-rendering.

## 2. No temp files are needed

delta infers syntax highlighting **entirely from the filename it is given**, and
its two-file mode accepts `/dev/fd/N`. So panels are handed to delta over pipes,
which is what the shell already does for `delta <(pbpaste) file.rs`.

A finding that also affects the plain shell workflow: **delta infers the language
from the right-hand path only.**

| invocation | syntax colours |
| --- | --- |
| `delta <(pbpaste) file.rs` | 6 |
| `delta file.rs <(pbpaste)` | **1 — silently lost** |
| `delta <(pbpaste) <(pbpaste)` | 1 |
| `delta --default-language=rs <(pbpaste) <(pbpaste)` | 6 |

`--default-language` is a true fallback: it does *not* override a real
extension. That is the right semantics for a per-panel language selector, but it
also means a panel bound to a real file cannot have its language overridden this
way.

Because a pasted panel has no filename to infer from, `language::detect` sniffs
the content instead. It is biased towards returning `None`: pasting prose is a
normal thing to do, delta renders unhighlighted text fine, and prose mistaken
for code gets sprayed with meaningless colour. Requiring the user to type a
language for every paste is the failure mode this avoids.

`--file-style=omit` suppresses delta's own `dev/fd/63 ⟶ b.rs` header, since the
app draws its own panel headers.

## 3. `COLORTERM=truecolor` must be injected

| child environment | result |
| --- | --- |
| full shell environment | 24-bit colour |
| `TERM`/`COLORTERM` unset | **falls back to 256-colour** |
| `env -i` (what a GUI launched from Finder or a hotkey gets) | **falls back to 256-colour** |

A GUI process has no `COLORTERM`. Without injecting it, output differs from the
user's terminal in a way that is invisible until someone compares side by side —
directly defeating the "visually indistinguishable" success criterion.
`Options::apply_env` sets it; `twenty_four_bit_colour_survives_an_empty_environment`
guards it.

## 4. Config discovery

| source | honoured |
| --- | --- |
| `$HOME/.gitconfig` `[delta]` | yes, even outside a repo |
| repo-local `.git/config` `[delta]` | yes, when cwd is inside that repo |
| `DELTA_FEATURES` | yes |
| `BAT_THEME` | yes, when no argument or config names a syntax theme |
| `GIT_CONFIG_GLOBAL` | **no** |
| `--no-gitconfig` | shuts out gitconfig, but not the two variables |

Two consequences. delta's output depends on the **working directory**, so
`Options::working_dir` is an explicit choice rather than an accident. And since
`GIT_CONFIG_GLOBAL` is ignored, the only way to keep gitconfig out of a
reproducible test is `--no-gitconfig` (or overriding `HOME`) — which is why every
test in `fidelity.rs` sets `inherit_gitconfig: false`. The two variables have to be
removed separately: delta 0.25.0 read both of them with that flag.

Measured again on 2026-12-22 with delta 0.25.0, one source at a time and with a log of the files that
delta opens. "Git" is what `git config` reports.

| source | delta | Git |
| --- | --- | --- |
| `~/.gitconfig` and `~/.config/git/config`, or the one in `XDG_CONFIG_HOME` | yes | yes |
| the repository's `.git/config`, from a subfolder too, and its `config.worktree` | yes | yes |
| `include.path` and `includeIf` in those files | yes | yes |
| `/etc/gitconfig` | yes | Homebrew's Git reads `/opt/homebrew/etc/gitconfig` instead |
| `git -c`, which arrives as `GIT_CONFIG_PARAMETERS` | yes | yes |
| `GIT_CONFIG_COUNT` with its keys and values | **no** | yes |
| `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM`, `GIT_CONFIG_NOSYSTEM`, `GIT_CONFIG` | **no** | yes |
| `GIT_DIR` | **no** | yes |

`config::discover` therefore takes the last three rows away from Git before it asks for the presets, and
`-c` too, because delgui does not pass that on to delta. `the_listed_presets_are_those_that_delta_reads`
holds the list to what delta draws.

## 5. Size limits are lower than they look

5% of lines changed, timed end to end:

| input | `git diff` | delta | ANSI out | lines |
| --- | --- | --- | --- | --- |
| 88 KB | 0.00 s | 0.04 s | 335 KB | 1.2 k |
| 2.3 MB | 0.02 s | **0.84 s** | 8.5 MB | 30 k |
| 19 MB | 0.16 s | **6.6 s** | 69 MB | 240 k |

delta is the bottleneck, not git, and its output is almost four times the input.
A pair that differs in more of its lines takes several times as long (§20).
Since **every width change re-runs delta**, debouncing resize is a correctness
requirement at a few MB, not polish. `MAX_PANEL_BYTES` is set to 4 MB.

## 6. Flag drift is a smaller risk than assumed

delta releases: 0.14.0 (Aug 2022), 0.15.x (Dec 2022), 0.16.x (Jun 2023),
0.17.0 (Mar 2024), 0.18.x (Aug–Sep 2024), 0.19.x (Mar 2026). Roughly one or two
releases a year with an 18-month gap in the middle. A floor of 0.18 costs
nothing; `Delta::discover` enforces it and reports the version in the UI.

## 7. Assorted fidelity details

- delta expands tabs itself, so the renderer needs no tab-stop logic. It writes a fixed number
  of spaces for each, wherever the tab begins: `tabs` from the gitconfig, or 8. The panels show
  the tabs themselves, so they have to be given the same number.
- CJK is padded by display width. The text after it is only in its column if the app puts it
  there, because the font does not (§14, §23). **egui's default font has no CJK glyphs at all.**
- `\ No newline at end of file` is emitted normally and needs no special casing.
- Wrapping is on by default; `--wrap-max-lines=0` truncates instead. §22 has where delta cuts a
  line that is longer than its limits.
- `delta A B` is byte-identical to `git diff --no-index A B | delta`, and shells
  out to git (falling back to `diff`) to get there. Both must be reachable from
  the child process.
- delta exits 1 when the inputs differ, like `diff`. Not an error — but see §12, because
  exit 1 also covers a file that is not there.

## 8. File watching watches directories, not files

Editors and formatters overwhelmingly save by writing a temporary file and
renaming it over the target. That swaps the inode, so a watch registered on the
file itself sees the first save and silently misses every one after it. The
watcher therefore registers each file's **parent directory** non-recursively and
filters events back down by name. `survives_an_atomic_rename_save` performs two
consecutive rename-saves and fails if the second goes unnoticed.

Two consequences worth knowing. macOS FSEvents delivers with latency and will
report writes from just *before* the watch was established, while a save between
reading a file and watching it has no event at all. So following starts with one
more look at the file, and a file with the same text starts no comparison. And a
save is rarely a single event, while a file caught mid-write reads as truncated
-- so events are coalesced for 180 ms before re-reading.

## 9. Prior art

No GUI frontend for delta exists. The library route is closed by design: delta's
output is hardcoded to ANSI, per [issue #317](https://github.com/dandavison/delta/issues/317)
and [discussion #2128](https://github.com/dandavison/delta/discussions/2128).
A subprocess is not a compromise, it is the only interface.

## 10. delta has no negative flags, and side-by-side turns line numbers on for itself

Measured against 0.19.2:

| attempt | result |
| --- | --- |
| `--side-by-side` with no `--line-numbers` | line numbers appear anyway |
| `--line-numbers=false` | **exit 2**, `unexpected value 'false'` |
| `--no-line-numbers`, `--no-side-by-side` | **exit 2**, no such flag |
| `--line-numbers-left-format= --line-numbers-right-format=` | works — line numbers *and* the column separators disappear |

The same shape applies to everything a `[delta]` gitconfig can set: omitting a flag means "whatever
gitconfig says", not "off". `--features=` with an empty value **does** override `delta.features`
(verified against a fake `HOME`), which is why `to_args` emits it even when the list is empty --
otherwise unticking every feature box in the UI would silently leave them all on.

`line_numbers_can_be_switched_off_in_side_by_side` pins the working lever.

## 11. `--light`/`--dark` is a separate axis from `--syntax-theme`

| | `--dark` | `--light` |
| --- | --- | --- |
| minus background | `#3f0001` | `#ffe0e0` |
| plus background | `#002800` | `#d0ffd0` |
| default syntax theme | Monokai Extended | GitHub |

Two findings behind that table. **Choosing a light syntax theme flips the backgrounds on its own**
-- `--syntax-theme=GitHub` alone yields `#ffe0e0`/`#d0ffd0` -- so a GUI that offers the theme list
without a light mode can produce near-black text on near-black ground with one click. And
`--dark --syntax-theme=GitHub` is honoured as stated: the mode decides the ground, the theme decides
the code. A GUI has no terminal to be queried about, so it must say which one it is in.

Separately, parsing every SGR delta emits across `--dark`, `--light`, side-by-side, `--hyperlinks`
and `--navigate`: **delta's default output uses exactly one of the sixteen palette colours, index 4
(`SGR 34`)**, 238 occurrences, for the hunk-header rules, the side-by-side divider and the `╎`
markers. Everything else is truecolor or the 256-cube. The other fifteen are still reachable through
a gitconfig that names colours (`--minus-style "normal red"` emits `SGR 41`), so the palette keeps
all sixteen -- but index 4 is the one that has to agree with the app's accent.

**A theme delta does not know is replaced by its dark default, under `--light` too**: exit 0, one
line on stderr. (0.18.2 on a Mac goes by the system's appearance instead, whatever `--dark` or
`--light` says.) Names are case-sensitive. Contrast of ordinary code against the unchanged
background, with the theme as asked for and with delta's default for that background:

| window | theme asked for | as asked | delta's default |
| --- | --- | --- | --- |
| light | Dracula | 1.07:1 | 12.63:1 |
| dark | GitHub | 1.52:1 | 17.99:1 |

**delta's line numbers are its faintest text.** Contrast on the window's background, in delta's
own colours and in the red, green and bright black that `LINE_NUMBER_STYLES` asks for:

| line | dark, delta's | dark, ours | light, delta's | light, ours |
| --- | --- | --- | --- | --- |
| unchanged | 1.97:1 | 5.00:1 | 1.36:1 | 4.80:1 |
| removed | 1.85:1 | 4.68:1 | 5.44:1 (red) | the same |
| added | 4.08:1 | 8.58:1 | 5.40:1 (green) | the same |

`appearance_picks_delta_s_colour_scheme` pins the backgrounds,
`the_default_theme_is_the_one_delta_picks_for_the_background` the two defaults.

## 12. Empty stdout means two different things

| invocation | exit | stdout |
| --- | --- | --- |
| identical inputs | 0 | **empty** |
| inputs differ | 1 | the diff |
| a path that does not exist | 1 | **empty**, stderr explains |
| an unreadable file | 128 | empty |
| an unknown flag | 2 | empty |

So "delta printed nothing" is *either* the answer or a failure, and the status alone does not
separate them either -- exit 1 covers both the normal case and a missing file. The rule that works
is **failing status *and* empty stdout**. Ignoring this rendered every delta failure as a blank pane
with no message, indistinguishable from "these two are the same".

## 13. `/dev/fd/N` is resolved by name, late

The read end of each pipe has to stay open in *our* process for as long as the child runs, not just
until `spawn` returns. delta shells out to `git diff --no-index`, and it is that grandchild that
opens the path -- milliseconds later. Closing the descriptor at `spawn` frees the *number*, a
concurrent render is handed it, and the first child fails with `could not access '/dev/fd/3'`. It
only reproduces under parallelism: the test suite passed single-threaded and failed with
`--test-threads` unset.

Leaking them instead is worse. Two descriptors per render, one render per keystroke: with
`RLIMIT_NOFILE` at 256 -- what `launchctl limit maxfiles` gives a Finder-launched GUI -- the app
broke permanently after **123 renders**, roughly two minutes of typing, and every later render
failed with "Too many open files". Both failure modes now have a test.

The same complaint has a second cause on macOS, with every descriptor held open as it should be. Each
process has its own `/dev/fd`, yet `stat` and `lstat` on `/dev/fd/N` can fail with `EBADF` while
*another* process asks about the same number. Among four processes that kept asking about one number,
about 6% of the calls failed. With a number each, none did. `open` never failed, and what `stat` did
report was always a pipe.

Before it opens its two inputs, Git calls `stat` and then `lstat` on both. A failed `lstat` ends it with
exit 1, no patch and "Could not access '/dev/fd/N'":

| neighbours asking about the same numbers | failed `git diff` runs |
| --- | --- |
| none | 0 of 60 |
| 2 | 23 of 400 |
| 6 | 301 of 1,500 |

Git has read nothing by then, so a new run over new pipes has the same chance as the first.
`over_two_inputs` allows five. Two tests that render many times show the difference. Each ran 80 times,
three copies at once, next to three programs that kept asking about the same numbers. With one start per
diff, `concurrent_renders_do_not_race_over_dev_fd_numbers` failed 5 times and
`rendering_repeatedly_does_not_leak_descriptors` 7 times. With up to five, neither failed. The three
programs only make it frequent: without them, four copies of the first test still failed once in 80 runs.

## 14. egui 0.36 font facts

egui 0.36 rasterises through `skrifa`/`harfrust`/`vello_cpu`, **not `ab_glyph`**: `.ttc`
collections and variable fonts both load, which matters because nearly every macOS system font ships
as a collection.

- The bundled families are `Ubuntu-Light` (proportional) and `Hack-Regular` (monospace), plus two
  emoji fonts. Between them they have **no `⏎`, `⌫`, `✕`, and no `→` in the proportional chain** --
  all four were on screen as tofu boxes, including in the primary button. `Hack` is not in the
  proportional fallback chain by default; adding it fixes the arrows and box-drawing. It has to
  come after `Ubuntu-Light`, or it draws the letters as well.
- **There is no bold face in the binary**, and `RichText::strong()` resolves to a *colour*, not a
  weight. A weight hierarchy needs a font file. macOS's `/System/Library/Fonts/SFNS.ttf` is a
  variable font with `wght` 1-1000, so one file registered twice at different `FontTweak::coords`
  gives real weights. It also has `opsz` 17-96 and starts out at 28, which is drawn for headlines:
  labels come out about 12 % narrower than at 17, the cut for text.
- `Fonts::has_glyph` is unusable as a coverage check: it compares against the replacement face and
  so reports *every* glyph as missing whenever the chosen font also supplies `◻`. `glyph_width > 0`
  is the reliable signal.
- `glyph_width` is independent of `pixels_per_point`, so the column count derived from it moves only
  with the font size -- which is why a font-size slider has to go through the resize debounce.
- CJK, measured as `width('中') / width(' ')` at 13pt: Maple Mono NF CN **2.000**, Hiragino Sans GB
  1.661, STHeiti Light 1.661, AppleSDGothicNeo 1.437, no fallback at all 0 (drawn as a one-column
  box). delta pads CJK to two columns, so nothing but exactly 2.0 stays aligned by itself (§23).
- Most installed fonts are not for a diff. Of 322 families on one Mac 158 have all of A-Z and a-z, and
  19 of those are fixed width. The others are for symbols, Braille, emoji or a single script. Looking at
  the character table and nine widths of every face takes about 0.1 s after fontdb's own 0.3 to 0.4 s
  (test profile). To draw a name in its own font takes 2 ms, once only that face is read out of a
  collection: `Iosevka.ttc` is 488 MB with 324 faces, and one of them is 11 to 14 MB.

## 15. Building a result: the structure has to come from the diff, not the render

Measured against delta 0.19.2 / git 2.55.0 on 2026-08-19, for the merge feature.

**Reading `@@` back out of delta's rendered output does not work.** It looks like it should:
`--hunk-header-style=raw` prints git's own header verbatim, and it is never wrapped or truncated
(intact at `--width=22`, in both wrap and truncate modes). Three things kill it:

| | |
| --- | --- |
| `--hunk-header-style` given twice | `error: … cannot be used multiple times`, exit 2, **empty stdout** — and `Options::to_args` already emits `=omit` whenever the *Hunk headers* checkbox is off, which is the default |
| `[delta] line-numbers-left-format = ""` | the gutter disappears, so a line of file content is drawn at column 0 and is indistinguishable from a header. Diffing two `.patch` files is enough |
| `[diff] context = 1` in gitconfig | changes what a hunk *is*, silently |
| `--hunk-label` | does **not** apply to the `raw` style — only to `line-number` |

**So merge mode runs the diff itself and pipes it to delta.** `delta A B` is byte-identical to
`git diff --no-index A B | delta` (md5, side-by-side + line numbers + `--file-style=omit`), which
§7 already recorded, so this changes what the app *knows*, not what it *draws*. In a unified diff
every body line carries a ` `/`+`/`-`/`\` prefix, so only a real header starts with `@@` — the
phantom-header problem cannot arise, and `--unified=0` is then ours to pass on the command line
rather than something to smuggle past gitconfig.

**Zero context is not a refinement, it is the feature.** Hunks per pair of examples:

| pair | `-U3` (git's default) | `-U1` | `-U0` |
| --- | --- | --- | --- |
| `examples/config_before.rs` → `config_after.rs` (13 lines, 4 changes) | **1** | 1 | **4** |
| a 233-line source file, 9 scattered changes | 7 | 9 | 9 |
| rendered rows for the first pair | 82 | 48 | 30 |

At the default, the app's own example pair is a single hunk: one button for the whole file. The
take unit is still git's — delgui never decides what a hunk is.

**What is still read out of the render** is only which rows each hunk occupies, and only as a
count: `--hunk-label=␟` marks exactly one row per hunk, at column 0, in every mode tested
(unified, side-by-side, with and without line numbers, `--width=24` wrapped and truncated, and
with the user's hunk headers switched off). `merge::locate` refuses to return anything if the
marks do not number exactly the hunks git reported, and `merge::verify` then checks that the
regions *between* hunks are identical on both sides — if that holds, every individual take is
correct by construction. `tests/merge.rs` pins all of it.

**delta prints a blank row between hunks**, which `locate` trims off the end of each span, since
merge mode draws its own separator. A *changed* empty line is not blank in that sense: it carries
the `ESC[K` fill that paints its background.

**`--no-gitconfig` does not sandbox the diff step by itself.** delgui therefore owns that step
for every render, states the algorithm/context/colour behavior explicitly, passes
`--no-ext-diff --no-textconv`, removes injected config and external-helper environment, and pipes
the resulting patch into delta. When `inherit_gitconfig` is off it also points global/system config
at `/dev/null`. A configured executable can no longer receive private panel snapshots.

**Cost.** 18 ms for a small pair, 27 ms for 4 000 lines with 109 hunks, plus about 10 ms for the
separate `git diff`. Two frames — which is why a take simply greys its controls until the next
render lands, instead of predicting where the remaining hunks moved to.

**egui, for the controls.** `Label` re-wraps a `LayoutJob` to `ui.available_width()` regardless of
`job.wrap.max_width`, so a diff laid out to exactly `--width` columns spills its last glyph onto a
line of its own the moment a scrollbar appears. `TextWrapMode::Extend` is required, and this was
already true of the single-label diff. `TextEditState`'s undoer is fed only while the field has
focus, at one-second granularity, so a burst of takes made with focus in the diff leaves its most
recent snapshot describing the text from *before all of them* — `clear_undoer` after every
programmatic write is what stops one ⌘Z throwing a merge away.

## 16. One render path, and what it buys

`delta a b` is documented as `diff -u a b | delta`, and it is: piping our own `git diff --no-index`
into `delta` produces **byte-identical** output for every mode the app offers
(`patch_path_matches_two_file_mode`). What differs is not the rendering but the names of the inputs:
under `--color-only` delta passes Git's `diff --git a/dev/fd/7 …` header straight through, and for
pipes Git writes no `index` line below it.

So the app runs the diff step itself for *every* render, not only while merging. What that buys is
everything decided before delta sees a patch, none of which reaches delta's argv or can be read back
out of the rendering:

- **Ignores.** `delta -w a b` is not an ignore. delta parses `-w` as `--width` and fails with
  *Invalid value for width: "a" is not an integer*. `git diff --no-index -w … | delta` suppresses a
  whitespace-only change exactly as expected. Same for `--ignore-blank-lines`,
  `--ignore-cr-at-eol` and `--ignore-matching-lines`.
- **Context width**, hence "differences only / some context / whole file".
- **Hunk ranges**, hence Previous/Next difference outside merge mode.

What it costs is one process spawn, not a second diff — delta was already shelling out to Git.

**Two flags are not free to force everywhere.** `--diff-algorithm=myers --no-indent-heuristic` are
merge mode's, because a take is a pair of line ranges into a buffer. `diff.indentHeuristic` is on by
Git's default and delta's two-file mode honours it; forced off, an added function comes out split
mid-comment instead of whole:

```
  with the heuristic          without it
  }                           }
 +/*                           /*
 + * Brand new function       + * Brand new function
 + */                         + */
 +static void brand_new()     +static void brand_new()
```

`--no-ext-diff`, `--no-textconv`, `--no-color`, `--text` and `-O/dev/null` are unconditional: they are
safety and parseability, not shape.

**Where Git runs matters too.** delta's two-file mode runs it in the current folder, and `--no-index`
does not stop Git from reading the repository there. Measured with Git 2.56.1 on 2026-12-22:

| in the folder | the comparison |
| --- | --- |
| `.gitattributes` or `.git/info/attributes` with `* binary` or `* -diff` | "Binary files differ" |
| a damaged `.git/config`, or a mistyped `diff.algorithm` in it | Git exits 128 |
| `diff.orderFile = name`, in a subfolder | Git exits 128 |
| a worktree whose main repository is gone | Git exits 128 |

Running Git in `/` with `--text` cures all of these from a terminal. `git difftool` starts its tool with
`GIT_DIR` and `GIT_WORK_TREE=.`, which bring the repository back, so both have to go. `git mergetool`
sets neither. A relative `diff.orderFile` in the user's own gitconfig is looked up from `/` and fails
there, hence `-O/dev/null`.

## 17. Marking every hunk is free, or nearly

`--hunk-label` is the only way to be told which row starts a hunk, and it applies to **whatever**
header style is in force — not only to `line-number`. Two cases, both measured:

- **Header off.** Ask for `--hunk-header-style=line-number --hunk-header-decoration-style=none`
  plus the label, then drop the marked rows: the result is byte-identical to
  `--hunk-header-style=omit`, in unified and side-by-side, at `-U0` and `-U3`
  (`dropping_the_marked_rows_restores_the_unmarked_rendering`).
- **Header on.** Keep delta's configured style, add the label, and take the mark off the front of
  the row. delta sizes the box around the header to its text, mark included, so `markers` takes
  the same two columns out of the rules above and below. The result is what delta draws without a
  label (`a_kept_header_is_the_one_delta_draws_without_a_mark`), with one exception: a header too
  long for one row was broken with the mark in it, so its first row ends two columns early.

Dropping a marker can expose a blank *context* line the marker was hiding, which `ansi::body_range`
would then trim — silently shifting every span by one. `merge::prepare_rows` re-trims and
recomputes, rather than assuming the body it was handed is still the body.

## 18. What `git mergetool` actually passes

Measured against real Git, with a stub in place of the app:

```
mergetool.<tool>.cmd = tool "$BASE" "$LOCAL" "$REMOTE" "$MERGED"

  BASE=f_BASE_98116.txt  LOCAL=f_LOCAL_98116.txt  REMOTE=f_REMOTE_98116.txt  MERGED=f.txt
    base line 2:   two
    local line 2:  MINE      (ours)
    remote line 2: SIDE      (theirs)
```

Three findings. The temp files **keep the original extension**, so delta still infers the syntax
from the filename and a merge does not arrive unhighlighted. `MERGED` is the working-tree file
itself, not a temp — so it collides with no panel's path and the app's "saving over an input"
refusal never fires on it. And with `trustExitCode = true`, exit 0 **stages** the file (`M  f.txt`)
while exit 1 leaves it conflicted (`UU f.txt`) — which is why the exit status is computed from
whether `MERGED` holds the merge *now*, not from whether a save ever happened.

## 19. Within-line granularity is two independent knobs

delta refines a removed/added line pair into emphasized spans, and **two separate options** decide
what comes out. `--max-line-distance` (default 0.6) decides whether a pair is close enough to be
refined at all; `--word-diff-regex` (default `\w+`) decides what a token is. Measured against
delta 0.19.2, on `"hi"` becoming `"hello"` (`granularity_narrows_what_is_emphasized`):

| flags | emphasized, removed side | added side |
| --- | --- | --- |
| defaults | `hi` | `hello` |
| `--word-diff-regex=.` | `i` | `ello` |
| `--max-line-distance=0` | — | — |

So character granularity is a regex change, not a distance change, and `--max-line-distance=0` is
how within-line highlighting is turned off entirely. Raising the distance to 1.0 changed nothing on
this fixture: it admits *more distant* pairs, it does not make an admitted pair finer. delta's own
`--help` suggests `--word-diff-regex="\S+" --max-line-distance=1.0` for the opposite end — closer
to `git --word-diff`.

The app exposes the pair as one control, because "how much of the line is highlighted" is one
question to a reader, and states only the flag that defines each choice. `--max-line-distance` is
deliberately left alone for the two regex choices: 0.6 against 0.8 is a tuning someone may have set
in their gitconfig on purpose, and it is not what the control is about. The corollary is that a
gitconfig `max-line-distance = 0` leaves the control nothing to size — the same way any other
inherited `[delta]` key wins, and only while gitconfig inheritance is on to say so.

**No token may end inside a character.** Measured on 2026-12-22 with delta 0.25.0. What the pattern
does not match is compared by character, as a reader counts them (`graphemes` in `edits.rs`, in
0.18.2 as well). `.` matches everything but the end of a line, so every skin tone, joiner and accent
was a token of its own, and with `\w+` so is the invisible end of `✔️`. The mark on half an emoji is
the lesser harm. Side by side, delta breaks a long line twice, by the colours of its syntax and by its
changes, and a boundary inside a character can make it break the two at different places. Then it
panics, with exit status 101 and "String mismatch encountered while superimposing style sections".

Of 500 random pairs of three long lines, code in eleven languages with emoji and words of nine
scripts anywhere in it, 338 ended that way with `.` and 300 with `\w+`. With `[^\s\S]`, which matches
nothing, and `\w+` without accents and joiners at its beginning, 188 did. There the boundary is one
of the syntax: the digit of `1️⃣` is a number in TOML and JSON, and a JavaScript template string is cut
inside most emoji that consist of several characters, although both parts then get the same colour.
Without syntax colours none of 700 such pairs panicked with either pattern. It can still happen:
where an invisible character such as U+200B or U+00AD stands before a wide one, both have become a
word, and a row ends exactly there, delta panics with any pattern and without colours. That was 1 of
1,400 other random drawings. In text without such characters nothing changes: 150 random pairs, and
twelve with every kind of line ending, gave the same bytes with `.` and with `[^\s\S]`.

Character granularity is the default. A one-character change — a `<` that became `<=`, one letter
in an identifier — is the one a reader is most likely to miss, and word granularity hides it inside
a marked word that looks like any other marked word.

## 20. Render cost follows the patch, and a stale render is worth nothing

Measured on 2026-10-10 against **delta 0.20.1** on an Apple M4, the way the app runs it: side by
side at 160 columns, character granularity, `--no-gitconfig`. The inputs are generated lines of
Rust-like code, about 42 bytes each. *Sparse* changes 5% of lines; *dense* changes two thirds of
them, scattered; *busy* changes two thirds with three tokens altered in each; *block* re-indents
the first two thirds as one run. Sizes are per panel, so a pair is twice the figure. Where a cell
shows a range, two runs disagreed by that much.

| per panel | change | context | `git diff` | delta | patch |
| --- | --- | --- | --- | --- | --- |
| 25 KB | sparse | 3 | 0.01 s | 0.03 s | 10 KB |
| 25 KB | dense | 3 | 0.01 s | 0.06 s | 43 KB |
| 0.5 MB | sparse | 3 | 0.02 s | 0.18 s | 0.19 MB |
| 0.5 MB | dense | 3 | 0.03 s | 0.73 s | 0.87 MB |
| 1 MB | sparse | 3 | 0.02 s | 0.32 s | 0.39 MB |
| 1 MB | dense | 3 | 0.02–0.03 s | 2.2–2.8 s | 1.7 MB |
| 2 MB | sparse | 3 | 0.03 s | 1.0 s | 0.77 MB |
| 2 MB | dense | 3 | 0.05–0.07 s | 3.9–4.2 s | 3.5 MB |
| 4 MB | sparse | 0 | 0.04 s | 0.42 s | 0.50 MB |
| 4 MB | sparse | 3 | 0.04 s | 1.2 s | 1.5 MB |
| 4 MB | sparse | whole file | 0.04 s | 3.2 s | 4.3 MB |
| 4 MB | dense | 3 | 0.06–0.09 s | 5.6–8.1 s | 6.9 MB |
| 4 MB | busy | 3 | 0.05–0.08 s | 4.2–6.4 s | 5.4 MB |
| 4 MB | busy | 0 | 0.05–0.07 s | 2.7–3.9 s | 3.3 MB |
| 4 MB | block | 3 | 0.07 s | 5.3 s | 5.5 MB |

`git diff` is never the cost. delta's time tracks the **patch**, at roughly 0.7 to 1.6 s per
megabyte of it across every shape here, and the patch is decided by how much of the pair differs
and how much context surrounds each change — not by the size of the files. The rule of thumb the
code used to quote, "about a second per megabyte" of input, is five or six times too pessimistic
for a sparse pair and too optimistic for a dense one. A separate set of dense pairs, timed on the same kind of
machine for this change, was worse and superlinear: 1.9 s at 1 MB, 3.8 s at 2 MB, 9.4 s at 4 MB
and **29.8 s at 8 MB** (pair sizes). These generators did not reproduce that curve, so it stands
as the worst case seen rather than a law.

**Size does not tell how long a comparison takes.** Measured on 2026-12-22 against **delta 0.25.0**
on an Apple M4 that was busy with other work, so each time is the fastest of 46 runs of `git diff`
and delta together. The input is the example file repeated, side by side at 150 columns.

| both panels together | changed lines | time |
| --- | --- | --- |
| 0.5 MB | a third | 0.43 s |
| 2 MB | one | 0.04 s |
| 2 MB | 0.5% | 0.09 s |
| 8 MB | one | 0.06 s |

A limit in bytes alone made the last three wait for Compare after every edit, and re-ran the first
one at every pause. Hence `QUICK_COMPARISON`: over `AUTO_RENDER_BYTES`, the time of the last
comparison decides whether the next one waits to be asked.

**The timeout scales with the input.** A fixed 15 s failed exactly the inputs `MAX_PANEL_BYTES`
admits. `ProcessLimits::for_input` now gives each child 15 s plus `TIMEOUT_PER_MEGABYTE` — 8 s —
for every megabyte it is handed: both panels for the diff step, the patch for delta. Two dense
4 MB panels make a 6.9 MB patch and get 70 s, nine times the slowest run measured here and well
over twice the 29.8 s case; a 50 KB pair gets 15.4 s where it had 15. Because delta's allowance
follows the patch, shrinking the patch shrinks the allowance too — but the 15 s floor does not
shrink, so a smaller patch still clears it, and the timeout banner says so: choosing *Differences
only* took the sparse 4 MB pair from 3.2 s at whole-file context to 0.42 s, and the busy one from
4.2 s to 2.7 s.

**A result for panels that have since changed is dropped before it is drawn.** `poll` used to put
every result in the cache, and the next frame laid it out on the UI thread — measured at 0.19 s
for 1 MB and 0.7 s for 4 MB — only for it to be replaced by the render the edit had already
scheduled. During steady typing that was a freeze per keystroke that outran a render. It is now
discarded unseen whenever a replacement follows: another render is in flight, one has been asked
for, or the pair is compared by itself and `tick` will start one once typing settles. Otherwise
nothing follows until Compare, so the result is kept: it is the newest diff there will be, and
dropping it would make the Compare that started it look like it did nothing.

A failure is dropped by the same rule, and that does not reopen the respawn loop of the
"attributable failure" constraint. `failed` exists so that `schedule`, which only ever starts the
*current* key, does not start a failed one again on the next frame. A stale failure is by
definition for a key that is not current, so remembering it could never have stopped anything;
for that key to be started again, someone has to make it current again, which is an action and
not a loop. The replacement is attributed in its own right if it fails as well
(`a_failure_of_the_current_panels_is_still_attributed`).

**A stale render is abandoned, not waited out.** Since its result can only be discarded, the time
spent waiting for it was pure delay — seconds on a dense pair, with the edit queued behind it.
`Cancel` is a shared flag that `capture_child` reads on the 10 ms poll it already ran for timeouts,
and acts on the same way: the process group is killed, the parent's `/dev/fd` read ends are
dropped, and the pumps feeding them fail with a broken pipe instead of blocking. One caveat holds
for any two concurrent renders, not just this: a read end is deliberately not close-on-exec, so a
child spawned elsewhere in that window inherits a copy and holds a pump until it exits — bounded
by that child, never forever. `a_cancelled_render_stops_promptly_and_leaks_nothing` cancels real
renders in both steps and counts descriptors afterwards.

`schedule` cancels only at the moment it is about to start the render that replaces the stale
one, so the single-flight slot is never empty with work outstanding, and the cancelled thread
sends nothing — no banner, no `failed`. It also cancels only a render that has run
`ABANDON_AFTER` (250 ms). Holding ⌘⏎ re-reads file-backed panels and holding ⌘Z rewrites the
result, so each repeat is a new key; without the floor, each would kill and respawn delta at
key-repeat rate, which is the churn single-flight was built to stop. A render shorter than the
floor is never interrupted, and waiting out the rest of a longer one costs at most the floor. The
abandoned process group can outlive its replacement's spawn by one poll, about 10 ms.

**Debounces.** Until now these were bare numbers.

- *Typing*, `EDIT_DEBOUNCE`, 300 ms. Forty to eighty words a minute, at five characters a word,
  is 150 to 300 ms between keystrokes — arithmetic, not a measurement. Waiting 300 ms starts a
  render at a pause rather than between letters; on a pair that takes delta a second, a render
  started between letters is overtaken by the next one and thrown away.
- *Typing on a small pair*, `SMALL_PAIR_EDIT_DEBOUNCE`, 150 ms below `SMALL_PAIR_BYTES` (50 KB
  combined). Such a pair renders in 40 to 70 ms end to end, so the wait was most of the latency,
  and a render started between letters is cheap to throw away. Pasted snippets live here.
- *Resize*, `RESIZE_DEBOUNCE`, 120 ms, unchanged. A window drag delivers a new width every frame,
  16 ms at 60 Hz; seven frames of stillness coalesces a drag into one render at its end. The first
  width a window measures is not a resize, so a window opened with files compares in its first frame.
- *Watch*, `WATCH_DEBOUNCE`, 180 ms, unchanged. An editor's save is a burst of events — write,
  rename, attribute change — and a file read mid-write is truncated (§8).

## 21. Shaping follows the viewport, not the diff

Measured on 2026-10-10 on an Apple M4 against **delta 0.20.1**, release build, egui 0.36.1, with
`large_diff_frame_cost` — an `#[ignore]`d test in `app/tests/comparison.rs` that renders through
`render_job` and times `diff_area` on a 1,600 × 1,000 window. The input is the example pair
repeated, every line tagged with its copy: four independent changes per thirteen lines, side by
side at 160 columns. At the default context that is one hunk covering the file; building a result
diffs at zero context, so it is a difference per change. Resident memory is from `ps`, one size
per process — the allocator keeps what an earlier size freed. The frame time excludes tessellation
and presenting, which the app pays on top.

| pair, per side | rows | first frame before | after | resident before | after | later frames before | after |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 MB | 41,200 | 874 ms | 9.3 ms | +1,408 MB | +7 MB | 3.4 ms | 0.06 ms |
| 4 MB | 162,928 | 3,496 ms | 8.4 ms | +1,996 MB | +7 MB | 20 ms | 0.07 ms |

Building a result, where the cost used to follow the number of differences:

| per side | differences | first frame before | after | resident before | after | later frames before | after |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 25 KB | 276 | 45 ms | 6.5 ms | +46 MB | +3 MB | 0.71 ms | 0.12 ms |
| 100 KB | 1,068 | 162 ms | 6.9 ms | +178 MB | +3 MB | 3.1 ms | 0.17 ms |
| 400 KB | 4,208 | 596 ms | 7.2 ms | +708 MB | +3 MB | 11.7 ms | 0.40 ms |

**What the time and memory were.** Every row of the diff was shaped into a galley before the
first frame: about 21 µs and 34 KB a row at 160 columns — a 160-column row's glyphs and the mesh
that draws them. At 4 MB the resident figure stops tracking it (163,000 rows at 34 KB would be 5.5 GB),
so read that cell as a floor. Merge mode shaped everything twice, once whole for find and copy and
once per hunk to draw, and then placed every take control on every frame whether or not it could
be seen: about 2.8 µs a difference a frame in this harness, which leaves out painting. The audit
that prompted this measured the real app at about 75 µs a difference, near 15 fps at 750.

**What replaced it.** `render::prepare_layout` only does arithmetic, and a frame shapes the
192-row chunks within one viewport height of the screen (`OVERSCAN_VIEWPORTS`). A chunk stays
shaped while it is within four viewport heights (`RETAIN_VIEWPORTS`) or holds a selection end, and
is dropped after that; the gap between the two numbers stops a chunk on the boundary being shaped
and dropped on alternate frames. Jumping from the top of the 4 MB pair to the end took 2.4 ms,
shaped the last 112 rows, dropped the first 192, and left +10 MB resident in all. Scrolling into
a fresh chunk costs its 192 rows once, about 4 ms. The overscan is a distance, not a count of
chunks, because a merge-mode chunk is one hunk and can be one row.

Three things had to stop reading galleys, which may no longer exist. Find and *Copy diff* scan the
parsed rows, shared with the cache as an `Arc<[Line]>`; a galley's text is its rows' text joined by
newlines, since an `ESC[K` fill is paint, so this is exact (`find_reports_the_same_rows_across_a_chunk_boundary`
pins it against a scan of the joined text, including a match split across two styled spans). The
AccessKit value of a chunk is built from the rows in the same way. And the content width: rows can
run past the column count in the unified view, which is not known until a row is shaped, so the
horizontal extent grows as wider rows come into view and never shrinks.

**Rows have to be on the pixel grid.** epaint rounds every laid-out row to whole physical pixels
(`text_layout.rs:971`). At 12 pt the line height is 16.32, which at 2× is drawn 16.5 apart, so
multiplying rows by 16.32 — as find and the hunk boxes always had — drifts 0.18 px a row: 900 px
by row 5,000. With chunks now placed by that same multiplication, it would also open gaps and
overlaps between them. `render::row_height` snaps the height before epaint sees it, which makes
its rounding a no-op, and `a_row_is_a_whole_number_of_physical_pixels` checks that a shaped chunk
is exactly as tall as the arithmetic says.

**Culling the take controls.** A control row's height is measured the first time one is drawn
(`hunk_control_height`, estimated from the theme until then) and every hunk is placed with it, so
the rows of a hunk whose control is not drawn are still exactly where they would be. Only the
control rows within the overscan are drawn. `hunk_boxes`, the "n of m" counter and Previous/Next
change cover every hunk by arithmetic, and a take's scroll restore therefore works for a hunk whose
control was culled — which is the usual case, since the take that moves the viewport is one made
above it. A culled control is absent from the AccessKit tree; ⌘⌥↓ is how the keyboard brings one
near. The location label in a control row is selectable, so a press there records the row as a
selection end, as a press on a chunk does, and that row is drawn wherever it is until the
selection ends.

**Copying a selection mounts only the stretch between its ends.** egui puts on the clipboard only
text from galleys it re-encounters in the copy frame, so a culled middle truncates silently.
Mounting everything was free when everything was shaped; now it would shape the whole diff, and
egui's `has_selection()` is true after a single click on any label anywhere, so every ⌘C in a
panel would have paid for it. When both ends are in the diff, the chunks and control rows between
them are mounted; when one is outside, everything is, since which side of the diff egui drew that
end on is not known here; when both are outside, nothing is. That last rule relies on nothing
selectable being drawn after the diff in a frame, and the stale pill, which is, is not selectable.

**In the app.** The audit's 885 KB pair, 5,975 rows and 747 differences at 157 columns, launched
with each build: 553 MB resident before, 398 MB after, against 146 MB for the thirteen-line
example. The 252 MB that remains is not the diff — the harness attributes +7 MB to it — and is most
likely the two input panels' text editors, which lay out their whole buffers; that was not
measured here.

## 22. Long lines: where delta cuts them, and what showing more costs

Measured on 2026-12-21 and 2026-12-22 on an Apple M4: CPU seconds of delta 0.25.0, best of five, the
characters that differ marked, and of **delta 0.18.2** where it is named, one run each.

**The rule.** Side by side, a line continues on `--wrap-max-lines` further rows. Every row but the
last gives one column to the wrap mark, so N extra rows hold a line of (N + 1) × (columns − 1) + 1.
The columns are half of the width, the odd one going to the right, less the number format, whose
digits follow the last line number of the hunk. A wide character that does not fit moves to the
next row; a tab is eight spaces. `--max-line-length` counts before that, a tab as one, and applies
to one column as it stands. Side by side delta raises it, but only to what the rows hold in a
terminal of 80 columns, so a wider window has to state it as well.

**Side by side, the cost is the rows drawn**, about 0.05 s for a thousand, at 160 columns:

| changed lines | 8 rows | 20 | 40 | 60 | no limit |
| --- | --- | --- | --- | --- | --- |
| one of 111 KB | 0.04 s | | | 0.02 s | 5.8 s |
| 200 of 4,500 characters | 0.31 s | 0.55 s | 0.73 s | 1.38 s | |

So one minified line can have sixty rows for nothing, and many of them cannot. `fit` allows the
longest changed line up to 60, as long as all lines together take no more than 10,000 rows beyond
the first eight each.

**In one column, drawing is cheap and comparing is not.** One line of 111 KB takes 0.02 to 0.03 s
however much of it is drawn. But delta compares a removed with an added line token by token, and how
that ends depends on the version. 0.18.2 keeps a table of every token against every other, 24 bytes
each. 0.25.0 needs 0.05 s and 26 MB at most, and gives up when more than 3,097 tokens lie between two
changes: it treats the pair as unrelated, marks nothing in either line, and side by side draws them
below each other. What counts is the number of tokens, and `--word-diff-regex` decides that:

| one pair of lines | token | delta 0.18.2 |
| --- | --- | --- |
| 3,000 characters, delta's own limit | a character | 0.13 s, 231 MB |
| 8,000 characters | a character | 1.3 s, 1,554 MB |
| 8,000 of minified code | `\w+`, and each character between words | 0.32 s, 510 MB |
| 8,000 of digits and commas | the same | 0.84 s, 1,553 MB |
| 6,000 of minified code | a word with what follows it | 0.04 s, 47 MB |
| 6,000 of digits and commas | the same | 0.10 s, 232 MB |
| 3,000 of digits and tabs | a character, of 13,500 after the tabs | 2.4 s, 4,390 MB |
| 6,000 of digits and tabs | a word with what follows it | 0.11 s, 237 MB |

| two changes, 100 characters from either end | last marked by 0.25.0 at: a character | `\w+` | a word with what follows it |
| --- | --- | --- | --- |
| prose | 3,250 | 7,750 | 15,000 |
| minified code | 3,250 | 5,500 | 16,000 |
| digits and commas | 3,250 | 3,250 | 6,250 |

Hence `LONG_LINE_TOKENS`, a word with what follows it. Only the first and the last token can be
shorter than two characters, so a line of 6,000 has no more of them than one of 3,000 has. At that
length 0.18.2 has no more to do than at its own limit, 0.25.0 still marks everything that changed,
and neither depends on what the line holds. That makes 6,000 the cap, and 3,000 × 3,000 characters,
tabs counted as the spaces they become, the size from which a pair is compared this way.

The window adds about 0.13 µs and 200 bytes for each column it lays out, which is why many long
lines share 500,000 columns.

## 23. The app puts characters on delta's columns, not the font

Measured on 2026-12-22 on an Apple M4 with **delta 0.25.0** and egui 0.36.2, in the bundled fonts at
12.5 pt.

delta fills the left half of a side-by-side diff with spaces up to a number of columns. What it counts
for a character shows in where it puts the `│` after it:

| characters | columns |
| --- | --- |
| Latin, Greek, Cyrillic, Hebrew and Thai letters, half-width `ｱ`, `→ ① ★ ± ❤` | 1 |
| Chinese, Japanese and Korean characters, full-width signs, most emoji | 2 |
| accents, vowel signs, joiners, U+200B, U+FEFF | 0 |
| a sequence: `👍🏽`, `👨‍👩‍👧`, `🏃‍♀️`, `🇩🇪`, `1️⃣`, `❤️` | 2 in all |

These are the numbers of the `unicode-width` crate, which the app uses as well. delta 0.18.2, the
oldest that is supported, is built with an older version of it. Of the characters above it differs
in the sequences of two emoji and more: it adds up their parts, 4 columns for `👍🏽` and `👩‍💻`. The
app does not follow it there, so with that version the right half of such a row starts two columns
too far left. Nor does it in one column, where a tab is one column of `--max-line-length` to 0.25.0
and none to 0.18.2.

**delta measures each span by itself.** A colour that covers a part of a sequence makes the line wider
or narrower than its text is. In TOML and JSON the digit of `1️⃣` is a number for the syntax, and its
colour ends before the invisible characters that make it an emoji: 1 column instead of 2. A highlight
did the same as long as delta compared by code point (§19): of a `👩‍💻` that had become `👨‍💻`, only the
first of its two emoji was marked, and each counted for itself. So a column can only be found with
the spans, not in the text of a row alone.

**Hardly any font keeps to that.** The bundled `😀` is 2.11 columns wide, `★` is 1.66, and a character
that no font has is a box of its own width. Of the CJK fonts in §14 only the one made for terminals is
right. So every such character moved the rest of its row, the right half included.

**Moving the characters after shaping is enough.** `grid::Cells` takes the row epaint has shaped, and
moves each piece of it to its columns: the glyph, its picture and its box, which is what a click, a
drag and *Copy* go by. The piece is one character with its accents, a whole emoji sequence, or a word
of a script whose letters are joined or stacked. So ligatures, accents and Arabic stay as the shaper
made them, which a layout with one piece of text per cell would lose. What is too wide for its
columns is drawn smaller.

A row of plain ASCII is on its columns already and is not looked at, up to 1,000 characters. epaint
adds up their widths and rounds each sum, and over a long stretch always to the same side: at 11 pt
and 1× the end of 30,000 characters stood 43 px too far right, more than six columns. In longer rows
every 20 characters are moved to their columns.

**epaint finds a character by the number of its glyph.** For a ligature it adds empty glyphs, which
keeps that true, but there are more of them than characters in a word that runs from right to left,
and in a letter that a font only has in parts: 62 of them in Hack, `ạ` for one, and `ำ` in many Thai
fonts. A font without a space gives a joiner none at all. One glyph too many or too few, and all
characters behind it are found in the wrong place. So `Cells::place` leaves exactly one for each. For
that it has to know which section of the text a glyph belongs to, and epaint does not say. But it does
keep the line height, so each section of such a row gets one that differs in the last bits.

**The first letter of a section decides its direction.** A number next to a Hebrew word was turned
round with it, so each such word is a section of its own. So is every sign of these scripts that stands
outside of a word, a vowel point or the invisible Arabic letter mark, and every Arabic digit: numbers
run from left to right in Arabic as well.

**Lines and colours belong to the cell as well.** At 12.5 pt Hack draws `│` 14.6 pt tall in a row of
17, so every rule had a gap in each row. The 80 box-drawing characters that consist of plain lines are
drawn as rectangles on whole pixels, from edge to edge of their cells. The rest are the font's
pictures, stretched to half a pixel beyond the cell, because their edges are soft. epaint draws the
colour behind a text 1 pt larger than the text on all sides, which put it beside its column and 2 pt
over the height of a row. The app draws it from column to column, the tail of `ESC[K` included.

**It costs nothing.** `shaping_frame_cost`, a probe that was not kept, shaped 192 rows of an 80-column
line that egui had not seen before. Release build, fastest of 60 passes, a load of 9 to 12 on 10 cores:

| rows | as the font has them | on delta's columns |
| --- | --- | --- |
| ASCII, one panel | 2.3 ms | 1.8 ms |
| ASCII, side by side | 2.6 ms | 2.2 ms |
| Japanese and an emoji in one half | 2.7 ms | 2.5 ms |

Two things are not in that table: that each span is measured by itself, and that each character has
exactly one glyph. They take 3 % more instructions in rows like the lower two, 4 % in rows of CJK
characters and none in rows of ASCII. A row of 6,000 plain characters, which has to be moved to its
columns too, takes 12 % more. That is the fewest of 6 rounds, with both versions in one test binary at
opt-level 3: the computer was too busy to go by the time. Counted in cycles, which vary more, rows of
6,000 CJK characters took 15 to 22 % more.

A chunk no longer goes through egui's galley cache, which would keep a second copy of rows that are
changed after shaping. The chunk is its own cache (§21).

## Open items

- **File reads run on the UI thread.** So do reloads and saves. Reloading a panel took 9 ms at 50 KB
  and 12 ms at 4 MB in the test profile, from a warm local disk. Before moving that to a worker,
  measure a release build with several followed files and slower storage. A read that finishes later
  has to check the document, its revision and the file it is bound to before it replaces any text.
- **The window waits for four programs.** Before it opens, `main` asks delta for its version and its
  themes, tries Git with two pipes and reads the gitconfig. One after another the four took 34 ms,
  all at once 15 ms: the fastest of 182 rounds on an Apple M4 that was busy with other work. What
  remains is the slowest of the four, the theme list, which a window could also open without.
- **Typing in one very long line is slow.** egui lays a paragraph out as a whole, so one more
  character took 37 ms in a 500 KB line and 73 ms in a 1 MB one, against 3 and 6 ms in lines of
  100 bytes. A [prototype that split the line](coverage-and-performance-plan.md#long-line-prototype)
  was fast but moved the cursor and the line breaks. Another attempt has to keep the positions of
  the whole paragraph.
- **CJK glyph coverage.** The default fonts have no Chinese, Japanese or Korean characters, so
  these are boxes, on the right columns, until the user picks a font that has them. An installed
  font behind the default ones would fix it. That means finding one for the reader's language, and
  reading some 50 MB.
- **Per-line takes.** A difference is git's unit, and at zero context that is one contiguous
  change — which is fine until two edits land on the same line. The result panel is a text field,
  so the answer for now is to take the difference and then type; a finer unit would mean deciding
  what a hunk is, which is the line this app does not cross.
- **Stepping inside a Whole file block.** The counter says how many differences one block holds
  ("3 differences in 1 block"), but Previous/Next move by Git's hunks, and **Whole file** view
  has one. Stepping between the differences inside it would mean knowing where each was drawn: in
  the two-column layout delta decides which rows a difference occupies, and the app reads nothing
  back out of the rendering beyond the one marked row per hunk (§17).
- **cwd policy.** When a panel is bound to a file inside a repo with its own
  `[delta]` config, should delta run there? Currently `working_dir` is unset. `--mergetool` makes
  this sharper rather than answering it: Git launches the tool at the repo root, so the process
  inherits the right directory by accident, and the panels are Git's temp files rather than the
  repo's.
- **The timeout allowance is calibrated on one fast machine.** §20's 8 s per megabyte leaves about
  twice the worst case seen on an Apple M4. A machine three times slower on that same pair would
  need about 90 s against the 70 it is given; nobody has measured one yet.
- **Ignores are a reading aid only.** They are forced off while a result is being built (§16), so
  the one workflow where "ignore whitespace" would be most useful — merging two reformatted
  versions — is the one that cannot have it. Lifting that means teaching `merge::verify` what an
  ignored difference is, which is a different proposition from passing a flag.
