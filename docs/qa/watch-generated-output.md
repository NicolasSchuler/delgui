# Watch generated output while it is rebuilt

**Task.** A script regenerates a report every time you change its input. Keep the expected report beside the generated one and let delgui re-compare on every rebuild. Check that it settles on the final state after a burst of writes and tells you plainly when the file disappears.

**Set up.** Create the expected and generated reports and start with both followed. Keep the terminal open for the commands in the walkthrough.

```sh
watch_dir=$(mktemp -d "${TMPDIR:-/tmp}/delgui-watch.XXXXXX")
report() { printf 'total=%s\nfailed=%s\nstatus=%s\n' "$1" "$2" "$3"; }
report 120 0 green > "$watch_dir/expected.txt"
report 120 3 red > "$watch_dir/actual.txt"
delgui --watch "$watch_dir/expected.txt" "$watch_dir/actual.txt" &
```

## Walkthrough

1. Both panel headers should say **following**. The diff should show `failed` and `status` as changed.
2. Rewrite the generated report in place, as a script would: `report 120 1 amber > "$watch_dir/actual.txt"`. Without touching the window, B and the diff should show one failure and `amber`.
3. Write five versions in quick succession.

   ```sh
   for n in 9 8 7 6 5; do report 120 "$n" red > "$watch_dir/actual.txt"; done
   ```

   When the window settles, B should show `failed=5`. It should not be left showing an earlier version or an empty panel.
4. Change the expected side: `report 125 0 green > "$watch_dir/expected.txt"`. A is followed too, so the diff should now also show `total` as changed.
5. Delete the generated report with `rm "$watch_dir/actual.txt"`. B should keep its last content, its header should say **reload failed**, and a message should explain that the previous snapshot is still shown. The diff should be marked as out of date with a reload failure, and **Copy diff** should be unavailable.
6. Generate it again: `report 125 0 green > "$watch_dir/actual.txt"`. B should pick up the new file by itself and return to **following**, and the window should report that the two reports are identical.
7. Type `# note to self` at the end of B. B's header should say **edited** and **follow paused**. Rewrite the file with `report 125 2 red > "$watch_dir/actual.txt"`. B should keep your typed line, and its header should add **changed on disk**. Press `⌘Enter` on macOS or `Ctrl+Enter` on Linux. Compare should keep the edit rather than re-read B from disk, because an edited panel's text is what gets compared.
8. Choose B's **⋯ → Discard my edits** and confirm. B should show two failures and return to **following**.
9. Turn off **Follow changes on disk** in both panel menus. Rewrite the generated report once more with `report 125 0 green > "$watch_dir/actual.txt"`. Nothing should change by itself. Press the Compare chord. Both files are re-read, and the window should report an identical pair.
10. Turn following back on for B, then remove the whole directory with `rm -r "$watch_dir"`. Without touching the window, within about two seconds, B's header should say **reload failed** instead of **following**, and an error should say that `actual.txt` and its folder are gone, so it is no longer followed, and that the last readable version is still shown. As in step 5, the diff should be marked as out of date and **Copy diff** should be unavailable, while B's last content stays readable. Close the window.

**Evidence to keep.** Record the header text of both panels after each step and how long the window took to settle in step 3. Note any moment when the diff showed content that was neither the latest readable file nor clearly marked as stale.
