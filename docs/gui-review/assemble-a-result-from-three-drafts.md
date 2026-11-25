# Assemble one announcement from three drafts

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. [Scenario walkthrough](../gui-scenarios/assemble-a-result-from-three-drafts.md)

**Status: completed with deviations.** The drafts and the saved file were protected at every step. Three issues, and one correction to the scenario itself.

## Scenario corrected

As written, the fixture put the date and the start time on adjacent lines. A difference is one contiguous change, so with C shown they were a single difference and the start time could not be taken without also removing the date, which step 2 asks for. I added the line `All regions are affected.` between them in the scenario's `base.md` and reran from the start. Everything below is from the corrected fixture.

## Findings

- **Medium — Removing the result panel leaves a different draft as the baseline.** Before **Combine…** the baseline was A, `base.md`. After **⋯ → Remove the result panel** the baseline was C, `sam.md`, and the title read "sam.md vs base.md". The plain comparison therefore showed the original as the change: `23:00 CET` on the removed side and `22:00` on the added side. Nothing announces the switch. Restore the baseline that was in effect before the result was created. Check: three files, **Combine…** from A, remove the result, read the **BASELINE** badge. [After removal](evidence/r2-drafts-after-remove-baseline-c.jpg)
- **Low — Save as… does not start from the result's current file.** With the result saved as `final.md` and then changed on disk by another program, the refusal says "Use Save as… to choose or confirm a destination." **Save as…** then suggested `sam.merged.md`, the name built from the shown candidate. Pressing **Save** there writes a second file and silently moves the result to it, which is what happened to me on the first try. Prefill the current file name once a result has one. Check: save as `final.md`, open **Save as…**, read the name field.
- **Low — The disabled Undo button gives the wrong reason after a hand edit.** Typing a line into the result disabled **Undo** and kept both takes, as documented. Its tooltip is the fixed string "Nothing taken yet" (`app.rs`, the `on_disabled_hover_text` on the Undo button), which is false at that point and does not mention the edit. I read this in the source; the background controller cannot hover. Say "Editing the result cleared the take history" when that is the cause.

## Outcome

| Step | Result |
| --- | --- |
| 1 | The menu offered **A · base.md**, **B · alex.md**, **C · sam.md** and **Start empty**. The result band appeared at the bottom, **not saved**, with "2 differences from B". |
| 2 | Took the date from B. With C shown there were three differences; `⌘⌥↓` moved to "2 of 3" and `⌘⇧Enter` took the start time. Result: date from B, `23:00 CET` from C. |
| 3 | The **Undo** button restored `22:00` and the difference. The chords were confirmed later, in [work-from-the-keyboard](work-from-the-keyboard.md): `⌘Z` undid a take and `⌘⇧Z` redid it. In this run they appeared to do nothing because the controller sends keys by position and this machine has a German layout, so its "Z" arrived as `⌘Y`. |
| 4 | New last line added; **Undo** disabled; takes kept. |
| 5 | **Right** and **Left** put the result in a column beside the diff, below the panel row and the strip, and the diff went from 157 to 98 columns in a 1240-point window. [Right](evidence/r2-drafts-result-right.jpg) The controller cannot resize a running window, so I checked the narrow case by restarting at 720 points wide with **Right** saved: the result was at the bottom. |
| 6 | **Stop building** removed the take controls and kept the result as the baseline; **Back to the result** brought them back. |
| 7 | `⌘S` opened the dialog in the drafts folder with `sam.merged.md` suggested. Choosing `alex.md` and accepting the system's Replace question was refused: "…/alex.md is open in panel B. Saving over it would replace what you are comparing against — choose another name." `alex.md` was byte-identical to its setup. |
| 8 | Saved as `final.md`: the band read **final.md · saved**. One more character: **unsaved changes**. `⌘S` saved without a dialog. |
| 9 | After `printf 'edited elsewhere\n' >> final.md` the band read **saved file missing or changed**. Saving was refused: "…/final.md changed outside delgui after the last save. Nothing was overwritten. Use Save as… to choose or confirm a destination." The file on disk still ended in `edited elsewhere`. **Save as…**, `final.md`, Replace: saved, and the file held the result. |
| 10 | Deviation: I could not navigate the dialog into `locked`, so I made the drafts folder itself read-only and saved again. "Could not write …/final.md: Permission denied (os error 13)"; the band stayed at **unsaved changes** and the file was unchanged. Whether the system dialog lets you pick a read-only folder was not observed. |
| 11 | **Copy** put the complete result on the clipboard, including the unsaved character. |
| 12 | "Start the result over? Starting over replaces the current result and clears its take history." with **Save result, then continue**, **Start over** and **Cancel**. After **Start over** the result was empty and the whole of A was one difference. |
| 13 | The empty result was removed without a question. See the first finding for what the window showed next. |

`final.md` after step 9:

```text
# Maintenance window
The service will be offline on Saturday 5 December.
All regions are affected.
Work starts at 23:00 CET.
We expect two hours of downtime.
Contact the helpdesk with questions.
Thank you for your patience.!?
```

The scenario describes the side placement as a full-height column. What I saw is a column that starts below the panel row. I left the scenario's wording alone because either could be intended. I was never unsure whether the result on screen matched the file: the band's state changed at every save, edit and outside change, once the window had drawn a frame.
