# Compare text that must not be written anywhere

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. [Scenario walkthrough](../gui-scenarios/compare-confidential-text.md)

**Status: completed with a deviation.** No issue found. The marker never left the window except through **Copy diff**.

## Outcome

| Step | Check | Result |
| --- | --- | --- |
| 1 | Token and scope shown as changed | Yes, paired on rows 2 and 3 with `old`/`new` and `,write` highlighted. |
| 2 | `ps -axww -o args \| grep -c '[C]ANARY-7f3a91'` with the diff on screen | `0` |
| 2 | `find "$TMPDIR" /tmp -newer "$profile/started" … grep -l` | printed nothing |
| 3 | `grep -rl 'CANARY-7f3a91' "$profile"` after changing **Diff size** to 13.5 pt, searching for `CANARY` and waiting 42 s | printed nothing; `app.ron` had been rewritten with `mono_pt:13.5` and no panel or find text |
| 4 | Clipboard after **Copy diff** | the labelled patch with both token lines, then `cleared` after overwriting it |
| 6 | Close, **Discard and quit**, `grep -rl … "$profile"` and the `find` from step 2 | both printed nothing; exit status 0 |
| 7 | Relaunch in the same profile | both panels empty, no find query, **Diff size** still 13.5 pt |

The close prompt named all three panels ("A · Pasted text, B · Pasted text, C · Result") and put keyboard focus on **Keep working**.

Two things to know when reading the table. The preferences file was only rewritten once the window drew a frame again; while it sat untouched in the background for 42 s it kept its old contents, so I sent a scroll event and checked the file after that. And with the find bar requested on an empty window, delgui answered "There is no rendered diff to search yet." instead of opening it.

## Deviations

- The two versions were typed into the panels. The background controller refuses paste chords, so nothing here covers what a paste leaves behind.
- Step 5 was run up to the Save dialog and then cancelled. For a result built from pasted text the dialog opened in the real Documents folder with `result.txt` suggested, and the controller cannot navigate a system file dialog to `$profile/out`. So `out/` stayed empty and step 6 listed no file at all. The property step 5 asks about, no partial file left beside a saved result, was seen in [combine-and-save](combine-and-save.md): the folder held exactly the two inputs and `rollout.conf`.
- The token and scope lines are adjacent, so in the result view they are one difference with one **Use B's version** button. "Take the token difference" took both lines.
