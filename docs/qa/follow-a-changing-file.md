# Follow a changing file

You are reviewing a configuration file while a teammate or generator saves new versions. Keep an approved copy as the baseline, try a change of your own in delgui, and get back to a trustworthy comparison if the file becomes unreadable.

## Setup

From the repository root, run `delgui` with no arguments. Keep a second shell in the repository root for the commands below. Use the same second shell throughout so `$scratch` stays defined.

```sh
scratch=$(mktemp -d "${TMPDIR:-/tmp}/delgui-follow.XXXXXX")
cp examples/config_before.rs "$scratch/baseline.rs"
cp examples/config_before.rs "$scratch/live.rs"
printf '%s\n' "$scratch"
```

## Walkthrough

1. In panel A, choose **⋯ → Open…** and select the scratch `baseline.rs`. In B, open `live.rs` the same way. Check that A is the baseline, the pair names the right files, and delgui reports that they are identical. Enable **⋯ → Follow changes on disk** on B only. Check that the option stays checked when you reopen the menu, then dismiss the menu before saving.
2. Simulate an editor that saves by replacing a file. Run these commands, then wait for the watcher and diff to settle before proceeding.

   ```sh
   sed 's/"hi"/"first external save"/' "$scratch/baseline.rs" > "$scratch/live.next"
   mv "$scratch/live.next" "$scratch/live.rs"
   ```

   B and the candidate side of the diff should show `first external save` automatically. A should still show `hi`.
3. In B's text field, replace `first external save` with `local draft`. Check that the diff uses the draft and B shows **edited** and **follow paused**. Save a new version to the same scratch file in the terminal, then return to delgui and allow the watch event to settle.

   ```sh
   sed 's/"hi"/"second external save"/' "$scratch/baseline.rs" > "$scratch/live.next"
   mv "$scratch/live.next" "$scratch/live.rs"
   sed -n '/let greeting/p' "$scratch/live.rs"
   ```

   The shell should show `second external save`. B and its diff should still show `local draft`.
4. Choose B's **⋯ → Reload from disk**. Check that the confirmation identifies B and explains that reloading replaces the edits. Choose **Cancel** and verify the draft is still present. Then choose **⋯ → Discard my edits → Discard and reload**. B and its diff should now show `second external save`, the edited and paused indicators should clear, and the follow option should still be checked.
5. Simulate a bad external save by replacing `live.rs` with invalid UTF-8. Wait for the automatic reload attempt.

   ```sh
   printf '\377\376' > "$scratch/live.next"
   mv "$scratch/live.next" "$scratch/live.rs"
   ```

   B should retain the last readable snapshot and show **reload failed**. A message above the diff should explain what happened and offer **Reload from disk**. Check that the diff is marked **Out of date** and still follows **Side by side**.
6. Uncheck **Follow changes on disk** on B so you can exercise manual recovery. Restore a readable file and choose **Reload from disk** beside the message, or in B's **⋯** menu.

   ```sh
   sed 's/"hi"/"recovered on disk"/' "$scratch/baseline.rs" > "$scratch/live.next"
   mv "$scratch/live.next" "$scratch/live.rs"
   ```

   B and its diff should show `recovered on disk`, with the message and the failed and stale indicators cleared. Close the window and remove the scratch directory when finished.

## Success and evidence

The diff follows successful saves, preserves the draft until you confirm discarding it, and gives you an identifiable last readable snapshot and a working retry after a bad save. Capture the first automatic update, the draft alongside the shell's second-save line, and the failure and recovered states. Record whether you could tell which version the diff represented at each checkpoint.
