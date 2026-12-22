# Capture three query revisions from another application

**Task.** A teammate sent three versions of a database query. Gather them from a text editor and compare the two proposals against the original without saving individual files.

**Set up.** Put these lines in a scratch document in another application. Prepare `delgui --paste --hotkey` in a terminal, then copy just the original line and execute the prepared command. Copying the command after the query would replace the clipboard contents.

```sql
SELECT COUNT(*) FROM jobs WHERE attempts > 2;
SELECT COUNT(*) FROM jobs WHERE attempts >= 2;
SELECT COUNT(*) FROM jobs WHERE attempts >= 3;
```

## Walkthrough

1. On launch, check that A contains the first query and B is still available. Return to the other application and copy only the second query.
2. With the other application still in front, press `⌘⇧D` on macOS or `Super+Shift+D` on Linux. Look for delgui to come forward, put this query in B, and show the difference against A. The second query includes jobs with exactly two attempts.
3. Copy the third query from the other application and use the global shortcut again. Check that the first two queries remain in place, C contains the new one, and the active pair identifies A and C. For whole-number attempt counts, this version expresses the same threshold as A using different text.
4. Switch back to the A/B comparison. Open B's syntax chip, set the language to `sql`, and compare again. Check the chip and the changed operator. Choose **Detect automatically** to return B to its original detection mode.
5. Close delgui. It should not ask about queries that were only pasted.

**If the global shortcut is unavailable.** Record any registration error in the launch terminal or other application that claimed the key. Switch to delgui and use `⌘⇧V` or `Ctrl+Shift+V` to paste into a fresh panel. Continue with the queries and record separately which capture route worked.

**Evidence to keep.** Record which window had focus before and after capture, which panel received each query, and how you returned to the proposal with the inclusive two-attempt threshold.
