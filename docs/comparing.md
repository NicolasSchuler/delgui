[← Documentation](README.md) · [First comparison](guide.md)

# Compare text and files

Open two files with `delgui old.rs new.rs`, or drop them on the window.
For text from an editor or a chat, paste one version into each panel. The diff appears as soon
as both hold text, and updates a moment after you stop typing.

[Compare three drafts](#the-baseline-and-comparisons) · [Find text](#finding-text) ·
[Copy a diff](#copying-the-diff) · [Ignore noise](#ignoring-noise)

## Try the example files

The files in the README differ in four places. In a checkout, run
`delgui examples/config_before.rs examples/config_after.rs`.
You can also download just the two files. Run these commands in an empty directory.

```sh
curl -fsSLO https://raw.githubusercontent.com/NicolasSchuler/delgui/main/examples/config_before.rs
curl -fsSLO https://raw.githubusercontent.com/NicolasSchuler/delgui/main/examples/config_after.rs
delgui config_before.rs config_after.rs
```

<a href="images/delgui-light.png" title="Open the screenshot at full size"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/delgui.png">
  <img src="images/delgui-light.png" alt="The two Rust files above a side-by-side diff. The counter shows 1 of 1 and explains that Git grouped four differences into one block.">
</picture></a>

1. **Look at the greeting.** In A it reads `"hi"`. On the right, delta highlights `"hello"`
   in B. You can edit either panel without writing to the original files.
2. **Step through all four differences.** With the default three lines of context Git groups
   them into one block. That’s why the counter says *1 of 1*. In **Settings → Differences**,
   change **Show** to **Differences only**. Now it says *1 of 4*. Click **Next difference**.
3. **Find a name.** Open Find with <kbd>⌘F</kbd> or <kbd>Ctrl+F</kbd>, type `cfg` and
   press <kbd>⌘G</kbd> or <kbd>Ctrl+G</kbd> to move through the matches. Press
   <kbd>Esc</kbd> to close the bar.
4. **Swap the sides.** Click **Swap**. B becomes the baseline and the greeting changes
   from `"hello"` to `"hi"`. Swap back to review the original direction.

delgui remembers **Show**. Choose **Some context** to return to the default.

## Panels and the baseline

A **panel** holds the text you compare. Paste, type, drop a file, or choose **⋯ → Open…**.
**Compare** reloads an untouched file from disk. Typing in the panel marks it **edited**.
From then on delgui compares your edits. Undo back to the file’s contents to clear the mark,
or choose **⋯ → Discard my edits** to reload the file.

[Follow changes on disk](watching.md) to see saves from another editor automatically.

### The baseline and comparisons

To review two revisions against one draft, run `delgui draft.txt first.txt second.txt`.
A is the **baseline**. Each other panel is a **candidate**.

- Select **B** or **C** in the strip to compare that revision with A. Each pair keeps its
  own scroll position. You can also use <kbd>⌘1…6</kbd> or <kbd>Ctrl+1…6</kbd>.
- To compare the revisions with each other, click **B** in its panel header or choose
  **⋯ → Make baseline**, then select **C** in the strip.
- **Swap** exchanges the two sides. While [building a result](combining.md), the result
  stays on the left and Swap is unavailable.

### Adding, loading and removing panels

**+ Panel** adds an empty panel. To open a file, choose **⋯ → Open…** in the panel, or press
<kbd>⌘O</kbd> or <kbd>Ctrl+O</kbd>. The shortcut fills the panel you are in if it is empty, then
the first empty one, and then replaces the candidate.

You can also drop files. On macOS they open in the panel you drop them on and the ones after
it. While **A** and **B** are both empty, two or more files always start at **A**. If the files
won’t all fit, delgui leaves the panels alone.

On Linux with X11, delgui cannot tell which panel you are pointing at. It fills empty panels
first and adds more as needed. Without an empty panel, the first file replaces the candidate. A
line in the diff area says where the files will go before you let go of them. On Wayland, delgui
cannot take dropped files.

**Clear panel** empties a panel and detaches its file. **Remove panel** closes it. At least two
panels stay open. delgui asks before it clears, removes or replaces pasted text or unsaved edits.

You can have [up to six panels](reference.md#limits), including a result. Each holds up to
4 MB of text. If an edit, paste or take would exceed that limit, the
previous text stays in place. Open individual text files, one per panel.

## Reading the diff

Git decides **which lines differ**. Delta highlights what differs inside those lines.
In **Settings → delta → Highlight**, choose **Characters** to spot a single added `=`,
**Words** to see whole words, or **Whole lines** to colour the entire line.
**Hunk headers** adds a line number above each block.

| Toolbar | What changes |
| --- | --- |
| **Side by side** | See the baseline on the left and candidate on the right. Turn it off to interleave removals and additions. |
| **Numbers** | Show or hide line numbers. In one column without them, each line starts with its `+` or `-` instead. |
| **Wrap** | Continue a long line on the rows below it. With Wrap off, the column edge cuts the line. This needs **Side by side**. In one column, scroll sideways. |

Resizing the window changes the column count beside **Copy diff**. After a short pause,
delta redraws and long texts in the panels are wrapped to the new width.
[Choose a language](appearance.md#the-language-chip) if pasted code looks plain.

> **No highlights on the last line?** If both versions lack a final newline, delta can show
> separate removed and added blocks. Add a newline to both to pair the lines.

### Reading very long lines

Side by side, a line continues for as many rows as the longest change needs, up to
[a limit](reference.md#limits). A line that is longer still, as in minified code, ends with
`→`. A note beside the difference counter then says how many changed lines are cut off.
Choose **Show in one column** there to see more of them. One column has a limit too, but
**Copy diff** always has whole lines.

### Moving between differences

**Next difference** and **Previous difference** move between blocks, wrapping at either end.
A block is one difference or several close to each other. Git calls it a *hunk*. **Whole
file** gives you a single block. Choose **Differences only** to visit each difference.

With more than one block, a blue bar to the left of the diff marks the current one, and the
counter gives its number. When you scroll it out of view, the nearest block in view becomes
the current one. **Next difference** goes on from there.

If delgui cannot match the rows to Git’s blocks, it explains why navigation and taking differences
are unavailable. A patch containing the marker `␟` can cause this. You can still read and
copy the diff. Links in delta’s output are selectable text.

### Finding text

Press <kbd>⌘F</kbd> or <kbd>Ctrl+F</kbd> and enter the exact text. Find is case-sensitive
and treats punctuation literally. It scrolls to the match, in one column also to the side,
and draws a blue outline around its row, or around all its rows if the text continues on the
next one. Press the shortcut again to replace your query. Use **Next** and **Previous** to
move between matches.

If the text is in the part of a line that is [cut off](#reading-very-long-lines), Find says
**in a cut-off line** and goes to that difference. Choose **Show in one column** to see more
of the line.

**Find searches the rendered diff.** An unchanged line far from a difference may be missing.
Set **Show** to **Whole file** and search again, or choose **Search whole file** after a
miss. That setting stays on until you change it.
While building a result, only changed lines are available. If the text is somewhere else in the
result, **Find in the result** goes there.

### Copying the diff

**Copy diff** puts a unified diff on your clipboard, even in side-by-side view.
The first two lines identify the panels. The baseline comes first.

```diff
--- A (baseline) · config_before.rs
+++ B (candidate) · config_after.rs
```

A `-` marks removals and a `+` marks additions. The copy respects **Show** and all active
filters. To share the complete text you assembled, use [Copy in the result panel](combining.md#saving-and-placing-the-result).

### When the diff is out of date

**Re-rendering…** means delta is working. **Out of date** means the panels have changed, or
that something failed and the message above the diff says what. **Copy diff** waits until the
comparison is current. Above 1 MB of combined input, click **Compare** the first time, and
after each edit if comparing takes longer than half a second.

### When something goes wrong

A message above the diff gives the reason. If delgui can help, there is a button beside it,
such as **Try again** or **Reload from disk**. The message goes away once the problem is
solved, or when you dismiss it with **×**.

You see the most important message first. **+2 more** opens the others, and **Read all** opens
one that is too long for the window. If you dismiss a failure without solving it, the diff
stays marked **Reload failed** or **Render failed**. Press <kbd>⌘Enter</kbd> or
<kbd>Ctrl+Enter</kbd> to retry.

## Ignoring noise

Open **Settings → Differences**. **Show** controls how much unchanged text surrounds each
difference. Choose **Differences only**, **Some context** (three lines on either side) or
**Whole file**.

| To ignore | Choose |
| --- | --- |
| Differences in indentation or trailing spaces | **Whitespace → Ignore amount**. A new space between previously joined words still counts. |
| All differences in whitespace | **Whitespace → Ignore all**. Choose **Exact** to count spaces again. |
| Blocks of added or removed blank lines | **Ignore blank lines** |
| CRLF versus LF | **Ignore Windows line endings** |
| Generated timestamps or build numbers | **Ignore lines matching** with `^(# generated\|build=)` |

For **Ignore lines matching**, every changed line in a block must match the regular
expression. Confirm the pattern with Return or leave the field. If Git rejects it, the
previous diff stays visible and a message explains the error.

The counter lists active filters, even when the panels look identical. They also affect
**Copy diff**. When you [combine changes](combining.md), delgui temporarily disables all
filters and uses **Differences only** so you can see exactly what each take will copy.

---

[Build a result](combining.md) · [All shortcuts](reference.md#keyboard) · [Troubleshooting](troubleshooting.md)
