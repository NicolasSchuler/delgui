# Use delgui with Git

delgui can be Git's diff tool and its merge tool. This page sets both up once, then walks through
reviewing changes with `git difftool` and resolving a conflict with `git mergetool`.

Shortcuts are written for macOS. On Linux, use Ctrl for ⌘ and Alt for ⌥; the
[reference](reference.md#keyboard) lists both.

## Set up

Run these once. They are the same lines `delgui --help` prints:

```sh
git config --global diff.tool delgui
git config --global difftool.delgui.cmd 'delgui -- "$LOCAL" "$REMOTE"'
git config --global merge.tool delgui
git config --global mergetool.delgui.cmd \
    'delgui --mergetool "$BASE" "$LOCAL" "$REMOTE" "$MERGED"'
git config --global mergetool.delgui.trustExitCode true
```

- The first two lines make `git difftool` open delgui with the old and the new version of a file.
- The next two make `git mergetool` open delgui with the three versions of a conflicted file, plus
  the file Git wants the answer written to.
- The last line tells Git to believe delgui's exit status, so a file is staged only when you
  actually saved a resolution.

The `--` in the difftool command makes every following argument a file path, even a name like
`--help`. Use it the same way at the terminal, for example `delgui -- before.txt --help`.
The four arguments after `--mergetool` are always paths, so that command needs no separator.

`git difftool` asks before it opens each file. To stop it asking, you can add
`git config --global difftool.prompt false`. It is not in the block above because it applies to
every diff tool you use, not only delgui. To skip the question for a single run, use
`git difftool -y` instead.

Git starts delgui by name, so `delgui` has to be on your `PATH`, along with delta and Git
themselves. [Install](install.md#requirements) covers this. Running `delgui --version` in the
terminal you use for Git is a quick check.

## Review changes with git difftool

Run `git difftool` wherever you would run `git diff`, with the same arguments:

```sh
git difftool                # changes you have not staged yet
git difftool --cached       # changes you have staged
git difftool main...HEAD    # everything on this branch since it left main
```

Git opens one delgui window per changed file, with the old version in panel A and the new version
in panel B. Close the window and Git opens the next file. When the last window closes, you are back
at the prompt.

Git often hands delgui temporary copies with long generated names, so each panel is labelled with
its role and the real file name instead: **Before · config.toml** and **After · config.toml**.
Everything else works as in any comparison: <kbd>⌘⌥↓</kbd> jumps to the next difference, and
[Reading the diff](guide.md#reading-the-diff) covers the rest. If the pair is over the
[automatic comparison limit](reference.md#limits), delgui waits for you to click **Compare** or
press <kbd>⌘Enter</kbd>.

A few kinds of change look different:

- **An added or deleted file.** The side that does not exist is empty and reads **Absent before**
  or **Absent after** beside the file name, so you never mistake it for an empty file. The diff
  shows every line as added or removed.
- **A binary file.** delgui compares text. Both panels keep their **Before** and **After** labels,
  the side that is not text is tagged *not text*, and the diff area says **Not a text file**:
  Git reports the file as changed, but delgui cannot show it. Close the window to move on.
- **Folders.** delgui compares one pair of files at a time, so `git difftool --dir-diff` is not
  supported. If you try it, the window says both arguments are folders. Run `git difftool` without
  `--dir-diff`.

## Resolve conflicts with git mergetool

When a merge, rebase or cherry-pick stops with conflicts, run `git mergetool`. Git opens one delgui
window per conflicted file. For each one:

1. **Check the inputs.** The common ancestor (Git's `BASE`) is panel A, your side (`LOCAL`) is B
   and the incoming side (`REMOTE`) is C. During a rebase Git swaps the two sides, so B is the
   branch you are rebasing onto. The panels are placed by position, so an empty A is normal when
   both branches added the same file: there was no ancestor. The banner names the file you are
   resolving, and the result panel shows it as **Git target**.
2. **Start from the ancestor.** The result panel starts as a copy of A, and it is the baseline. So
   each side's changes arrive as differences to take, not as Git's conflict markers.
3. **Take what you want.** Click B's tab and click **Use B's version** on each difference you want
   from your side. Then click C's tab and do the same with **Use C's version**.
   <kbd>⌘⇧Enter</kbd> takes the current difference, and <kbd>⌘Z</kbd> undoes a take when no text
   field has focus. [Building a result](guide.md#building-a-result) explains takes in full.
4. **Settle overlaps by hand.** Where both sides changed the same lines, take one side's version,
   then edit the result panel directly. It is an ordinary text field.
5. **Save.** <kbd>⌘S</kbd> writes the result to Git's file (`MERGED`) without asking where. If you
   have not taken or changed anything yet, delgui first asks **Save unchanged result?**, because
   that would drop both sides' changes and still mark the conflict resolved. Choose **Save
   unchanged result** if the ancestor really is the answer, or **Cancel** to keep working.
6. **Close the window.** When the banner says "Saved rollout.conf. Close this window to return to
   Git.", close it. Git moves on to the next conflicted file, or back to the prompt.

To keep a copy somewhere else, for a colleague say, choose **Export copy…** from the result's
**⋯** menu. It writes a separate file and does not resolve the conflict.

If you close the window while Git's file does not hold your result, delgui asks **Git merge is not
saved** and offers **Save to Git target and quit**, **Quit unresolved** or **Keep working**.

**Quitting unresolved can restore Git’s backup over the working file**, including
changes made outside delgui or an earlier save. In either case, choose
**Save disk copy…** to preserve its current contents in a separate file. Use
**Keep working** and **Export copy…** to preserve your edited result separately.

On macOS, application Quit requests go through the window's close prompt.
Save your result before logging out or shutting down.

With `trustExitCode` set, delgui's exit status is the answer Git acts on:

| Exit status | When | What Git does |
| --- | --- | --- |
| 0 | Git's file holds the result you saved | Stages the file |
| 1 | You closed without saving, or edited the result after saving | Leaves the file conflicted |

Saving and then typing more counts as unsaved, so the banner changes to "Unsaved changes for …"
until you save again. If you quit unresolved while other files are still conflicted, Git asks
whether to carry on with them.

## If something goes wrong

- **Another program changed Git's file after you saved.** The banner says so, and <kbd>⌘S</kbd>
  refuses to overwrite it. Check the file first. To replace it anyway, use **Export copy…** and
  choose Git's file itself. A separate hard link or symbolic link is an export.
- **The target cannot be verified.** delgui checks regular files up to 16 MB before
  a plain Save. If the file is larger or cannot be read, use **Export copy…** to
  keep the result separately. Preserve the existing file yourself before quitting
  unresolved when delgui cannot read it.
- **An input could not be read.** The window is titled "Git merge unavailable" and nothing can be
  saved. Close it, and Git keeps the conflict, so you can retry.

For anything else, see [Troubleshooting](troubleshooting.md).
