[← Documentation](README.md) · [Install delgui](install.md)

# Use delgui with Git

Open a change in **git difftool** to review it. Open a conflict in **git mergetool**
to build and save a resolution. You can use either tool on its own.

[Set up](#set-up) · [Review changes](#review-changes-with-git-difftool) ·
[Resolve conflicts](#resolve-conflicts-with-git-mergetool) · [Quit safely](#before-you-quit-unresolved)

## Set up

Run `delgui --version` and `delgui --help` in the same terminal you use for Git.
The help text includes the recipe for your installed build.

> **Using delgui 0.2.0?** Copy the [0.2.0 setup](https://github.com/NicolasSchuler/delgui/blob/v0.2.0/docs/reference.md#as-gits-diff-and-merge-tool)
> or the one in your local help. That release uses `delgui "$LOCAL" "$REMOTE"`.
> It rejects the extra `--` in the development recipe below. On macOS, read the
> [merge warning](#resolve-conflicts-with-git-mergetool) before enabling mergetool.

### Development build

The following commands match `delgui --help` on `main`. Run them once in a
POSIX shell such as Bash or Zsh. **`--global` changes the defaults for all your
repositories.** For just one repository, run the commands inside it without `--global`.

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
Close the window to move to the next file. For a large pair, click **Compare**.
[Read and navigate a diff](comparing.md#reading-the-diff).

Git normally prompts before each file. Use `git difftool -y` to skip the prompt for one
run. The optional setting `git config --global difftool.prompt false` skips it for all
your diff tools.

Git can hand delgui temporary files. Current builds use **Before** and **After** labels
with the real file name. Here’s what to expect for special cases.

- **Added or deleted file.** The missing side reads **Absent before** or **Absent after**.
  Every line appears on the other side.
- **Binary file.** The window reports **Not a text file**. Close it to continue.
- **Directories.** Run `git difftool` without `--dir-diff`. delgui compares one pair of
  text files per window.

## Resolve conflicts with git mergetool

> **delgui 0.2.0 on macOS** can report success for an unsaved merge if you quit from
> the Dock, use AppleScript to quit or log out. Git could then stage an unresolved file.
> Bring the window forward, save your resolution and use the window’s close button.
> Check `git diff --cached` before continuing. The [development build](install.md#build-from-source)
> fixes this exit-status problem.

When Git stops a merge, rebase or cherry-pick with conflicts, run `git mergetool`.
Each conflicted file gets its own window.

| Panel | Git input | What you see |
| --- | --- | --- |
| A | `BASE` | The common ancestor. It can be empty if both branches added the file. |
| B | `LOCAL` | Your side in a merge. During a rebase this is the branch you’re rebasing onto. |
| C | `REMOTE` | The incoming side in a merge, or the commit being replayed in a rebase. |
| Result | `MERGED` | The file Git wants you to save. The result starts with a copy of A. |

1. **Review both sides.** Select B and use **Use B's version** for each change you want.
   Switch to C and repeat. Check the whole file, including changes outside the original
   conflict. You’re starting from the ancestor.
2. **Edit overlaps.** Where both sides changed the same lines, take the closer version
   and edit the result. [How to undo a take](combining.md#undo-and-redo).
3. **Save to Git’s target.** Press <kbd>⌘S</kbd> or <kbd>Ctrl+S</kbd>. If you see
   **Save unchanged result?**, continuing would keep the ancestor and drop both sides’
   changes. Choose **Cancel** to keep working unless that is the resolution you intend.
4. **Return to Git.** Check the result’s saved status and close the window. With
   `trustExitCode` enabled, Git stages the resolved file. Review the staged result with
   `git diff --cached` before continuing your merge or rebase.

The number of differences from B or C can be nonzero after a successful merge. What
matters is that Git’s target holds the result you saved. Typing more after saving
means you need to save again.

## Before you quit unresolved

> **Git can restore its backup over the working file when you quit unresolved.**
> That can replace an earlier save or someone else’s edit on disk.

- To keep the text you assembled, choose **Keep working**, then **⋯ → Export copy…**
  in the result. Pick a separate file. Exporting there leaves the conflict unresolved.
- To preserve the file as it exists on disk, choose **Save disk copy…** when offered.
  On 0.2.0 or if delgui cannot read it, copy that file separately before quitting.
- To finish the resolution, use **Save to Git target and quit** when offered.

With `trustExitCode` enabled, Git treats exit status **0** as a resolution and stages
the file. Status **1** leaves the conflict unresolved. Git may ask whether to continue
with other files. Save before logging out or shutting down.

## If something goes wrong

- **Another program changed Git’s file.** Check the file and preserve any edits first.
  A normal save stops. To confirm replacement, choose **Export copy…** and select Git’s
  exact target. On current builds a different hard link or symbolic link is an export.
- **The target cannot be verified.** Current builds check regular files up to
  [16 MB](reference.md#limits). Export your result separately and preserve the existing
  file before closing.
- **An input could not be read.** A window titled **Git merge unavailable** cannot
  save a resolution. Close it, fix the file problem and retry `git mergetool`.

---

[Git command reference](reference.md#use-with-git) · [Troubleshooting](troubleshooting.md)
