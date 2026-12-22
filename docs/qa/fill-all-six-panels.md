# Fill all six panels and run out of room

**Task.** You are comparing five vendor quotes against the current contract. Load them all, switch between them quickly, and find out what delgui does when there is no panel left for the next thing you paste, drop or combine.

**Set up.** Create seven small files and open the first two. Keep the folder open in the desktop file manager.

```sh
quotes_dir=$(mktemp -d "${TMPDIR:-/tmp}/delgui-quotes.XXXXXX")
for n in 1 2 3 4 5 6 7; do
  printf 'item=licence\nseats=100\nprice_per_seat=%s\nsupport=standard\n' "$((40 + n))" \
    > "$quotes_dir/quote$n.txt"
done
printf '%s\n' "$quotes_dir"
delgui "$quotes_dir/quote1.txt" "$quotes_dir/quote2.txt"
```

## Walkthrough

1. Choose **+ Panel**. C should appear, empty. In the file manager, select `quote3.txt` to `quote6.txt` together and drop them on C. The four files should fill C, D, E and F in order, adding panels as needed, and the pair strip should offer a tab for each of B to F.
2. With six panels open, look at **+ Panel**. It should be unavailable, with a tooltip saying that all six panels are in use. Press `⌘N` on macOS or `Ctrl+N` on Linux and check that nothing is added.
3. Press `⌘2` to `⌘6`, or `Ctrl+2` to `Ctrl+6`, in turn. Each press should show that panel against A, and the selected tab, the window title and the price in the diff should agree every time. Press `⌘1` or `Ctrl+1`, the baseline's own number. A note over the diff should say that A is the baseline.
4. Select `quote6.txt` and `quote7.txt` together and drop them on F. Nothing should be loaded, and a notice should say that the drop has two files and only one panel slot is available. On macOS, drop `quote7.txt` on the diff area instead of a panel. A notice should say to drop files onto a panel.
5. Copy any text and press `⌘⇧V` or `Ctrl+Shift+V`. No panel should change. A notice should say that all six panels are full and suggest clearing or removing one.
6. Look at **Combine…**. A result needs a panel of its own, so it should be unavailable, with the same tooltip as **+ Panel**: all six panels are in use.
7. Click the letter **D** in D's header. D should become the baseline and the tabs should now be A, B, C, E and F. Click **A** to restore the original baseline.
8. Type `negotiated` on a new line in E's editor. Open E's **⋯** menu and choose **Clear panel**. A confirmation should say that clearing removes text that has not been saved anywhere. Cancel, and check that the typed line is still there.
9. Drop `quote7.txt` on E. On Linux, press `Ctrl+5` first, because a full window replaces the panel on screen. A confirmation should ask whether to replace unsaved panel contents. Cancel. Then choose **⋯ → Remove panel** on E and confirm the removal. Five panels should remain, and the file that was in F should now be in E.
10. Remove panels until two are left. In both remaining menus **Remove panel** should be absent. Close the window and remove `$quotes_dir`.

**Evidence to keep.** Record the wording of each notice and confirmation, and which panel held which file after steps 1 and 9. Note any action that changed a panel without asking when it held typed text.
