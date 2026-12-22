[← Documentation](README.md) · [Install delgui](install.md)

# Troubleshooting

- **Can’t start?** Check [your PATH](install.md#check-that-it-works), [delta](#delta-was-not-found-on-path)
  or [Git](#git-was-not-found-on-path).
- **No diff?** Check [whether a panel is still empty](#the-diff-area-says-add-the-other-version),
  [large inputs](#a-large-pair-does-not-compare-by-itself) or [a paused file](watching.md#why-did-following-stop).
- **Unexpected colours?** Check the [language](#pasted-text-is-not-highlighted),
  [font](#characters-show-as-boxes-or-the-columns-do-not-line-up) or [delta configuration](#my-delta-settings-do-not-apply).
- **Git trouble?** Check [the setup](git.md#set-up)
  or [a merge that won’t save](git.md#if-something-goes-wrong).
- [Capture shortcut](#the-capture-shortcut-does-nothing) · [Common questions](#frequently-asked-questions) · [Report a problem](#still-stuck)

## `delta` was not found on PATH

delgui prints this and exits before opening a window:

```text
delgui: `delta` was not found on PATH or where Homebrew, MacPorts, Cargo and ~/.local/bin install it.
delgui renders diffs with the real delta binary and does not
substitute its own renderer.

  brew install git-delta
  cargo install git-delta
```

Started from Finder, the Dock or a launcher, it shows the same text in a dialog titled "delgui
can’t start". Run `command -v delta` in a terminal. If it prints nothing,
[install delta](install.md#install-delta). If it prints a path, delta is in a folder that delgui does
not know. Start delgui from that terminal, or
[tell the launcher where delta is](install.md#start-delgui-from-a-terminal-on-macos).

## found delta …, but delgui needs at least 0.18

The delta that delgui found is older than 0.18. The message names its version and where it is. Upgrade
with `brew upgrade git-delta`, `cargo install git-delta` or a download from
[delta's releases](https://github.com/dandavison/delta/releases); distribution packages often lag
behind. If you already installed a newer delta, the older copy comes first on your `PATH`, and delgui
uses the first one there. `which -a delta` lists every copy in that order.

## could not parse `delta --version` output

The program called `delta` on your `PATH` answered `--version` without a version number, and the
message quotes what it printed. It is probably another program, or a script, with the same name.
Run `which -a delta` and `delta --version`: the right one prints `delta` and a version number.

## `git` was not found on PATH

```text
delgui: `git` was not found on PATH or where Homebrew, MacPorts, Cargo and ~/.local/bin install it.
delgui runs `git diff --no-index` before every delta render,
so it needs Git too.
```

Git finds the differences that delta draws, so delgui needs it even for pasted text. Install it
(on macOS, `xcode-select --install` or `brew install git`). If it is installed, delgui does not know its
folder, and the advice for delta above applies too.

## found Git …, but delgui needs at least 2.42

Before it opens a window, delgui lets Git compare two short texts. Older versions on Linux compare the
names of the two pipes instead of the text inside them. The message names the version and where that Git
is. Update it. If a newer one is already installed, put its folder first on your `PATH`: `which -a git`
lists every copy in the order they are found.

On macOS, delgui passes over Apple’s own Git if that is too old and Homebrew or MacPorts has installed
another.

## … could not compare two short texts

The same check failed, but not because of the version. The message names the Git that delgui started and
quotes its complaint. Repair or reinstall that Git, or put the folder of another one first on your `PATH`.

## delta exited with status …, or git exited with status …

delgui says **Could not draw this comparison** and adds the program's own complaint. A diff that
was there before stays on screen. delta usually objects to a value in your `[delta]` gitconfig:
`minus-style = notacolour` gives "Invalid color or style attribute: notacolour". Turning off
**Use my [delta] gitconfig** (Settings › delta) confirms it. Git usually objects to an invalid
regular expression in Settings › Differences › **Ignore lines matching**. Fix the value. After a
change in your gitconfig, choose **Try again**.

Status 101 means that delta itself crashed, which it can where it breaks a long line in two. Turn off
**Wrap** or **Side by side** in the toolbar.

## delta did not finish within … seconds

The message goes on: "delta's time grows with how much it has to draw: choose Differences only in
Settings to leave out the unchanged lines, or compare smaller inputs." Larger input gets more time
([Limits](reference.md#limits)), but a big pair that differs a lot, shown with context or whole,
can still run out. Set Settings › Differences › **Show** to **Differences only**, or compare smaller
pieces, then press **Compare** (<kbd>⌘Enter</kbd> or <kbd>Ctrl+Enter</kbd>).

## … it crashed over the syntax colours of a long line

In some languages delta 0.25 colours the parts of an emoji separately, and it can then crash where
it has to break the line. delgui draws such a comparison again without syntax colours, and says so
above it. To get them back, turn off **Wrap** or **Side by side** in the toolbar.

## Pasted text is not highlighted

delta picks a syntax from a file name, and pasted text has none, so delgui guesses from the
content and answers `prose` when it is unsure. Click the chip in the panel's header, beside its
**⋯** menu, and type an extension such as `rs`, or load the text from a file with the right
extension. [The language chip](appearance.md#the-language-chip) has the details.

## The diff area says Add the other version

One of the two panels in the comparison is still empty. The message names it, and **Paste** and
**Open…** fill it. The diff then appears by itself. To see one text against an empty panel, press
**Compare** (<kbd>⌘Enter</kbd> or <kbd>Ctrl+Enter</kbd>).

## A large pair does not compare by itself

The diff area says **Ready to compare** and "Automatic comparison is paused for large inputs."
With more than 1 MB of text in the two panels together, comparing can take seconds. Press
**Compare** (<kbd>⌘Enter</kbd> or <kbd>Ctrl+Enter</kbd>). If that took less than half a second, the
diff follows your edits from then on. If it took longer, the diff is marked "Out of date" after an
edit until you press **Compare** again.

A panel over 4 MB is refused, with a message such as "Could not read export.csv: it is 5.2 MB.
delgui stops at 4 MB so the GUI stays responsive." Compare smaller pieces instead.
[Limits](reference.md#limits) has the exact numbers.

## A dropped file opens in another panel, or not at all

On Linux with X11, delgui cannot tell which panel you are pointing at. It follows
[an order of its own](comparing.md#adding-loading-and-removing-panels) and shows it before you let
go. On Wayland, it cannot take dropped files. Choose **⋯ → Open…** in the panel you want instead.

## The capture shortcut does nothing

<kbd>⌘⇧D</kbd> on macOS, or <kbd>Super+Shift+D</kbd> in a Linux X11 session, brings delgui
forward and pastes the clipboard into a fresh panel while another app has focus. It is off unless
you start `delgui --hotkey`, and it works only while delgui is running: it cannot start delgui.

Open **?** to see whether capture is active. **Global capture unavailable** means that another
app or delgui window may hold the shortcut, or that you may be using Wayland. With delgui
focused, <kbd>⌘⇧V</kbd> or <kbd>Ctrl+Shift+V</kbd> pastes into a fresh panel.

[Compare clipboard text with a file](clipboard.md).

## Characters show as boxes, or the columns do not line up

Both come from the diff font, which the panels use too. Choose another in Settings › Appearance ›
**Diff font**.

- **Boxes** are characters the font lacks. The default fonts have no Chinese, Japanese or Korean
  characters, so pick an installed font that has them.
- **Drifting columns**: delta lays its output out in columns, so the font must be monospaced.
  delgui measures the font you pick and warns "That font is not monospaced." The fonts that line up
  are at the top of the list. Chinese, Japanese, Korean and emoji line up with any of them.

## My [delta] settings do not apply

delgui runs delta with your gitconfig, so your `[delta]` section normally applies. When it does
not, open Settings › delta:

- **Use my [delta] gitconfig** is unticked. Tick it.
- **A toolbar switch unticked it.** delta cannot say no to an inherited `side-by-side`, or to
  `line-numbers` in the unified view, so switching one off in the toolbar says "The view controls
  now override your gitconfig; config inheritance was turned off." Tick the box to undo that.
- **A feature preset is unticked.** delgui ticks the presets `delta.features` names on first run,
  then remembers your choice, so a preset added to your gitconfig later starts unticked.
- **delgui states it itself** on every render: the width, wrapping, the file header, light or dark
  (Settings › Appearance › **App theme**) and within-line highlighting (**Highlight**). A syntax
  theme picked in Settings › Syntax replaces yours, and `hunk-header-style` applies only while **Hunk
  headers** is on. Side by side with **Wrap** on, a line can be longer than your `max-line-length`.
- **Your syntax theme does not suit the window.** A dark theme in a light window, or a name delta
  does not know, gives way to delta's default theme. Settings › Syntax says which one. Pick yours
  in the list there to use it anyway.
- **It is in one repository's config.** delta reads that only inside the repository, so start
  delgui from there.

Settings › Diagnostics shows the arguments delgui passes for the comparison on screen; the
[reference](reference.md#the-pipeline) explains every one.

## The saved preferences could not be read

Something damaged the file, such as a hand edit that broke its syntax. delgui keeps every setting
it can still read. "Part of the saved preferences could not be read" means that the rest are at
their defaults, so check your settings. If delgui can read nothing at all, it starts with its
defaults. Either way it keeps the damaged file beside the new one
([where](reference.md#settings-file-and-privacy)), and the notice ends with its name:
`app.unreadable.ron`, or `app.unreadable.2.ron` and so on. Recover what you need from it, then
delete it.

"This version of delgui cannot read the saved value for" a setting means that another version of
delgui saved it, or that it was mistyped by hand. That one setting is at its default, and the saved
value stays in the file until you choose another. Your other settings are not affected.

Notices about text sizes, a syntax theme or a feature preset mean delgui repaired that one setting
and kept the rest.

## Frequently asked questions

### Is my text written anywhere?

Comparisons use local pipes. Saving or exporting a result writes a file. The system
clipboard may keep text you copy, and Git may create temporary files or backups.
Preferences include ignore patterns and exclude panel text.
[See what delgui stores](privacy.md).

### Why is there no Windows version?

Handing text to delta without temporary files, and stopping a render that runs too long, both rely
on Unix features Windows lacks, so delgui does not build there
([Requirements](install.md#requirements)).

### Can I start delgui from Finder or the Dock?

Yes, with an app you build on your own Mac: `just app` in a checkout of the source makes it
([Install guide](install.md#start-delgui-from-a-terminal-on-macos)). There is no app to download,
because macOS blocks one that isn't signed with an Apple Developer account.

### Why does delgui highlight single characters, not words?

A difference of one character, such as `<` against `<=`, is the easiest to miss, so by default
delgui picks out exactly the characters that differ; delta's default marks whole words. To
change it, open Settings (<kbd>⌘,</kbd> or <kbd>Ctrl+,</kbd>) › delta › **Highlight** and choose **Characters**,
**Words** or **Whole lines**.

## Still stuck?

[Open an issue](https://github.com/NicolasSchuler/delgui/issues) with your operating system,
the exact error message, and the output of `delgui --version`, `delta --version` and
`git --version`. If possible, include a small example with invented text.

For rendering problems, **Settings → Diagnostics → Copy pipeline shape** copies
the command arguments. [Check for private details](privacy.md#clipboard-and-diagnostics)
such as ignore patterns, paths and preset names before sharing anything.
