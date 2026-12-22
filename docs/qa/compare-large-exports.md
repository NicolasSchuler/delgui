# Compare two large exports and recover from a refused file

**Task.** Two overnight job exports should agree on the batch status. Find the discrepancy, try a proposed correction in the panel, recover when a third export exceeds the file limit, and edit a pair that takes long to compare.

**Set up.** From a terminal with `delgui` on the path, prepare the files below. Each ordinary export is under 4 MB, every pair exceeds the 1 MB up to which delgui always compares by itself, and `oversize.txt` is 4.1 MB. In `refused.txt` nearly every line is different. Keep the printed directory path for the file picker.

```sh
exports_dir=$(mktemp -d)
printf '%s\n' "$exports_dir"
awk 'BEGIN { print "status=pending"; for (i=1; i<=50000; i++) printf "record %05d accepted\n", i }' > "$exports_dir/yesterday.txt"
sed '1s/pending/ready/' "$exports_dir/yesterday.txt" > "$exports_dir/today.txt"
sed 's/accepted/refused, and it will be sent again with the next export/' "$exports_dir/yesterday.txt" > "$exports_dir/refused.txt"
awk 'BEGIN { for (i=0; i<100000; i++) print "0123456789012345678901234567890123456789" }' > "$exports_dir/oversize.txt"
delgui "$exports_dir/yesterday.txt" "$exports_dir/today.txt"
```

## Walkthrough

1. Identify both files and read the initial message before choosing an action. The GUI should explain that the inputs are ready and that large pairs require **Compare**. Choose it and identify the change from `pending` to `ready`.
2. From B's **⋯ → Open…**, select `oversize.txt`. Look for the filename and the size limit in the error. Dismiss it and check whether B still names `today.txt` and contains `status=ready`. Choose **Compare** again to confirm the original pair is usable.
3. In B's editor, change only the first line to `status=approved`, then pause. Comparing these two was quick, so the window should now do it again by itself and show `pending` becoming `approved`. Run `head -n 1 "$exports_dir/today.txt"` in a second terminal. The file should still contain `status=ready`.
4. From B's **⋯ → Open…**, select `refused.txt` and let it replace the scratch edit. The window has not compared these two yet, so it should ask for **Compare** again. Choose it. This should take noticeably longer.
5. Change the first line of B and pause before acting, then decide whether the rendered result can be used. The old comparison should be marked out of date and **Copy diff** should be unavailable until you choose **Compare**. Close the window and discard the scratch edit.

**Evidence to keep.** Record the cues that distinguish waiting for a manual comparison, a refused input, and an out-of-date result. Keep the old and new status values alongside those cues.
