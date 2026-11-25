# Resolve a conflict launched by Git

Completed on macOS with delgui debug build `0053011`, delta 0.22.0, Git 2.56.1, isolated settings, and a content area of about 980 × 860. [Scenario walkthrough](../gui-scenarios/resolve-a-git-conflict.md)

## Finding

- **Medium — The merge instructions still tell the user to edit before saving after the result is saved.** The prominent banner still headed the window with “Resolving rollout.conf for git” and advised taking changes or editing the result before saving. Lower down, the result was labeled **saved**, with **Saved to rollout.conf** and two expected differences from the selected candidate still visible. These cues can make someone unsure whether it is safe to close or whether more differences must be taken. Replace the startup instruction once Save writes the Git target with a status that tells the user to close the window and return to Git. Verify that Save replaces the startup banner, that a subsequent edit updates the status, and that the saved result is staged when the window closes successfully. [Instructions still shown after saving](evidence/git-saved.jpg)

## Outcome

On the first launch, the ancestor, local branch, and incoming branch showed 30, 60, and 15 seconds respectively. Saving before editing opened **Save unchanged result?**. After Cancel, closing opened **Git merge is not saved**. **Quit unresolved** returned exit status `1`. Git still reported `UU rollout.conf`, and the conflict file matched its original bytes. [Unchanged-save warning](evidence/git-unchanged-save.jpg) · [Quit unresolved](evidence/git-quit-unresolved.jpg)

On the second launch, the result took `retries=4` from B and `log_level=debug` from C, with the timeout edited to `45` in the result. **Save** wrote `rollout.conf` and left the window open. Closing returned exit status `0`. Git listed no unmerged index entries, the staged and working-tree versions matched the six expected lines exactly, and status showed `M  rollout.conf`. [Saved Git target and final contents](evidence/git-saved.jpg)

## Second round, 25 November 2026

Smoke check after the dependency update on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. **Status: first two steps only, as planned; nothing differed from the retest.** The window showed the ancestor, ours and theirs with 30, 60 and 15 seconds, a result seeded from the ancestor with no conflict markers, and **Git target: rollout.conf**. **Save** on the untouched result asked "Save unchanged result?", and **Cancel** left it unsaved. Closing asked "Git merge is not saved"; **Quit unresolved** returned exit status 1, `UU rollout.conf`, and a conflict file byte-identical to the copy taken before.
