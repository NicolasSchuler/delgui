# Watch generated output while it is rebuilt

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. [Scenario walkthrough](../gui-scenarios/watch-generated-output.md)

**Status: completed as written.** Following on notify 8.2.2 settles on the last write and reports a deleted file plainly. Removing the whole directory is handled less well.

## Findings

- **Medium — When the watched directory disappears, the diff is left looking current.** With B followed and `rm -r "$watch_dir"`, a notice appeared: "Cannot watch /var/folders/…/delgui-watch.B0Cb5w/actual.txt: No path was found. about ["/var/folders/…/delgui-watch.B0Cb5w"]". B's header lost **FOLLOWING** and gained nothing in its place, and the diff area went on saying "No differences. expected.txt and actual.txt are identical — 3 lines." with **Copy diff** available. Deleting only the file (step 5) gets **RELOAD FAILED**, a stale mark on the diff and **Copy diff** disabled. The directory case should end in the same state, and its notice should drop the library's wording ("No path was found. about [...]") for a sentence such as "actual.txt and its folder are gone; the last readable version is shown." The last content did stay readable and copyable. Check with step 10. [Directory removed](evidence/r2-watch-directory-removed.jpg)
- **Low — A paused panel does not say that the file changed underneath it.** In step 7 the file was rewritten to `failed=2`, `status=red` while B held a typed line. B kept the edit and showed **EDITED** and **FOLLOW PAUSED**, and `⌘Enter` compared the edit, not the disk, without comment. That is the safe choice. What is missing is any sign that the disk now holds something newer, so the user cannot tell a paused panel that is still in step with its file from one that is not. Add "changed on disk" to the header when a write arrives while paused.

## Outcome

| Step | Header A | Header B | Diff |
| --- | --- | --- | --- |
| 1 | BASELINE · FOLLOWING | FOLLOWING | `failed` and `status` changed |
| 2, in-place rewrite | same | same | `failed=1`, `amber` without touching the window |
| 3, five writes in a burst | same | same | one render, finished about 0.5 s after the loop; B showed `failed=5` |
| 4 | same | same | `total` also changed |
| 5, file deleted | same | RELOAD FAILED | last content kept; "Panel B could not reload: Could not read …/actual.txt as text: No such file or directory (os error 2). delgui compares text. The previous snapshot is still shown; retry Reload from disk when the file is available."; "Reload failed — ⌘Enter to retry"; **Copy diff** disabled |
| 6, file recreated | same | FOLLOWING | "expected.txt and actual.txt are identical — 3 lines." |
| 7 | same | EDITED · FOLLOW PAUSED | the typed line kept through the rewrite and through `⌘Enter` |
| 8 | same | FOLLOWING | `failed=2`, `red` after **Discard and reload** |
| 9, following off on both | BASELINE | no badge | no render after the rewrite; **Compare** re-read both and reported an identical pair |
| 10 | BASELINE | no badge | see the first finding |

At no point before step 10 did the diff show content that was neither the latest readable file nor marked as stale.
