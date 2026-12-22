[← Documentation](README.md) · [Install delgui](install.md)

# Use delgui with Git

Open a change in **git difftool** to review it. Open a conflict in **git mergetool**
to build and save a resolution. You can use either tool on its own.

[Set up](#set-up) · [Review changes](#review-changes-with-git-difftool) ·
[Resolve conflicts](#resolve-conflicts-with-git-mergetool) · [Quit safely](#before-you-quit-unresolved)

## Set up

Check that `delgui --version` works in the terminal you use for Git. Then run these commands
once in a POSIX shell such as Bash or Zsh. `delgui --help` prints the same ones.
**`--global` changes the defaults for all your repositories.** For just one repository, run
the commands inside it without `--global`.

> **Coming from 0.2.0?** [Install the new version first](install.md#upgrading-from-020).

```sh
git config --global diff.tool delgui
git config --global difftool.delgui.cmd 'delgui -- "$LOCAL" "$REMOTE"'
git config --global merge.tool delgui
git config --global mergetool.delgui.cmd \
    'delgui --mergetool "$BASE" "$LOCAL" "$REMOTE" "$MERGED"'
git config --global mergetool.delgui.trustExitCode true
```

The first two settings configure difftool. The other three configure mergetool and tell
Git to use delgui’s exit status to decide whether to stage the resolution.

Keep the single quotes so Git can supply the paths when it starts delgui. The `--` tells
delgui to treat every following argument as a file, even one named `--help`.
After `--mergetool`, all four arguments are already literal paths.

## Review changes with git difftool

```sh
git difftool                # unstaged changes
git difftool --cached       # staged changes
git difftool main...HEAD    # changes on this branch since it diverged from main
```

Git opens one window per changed file. **A** is the old version and **B** is the new one.
Close the window to move to the next file. If a file is large, click **Compare** first.
[Read and navigate a diff](comparing.md#reading-the-diff).

Git normally prompts before each file. Use `git difftool -y` to skip the prompt for one
run. The optional setting `git config --global difftool.prompt false` skips it for all
your diff tools.

Git can hand delgui temporary files. delgui uses **Before** and **After** labels
with the real file name. Here’s what to expect for special cases.

- **Added or deleted file.** The missing side reads **Absent before** or **Absent after**.
  Every line appears on the other side.
- **Binary file.** The window reports **Not a text file**. Close it to continue.
- **Directories.** Run `git difftool` without `--dir-diff`. delgui compares one pair of
  text files per window.

## Resolve conflicts with git mergetool

When Git stops a merge, rebase or cherry-pick with conflicts, run `git mergetool`.
Each conflicted file gets its own window.

| Panel | Git input | What you see |
| --- | --- | --- |
| A | `BASE` | The common ancestor. It can be empty if both branches added the file. |
| B | `LOCAL` | Your side in a merge. During a rebase this is the branch you’re rebasing onto. |
| C | `REMOTE` | The incoming side in a merge, or the commit being replayed in a rebase. |
| Result | `MERGED` | The file Git wants you to save. It starts with every change that only one side made. |

1. **See what is left.** The result says how many conflicts are open, for example **1 conflict
   left · not saved**. In a conflict both sides changed the same lines. Until you decide, the
   result has the text of A there. The window opens at the first one.
2. **Decide each conflict.** Compare B with C, then click **Use B's version** or **Use C's
   version** above the difference. If you need something of both, take the closer one and edit
   the result. [How to undo a take](combining.md#undo-and-redo).
3. **Read the whole result.** Two changes in different lines can still break each other. To take
   one out again, open the other side and click **Restore the original text**.
4. **Save and return to Git.** The button of that name saves the result and closes the window.
   You can also press <kbd>⌘S</kbd> or <kbd>Ctrl+S</kbd> and close it yourself. With
   `trustExitCode` enabled, Git stages the resolved file. Review the staged result with
   `git diff --cached` before continuing your merge or rebase.

**delgui asks before it saves an unfinished merge.** It names the lines of conflicts you have not
decided and of changes that are gone from the result. If there are more than four, it counts the
rest. **Go back** shows you the first one. **Save anyway** tells Git that the file is finished as
it is.

**No conflict left?** Sometimes the changes of both sides go together without your help. Git still
waits for you to save the result. Closing the window without that leaves the conflict open.

If delgui cannot put the two sides together, the result starts with a copy of A, and a message
above the diff says so. Take every change you want from B and from C then.

By default Git leaves the conflicted version beside the file as `name.orig`. You can delete
it. To stop Git from keeping one, run `git config --global mergetool.keepBackup false`.

The result still differs from B and from C after a successful merge, because it has the changes
of the other side too. What matters is that Git’s target holds the result you saved. Typing more
after saving means you need to save again.

If one side deleted the file, Git asks in the terminal what to do and opens no window.

## Before you quit unresolved

> **Git can restore its backup over the working file when you quit unresolved.**
> That can replace an earlier save or someone else’s edit on disk.

- To keep the text you assembled, choose **Keep working**, then **⋯ → Export copy…**
  in the result. Pick a separate file. Exporting there leaves the conflict unresolved.
- To preserve the file as it exists on disk, choose **Save disk copy…** when offered.
  If delgui cannot read it, copy that file separately before quitting.
- To finish the resolution, use **Save and return to Git** when offered.
  If the save fails, the question stays open and says why.

With `trustExitCode` enabled, Git treats exit status **0** as a resolution and stages
the file. Status **1** leaves the conflict unresolved. Git may ask whether to continue
with other files. Save before logging out or shutting down.

## If something goes wrong

- **Another program changed Git’s file.** Check the file and preserve any edits first.
  A normal save stops. To confirm replacement, choose **Export copy…** and select Git’s
  exact target. A different hard link or symbolic link is treated as an export.
- **The target cannot be verified.** delgui checks regular files up to
  [16 MB](reference.md#limits). Export your result separately and preserve the existing
  file before closing.
- **An input could not be read.** A window titled **Git merge unavailable** cannot
  save a resolution. Close it, fix the file problem and retry `git mergetool`.

---

[Git command reference](reference.md#use-with-git) · [Troubleshooting](troubleshooting.md)
