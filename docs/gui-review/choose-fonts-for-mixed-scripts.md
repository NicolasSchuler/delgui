# Choose fonts for text in several scripts

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. [Scenario walkthrough](../gui-scenarios/choose-fonts-for-mixed-scripts.md)

**Status: completed with deviations; the minimum-window part of step 5 not run.** Fonts and sizes can be chosen and are kept. Four issues, two of which leave text unreadable.

## Findings

- **Medium — Japanese text is drawn as empty boxes with the default fonts, and the note does not say so.** In both editors and in the diff, `保存する` and `保存します` were rows of `□`. The scenario expects no empty box anywhere. The note under the diff font reads "No double-width CJK in this font, so lines containing CJK will drift. delta pads them to two columns.", which describes misalignment, not missing characters. `docs/research.md` records this as an open item ("no fallback at all … drawn as a one-column box"). Someone comparing Japanese, Chinese or Korean text cannot read either side. At minimum the note should say the characters cannot be drawn with this font and name one that can; better, fall back to a system CJK font and accept the drift the note already warns about. Check: the scenario's two blocks with default settings. [Default fonts](evidence/r2-fonts-japanese-empty-boxes.jpg)
- **Medium — Changing only the interface font turns the diff into garbage until something re-renders it.** After picking a different **Interface** family, every glyph in the diff was replaced by a wrong one (the backgrounds and layout stayed). **Compare** did not help, because nothing about the comparison had changed. Toggling **Numbers** off and on drew it correctly again. Replacing the font set discards the glyph atlas, and the rows already shaped for the diff keep pointing into the old one. Changing the diff font does not show this, because the new width forces a render. Drop the shaped rows whenever the font definitions are replaced. Check: compare anything, change **Interface**, look at the diff. [Garbled diff](evidence/r2-fonts-diff-garbled-after-interface-font.jpg)
- **Low — The "not monospaced" warning is one font change behind.** Picking American Typewriter, a proportional face, as the diff font showed only the CJK note. Picking Andale Mono next, which is monospaced, showed "That font is not monospaced. delta lays its output out in columns, so the diff will not line up." After the next font change of any kind the note was right again. `sync_appearance` clears the measurement when the faces change and the same frame measures again, before the new faces are live. Measure on the following frame. Check: pick a proportional diff font and read the note at once. [Warning on a monospaced font](evidence/r2-fonts-warning-one-change-behind.jpg) · [No warning on a proportional one](evidence/r2-fonts-proportional-no-warning.jpg)
- **Medium — The Option key is an empty box in the keyboard overlay.** `⌘⌥↓`, `⌘⌥↑` and `⌘⌥S` are listed as `⌘□↓`, `⌘□↑` and `⌘□S`, with the default fonts and with Andale Mono. The overlay is where a user learns these chords. `⌥` (U+2325) is missing from the chain the chords are drawn with; `⌘`, `⇧` and the arrows are present. Add it to the glyphs `fonts.rs` guarantees, next to `⏎` and `⌫`. Check: open the overlay and read the three rows. [Overlay](evidence/r2-fonts-overlay-option-key-box.jpg)

## Outcome

| Step | Result |
| --- | --- |
| 1 | Three lines marked as changed. Accented Latin text drew correctly. Japanese was boxes (first finding). `✅` and `🚧` were drawn as small monochrome symbols, not boxes. |
| 2 | On the Japanese row the divider and the right-hand line number sat about four columns left of their place on the other rows, and the right-hand background ended about six columns short. The emoji rows were off by about one column. The note is quoted above. |
| 3 | The **Diff** list opened at once with the installed families. American Typewriter: the columns visibly lost their alignment and the width went from 157 to 250 columns; no warning (third finding). Andale Mono: Latin rows lined up again at 104 columns. |
| 4 | American Typewriter as **Interface**: every label, button and menu changed. The overlay's chords stay in the diff font; see the fourth finding. |
| 5 | At 20 pt and 24 pt every toolbar control stayed on screen in a 1240-point window and the drawer scrolled. Panel A's header cut its name to "Pasted …" and lost the word "lines" after the count. The controller cannot shrink a running window, so the minimum size was not tried. |
| 6 | After **Discard and quit** and a restart: American Typewriter, Andale Mono, 20.00 pt and 24.00 pt were all back. |
| 7 | Nothing to restore; the profile was disposable. |

## Deviations

A was filled from the clipboard with `--paste` and B was typed. The font lists are pop-up menus the controller will not click open; I opened them by giving the control focus and pressing Space, which is also evidence that they work from the keyboard.
