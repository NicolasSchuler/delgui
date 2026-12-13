[← Documentation](README.md) · [First comparison](guide.md)

# Compare clipboard text with a file

Copy a snippet from an editor, chat or browser, then run the following command.

```sh
delgui --paste new.rs
```

Panel **A** holds your clipboard text and **B** holds `new.rs`. The diff shows how the file
differs from what you copied. Click **Swap** to read it in the other direction.

Run `delgui --paste` without a file to start with just the clipboard. If it holds no text,
delgui skips the paste. Check which panel contains the file before you continue.

## Paste without replacing a selection

**Using 0.2.0?** Click in an empty panel and paste normally. The fresh-panel shortcut
in this release can replace text selected in the editor.

On the development build, press <kbd>⌘⇧V</kbd> on macOS or <kbd>Ctrl+Shift+V</kbd> on
Linux while delgui has focus. delgui fills the first empty panel or adds one if needed.
Selected text stays intact. If all six panels are full, clear or remove one first.

## Capturing from other apps

To compare several revisions without switching windows each time, copy the first version,
then start delgui with capture enabled.

```sh
delgui --paste --hotkey
```

1. Copy the next revision in the other app.
2. Press <kbd>⌘⇧D</kbd> on macOS or <kbd>Super+Shift+D</kbd> on Linux with X11.
   delgui comes forward and pastes into a fresh panel.
3. Repeat with another revision. Use the **B** and **C** tabs to compare each with **A**.

The shortcut works only while that instance of delgui is running. On macOS it needs no
Accessibility permission. On the development build, open **?** to check whether capture
is active. On 0.2.0, check your terminal for errors if capture fails.

**On Wayland**, or if another app already uses that shortcut, bring delgui forward and
[paste into an empty panel](#paste-without-replacing-a-selection).
[Check a shortcut that does nothing](troubleshooting.md#the-capture-shortcut-does-nothing).

---

[Compare more than two versions](comparing.md#the-baseline-and-comparisons) ·
[Clipboard privacy](privacy.md#clipboard-and-diagnostics)
