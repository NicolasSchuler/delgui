[← Documentation](README.md) · [Preferences reference](reference.md#settings-file-and-privacy)

# What happens to my text?

You can compare text locally without creating files for the two versions.
delgui sends snapshots of the panels to Git through pipes. Git finds the differences,
then delta highlights the patch. Both programs run on your computer.

The comparison uses `git diff --no-index` with external diff commands and text conversion
helpers disabled. delgui creates no temporary copies of the input text for this step.
When you start it through Git, **Git itself** may supply temporary files and keep backups.

## What delgui writes to disk

| Action | What gets written |
| --- | --- |
| Edit an input panel | Your edits stay in the window. The original file stays as it was. |
| Save a result | The result goes to the destination you choose. In a Git merge, **Save** writes to Git’s target. |
| Export a copy | The result goes to the chosen file. A separate export leaves Git’s conflict unresolved. |
| Save a disk copy during a Git merge | **Save disk copy…** preserves the working file as it exists on disk, including external edits. |
| Change preferences | `app.ron` holds settings, including the **Ignore lines matching** pattern. `window.ron` stores window geometry. `app.lock` is empty and stops two windows from saving at the same time. |

Preferences exclude panel text, input file paths, the Find query, the result and undo
history. Avoid putting private text in a saved ignore pattern. See the
[settings file locations and reset instructions](reference.md#settings-file-and-privacy).

## Before closing the window

**Save or copy anything you want to keep.** There is no session recovery for panel text.
delgui asks before closing if you would lose work you did here:

- text you typed or edited in a panel, also after you moved it to another one
- a result you changed and have neither saved nor copied since

It does not ask about text you only pasted or opened. For a result, **Copy** counts until you
change the result again. Copying a part of it does not count. On Linux, copied text can
disappear with the window unless your desktop runs a clipboard manager.

**Clear panel**, **Remove panel** and opening a file over a panel ask about pasted text too.

During a [Git merge](git.md#resolve-conflicts-with-git-mergetool), delgui also asks about pasted
text, and about the merge until you save it to Git’s target. Quitting unresolved can cause Git to
restore a backup over the working file.

## Clipboard and diagnostics

**Copy** puts the entire result on the system clipboard. **Copy diff** includes the
changed text, context, and panel names. A clipboard manager
may keep a history of both.
The optional [capture shortcut](clipboard.md#capturing-from-other-apps) reads the clipboard
when you invoke it.

**Copy pipeline shape** copies command arguments. It omits panel contents, but may
include your ignore pattern, language, theme or preset names. Review it and remove
sensitive values, file names and paths from diagnostics before sharing them.

---

[Clipboard capture](clipboard.md) · [Get help](troubleshooting.md#still-stuck)
