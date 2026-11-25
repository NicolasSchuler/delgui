# Combine two versions and save a new file

Completed on macOS with delgui debug build `0053011`, delta 0.22.0, isolated settings, and a 1240 × 860 content area. [Scenario walkthrough](../gui-scenarios/combine-and-save.md)

## Finding

- **Low — The first Save can open in a directory unrelated to either input.** The picker suggested `proposal.merged.conf` and initially showed the folder used in the earlier file-following scenario. Saving the rollout beside the source files required changing both the folder and the filename. When all file-backed inputs share a directory, start the first Save there and retain the editable, nonconflicting filename. Verify by opening an unrelated folder in the picker first, then combining two sibling files and checking the initial Save location. The saved result confirms the destination chosen in the run. [Saved result](evidence/combine-saved.jpg)

## Outcome

The result started from `current.conf`. Taking B's timeout and retry changes brought the result to `45` and `5`. Undo restored `retries=2`, retained the 45-second timeout, and brought the retry difference back. Editing the result changed the logging level to `debug` while the proposal still showed `info`. [Result and retry difference after Undo](evidence/combine-after-undo.jpg)

The result was saved as `rollout.conf` beside the two source files. The disk check confirmed the six expected lines and final newline, including `timeout_seconds=45`, `retries=2`, and `log_level=debug`. Closing the window returned control without an unsaved-content prompt. [Saved filename and result](evidence/combine-saved.jpg)

## Second round, 25 November 2026

Rerun after the dependency update on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. **Status: completed with a deviation.** No issue found.

The first Save dialog on rfd 0.18 opened in the fixture folder that holds both inputs and suggested `proposal.merged.conf`, which is the behaviour the first review asked for. [First Save dialog](evidence/r2-combine-first-save-dialog.jpg) Saving as `rollout.conf` produced a file byte-identical to the expected six lines with a final newline, and `current.conf` and `proposal.conf` were unchanged (`cmp` against the setup). The window then read **rollout.conf · saved** and closed with exit status 0 and no prompt. [Saved result](evidence/r2-combine-saved.jpg)

Before that, the result started from `current.conf`, taking both differences reached "No differences", and **Undo** restored `retries=2` while keeping `timeout_seconds=45`. [After Undo](evidence/r2-combine-after-undo.jpg)

Deviations: the controller cannot delete single characters in an editor, so I made the manual edit by selecting the whole result and retyping its six lines with `log_level=debug`. It also required the Save dialog to be expanded before it would press **Save**. The edit disabled **Undo**, as documented for a hand edit.
