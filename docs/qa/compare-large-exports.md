# Compare two large exports and recover from a refused file

**Task.** Two overnight job exports should agree on the batch status. Find the discrepancy, try a proposed correction in the panel, and recover when a third export exceeds the file limit.

**Set up.** From a terminal with `delgui` on the path, prepare the files below. Each ordinary export is under 4 MB, the pair exceeds the 1 MB automatic comparison limit, and the third file is 4.1 MB. Keep the printed directory path for the file picker.

```sh
exports_dir=$(mktemp -d)
printf '%s\n' "$exports_dir"
awk 'BEGIN { print "status=pending"; for (i=1; i<=26000; i++) printf "record %05d accepted\n", i }' > "$exports_dir/yesterday.txt"
sed '1s/pending/ready/' "$exports_dir/yesterday.txt" > "$exports_dir/today.txt"
awk 'BEGIN { for (i=0; i<100000; i++) print "0123456789012345678901234567890123456789" }' > "$exports_dir/oversize.txt"
delgui "$exports_dir/yesterday.txt" "$exports_dir/today.txt"
```

## Walkthrough

1. Identify both files and read the initial message before choosing an action. The GUI should explain that the inputs are ready and that large pairs require **Compare**. Choose it and identify the change from `pending` to `ready`.
2. From B's **⋯ → Open…**, select `oversize.txt`. Look for the filename and the size limit in the error. Dismiss it and check whether B still names `today.txt` and contains `status=ready`. Choose **Compare** again to confirm the original pair is usable.
3. In B's editor, change only the first line to `status=approved`. Pause before acting, then decide whether the rendered result can be used. The old comparison should be marked out of date and **Copy diff** should be unavailable until you refresh it.
4. Choose **Compare**. The result should now show `pending` becoming `approved`. Close the window, discard the scratch edit, and run `head -n 1 "$exports_dir/today.txt"` in the same terminal. The file should still contain `status=ready`.

**Evidence to keep.** Record the cues that distinguish waiting for a manual comparison, a refused input, and an out-of-date result. Keep the old and new status values alongside those cues.
