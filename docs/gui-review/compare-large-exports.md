# Compare two large exports and recover from a refused file

Completed on macOS with delgui debug build `0053011`, delta 0.22.0, isolated settings, and a content area of about 980 × 860. [Scenario walkthrough](../gui-scenarios/compare-large-exports.md)

## Outcome

The initial state instructed the user to compare manually. **Compare** showed the one change from `status=pending` to `status=ready`. Opening `oversize.txt` in B showed a banner naming the refused file, its 4.1 MB size, and the 4 MB limit. B still identified the 572,013-byte `today.txt` and contained `status=ready`. The original pair could still be compared after dismissing the banner. [Initial comparison](evidence/exports-compared.jpg) · [Oversize refusal and retained comparison](evidence/oversize-refused.jpg)

Editing B to `status=approved` left the previous `ready` result on screen. The diff showed **Out of date — ⌘Enter to re-render**, and **Copy diff** was disabled. **Compare** refreshed the result to `pending` → `approved`. After discarding the edit, the first line on disk was still `status=ready`. [Edited input and out-of-date comparison](evidence/exports-out-of-date.jpg)

No material issue surfaced in this walkthrough. The initial instruction, refusal banner, and out-of-date indicator distinguished the three states.

## Second round, 25 November 2026

Smoke check after the dependency update on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. **Status: step 1 as written, step 2 with a deviation.** The pair opened with "Automatic comparison is paused for large inputs. Choose Compare to see the differences.", and **Compare** showed `status=pending` becoming `status=ready`. Step 2 opens the oversize file through the native picker, whose file list the background controller may not touch. Starting delgui with `oversize.txt` as the second argument instead left B empty and showed "Could not read …/oversize.txt: it is 4.1 MB. delgui stops at 4 MB so the GUI stays responsive." The in-window route, and whether B keeps `today.txt`, were not rechecked.

The process held about 460 MB of resident memory with one 572 KB, 26,001-line file loaded and about 620 MB after loading the second and comparing, against about 145 MB for a window with two small files. The long-diff scenario follows this up.
