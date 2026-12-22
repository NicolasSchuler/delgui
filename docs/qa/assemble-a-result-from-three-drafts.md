# Assemble one announcement from three drafts

**Task.** Two colleagues each edited your draft announcement. Build the final text from their versions, try the result panel in each position, and find out what protects the drafts and the saved file while you work.

**Set up.** Create the three drafts and open them together.

```sh
drafts_dir=$(mktemp -d "${TMPDIR:-/tmp}/delgui-drafts.XXXXXX")
mkdir "$drafts_dir/locked"
cat > "$drafts_dir/base.md" <<'EOF'
# Maintenance window
The service will be offline on Saturday.
All regions are affected.
Work starts at 22:00.
We expect two hours of downtime.
Contact the helpdesk with questions.
EOF
sed -e 's/on Saturday/on Saturday 5 December/' -e 's/two hours/ninety minutes/' \
  "$drafts_dir/base.md" > "$drafts_dir/alex.md"
sed -e 's/22:00/23:00 CET/' -e 's/the helpdesk/ops@example.invalid/' \
  "$drafts_dir/base.md" > "$drafts_dir/sam.md"
chmod a-w "$drafts_dir/locked"
delgui "$drafts_dir/base.md" "$drafts_dir/alex.md" "$drafts_dir/sam.md"
```

## Walkthrough

1. Open **Combine…**. The menu should offer each draft by letter and file name, and **Start empty**. Choose A, `base.md`. A result band should appear along the bottom, marked **not saved**, and the strip should say **2 changes from B**.
2. With B shown, take the date with **Use B's version**. Switch to C's tab. C never had the date, so the button above the first difference should read **Restore A's text**, and the strip **2 changes from C · 1 where C kept A's text**. Leave that one. Move to the start time with `⌘⌥↓` on macOS or `Ctrl+Alt+Down` on Linux. Its line should be marked in the result and in C. Take it with `⌘⇧Enter` or `Ctrl+Shift+Enter`. The result should now carry the date from B and the start time from C.
3. Click an empty part of the toolbar so that no text field has focus. Press `⌘Z` or `Ctrl+Z`. The start time should return to `22:00` and its difference should reappear. Press `⌘⇧Z` or `Ctrl+Shift+Z` and check that it is taken again.
4. Type `Thank you for your patience.` as a new last line in the result. Then look at **Undo**. A hand edit clears the take history, so **Undo** should be unavailable and the earlier takes should stay in place. Its tooltip should say that editing the result cleared the take history.
5. Open the result's **⋯** menu and set **place** to **Right**. The result should become a full-height column on the right, with the diff narrower beside it. Try **Left**. Then narrow the window below about 760 points. The result should move to the bottom by itself, and return to the side when you widen the window again. Finish with **Bottom**.
6. Choose **Stop building**. The take controls should disappear and the result text should stay. Choose **Back to the result** and check that the controls return.
7. Press `⌘S` or `Ctrl+S`. The dialog should open in the drafts folder and suggest a name ending in `.merged.md`. Choose `alex.md` instead, accepting the system's overwrite question. delgui should refuse, saying the file is open in panel B and asking for another name. Verify with `head -n 2 "$drafts_dir/alex.md"` that the draft is untouched.
8. Save again as `final.md`. The band should name the file and say **saved**. Change one character in the result: the state should become **unsaved changes**. Press the save chord: it should save without asking where.
9. Change the saved file behind delgui's back with `printf 'edited elsewhere\n' >> "$drafts_dir/final.md"`. The band should report that the saved file is missing or changed. Change one more character and save. delgui should refuse to overwrite, say the file changed outside delgui, and point to **Save as…**. Use **⋯ → Save as…**, choose `final.md` again and confirm. The save should now go through.
10. Use **⋯ → Save as…** once more and try to save into the `locked` folder. An error should name the path and say it could not be written. **Observe.** Record whether the system's dialog let you choose that folder at all.
11. Choose **Copy** and paste into a scratch note. It should be the complete result.
12. Open **⋯** and choose **Start empty** under *start over from*. If the result holds anything unsaved, a confirmation should say that starting over replaces the result and clears its take history. Confirm. The result should be empty and the whole candidate should be offered as one difference.
13. Open **⋯** and choose **Remove the result panel**, confirming if asked. The window should return to the plain comparison of the drafts. Close it, then run `chmod u+w "$drafts_dir/locked"` and remove `$drafts_dir`.

**Evidence to keep.** Keep `final.md` after step 9 and both refusal messages. Capture the result at the bottom and at the side. Note any step where you were unsure whether the result on screen matched the file on disk.
