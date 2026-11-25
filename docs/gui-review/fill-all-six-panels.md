# Fill all six panels and run out of room

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. [Scenario walkthrough](../gui-scenarios/fill-all-six-panels.md)

**Status: completed with a deviation; the drop steps (1, 4 and the first half of 9) and the paste step (5) not run.** The background controller cannot drag from Finder or send `⌘⇧V`. I started delgui with all seven files on the command line instead, which fills the six panels and exercises the limit at launch. No action changed a panel that held typed text without asking.

## Findings

- **Low — The "too many files" notice for a drop is ungrammatical for one free slot.** Not seen in the window, because drops could not be driven. The source builds it as "This drop has {} files but only {} available panel slots." (`app.rs`), so two files onto the last panel read "only 1 available panel slots". Use "slot" for one. Check with step 4.
- **Low — With seven files on the command line, the notice does not say which one was left out.** The window showed "Only 6 panels can be opened; remaining files were not loaded." Name the skipped files, since at launch there is no other trace of them. Check: `delgui` with seven paths.
- **Low — Combine… stays available when it cannot work.** With six panels in use the menu still offered every starting point, and only after choosing one did the notice appear: "All 6 panels are in use. Remove one from its ⋯ menu first." **+ Panel** in the same state is disabled. Disable **Combine…** the same way, with the same reason.

## Outcome

| Step | Result |
| --- | --- |
| 1 (deviation) | Seven paths at launch gave A to F holding `quote1.txt` to `quote6.txt`, tabs for B to F, and the notice above. The panel row scrolls sideways; E and F start off screen. |
| 2 | **+ Panel** was disabled. `⌘N` added nothing. The tooltip is "All six panels are in use" in the source; the controller cannot hover. |
| 3 | `⌘2` to `⌘6` each selected that panel's tab, changed the title to "quote1.txt vs quoteN.txt", showed that price in the diff (42 to 46), and scrolled the panel row to the chosen card. `⌘1`, the baseline's own number, changed nothing and gave no feedback. |
| 6 | See the third finding. |
| 7 | Clicking **D** made D the baseline with tabs A, B, C, E, F and the title "quote4.txt vs quote2.txt". Clicking **A** restored the original. |
| 8 | Typing `negotiated` marked E as **EDITED**. **Clear panel** asked "Clear unsaved panel contents? Clearing removes text that has not been saved anywhere." naming **E · quote5.txt**. Esc kept the line. |
| 9 | **Remove panel** on E asked "Remove a panel with unsaved contents? Removing this panel also removes text that has not been saved anywhere." After confirming, five panels remained and `quote6.txt` was E. |
| 10 | Removing the unedited last panel asked nothing. I stopped at four panels; the two-panel menu without **Remove panel** was checked in [compare-three-versions](compare-three-versions.md). |

In a six-panel row the baseline card is too narrow for its header: the line count is cut off after the **BASELINE** badge ("4" and a fragment). [Header](evidence/r2-six-panels-baseline-header.jpg)

Panels scrolled out of the row were also missing from the accessibility tree: with A to E in view, there was no "Use panel F as baseline" control to find until the row scrolled.
