# delgui guide

This guide walks through everything you do in delgui, task by task: comparing text, reading the
diff, filtering out noise, building one file from several, and making the diff look the way you
like. Every setting, shortcut and limit is also listed in the [reference](reference.md).

Shortcuts are written for macOS. On Linux, use Ctrl for ⌘ and Alt for ⌥; the
[reference](reference.md#keyboard) lists both.

## A five-minute tour

This tour uses the example pair in the repository: two versions of a short Rust file with four
separate changes. You need delgui, delta and Git installed; [Install](install.md) covers all three.

1. **Get the example pair and open it.**

   ```sh
   curl -fsSLO https://raw.githubusercontent.com/NicolasSchuler/delgui/main/examples/config_before.rs
   curl -fsSLO https://raw.githubusercontent.com/NicolasSchuler/delgui/main/examples/config_after.rs
   delgui config_before.rs config_after.rs
   ```

   In a checkout of the repository, `delgui examples/config_before.rs examples/config_after.rs`
   does the same.

   ![delgui comparing config_before.rs and config_after.rs: the two files in editable panels A
   and B at the top, the strip naming the pair with Swap and Combine… beside it, the counter
   reading 1 of 1 with the note 4 changes in 1 block, and delta's highlighted side-by-side diff
   below](images/delgui.png)

2. **Read the diff.** The panels at the top hold the two files, and you can edit both. Below them
   is delta's own rendering, with syntax highlighting and only the changed characters picked out.
   Panel A is tagged **baseline**: everything else is compared against it, so the left column
   shows A and the right column shows B.

3. **Step through the differences.** Above the diff the counter reads *1 of 1*, with the note
   *4 changes in 1 block*: with three lines of context around each change, Git reports these
   nearby changes as one block, so **Next change** has nowhere to go yet. Open Settings with
   <kbd>⌘,</kbd> and, under **differences**, set **Show** to **Changes only**. The counter now
   reads *1 of 4*: click **Next change** or press <kbd>⌘⌥↓</kbd> to move from change to change.
   delgui remembers this setting, so set it back to **Some context** when you finish the tour if
   you prefer; [Ignoring noise](#ignoring-noise) explains the choices.

4. **Find text.** Press <kbd>⌘F</kbd> and type `cfg`. The bar reads *1 of 3 · Changes only* and
   scrolls to the first match; <kbd>⌘G</kbd> and <kbd>⌘⇧G</kbd> move between them, and
   <kbd>Esc</kbd> closes the bar.

5. **Swap the sides.** Click **Swap** at the right of the strip, or press <kbd>⌘⇧R</kbd>. B becomes
   the baseline and the diff reads the other way round: `"hello"` is now removed and `"hi"` added.

6. **Copy the diff.** Click **Copy diff** and paste into any editor: a plain unified diff with both
   panel names in its header, ready for a message or a ticket.

7. **Compare your own text.** Choose **Clear panel** from each panel's **⋯** menu, or start a
   fresh `delgui`. Paste one version into A and the other into B, and press <kbd>⌘Enter</kbd> if
   the diff has not appeared. From then on the diff follows your typing a moment after you pause.
   The chip beside each panel's ⋯ shows the syntax delgui guessed; `prose` stays unhighlighted.

To merge two versions into one file, carry on with [Building a result](#building-a-result).
<kbd>⌘/</kbd>, or the **?** button in the toolbar, lists every shortcut and mouse gesture.

## Panels and the baseline

A **panel** is an editable text buffer. Its text can come from a file, the clipboard or your
typing, and what gets compared is always what the panel holds. A panel opened from a file mirrors
that file until you type into it: **Compare** (<kbd>⌘Enter</kbd>) re-reads the file first. Once
you type, the header says **edited** and your text is compared instead; the file itself is never
changed. **Discard my edits** or **Reload from disk**, in the panel's **⋯** menu, loads the file
again, and undoing your typing back to what the file holds removes the **edited** mark by itself.

### The baseline and comparisons

delta compares two things at a time, so one panel is the **baseline** and every other panel is a
**candidate** compared against it. The baseline and one candidate make a **comparison**, and the
strip under the panels names the one on screen. With three or more panels it shows one tab per
comparison: click a tab, or press <kbd>⌘1…6</kbd> (⌘1 for A, ⌘2 for B and so on). Opening or
dropping a file into a candidate, or pasting into one with <kbd>⌘⇧V</kbd>, shows its comparison.

To choose another baseline, click a panel's letter (**A**, **B**, …), choose **Make baseline**
from its ⋯ menu, or press <kbd>⌘R</kbd> to promote the candidate on screen.

**Swap** (<kbd>⌘⇧R</kbd>) compares the same two panels the other way round, so what was removed
reads as added. It is not available while you build a result, where the result is the baseline.

### Adding, loading and removing panels

delgui starts with two panels and holds up to six. **+ Panel** in the toolbar (<kbd>⌘N</kbd>) adds
an empty one. To load files, name them on the command line, choose **Open…** from a panel's ⋯
menu (<kbd>⌘O</kbd> opens into the candidate on screen), or drop them onto a panel. Several files
dropped at once fill that panel and the ones after it, adding panels as needed; if they would not
fit, nothing is loaded and delgui says so. If loading would replace text that exists only in
delgui, such as a paste or your edits, delgui asks first. Folders, files that are not text and
files over 4 MB are refused with a message ([limits](reference.md#limits)). The same size limit
applies to editing, pasting and taking a difference. If a change would exceed it, delgui keeps
the previous text.

**Clear panel** empties a panel and detaches it from its file. **Remove panel** in the ⋯ menu, or
<kbd>⌘⇧W</kbd> for the candidate on screen, removes it; there are always at least two. A result
panel counts towards the six.

### Following a file as it changes

**Follow changes on disk**, in a file panel's ⋯ menu, re-reads the file and compares again every
time it is saved, including by editors that save by replacing the file. `delgui --watch a.rs b.rs`
turns it on for every file named on the command line. The panel header shows where things stand:

| header | meaning |
| --- | --- |
| **following** | Saves to the file are loaded automatically. |
| **follow paused** | You have edited the panel, so a save cannot overwrite your text. |
| **changed on disk** | The file was saved while following was paused. **Discard my edits** loads it. |
| **reload failed** | The file could not be read. The last readable version stays, the diff is marked out of date, and **Reload from disk** tries again. |

Following lasts for the session; it is not remembered after a restart.

### The language chip

Beside its ⋯ menu, each panel's header shows the syntax delta will highlight it with: the file's
extension, a guess from the content, or `prose`. The guess leans towards `prose` on purpose,
because prose coloured as code is harder to read than prose left plain. Click the chip to type an
extension such as `rs`, `py` or `json`; delgui warns you if delta does not know it. **Detect
automatically** goes back to the guess. A comparison is highlighted in the candidate's language,
or the baseline's if the candidate has none. If delta cannot list the extensions, choose
**Retry language lookup** in the chip menu.

## Reading the diff

The toolbar sets the layout, and delgui remembers your choices:

- **Side by side** (<kbd>⌘⌥S</kbd>) puts the baseline on the left and the candidate on the
  right. Off, delta draws one column with removed and added lines interleaved.
- **Numbers** (<kbd>⌘L</kbd>) shows line numbers.
- **Wrap** (<kbd>⌘⇧L</kbd>) continues a long side-by-side line on up to eight more rows; anything
  longer ends with a truncation marker. Off, each side is cut at its column edge. The single-column
  view never wraps; scroll sideways instead.

delta lays out its output to a number of columns, so delgui turns the window's width into a column
count (shown beside **Copy diff**) and renders again shortly after you resize.

**Highlight**, in the **delta** section of Settings, decides how much of a changed line is picked
out: **Characters** marks only the characters that differ, **Words** the whole changed word
(delta's own default), and **Whole lines** nothing inside the line. Characters is the default
because a one-character change, such as a `<` that became `<=`, is the one you are most likely to
miss. **Hunk headers**, in the same section, adds delta's header with the line number above each
difference. It is off by default, but worth having on a long diff.

> [!TIP]
> When neither panel ends with a newline, a change on the last line is drawn as a removed block
> and a separate added block, with nothing highlighted inside the line. That is how delta draws
> such a pair. End both panels with a newline and the lines pair up again.

### Moving between differences

A **difference** is one block of changes as Git reports it; Git and delta call it a *hunk*, hence
**Hunk headers**. **Previous change** and **Next change** (<kbd>⌘⌥↑</kbd> and <kbd>⌘⌥↓</kbd>)
scroll to each difference in turn, wrapping round at the ends, and the *n of m* counter says where
you are. Each pair of documents keeps its own position.

If delgui cannot match the displayed rows to Git's differences, the window explains why
navigation and Take are unavailable. This happens, for example, if the patch itself contains
the marker `␟`. You can still read the comparison and use **Copy diff**. Links printed by delta
remain selectable text because the comparison uses buffer snapshots with temporary pipe names.

How many blocks there are depends on **Show** (see [Ignoring noise](#ignoring-noise)). With
context around each change, nearby changes share a block and the counter adds a note such as
*4 changes in 1 block*; in **Whole file** view the whole file is one block. To step through every
change on its own, choose **Changes only**.

### Finding text

<kbd>⌘F</kbd> opens a find bar that looks for exactly what you type in the rendered diff: a
literal, case-sensitive match, with no regular expressions. Return, **Next** or <kbd>⌘G</kbd>
moves to the next match. Shift+Return, **Previous** or <kbd>⌘⇧G</kbd> moves back. Both wrap round.
Find scrolls to the matching line but does not highlight the text within it. Press <kbd>⌘F</kbd>
again to select the query and type a new one, and <kbd>Esc</kbd> to close the bar.

Find sees only what the diff shows, and the count names that context, for example *2 of 5 · Some
context*. An unchanged line far from any change is therefore not found in **Changes only** or
**Some context** view. After a miss, **Search whole file** switches **Show** to **Whole file**
(where it stays until you change it back) and repeats the search.

### Copying the diff

**Copy diff** puts the comparison on the clipboard as a unified diff whose header names both
panels, baseline first:

```diff
--- A (baseline) · config_before.rs
+++ B (candidate) · config_after.rs
```

Removed lines start with `-` and added lines with `+`, whichever layout is on screen, and the copy
follows your **Show** and ignore settings.

### When the diff is out of date

A label over the diff says when it is not current: *Re-rendering…* while delta runs, *Out of date*
while it waits, or *Reload failed* or *Render failed* with <kbd>⌘Enter</kbd> to retry. **Copy
diff** waits until the diff is current again. Above 1 MB of text in the two panels together,
edits are not compared on every keystroke; they wait for **Compare** (<kbd>⌘Enter</kbd>)
([limits](reference.md#limits)).

## Ignoring noise

Some differences are noise: re-indented code, a timestamp, Windows line endings. The
**differences** section of Settings (<kbd>⌘,</kbd>) decides what counts as a difference. These
settings change what Git reports before delta draws anything, and delgui remembers them.

| setting | choice | effect |
| --- | --- | --- |
| **Show** | **Changes only** | Just the changed lines, so each separate change is its own difference. |
| **Show** | **Some context** (the default) | Three unchanged lines around each change, as Git does. |
| **Show** | **Whole file** | The entire file, with the changes marked. |
| **Whitespace** | **Exact** (the default) | Every whitespace change counts. |
| **Whitespace** | **Ignore amount** | Changed indentation and trailing spaces do not count, but space added where there was none does. Git's `-b`. |
| **Whitespace** | **Ignore all** | Whitespace never counts, indentation included. Git's `-w`. |

Three more filters sit below them:

- **Ignore blank lines**: a change that only adds or removes blank lines is not a difference.
- **Ignore Windows line endings**: a file saved with CRLF line endings no longer differs on every
  line from the same file saved with LF.
- **Ignore lines matching**: a regular expression. A change whose lines all match it is not a
  difference; for a generated file that starts with a timestamp and a build number,
  `^(# generated|build=)` hides both. The pattern applies when you press Return or leave the field.
  If Git rejects it, a banner shows Git's message and the previous diff stays on screen.

**An ignore is never invisible.** Whatever is left out is written beside the difference counter,
for example *ignoring whitespace, blank lines*. When nothing else differs, the identical-pair
screen says it in the same sentence, for example *notes.txt and draft.txt are identical — 12
lines — ignoring line endings.*, so "the same apart from line endings" never reads as "the same".
**Copy diff** leaves out what you ignore, too.

While you build a result, every ignore is off and Show is forced to **Changes only**: a take copies
a difference's lines exactly, so nothing may be hidden from it. Settings says so, and your choices
come back when you stop building.

## Building a result

A **result** is a new panel you assemble from the others: you take the differences you want from
each version, type whatever none of them has, then save or copy it.

1. Load the versions into panels: `delgui ours.rs theirs.rs`, or paste or drop them.
2. Click **Combine…** at the right of the strip and choose what the result starts from: one of
   the panels, or **Start empty**. `delgui --combine ours.rs theirs.rs` does this at launch,
   starting from the first panel.
3. The result appears in its own band, along the bottom unless you have moved it, and becomes the
   baseline, so the diff reads *result against candidate*. The strip says **Building** and how
   many differences remain from the candidate on screen. While you build, every separate change
   is its own difference.
4. Each difference has a control row above it: **Use B's version**, named after the candidate,
   and where the difference is. Clicking it replaces the result's lines for that
   difference with B's, and the diff stays still under your pointer. <kbd>⌘⇧Enter</kbd> takes the
   current difference, and <kbd>⌘⌥↓</kbd> and <kbd>⌘⌥↑</kbd> move between them.
5. To take from another panel, switch tabs (or press <kbd>⌘1…6</kbd>). Where two versions changed
   the same lines, take one and edit the result by hand. Type into the result for anything no
   panel supplies, then save it as described below.

![delgui building a result after taking B's first difference: the strip reads Building Result
from A and B, 3 differences from B, with Undo and Stop building; each of the three differences
left has a Use B's version button above it; and the result panel, which now has B's greeting,
runs along the bottom with Copy and Save…](images/merge.png)

If delgui cannot be sure a take would copy exactly the right lines, it hides the take buttons and
says why rather than guess; the diff itself is unaffected. When Git starts delgui to resolve a
merge conflict, the same controls apply: see
[Resolve conflicts with git mergetool](git.md#resolve-conflicts-with-git-mergetool).

### Undo and redo

**Undo** in the strip, or <kbd>⌘Z</kbd>, puts the result back as it was before the last take, and
<kbd>⌘⇧Z</kbd> redoes it. The two chords act on takes only when no text field has focus; inside a
panel or the result editor they are that field's own undo and redo. Typing into the result clears
the take history, so undo any takes you want undone before you edit by hand. The history holds a
limited number of takes ([limits](reference.md#limits)).

### Saving and placing the result

The result's header shows its state: *not saved*, *saved*, *unsaved changes*, or *saved file
missing or changed*.

- **Save…** (<kbd>⌘S</kbd>) asks where the first time. It suggests a name such as
  `config_after.merged.rs` and opens in the folder your file inputs share, if they share one.
  After that, <kbd>⌘S</kbd> writes to the same file without asking.
- **Save as…** (<kbd>⌘⇧S</kbd>, also in the result's ⋯ menu once saved) writes to a new file, and
  later saves go there.
- **Copy** puts the whole result on the clipboard.

delgui will not save over a file that is open in another panel. If something else changed the
saved file since your last save, <kbd>⌘S</kbd> refuses rather than overwrite it; use **Save as…**
to choose or confirm the destination.

The result's **⋯** menu places it at the **Bottom**, **Left** or **Right** of the window.
**Bottom** keeps the diff full width; **Left** or **Right** shows more of the result at once, and
**Left** sits beside the diff column holding the result's own text. A narrow window keeps it at the
bottom ([placement](reference.md#result-placement)).

**Stop building**, in the strip or the result's ⋯ menu, puts the take controls away and keeps the
result; **Back to the result** brings them back. Clicking another panel's letter has the same
effect, because building means the result is the baseline. **Start over from**, in the ⋯ menu,
replaces the result with another panel's text or empties it, asking first if that would lose
unsaved work. **Remove the result panel** removes it, when there are more than two panels.

## Capturing from other apps

delgui is built for text that does not live in files: a snippet in a chat, a query in a log
viewer, two answers in a browser. There are three ways to bring the clipboard in.

**At launch.** `delgui --paste` puts the clipboard into panel A, and `delgui --paste file.rs`
compares it with a file straight away. If the clipboard holds no text, the window says the paste
was skipped.

**With delgui in front.** <kbd>⌘⇧V</kbd> pastes into the first empty panel, or adds a panel if
every one is in use. It never overwrites a panel; with all six full, it says so. It works even
while text is selected in a panel, where an ordinary paste would replace the selection.

**From another app.** Start delgui with `--hotkey`. While it runs, press <kbd>⌘⇧D</kbd> on macOS
or <kbd>Super+Shift+D</kbd> on Linux in an X11 session, in any app, to bring delgui forward and
paste the clipboard into a fresh panel, just as <kbd>⌘⇧V</kbd> would. To compare three versions
of a query a colleague sent you, copy the original and run `delgui --paste --hotkey`; then copy
each revision in the other app and press <kbd>⌘⇧D</kbd>. They land in B and C, each compared
against the original in A. On macOS this needs no accessibility permission, and the keyboard
overlay (<kbd>⌘/</kbd>) says whether the shortcut is active.

If the shortcut cannot be registered (on Wayland, or when another app or a second delgui holds
it), delgui says so, and <kbd>⌘⇧V</kbd> with delgui focused still works; see
[The capture shortcut does nothing](troubleshooting.md#the-capture-shortcut-does-nothing).

## Matching your terminal

delgui runs the real delta, so it can draw what your terminal draws. These settings decide how
close it gets.

**Your `[delta]` gitconfig.** **Use my [delta] gitconfig**, in the **delta** section of Settings,
is on by default, so your gitconfig's `[delta]` options apply. Turn it off for output that does
not depend on your gitconfig at all. Each `[delta "name"]` section, and each feature named in
`delta.features`, gets a checkbox under *features from your gitconfig*; hover one to see what it
sets. On first run the boxes reflect `delta.features` and `DELTA_FEATURES`. Later presets take
precedence when the same option is set twice. Untick and reselect a preset to put it last.
delgui remembers this order even if you switch inheritance off and restart. The gitconfig
files delgui read are listed underneath.

If a lookup fails, delgui keeps the saved selection. Use **Retry theme and Git discovery**
in the **syntax** section of Settings to refresh the lists.

**Themes.** **Theme**, in the **syntax** section, lists every syntax theme your delta knows, each
labelled light or dark; the first entry, *from your gitconfig*, keeps whatever your gitconfig
says. **Theme**, in the **appearance** section, is **System**, **Light** or **Dark**, and
**System** follows your operating system as it changes. In a terminal, delta asks the terminal
whether its background is light or dark; delgui has no terminal to ask, so it tells delta the
window's theme, and the diff's backgrounds always match the window. A syntax theme made for the
other appearance is legible only by accident, so picking one shows a warning such as *GitHub is a
light theme.* with a **Switch to light** or **Switch to dark** button that changes the window.

**Fonts.** The **appearance** section also sets the **Interface** and **Diff** fonts and their
sizes ([appearance](reference.md#appearance)). The diff font must be monospaced, because delta
lays out its output in columns; delgui warns you if it is not. It also notes when the diff font
has no double-width characters for Chinese, Japanese or Korean, which then drift out of alignment.

**Where delgui's defaults differ.** Until you change them, delgui draws a little differently from
delta in a terminal:

| setting | delgui | delta in a terminal |
| --- | --- | --- |
| **Highlight** | Characters | Words |
| **Side by side**, **Numbers** | on | off |
| **Hunk headers** | off | on |

delgui always tells delta its own **Highlight** and **Wrap** choices and the window's light or dark
theme, so `word-diff-regex`, `wrap-max-lines`, `light` and `dark` in your `[delta]` section have no
effect; set those in delgui instead. The **render pipeline** section of Settings shows the Git and
delta commands delgui runs, and **Copy pipeline shape** copies them.

If a toolbar switch contradicts your gitconfig, delgui turns off **Use my [delta] gitconfig** and
says so; see [My [delta] settings do not apply](troubleshooting.md#my-delta-settings-do-not-apply).

## What delgui writes to disk

delgui is meant for text you would not paste into a website, so it keeps what you compare to
itself.

- **Nothing you paste or type is written to disk** unless you save a result. Comparing never
  creates a file: the panels reach Git and delta through pipes, not temporary files.
- **Saving a result is the only time delgui writes a file**, and only where you choose. Edits to a
  panel opened from a file are never written back to that file.
- Git is told not to run any external diff or text conversion helper you have configured, so
  panel text goes only to Git and delta.
- **Copy diff** and **Copy** use the system clipboard, where a clipboard manager may keep the text.

delgui remembers your preferences, never your text: panel contents, file paths, the find query and
the result are not stored. The preferences live in `app.ron`; the
[reference](reference.md#settings-file-and-privacy) lists where it is, every field it holds, and
how to start from defaults. Because nothing you compare is kept, closing the window (<kbd>⌘W</kbd>)
or quitting (<kbd>⌘Q</kbd>) asks first when a panel holds text that exists only in delgui, or the
result has unsaved changes.

**Where next:** [use delgui with Git](git.md) · [troubleshooting](troubleshooting.md) ·
[every setting, shortcut and limit](reference.md)
