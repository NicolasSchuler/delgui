# Choose fonts for text in several scripts

**Task.** You review translated interface strings that mix Latin, Japanese, accented characters and emoji. Pick fonts and sizes you can read, and find out how well the two columns of the diff stay aligned on such lines.

**Set up.** Start `delgui` without arguments in a window wide enough for side-by-side view. Note your current fonts and sizes under **Settings → Appearance** so you can restore them. Paste the first block into A and the second into B.

```text
save_button = Save
save_button_ja = 保存する
greeting = Grüße aus Zürich
status = ✅ done
note = naïve café
```

```text
save_button = Save
save_button_ja = 保存します
greeting = Grüße aus Genf
status = 🚧 pending
note = naïve café
```

## Walkthrough

1. Three lines should be marked as changed. In the Japanese line only the characters that differ should be highlighted. With the default fonts the Japanese characters are empty boxes ([why](../troubleshooting.md#characters-show-as-boxes-or-the-columns-do-not-line-up)). Everything else should be readable, the accents and emoji too.
2. Look at the column divider and the edges of the coloured backgrounds. The divider should be one straight line without gaps through all lines, the Japanese and emoji ones included, and each colour should begin and end at the characters it belongs to. Drag over a few Japanese characters and copy them: the clipboard should hold exactly the ones that were coloured.
3. Open the **Diff font** list. It may say that it is looking for installed fonts for a moment. The fixed-width fonts should come first, every name should be drawn in its own font, and fonts without letters, such as Braille and emoji, should not be there. Type part of a proportional family such as Helvetica or DejaVu Sans and press Enter. A warning should say the font is not monospaced and that the diff will not line up, and the columns should visibly lose their alignment. Open the list again and pick a fixed-width family such as Menlo or DejaVu Sans Mono with the arrow keys. The warning should disappear and the columns should line up again. If a font with Japanese characters is installed, such as Noto Sans Mono CJK JP, pick it: now nothing should be an empty box any more, in the diff or in the editors. Open the list once more and press Esc: only the list should close.
4. Open the **Interface font** list and pick a different family. Every label, button and menu should change. Open the keyboard overlay with `⌘/` or `Ctrl+/` and check that each chord is legible, including the Shift and arrow symbols, with no empty boxes and all in one style.
5. Drag **Interface size** to its maximum of 20 pt and **Diff size** to its maximum of 24 pt. Shrink the window to its minimum size. Every toolbar control, both editors and the settings drawer should still be reachable, by scrolling if necessary, and no label should be cut off in a way that hides its meaning.
6. Quit and start `delgui` again. The two fonts and both sizes should have been kept.
7. Restore the fonts and sizes you noted, and quit.

**Evidence to keep.** Capture the Japanese and emoji lines with the default font, with the proportional font and with your chosen monospaced font. Record the font names, the wording of the warning, and anything that became unreachable at the largest sizes.
