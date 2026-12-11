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

1. Choose **Compare**. Three lines should be marked as changed. In the Japanese line only the characters that differ should be highlighted, and no character should be drawn as an empty box anywhere in the diff or the editors.
2. Look at the column divider and the right edge of the coloured backgrounds on the Japanese and emoji lines. Open Settings and read the note under the diff font. With a font that has no double-width CJK glyphs, it should say that lines containing CJK will drift. Record how far the divider is displaced on those lines, in characters.
3. Open the **Diff** font list. It may say that it is looking for installed fonts for a moment. Pick a proportional family such as Helvetica or DejaVu Sans. A warning should say the font is not monospaced and that the diff will not line up, and the columns should visibly lose their alignment. Pick a monospaced family such as Menlo or DejaVu Sans Mono. The warning should disappear and the columns should line up again on the Latin lines.
4. Open the **Interface** font list and pick a different family. Every label, button and menu should change. Open the keyboard overlay with `⌘/` or `Ctrl+/` and check that each chord is legible, including the Enter, Shift and arrow symbols, with no empty boxes.
5. Drag **Interface size** to its maximum of 20 pt and **Diff size** to its maximum of 24 pt. Shrink the window to its minimum size. Every toolbar control, both editors and the settings drawer should still be reachable, by scrolling if necessary, and no label should be cut off in a way that hides its meaning.
6. Quit, choosing **Discard and quit**, and start `delgui` again. The two fonts and both sizes should have been kept.
7. Restore the fonts and sizes you noted, and quit.

**Evidence to keep.** Capture the Japanese and emoji lines with the default font, with the proportional font and with your chosen monospaced font. Record the font names, the wording of each note or warning, and anything that became unreachable at the largest sizes.
