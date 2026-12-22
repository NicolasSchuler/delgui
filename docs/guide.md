[← Documentation](README.md) · [Install delgui](install.md)

# Compare two versions

A teammate proposes two changes. You want the longer timeout and the original retry limit.

## Paste both versions

Run `delgui` from your terminal. Paste the first block into **A** and the second into **B**.

**A** · Current settings

```text
timeout_seconds=30
endpoint=internal
retries=2
log_level=info
```

**B** · Proposed settings

```text
timeout_seconds=45
endpoint=internal
retries=5
log_level=info
```

The diff appears as soon as both panels hold text. The timeout increases from 30 to 45 seconds and
the retry limit from 2 to 5. The differences are close together, so the counter reads **1 of 1** and
**2 differences in 1 block**.

## Keep only the longer timeout

1. Click **Combine…** and choose **A · Pasted text** as your starting point. Each change now
   has its own **Use B's version** button.
2. Click the button above `timeout_seconds`.
3. Check the result. It should contain `timeout_seconds=45` and `retries=2`.

> **One difference left?** That’s expected. The result still differs from B because you kept
> A’s retry limit. You can finish with a difference still on screen.

<a href="images/tutorial-light.png" title="Open the screenshot at full size"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/tutorial.png">
  <img src="images/tutorial-light.png" alt="The result has a 45-second timeout and two retries. Only the difference between two and five retries remains above it.">
</picture></a>

In the **result** panel, choose **Copy** for the clipboard or **Save…** to create a new file.
**Copy diff** would copy the remaining difference instead.

## A five-minute tour

To try the same controls on files, [open the two example Rust files](comparing.md#try-the-example-files).
You’ll see how to step through four differences, find a name and swap the two sides.

## Where next?

<!-- Point old guide bookmarks at the corresponding chapter links. -->
- <a name="panels-and-the-baseline"></a><a name="the-baseline-and-comparisons"></a><a name="adding-loading-and-removing-panels"></a>[Open more files and choose a baseline](comparing.md#panels-and-the-baseline)
- <a name="reading-the-diff"></a><a name="moving-between-differences"></a><a name="when-the-diff-is-out-of-date"></a>[Read a diff](comparing.md#reading-the-diff) · <a name="finding-text"></a>[Find text](comparing.md#finding-text) · <a name="copying-the-diff"></a>[Copy a diff](comparing.md#copying-the-diff)
- <a name="ignoring-noise"></a>[Ignore noise](comparing.md#ignoring-noise) · <a name="following-a-file-as-it-changes"></a>[Follow a file on disk](watching.md)
- <a name="building-a-result"></a><a name="undo-and-redo"></a><a name="saving-and-placing-the-result"></a>[Undo, edit and save a result](combining.md)
- <a name="capturing-from-other-apps"></a>[Capture text from other apps](clipboard.md)
- <a name="the-language-chip"></a><a name="matching-your-terminal"></a>[Choose a language or theme](appearance.md) · <a name="what-delgui-writes-to-disk"></a>[See what gets saved](privacy.md)
