[← Documentation](README.md) · [Compare files](comparing.md)

# Follow a file on disk

Keep a comparison open while you edit in another app. Each time you save, delgui reloads
the file and updates the diff. This also works with editors that replace a file on save.

## Follow one file or both

For a fixed starting point, open both files and turn on **⋯ → Follow changes on disk**
only in the panel you’re editing elsewhere. To follow every file you open from the
terminal, run the following command.

```sh
delgui --watch before.rs after.rs
```

Save `after.rs` in your editor. Its panel should update, and its header shows
**following** while it watches the file. A file that is written to all the time, such as a
log, is reloaded about once a second.
If the two inputs total more than [1 MB](reference.md#limits), click **Compare** once.
The diff then follows the file too, unless comparing takes longer than half a second.

## Why did following stop?

| Panel header | What to do |
| --- | --- |
| **following** | Keep editing the file in your other app. delgui picks up each save. |
| **follow paused** | You edited the panel. Keep your changes there, or undo them to return to the file’s contents. |
| **changed on disk** | The file changed while your panel had edits. Copy anything you want to keep, then choose **⋯ → Discard my edits** to load the file. |
| **reload failed** | The previous text remains visible and the diff is out of date. The message above the diff says why. Check that the file exists and is readable, then choose **Reload from disk** beside the message. |

An edit inside delgui stays in the panel. To write selected changes to a new file,
[build and save a result](combining.md).

Turn off **Follow changes on disk** in the same menu to stop watching.
The next time you open delgui, choose it again or pass `--watch`.

---

[Compare three drafts](comparing.md#the-baseline-and-comparisons) ·
[Comparison limits](reference.md#limits)
