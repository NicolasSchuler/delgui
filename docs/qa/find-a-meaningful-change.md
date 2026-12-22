# Find a behavior change among formatting edits

**Task.** A colleague says a deployment configuration was only reformatted. Decide whether a setting would actually change, then show which differences remain once you correct it.

**Set up.** Open `delgui` with two empty panels. Paste the first block into A and the second into B. Note any original preferences to restore afterward. In **Settings → differences**, start with **Differences only**, **Exact** whitespace, the ignore checkboxes off, and an empty **Ignore lines matching** field. Under **delta**, turn off **Hunk headers** so that Find searches just the rendered lines of the configuration.

A, deployed configuration:

```text
service=mail
route=primary
retry_limit=3
queue=outbox
retry_delay=10
region=west
notify=owner
```

B, proposed configuration:

```text
service = mail
route=primary
retry_limit=5
queue=outbox
retry_delay=10
region=west
notify = owner
```

## Walkthrough

1. The diff should already be there. Use **Next difference** and **Previous difference** to walk all three differences. Identify the old and new retry limit and the two lines where only spacing changed.
2. Open Find with `⌘F` on macOS or `Ctrl+F` on Linux. Search for `retry_delay`. Expect **No matches** because the unchanged delay is outside the rendered changes. Switch **Show** to **Whole file** and repeat the search. The delay should now be findable. Search for `retry_` and use the find bar's **Next** and **Previous** to visit the limit and the delay. Press Escape to return to the comparison.
3. Restore **Differences only**, then set **Whitespace** to **Ignore all**. Expect one difference, `retry_limit=3` becoming `retry_limit=5`. Look next to the difference count for the explanation of what is being ignored.
4. In B, change the limit back to `3` and pause. Read the identical-pair message, including its whitespace qualification. Switch to **Exact**. The two spacing changes should reappear while the retry limit stays at 3 in both inputs.
5. Restore the settings recorded at setup. Close the window and discard the scratch buffers.

**Evidence to keep.** Record the settings and difference counts before filtering, after filtering, and after correcting the limit. Capture the wording that would let a colleague distinguish an exact match from a match under the whitespace rule.
