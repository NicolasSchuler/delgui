[← Documentation](README.md) · [Try it with sample text](guide.md)

# Combine changes into a result

Keep the lines you want from each version, then edit, copy or save the finished text.
delgui puts it in a separate **result** panel. Your input files stay as they were.

## Building a result

1. Open or paste your versions. Click **Combine…** and choose the closest starting point,
   such as **A**. Choose **Start empty** to write from scratch.
2. Select another version, such as **B**. The result is now the baseline. Read each
   difference from the result on the left to B on the right.
3. Click **Use B's version** above a difference to replace just those lines in the result.
   To take the one with the blue bar from the keyboard, press <kbd>⌘⇧Enter</kbd> or
   <kbd>Ctrl+Shift+Enter</kbd>. If it is out of view, the first press only shows it. The
   shortcut skips what would replace a change you already have. That needs the button.
   With several changes left, **Take all** takes them in one step. It says **Take 2 of 5** if
   the others would replace something, and leaves those to you.
4. Switch to another tab to take changes from that version. If two versions changed the
   same lines, a note beside the button says what you would lose. Take the closer one and
   edit the result by hand.

**Restore A's text** takes something out of the result again. You see it instead of
**Use C's version** where C has the same text as A, the version you started from.

To start directly from the first file, run `delgui --combine ours.rs theirs.rs`.
Leave a panel free for the result. There’s room for five inputs and one result.

<a href="images/merge-light.png" title="Open the screenshot at full size"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/merge.png">
  <img src="images/merge-light.png" alt="The result at the bottom contains B’s new greeting. The strip shows that three changes from B are left, and offers Undo.">
</picture></a>

In the [example files](comparing.md#try-the-example-files), taking B’s greeting leaves
three changes. To keep A’s greeting and take the validation check instead, start
from A and choose **Use B's version** above the difference containing `cfg.validate()?`.

**The count is about the selected version.** For example, **2 changes from C · 1 where C kept A's
text** means that C has two changes you can take. You can save at any count, and it is different in
each tab. If you edit or remove the version you started from, delgui can no longer tell the two
apart. It then counts differences, and every button says **Use C's version**.

**The result and the selected version show where you are.** They scroll to the difference you go to
and mark its lines. To go to another one, click its place, such as **line 16**, beside the button.

During a merge, delgui shows **Differences only** and turns off ignore filters. Your choices
return when you stop building. If delgui cannot match the visible changes to the exact lines
it would copy, it hides the take buttons and displays the reason. You can still edit by hand.

## Undo and redo

**Undo** in the strip reverses the last take. So does <kbd>⌘Z</kbd> or <kbd>Ctrl+Z</kbd>,
also with the cursor in the result. Press <kbd>⌘⇧Z</kbd> or <kbd>Ctrl+Shift+Z</kbd> to redo.
Once you have typed in the result, and in every other text field, these shortcuts affect
your typing. [A very long text has fewer steps](reference.md#limits).

> **Undo unwanted takes before typing in the result.** A manual edit clears the
> [take history](reference.md#limits). The original panels stay available.

## Saving and placing the result

- **Copy** puts the entire result on the clipboard. [Copy diff](comparing.md#copying-the-diff)
  copies the remaining changes between the result and the selected version.
- **Save…** (<kbd>⌘S</kbd> or <kbd>Ctrl+S</kbd>) asks for a destination the first time.
  It suggests a name such as `config_after.merged.rs` in the inputs’ shared folder when
  possible. Subsequent saves go to the same file.
- **Save as…** (<kbd>⌘⇧S</kbd> or <kbd>Ctrl+Shift+S</kbd>) changes the destination for
  future saves. After the first save, you’ll also find it in the result’s **⋯** menu.
  If you choose a link, delgui writes the file it leads to and keeps the link.

The header tracks whether you’ve saved and whether the file still matches. If it says
**saved file missing or changed**, check the file before using **Save as…** to pick or
confirm a destination. A normal save stops if another program changed the file.
delgui also protects files open in other panels. If a save fails, the message above the diff
says why and offers **Save as…**. It stays until a save works or you dismiss it.

**Resolving a Git conflict?** Git supplies the save destination. A separate export leaves
the conflict unresolved. Follow [the Git merge instructions](git.md#resolve-conflicts-with-git-mergetool)
before closing the window.

### Move, pause or restart

In the result’s **⋯** menu, choose **Bottom** for a full-width diff. Choose **Left** or
**Right** for a taller editor. A [narrow window](reference.md#result-placement) keeps the
result at the bottom.

**Stop building** keeps the result and hides the take controls. Choosing a different
baseline also stops building. **Back to the result** resumes where you left off.

**Start over from** replaces the result with a panel’s text or an empty buffer.
delgui asks first if you would lose unsaved work. **Remove the result panel** is available
with more than two panels.

---

[Resolve a Git conflict](git.md#resolve-conflicts-with-git-mergetool) ·
[Result controls](reference.md#result-panel) · [What gets saved](privacy.md)
