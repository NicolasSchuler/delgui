# Follow a changing file

Completed on macOS with delgui debug build `0053011`, delta 0.22.0, isolated default settings, and a 1240 × 860 content area. [Scenario walkthrough](../gui-scenarios/follow-a-changing-file.md)

## Finding

- **Low — Active following is visible through the file menu.** The checked **Follow changes on disk** item indicated that watching was enabled. The panel header surfaced **FOLLOW PAUSED** as soon as a local edit paused it, while the active state had no corresponding header indicator. A reviewer can tell a draft has paused the watcher but needs to reopen the menu to confirm the watcher is active before an external save. Add a compact active indicator in the same location as **FOLLOW PAUSED**. Check the header when following is enabled, paused by an edit, resumed after discarding the draft, and turned off. [Draft and paused state](evidence/watch-draft.jpg)

## Outcome

The initial pair was identical. After following B, an atomic file replacement updated only B and the diff to `first external save`. Editing B showed **EDITED** and **FOLLOW PAUSED**, and the next write to disk left the comparison on `local draft`. Canceling reload preserved the draft. **Discard and reload** then showed `second external save` and cleared the edit and pause indicators. [Draft retained after the second write](evidence/watch-draft.jpg)

An invalid UTF-8 replacement left `second external save` in the diff. B showed **RELOAD FAILED**, the banner explained that the previous snapshot was still shown, and **Copy diff** was disabled. After turning off following and restoring valid text, manual reload showed `recovered on disk` and cleared the warnings. [Failed reload and retained snapshot](evidence/watch-reload-failed.jpg) · [Manual recovery](evidence/watch-recovered.jpg)

## Second round, 25 November 2026

Rerun after the dependency update on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. **Status: completed with a deviation.** No issue found; following files on notify 8.2.2 behaved as in the retest.

| Step | What happened |
| --- | --- |
| Follow B | The header showed **FOLLOWING** and the menu item stayed checked. |
| First save by rename | B and the diff showed `first external save` without any action in the window. A kept `hi`. |
| Local edit, second save | B showed **EDITED** and **FOLLOW PAUSED**. The shell printed `second external save`; B and the diff kept the draft. [Draft kept](evidence/r2-follow-draft-kept-menu-checked.jpg) |
| Reload, then Cancel | "Discard edits and reload?" named **B · live.rs**. Esc kept the draft. |
| Discard and reload | B and the diff showed `second external save`, both indicators cleared and **FOLLOWING** returned. |
| Invalid UTF-8 | **RELOAD FAILED**, a banner naming the file and the reason, the last readable snapshot kept, **Copy diff** disabled and "Reload failed — ⌘Enter to retry" on the diff. [Failed reload](evidence/r2-follow-reload-failed.jpg) |
| Follow off, file restored, Reload | `recovered on disk`, with the warnings gone and **Copy diff** back. [Recovered](evidence/r2-follow-recovered.jpg) |

Deviations: the two files were passed on the command line. **⋯ → Open…** did open the native picker, but its file list belongs to a separate system process the background controller may not touch, so I cancelled it. The local draft was an inserted `// local draft` comment instead of a replaced string, for the reason given in the combine report.
