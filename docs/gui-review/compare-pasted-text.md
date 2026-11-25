# Compare two notes from the clipboard

Completed on macOS with delgui debug build `0053011`, delta 0.22.0, isolated default settings, and a 1240 × 860 content area. [Scenario walkthrough](../gui-scenarios/compare-pasted-text.md)

## Finding

- **Low — The copied comparison loses its direction labels.** Pasting **Copy diff** into TextEdit produced both weekdays on separate padded rows with box-drawn gutters and no A/B labels or header. In delgui, the **BASELINE** badge, the A → B strip, and the colored rows made the change easy to read. A recipient of the scratch note has to infer which line came first, especially if their editor wraps the padding or uses a proportional font. Include the baseline and candidate labels in the copied text and mark removed and added lines with plain-text prefixes. Repeat the paste into an ordinary text editor and verify that a reader can tell that Thursday replaces Tuesday even when wrapping is enabled. [Diff and copy confirmation](evidence/paste-diff.jpg)

## Outcome

The welcome area exposed the keyboard shortcuts and the comparison shortcut. Escape returned to the editors. After pasting and comparing, A was the baseline, Thursday replaced Tuesday, and Priya remained the recipient. Changing B back to Tuesday kept both editors available and changed the result to “Pasted text and Pasted text are identical — 1 line.” **Keep working** preserved the notes, and **Discard and quit** closed the window on the second attempt. [Welcome screen](evidence/paste-welcome.jpg) · [Compared notes](evidence/paste-diff.jpg)

## Second round, 25 November 2026

Rerun after the dependency update on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. **Status: completed with a deviation.** The two notes were typed, because the controller refuses `⌘V`; ordinary paste into an editor was therefore not exercised.

**Copy diff** on arboard 3.7 put this on the system clipboard, read back with `pbpaste`:

```text
--- A (baseline) · Pasted text
+++ B (candidate) · Pasted text
@@ -1 +1 @@
-Send the draft to Priya on Tuesday.
\ No newline at end of file
+Send the draft to Priya on Thursday.
\ No newline at end of file
```

The comparison waited for **Compare** the first time and then followed edits: retyping B with Tuesday changed the result to "Pasted text and Pasted text are identical — 1 line." without another action. Closing showed "Unsaved panel contents" naming both panels. **Keep working** kept both notes, and **Discard and quit** ended the process.

### Finding

- **Low — A close request that follows Keep working with no input in between is ignored.** After clicking **Keep working**, pressing the window's close button did nothing: no prompt, window still open. The next press showed the prompt again. I reproduced it twice. It did not happen when the prompt was dismissed with Esc, or when any pointer event (a scroll) arrived between the click and the close. I only saw it with a synthetic click followed by an accessibility press on the close button, so it may never reach someone using a mouse, who moves the pointer in between; `⌘W` straight after clicking **Keep working** is the likeliest way to meet it. Add a test that answers the prompt with a click on **Keep working** and then delivers a close request in the very next frame, and expect the prompt.

The prompt draws **Discard and quit** and **Keep working** in the same plain style, while the reload confirmation marks its safe choice as **Cancel Esc** in the primary colour. Esc does keep working here too; the button does not say so.
