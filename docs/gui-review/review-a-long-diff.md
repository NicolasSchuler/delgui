# Review a long diff with hundreds of changes

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. [Scenario walkthrough](../gui-scenarios/review-a-long-diff.md)

**Status: completed with deviations; steps 2 (scrollbar drag), 6 and 8 not run as written.** The window never stopped responding. One counting issue, and a note on memory.

## Findings

- **Medium — In Whole file view the difference counter says 1 and navigation stops working.** With **Show** set to **Whole file** the strip read "1 of 1" for a pair that has 900 changes, where the scenario expects 900. The log line for that render says "9000 rows, 1 differences". Git emits one hunk at that context width, and delgui counts hunks. So **Previous change** and **Next change** have nowhere to go, and a reader who relies on the counter is told there is one difference. The same 900 changes are all still drawn. Count and navigate the changed blocks inside a hunk when the context is the whole file. Check with step 5. [Whole file, 1 of 1](evidence/r2-long-whole-file-one-difference.jpg)
- **Low — Memory grows to about 700 MB for 830 KB of text.** Resident memory was 426 MB after the first render, 688 MB after the whole-file render, and stayed near 694 MB after returning to **Some context**. A window with two small files uses about 145 MB. With a 572 KB file in one panel it was already 460 MB (see [compare-large-exports](compare-large-exports.md)). The editors seem to cost most of it: the number moves with what the panels hold more than with what the diff shows. Not harmful on this machine; worth a look before raising any size limit.

## Outcome

| Step | Count | Time and notes |
| --- | --- | --- |
| 1 | "1 of 900" | first render 590 ms, without pressing **Compare** |
| 2 (deviation) | — | Scrolled with wheel events only. Rows were filled wherever I stopped; the view after a jump to the end and back was complete. The scrollbar drag was not done. |
| 3 (deviation) | "10 of 901" after eight presses | The controller sends single presses, not a held key. Each press moved the view to the next difference and the counter agreed with the highlighted row. |
| 4 | `ap-south`: "1 of 1", on entry 06000; `status=retry`: "1 of 900" | the view jumped to the match |
| 5 | "1 of 1" in **Whole file** | 9,000 rows in 758 ms; `ap-south` still "1 of 1 · Whole file". See the first finding. |
| 6 | — | Not run. The controller's drag cannot scroll the view past its edge, and it refuses `⌘C`. |
| 7 | "2 of 901" | One character changed in B's first line; B showed **EDITED**, the diff showed "Out of date" and then re-rendered in 593 ms. |
| 8 | — | Not run as written; the controller cannot resize a running window. The window was resized once from outside during the run (1240 to 1300 points): the diff re-rendered at 165 columns instead of 157 and no row lost its last character. |
| 9 | 901 down to 897 | Each difference had its own **Use B's version** row as it scrolled into view. Five takes in a row with the pointer left at one spot: after each, the next difference was under the pointer (lines 300, 310, 320, 330, 340), the diff showed "Re-rendering…" for about 0.6 s, and nothing jumped. |

Over the whole run delgui completed 12 renders of this pair and abandoned one that a setting change had made stale.

## Notes

In step 4 the find field kept my earlier text when I typed a new query: opening Find again with `⌘F` focuses the field and puts the caret at the end without selecting what is there, so the new text was appended ("ap-southstatus=retry", **No matches**). Most applications select the existing query on `⌘F`.

While the diff was re-rendering, the Settings button and other controls further along the same row could not be reached through accessibility presses; clicks by position worked. I could not tell whether that is delgui or the controller.
