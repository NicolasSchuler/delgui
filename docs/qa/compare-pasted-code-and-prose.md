# Compare pasted code, then pasted prose

**Task.** You paste snippets from a browser and a chat window, where nothing has a filename. Check that code is highlighted as the right language, that ordinary prose is left plain, and that you can correct the guess when it is wrong.

**Set up.** Start `delgui` without arguments from the repository root, in a window wide enough for side-by-side view. Keep these two Python snippets ready to copy.

Older snippet, for A:

```python
import json

def load(path):
    with open(path) as handle:
        data = json.load(handle)
    print("loaded", len(data))
    return data or None
```

Newer snippet, for B:

```python
import json

def load(path):
    with open(path) as handle:
        data = json.load(handle)
    print("loaded", len(data), "records")
    return data or None
```

## Walkthrough

1. Paste the older snippet into A and the newer one into B. A small chip in each panel's header should read `py`. Hover a chip: the tooltip should say the language was sniffed from the content and that you can click to set it yourself. In the diff, Python keywords and strings should be coloured, and the added `, "records"` should be the only marked change.
2. Replace both panels with prose. Select all in A and paste the contents of `examples/motivation_draft1.txt`, then do the same in B with `examples/motivation_draft2.txt`. Both chips should read `prose`. The diff should show the changed words with no syntax colouring on the surrounding text.
3. Click B's chip, type `md` into the field, and close the menu. The chip should read `md`. Record whether the rendering changes. Reopen the chip and choose **Detect automatically**. The chip should return to `prose`.
4. Replace A with `{"retries": 3, "mode": "safe"}` and B with `{"retries": 5, "mode": "safe"}`. Both chips should read `json`, and only the digit should be marked as changed.
5. Replace A with a script that begins with `#!/bin/sh` on its first line and `echo one` on its second, and B with the same script saying `echo two`. Both chips should read `sh`.
6. Use B's **⋯ → Open…** to load `examples/config_after.rs`, confirming the replacement if asked. B's chip should read `rs`, and its tooltip should now say the language comes from the file's name. Paste the contents of `examples/config_before.rs` into A, whose chip should also read `rs`, this time sniffed. The diff should be highlighted as Rust.
7. Click B's chip and type `txt`. The menu says that the language was taken from the file's name. The Rust colouring should disappear. Choose **Detect automatically** and check that it returns.
8. Choose **Swap** in the pair strip. The same two inputs should now read in the other direction, still highlighted as Rust. Close the window. It should ask only if you typed or edited something in a panel.

**Evidence to keep.** Record the chip text after each paste and capture one highlighted and one prose comparison. Note any paste where the chip named a language you would not have chosen, with the pasted text.
