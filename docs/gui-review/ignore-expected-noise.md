# Ignore the noise a generator adds

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. [Scenario walkthrough](../gui-scenarios/ignore-expected-noise.md)

**Status: completed with a deviation.** No state had an ignore in force without saying so. One issue, already reported in another scenario, showed up again at the end.

## Outcome

| Step | Count and wording beside it | Diff |
| --- | --- | --- |
| 1, **Changes only**, nothing ignored | "1 of 1" | every line of Monday's dump marked as changed |
| 2, + **Ignore Windows line endings** | "1 of 3 · ignoring line endings" | timestamp and build together, the extra blank line, the limit |
| 3, + **Ignore blank lines** | "1 of 2 · ignoring blank lines, line endings" | timestamp and build, the limit |
| 4, + pattern `^(# generated\|build=)`, applied on Tab | "1 of 1 · ignoring blank lines, line endings, matching lines" | `limit=20` becoming `limit=25` |

Step 5, the pattern `[`: a banner read "git diff exited with status 129." followed by Git's own message, here in the system's language ("Fehler: ungültiger regulärer Ausdruck für -I gegeben: '['"). The previous diff stayed, with "Render failed — ⌘Enter to retry" on it and **Copy diff** disabled. Restoring the pattern brought the single difference back and the banner cleared by itself.

Step 6, the clipboard after **Copy diff**:

```text
--- A (baseline) · monday.conf
+++ B (candidate) · tuesday.conf
@@ -6 +7 @@ mode=active
-limit=20
+limit=25
```

The added line ends in a carriage return in the copied text, which is what the file holds.

Step 7: "No differences. monday.conf and tuesday.conf are identical — 7 lines — ignoring blank lines, line endings, matching lines."

Step 8: with a result started from A the strip read "2 differences from B", and the timestamp, build number and blank line were offered as takes. Settings kept the three options ticked and added "While a result is being built these are off: a take copies a difference's lines exactly, so nothing may be left out of one." Removing the result asked for confirmation because the result had not been saved, and the identical-pair sentence came back with its note.

## Finding seen again

After the result panel was removed, B (`tuesday.conf`) was the baseline and the title read "tuesday.conf vs monday.conf". Before **Combine…** the baseline was A. This is the first finding in [assemble-a-result-from-three-drafts](assemble-a-result-from-three-drafts.md), here with two panels.

The banner in step 5 does not say which setting to look at. Git's message mentions `-I`, which will mean something only to someone who knows the flag. Adding "Check **Ignore lines matching** in Settings" would close the gap.

## Deviation

For step 7 the controller cannot change two characters in place, so I retyped the whole of B with `limit=20`. That also turned B's line endings into plain newlines, so in step 8 the takeable differences were the timestamp, build number and blank line, without the line endings.
