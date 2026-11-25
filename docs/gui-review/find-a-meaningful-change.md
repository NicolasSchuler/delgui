# Find a behavior change among formatting edits

Completed on macOS with delgui debug build `0053011`, delta 0.22.0, isolated settings, and a 1240 × 860 content area. The scenario started with **Changes only**, **Exact** whitespace, and hunk headers off. [Scenario walkthrough](../gui-scenarios/find-a-meaningful-change.md)

## Finding

- **Low — Find leaves the active search scope unclear.** The bar says **Find in diff** and reported **No matches** for `retry_delay` in **Changes only**, with the setting visible in both editors above it. **Whole file** found it. Show the active scope beside the search result and point to **Whole file** on a miss in **Changes only**. With the same query entered, verify that switching to **Whole file** exposes the two occurrences without retyping. [Search with Changes only](evidence/find-no-matches.jpg)

## Outcome

The exact comparison showed three changes, and Next and Previous navigated them. The only behavior change was `retry_limit=3` becoming `retry_limit=5`. Under **Whole file**, `retry_delay` showed **1 of 2** for the same setting on both sides, and `retry_` showed **2 of 4** after Next.

With **Changes only** and **Ignore all** whitespace, only the retry limit differed. Correcting B to `3` yielded **No differences** and “Pasted text and Pasted text are identical — 7 lines — ignoring whitespace.” Restoring **Exact** brought back the two spacing differences. [Qualified match](evidence/filtered-identical.jpg)

## Second round, 25 November 2026

Smoke check after the dependency update on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. **Status: first two steps only, as planned; nothing differed from the retest.** With **Show** set to **Changes only**, the counter walked 1 of 3, 2 of 3, 3 of 3 and back. Find for `retry_delay` showed **No matches · Changes only**, and **Search whole file** kept the query and showed **1 of 2 · Whole file** with the matching row in view. The text was typed, because the controller refuses paste chords.
