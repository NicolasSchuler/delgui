# Review a changeset with added, deleted and binary files

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. [Scenario walkthrough](../gui-scenarios/review-added-deleted-and-binary-files.md)

**Status: completed as written.** Added and deleted files are labelled well. The binary file is not.

## Findings

- **Medium — A changed binary file opens as an empty, unlabelled window.** For `logo.png` the title was just "delgui", both panels read **Empty** with the "Paste here, or drop a file" hint, and the diff area showed the first-run text "Nothing to compare yet. Put text in two panels, or drop a file onto one…". The only sign of the file was one banner: "Could not read /var/folders/…/git-blob-qNpfEI/logo.png as text: invalid utf-8 sequence of 1 bytes from index 0. delgui compares text." It names Git's temporary copy of the old side and says nothing about the new side or about the file having changed. In a run of four windows this one reads as a glitch or as an empty file, which is the mistake the task warns about. Keep the **Before · logo.png** and **After · logo.png** labels, mark each side as not text, and replace the first-run text with a sentence such as "logo.png is not text. Git reports it as changed; delgui cannot show it." Check with step 3. [Binary window](evidence/r2-changes-binary-file.jpg)
- **Low — A directory diff gets the same empty window and a message about one path.** `git difftool --cached --dir-diff` opened the same empty layout with "Could not read /var/folders/…/git-difftool.BLMcVR/left/ as text: it is not a regular file." Nothing says that delgui compares one pair of files at a time or that `--dir-diff` is the cause. Detect two directories and say so, with the command to use instead. Check with step 6.

## Outcome

Git presented the files in the order `added.toml`, `kept.toml`, `logo.png`, `removed.toml`, each in its own window, without asking anything in the terminal.

| File | Panel A | Panel B | Diff |
| --- | --- | --- | --- |
| `added.toml` | **Absent before · added.toml**, empty | **After · added.toml**, `feature = "beta"` | one added line. [Added](evidence/r2-changes-added-file.jpg) |
| `kept.toml` | **Before · kept.toml** | **After · kept.toml** | `2` becoming `4` |
| `logo.png` | **Empty** | **Empty** | first-run text and the banner above |
| `removed.toml` | **Before · removed.toml**, `legacy = true` | **Absent after · removed.toml**, empty | one removed line. [Deleted](evidence/r2-changes-deleted-file.jpg) |

After the last window `git difftool` returned exit status 0 and `git status --short` still listed `A  added.toml`, `M  kept.toml`, `M  logo.png`, `D  removed.toml`. The directory diff also returned 0 after its window was closed.

One small thing in the absent panels: they carry the label and still show "Paste here, or drop a file", which invites filling a side that Git says does not exist.
