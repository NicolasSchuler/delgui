# Resolve conflicts that do not follow the simple path

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. [Scenario walkthrough](../gui-scenarios/resolve-an-awkward-conflict.md)

**Status: completed with a deviation; the two Export steps (3 and the second half of 7) not run, so step 8's final state was only half reached.** Git never received a resolution that had not been saved. Three issues, none of which loses data.

## Findings

- **Medium — After an outside edit, the quit prompt's main button does nothing.** With `rollout.conf` saved and then changed by another program, `⌘S` was refused with a clear message (below). Closing the window then showed "Git merge is not saved" with **Save to Git target and quit ⌘S** as the highlighted choice. Clicking it, twice, changed nothing: the prompt stayed, the file on disk kept the outside edit, and no new message appeared. Refusing to overwrite is right. What is missing is any sign that the click was refused, since the explanation sits in a banner behind the prompt. In this state, replace the button with the reason and the way out ("Git's file changed on disk. Export a copy, or quit unresolved"), or disable it with that text. Check: save, append a line to Git's file from a terminal, close the window, and read the prompt. [State before closing](evidence/r2-awkward-save-refused-after-outside-edit.jpg)
- **Low — Export copy… starts in an unrelated folder under one of Git's temporary names.** For `notes.txt` the dialog opened in the Documents folder and suggested `notes_REMOTE_15745.merged.txt`; for `rollout.conf` it suggested `rollout_LOCAL_15745.merged.conf`. The name comes from whichever side happens to be shown, not from the file being resolved, and the refusal message sends the user to this dialog to "choose Git's exact target there". That target is in the repository, several folders away from where the dialog opens. Suggest a name built from Git's target (`notes.copy.txt`), and when the export is the documented way to replace a changed target, start in the target's folder. Check both dialogs after the steps above.
- **Low — Closing an unusable merge window still asks for confirmation.** With an unreadable ancestor the window says "Close this window and retry the merge; the conflict remains unresolved." Closing it then asks "Git merge is not saved … Quitting unresolved makes the mergetool report failure", with **Quit unresolved** and **Keep working**. Nothing can be saved in that window, so the question has one useful answer. Let this state close directly. Check with step 10's command.

## Outcome

| Step | Banner or message | Git |
| --- | --- | --- |
| 1 | "Resolving notes.txt for Git. Take changes or edit the result, then save before closing." A empty, B two lines, C three, result empty and "Nothing taken yet · not saved", **Git target: notes.txt**. | `AA notes.txt`, `UU rollout.conf` |
| 2 | After both takes the result read owner, monthly review, escalation. | unchanged |
| 3 | Not run: the Export dialog could not be navigated in the background and I did not want to write into the real Documents folder. | — |
| 4 | "Saved notes.txt. Close this window to return to Git." | — |
| 5 | After adding `Status: draft`: "Unsaved changes for notes.txt. Save the result before returning to Git." Closing asked "Git merge is not saved" with all three choices; **Save to Git target and quit** closed the window. | `M  notes.txt` with the four lines |
| 6 | Git opened `rollout.conf` without asking anything. Take from B, `⌘S`: "Saved rollout.conf. Close this window to return to Git." | — |
| 7 | After `printf '# edited elsewhere\n' >>`: "Git's target rollout.conf changed on disk. Check the file before saving again." and the result back to **not saved**. `⌘S`: "rollout.conf changed outside delgui after the last save. Nothing was overwritten. Use Export copy… to preserve both versions, or choose Git's exact target there to confirm replacing it." The export itself was not run. | file still held the outside edit |
| 8 | I left with **Quit unresolved**: exit status 1, "merge of rollout.conf failed", Git restored the conflict markers. | `M  notes.txt`, `UU rollout.conf` |
| 9 | After `merge --abort` and a new merge, **Quit unresolved** on the first window: Git asked "Continue merging other unresolved paths [y/n]?", answered `n`. | exit status 1; `AA notes.txt`, `UU rollout.conf` |
| 10 | Title "Git merge unavailable", "Could not read /nonexistent/base as text: No such file or directory (os error 2). … Git merge cannot continue with an unreadable input.", **Combine…** disabled, `⌘S` answered "Git merge inputs did not load. Nothing was saved; close this window and retry the merge." | exit status 1; `merged-probe` does not exist |

At no point did the window say a conflict was resolved while Git's file held something else. The banner about the outside edit appeared once the window drew its next frame; I cannot say how quickly a person would see it, because a background window only draws when it receives an event.
