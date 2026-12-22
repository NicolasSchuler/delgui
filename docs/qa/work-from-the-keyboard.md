# Work through a comparison without the mouse

**Task.** Your pointing device is unavailable, or you simply prefer the keyboard. Compare three versions, find a change, build a result and save it using keys alone, and check that delgui's shortcuts never take over the keys you use for ordinary text editing.

**Set up.** From the repository root, run `delgui examples/config_before.rs examples/config_after.rs`. Do not touch the mouse or trackpad until the last step. Chords are written for macOS first and Linux second.

## Walkthrough

1. Press `⌘/` or `Ctrl+/`. The **Keyboard & gestures** overlay should open and list every chord in groups. Press Escape to close it.
2. Press `⌘⌥↓` or `Ctrl+Alt+Down` repeatedly. The view should move to each difference in turn, and the counter and the blue bar beside the diff should go with it. **Observe.** Record what happens when you press it again on the last difference. Go back with `⌘⌥↑` or `Ctrl+Alt+Up`.
3. Press `⌘F` or `Ctrl+F`, type `greeting`, and step through the matches with `⌘G` and `⌘⇧G`, or `Ctrl+G` and `Ctrl+Shift+G`. The count should update as you move and wrap at the ends, and a blue outline should mark the match. Press Escape to close the find bar.
4. Toggle wrapping with `⌘⇧L`, line numbers with `⌘L` and the layout with `⌘⌥S`, or `Ctrl+Shift+L`, `Ctrl+L` and `Ctrl+Alt+S`. Each press should change the matching toolbar control, and the diff with it wherever a line is long enough to wrap. In one column **Wrap** should be disabled, and its shortcut should say why it does nothing. Return to side by side with numbers and wrapping on. Open Settings with `⌘,` or `Ctrl+,`, go to one of its controls with Tab and press Escape. The drawer should close, and the keyboard should be back where it was before.
5. Press `⌘N` or `Ctrl+N`. Panel C should appear with the text cursor in its editor. Press `⌘3` or `Ctrl+3` to put C's comparison on screen, then `⌘O` or `Ctrl+O`, and open `examples/config_variant.rs` from the file dialog using the keyboard. C should hold the variant and its comparison should show `backoff: Duration` as an addition.
6. Press `⌘2` and `⌘3`, or `Ctrl+2` and `Ctrl+3`, to switch between the candidates. Press `⌘⇧R` or `Ctrl+Shift+R` to swap the sides and check that the addition reads as a removal. Swap back. Press `⌘R` or `Ctrl+R` to make the shown panel the baseline, then make A the baseline again by showing it and pressing the same chord.
7. Move focus into B's editor with Tab and type a word. Check each of these standard editing keys there.
   - `⌘Z` or `Ctrl+Z` should undo your typing inside the editor.
   - On macOS, `⌘⌫` should delete to the start of the line, leaving the rest of the panel alone.
   - Select all, copy and plain paste should act on the editor's text.

   Undoing back to the file's own text clears B's **edited** mark, so finish by typing a word into B: its header should then say **edited**. Press Tab until focus leaves the editors and reaches the toolbar. At every stop, the focused control should be visibly outlined.
8. Reach **Combine…** with Tab, open it with Space or Enter, and start the result from A. Move to a difference with `⌘⌥↓` or `Ctrl+Alt+Down` and take it with `⌘⇧Enter` or `Ctrl+Shift+Enter`. Undo the take with `⌘Z` or `Ctrl+Z` and redo it with `⌘⇧Z` or `Ctrl+Shift+Z`. The result should lose and regain the taken lines. Press `⌘D` or `Ctrl+D` and then Tab. The take button of the difference with the blue bar should be outlined, and Space should take it.
9. Press `⌘S` or `Ctrl+S`, type a name for the result in the dialog, and save it to a scratch location. The result band should name the saved file.
10. Press `⌘W` or `Ctrl+W`. The unsaved-content dialog should appear, because B was edited. Reach **Keep working** by keyboard and confirm you are back in the comparison. Press `⌘Q` or `Ctrl+Q`, and this time choose **Discard and quit** by keyboard.
11. **Optional, with a screen reader.** Repeat steps 2, 5 and 8 with VoiceOver or Orca running. Each panel editor should be announced with its letter and file name, each **⋯** button as that panel's options, the syntax chip as that panel's language, and the counter as "Difference n of m".

**Evidence to keep.** List every point where you had to reach for the mouse or could not tell which control had focus. Record any chord that did something other than what the overlay says, and any text-editing key that delgui intercepted.
