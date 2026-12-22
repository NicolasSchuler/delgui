[← Documentation](README.md) · [Read a diff](comparing.md#reading-the-diff)

# Match your terminal

delgui runs the delta it finds on your `PATH`. If a diff looks different in your terminal,
first check **Settings → delta → Use my [delta] gitconfig**. It starts on. For a
repository-specific configuration, launch delgui from that repository.

## Choose a theme

- **Settings → Appearance → App theme** changes the window. **System** follows your operating
  system. **Light** or **Dark** keeps the window fixed.
- **Settings → Syntax → Syntax theme** changes code highlighting. Choose *from your gitconfig*
  or select a theme installed with delta. Each is labelled light or dark.

delgui tells delta the window’s background. If you choose a syntax theme for the other
background, **Switch to light** or **Switch to dark** changes the window to match.

A theme from your gitconfig or `BAT_THEME` can be made for the other background, or be one
that delta does not know. The code would then be hard to read, so delgui uses delta’s default
theme for that background and says so under **Syntax**. To use your theme anyway, pick it in
the list.

## The language chip

Look beside **⋯** in the panel header. A file extension such as `rs`, or a whole file name
such as `Makefile`, tells you which language delta will use. For pasted text, delgui makes
a guess. **prose** leaves the text plain.

Click the chip and type an extension such as `json` to override it, including for a file
with a different extension. **Detect automatically** restores the guess. The candidate’s
language takes precedence. If it has none, delgui uses the baseline’s language.

If delta cannot list the languages it knows, choose **Try again** in that menu.
If the extension is unknown, check the installed delta’s `--list-languages`.

## Use your delta presets

Under **Settings → delta**, each `[delta "name"]` section and each name in `delta.features`
has a checkbox. Hover over a name to see what it changes. The first time you open delgui,
the selection reflects `delta.features` and `DELTA_FEATURES`.

Later presets take precedence. Untick and reselect one to move it to the end. delgui
remembers the order even when you turn inheritance off. Below the presets you can see
which Git configuration files delgui read. If discovery failed, use
**Retry theme and Git discovery** under **Syntax**.

## Where the defaults differ

| Control | delgui | delta in a terminal |
| --- | --- | --- |
| **Highlight** | Characters | Words |
| **Side by side** and **Numbers** | On | Off |
| **Hunk headers** | Off | On |

delgui sets the width, wrapping, background and within-line highlighting for the window.
It also picks colours for the line numbers that are easy to read, unless your gitconfig sets
them. Use **Wrap**, **App theme** and **Highlight** here to change those choices. If a toolbar
choice conflicts with a setting delta cannot switch off, delgui disables inheritance and
shows a notice. [Check which options apply](troubleshooting.md#my-delta-settings-do-not-apply).

A tab is as wide in the panels as in the diff: 8 columns, or what `tabs` in your `[delta]`
section says.

**Settings → Diagnostics** shows the Git and delta arguments for the current comparison.
[The pipeline](reference.md#the-pipeline) explains how they fit together.

## Choose fonts

**Settings → Appearance → Interface font** changes labels and menus. **Diff font** changes the
panels and the diff. Each name in the lists is drawn in its own font. Type to search the
list, move through it with the arrow keys and choose with Enter. <kbd>Esc</kbd> closes it.

The list for the diff begins with the fixed-width fonts, because the columns of a diff only
line up in those. delgui warns you when you choose another. Chinese, Japanese, Korean and
emoji line up in every fixed-width font. The default fonts do not have the characters of
these languages, so pick one that does.

## Go back to the defaults

**Reset to defaults…** at the end of Settings undoes every choice you made there. It lists what
would change and asks first. The toolbar, your panels and the result stay as they are.
**Undo reset** brings your choices back until you close Settings.

---

[Fix missing characters](troubleshooting.md#characters-show-as-boxes-or-the-columns-do-not-line-up) ·
[Settings reference](reference.md#settings)
