# Review a Git changeset in delgui

Completed on macOS with delgui debug build `0053011`, delta 0.22.0, Git 2.56.1, isolated settings, and a content area of about 980 × 860. [Scenario walkthrough](../gui-scenarios/review-a-git-changeset.md)

## Finding

- **Low — Git input labels obscure which version is on each side.** In both windows, the title and A label showed Git's long absolute `git-blob` temporary path. B ended with a dangling dash where a role label could identify the working-tree version. The shared filename and **BASELINE** badge establish the comparison direction, but the temporary path takes space without explaining which Git version A represents. In the title, panels, and pair strip, prefer the repository filename and meaningful source labels where Git provides enough information, such as **Index** and **Working tree** for this unstaged comparison. Omit the separator when a label is unavailable, and retain the physical path in a tooltip or details view. Repeat the two-file review and verify both sources are scannable at 980 pixels. [Client window](evidence/difftool-first.jpg) · [Operator notes window](evidence/difftool-second.jpg)

## Outcome

Git first opened `client.toml`, where the timeout changed from 5 to 15 seconds. Closing that window opened `operations.md` without another prompt. The operator notes showed the same 5-to-15-second change. Closing the second window returned to the terminal with exit status `0`, and both files were still listed as unstaged modifications. [Implementation change](evidence/difftool-first.jpg) · [Matching documentation change](evidence/difftool-second.jpg)

## Second round, 25 November 2026

Smoke check after the dependency update on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. **Status: completed as written; nothing differed from the retest.** Git opened `client.toml` and then `operations.md`, each titled **Before · … vs After · …** and each showing 5 becoming 15. Closing the second window returned exit status 0 with both files still unstaged. The terminal running `git difftool` also received two diagnostic lines per comparison ("delgui: rendering panel B against A (59 bytes, 157 columns)" and "render completed in 37 ms …"), which is covered in the command-line scenario.
