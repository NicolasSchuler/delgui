# Work through a comparison without the mouse

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. [Scenario walkthrough](../gui-scenarios/work-from-the-keyboard.md)

**Status: completed with deviations; the file-dialog steps (5 and 9) and step 11 not run, and focus visibility not judged.** Every chord that could be sent did what the overlay says, and no text-editing key was taken over. One issue.

## Finding

- **Low — Undoing an edit back to the file's contents leaves the panel marked as edited.** I typed into B (`config_after.rs`) and undid it with `⌘Z` until the text matched the file again. B's header still said **EDITED**, and closing the window then listed "B · config_after.rs" under "Unsaved panel contents. 2 panels contain text or edits that exist only in delgui." Nothing in B exists only in delgui at that point. Clear the edited state when the buffer is byte-identical to what was loaded. Check: type a character into a file-backed panel, undo it, read the header and close the window.

## Outcome

| Step | Chord | Result |
| --- | --- | --- |
| 1 | `⌘/` | Not sent: the controller cannot deliver this key. The overlay was opened by its button in other scenarios. |
| 2 | `⌘⌥↓`, `⌘⌥↑` | Moved between differences and the counter followed (seen with 900 differences in [review-a-long-diff](review-a-long-diff.md)). On the last difference another press did nothing and gave no feedback; it does not wrap. |
| 3 | `⌘F`, `⌘G`, `⌘⇧G`, Esc | `greeting`: "1 of 4", then "2 of 4"; two steps back from there read "4 of 4", so it wraps. Esc closed the bar. |
| 4 | `⌘⌥S`, `⌘L`, `⌘⇧L` | Each changed the diff and its toolbar button together, and back. |
| 5 | `⌘N`, `⌘3`, `⌘O` | `⌘3` showed C's comparison and its tab. `⌘N` was seen refusing a seventh panel in [fill-all-six-panels](fill-all-six-panels.md). `⌘O` was not pressed: it opens a native dialog, which this run avoided. The three files were given on the command line. |
| 6 | `⌘2`/`⌘3`, `⌘⇧R`, `⌘R` | Swap made C the baseline with A shown and turned `backoff: Duration` into a removal; swapping back restored it. `⌘R` made the shown panel the baseline, and `⌘1` then `⌘R` gave it back to A. |
| 7 | `⌘Z`, `⌘⌫` in B's editor | `⌘Z` undid typing inside the editor. `⌘⌫` deleted from the caret to the start of the line and left the rest of the panel alone; two more `⌘Z` restored it. Select all worked. Copy and paste chords are refused by the controller. |
| 8 | `⌘⇧Enter`, `⌘Z`, `⌘⇧Z` | The take went from 4 to 3 differences and put `"hello"` in the result. With focus on the toolbar, `⌘Z` brought back `"hi"` and the fourth difference, and `⌘⇧Z` took it again. **Combine…** itself was opened with a click. |
| 9 | `⌘S` | Not pressed here, to avoid the native dialog. It opened the Save dialog in [assemble-a-result-from-three-drafts](assemble-a-result-from-three-drafts.md). |
| 10 | `⌘W`, Return, `⌘W`, Shift+Tab, Return | `⌘W` raised the unsaved-content prompt with keyboard focus on **Keep working**; Return went back to the comparison. The second time, Shift+Tab then Return chose **Discard and quit** and the process ended with status 0. `⌘Q` was not sent. |

## What could not be judged

- **Whether the focused control is visibly outlined.** A background window is never the key window, and I saw no focus ring at any stop. That says nothing about a focused window.
- **Tab order from the editors to the toolbar and to Combine….** Tab did leave B's editor without inserting a tab character; where focus went could not be seen.
- **Step 11.** No screen reader was run. The accessibility tree does carry the labels the step asks about: "Use panel A as baseline", "Panel B options", "Panel B language override", "Find in rendered diff", "Use B's version at line 2 — alex.md", and dialogs labelled "Unsaved panel contents" and "Unresolved Git merge".

A note for whoever repeats this with a scripted keyboard: the controller sends keys by position, and on this machine's German layout its "Z" arrives as `⌘Y`. I first read that as undo being broken. Sent as the key that produces Z, undo and redo worked everywhere.
