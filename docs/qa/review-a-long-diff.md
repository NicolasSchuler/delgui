# Review a long diff with hundreds of changes

**Task.** A job log from last night has 9,000 lines. Find out how many entries changed status and locate the one entry that moved to a different region. The window should stay responsive from the first scroll to the last edit.

**Set up.** Generate the two logs. Together they are about 830 KB, below the 1 MB limit for automatic comparison, and they differ in 900 separate places.

```sh
long_dir=$(mktemp -d "${TMPDIR:-/tmp}/delgui-long.XXXXXX")
awk 'BEGIN { for (i = 1; i <= 9000; i++) printf "entry %05d status=ok region=eu-west shard=%02d\n", i, i % 16 }' \
  > "$long_dir/old.log"
awk '{ if (NR % 10 == 0) sub(/status=ok/, "status=retry"); if (NR == 6000) sub(/region=eu-west/, "region=ap-south"); print }' \
  "$long_dir/old.log" > "$long_dir/new.log"
delgui "$long_dir/old.log" "$long_dir/new.log"
```

In **Settings → differences**, start with **Some context**, **Exact** whitespace and every ignore off.

## Walkthrough

1. Wait for the first render, which should arrive without pressing **Compare**. The difference counter should report 900 differences.
2. Drag the scrollbar from top to bottom in one motion, then scroll back with the wheel or trackpad. Rows should be filled in as fast as you scroll, with no region left blank once you stop. The last line number should be 9000.
3. Hold `⌘⌥↓` on macOS or `Ctrl+Alt+Down` on Linux for a few seconds. The counter should climb steadily and the view should keep up. Release the keys and check that the highlighted difference and the counter agree.
4. Open Find with `⌘F` or `Ctrl+F` and search for `ap-south`. There should be exactly one match, on entry 06000, and the view should jump to it. Search for `status=retry`. The count should be 900.
5. Set **Show** to **Whole file**. The diff should now contain all 9,000 lines, and the `ap-south` search should still find one match. Git reports the whole file as one block, so the counter should say `1 of 1` with **900 differences in 1 block** beside it, and **Previous difference** and **Next difference** should be unavailable, with a tooltip saying why. Return to **Some context**.
6. Select text across several screens: press on a changed line, drag past the bottom edge so that the view scrolls, and release a few hundred lines later. Copy with `⌘C` or `Ctrl+C` and paste into a scratch note. The pasted text should run without gaps from the first selected line to the last. **Observe.** Record whether dragging past the edge scrolled the view, and how you extended the selection if it did not.
7. Click into B's editor and change `entry 00001` to `entry 0000X` on its first line. Typing should stay fluent. Shortly after you stop, the diff should be marked as re-rendering and then show 901 differences.
8. Drag the window narrower, then wider. After a brief pause the diff should be laid out again for the new width, with no line losing its last character at the right edge.
9. Choose **Combine…** and start the result from A. Each difference should carry its own take control, appearing as you scroll. Scroll to the middle of the diff and take five differences in a row with **Use B's version**, waiting for the refresh after each. After every take the neighbouring differences should stay where they were on screen instead of jumping, so the next one is where you expect it. Close the window, choose **Discard and quit**, and remove `$long_dir`.

**Evidence to keep.** Record the counts from steps 1, 4, 5 and 7, and how long the first render and the re-render in step 7 took by your own estimate. Note every moment the window stopped responding to input, with what you had just done.
