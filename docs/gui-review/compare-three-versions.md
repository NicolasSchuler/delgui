# Compare three versions

Completed using the native Open picker on macOS with delgui debug build `0053011`, delta 0.22.0, isolated default settings, and a 1240 × 860 content area. The desktop controller could locate the fixture in Finder. Its window-scoped controls left the cross-window drag and drop feedback unverified. [Scenario walkthrough](../gui-scenarios/compare-three-versions.md)

## Finding

- **Medium — Opening a new candidate focuses its editor and leaves the previous comparison selected.** Loading `config_variant.rs` into C focused C's editor while the title, selected tab, and diff still described A → B. C showed `backoff: Duration` in its editor, so someone expecting the new file's changes could read the old comparison and miss that addition. Select the new candidate tab when Open successfully fills an empty candidate panel. Check that opening into C while A → B is active leaves A as baseline and aligns the focused editor, selected tab, title, and rendered diff with C. [C focused while B is selected](evidence/loaded-c-shows-b.jpg)

## Outcome

Selecting B and C explicitly switched the displayed comparison. Both candidates changed the greeting, added a timeout, and added the validation call. Setting B as the baseline with C selected showed `backoff: Duration` as an addition. **Swap** made C the baseline and showed `backoff: Duration` as a removal. Swapping back restored the addition. Removing B returned to two panels, with the original A as baseline and the former C relabeled B. [Swapped C → B comparison](evidence/swapped-candidates.jpg)

The checked-in `config_variant.rs` also contains `// appended by watch test`. The swapped comparison therefore showed two hunks and removed that trailing comment as well as `backoff: Duration`. [Fixture](../../examples/config_variant.rs) · [Both hunks](evidence/swapped-candidates.jpg)

## Second round, 25 November 2026

Rerun after the dependency update on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. **Status: completed with a deviation; step 2 not run.** No issue found in the steps that ran.

Step 2 loads the third file by dragging it from Finder, or through the native Open picker. The background controller can do neither: a drag cannot cross from Finder into delgui, and the picker's file list belongs to a separate system process. **⋯ → Open…** did bring up the picker on rfd 0.18 and **Cancel** returned to an unchanged window. I started delgui with all three example files instead, so the first review's finding about the title and tab after Open was not retested.

With A, B and C loaded, every checkpoint agreed between the baseline badge, the title, the selected tab and the diff. B and C both showed the new greeting, the timeout and the validation call, and only C showed `backoff: Duration`. With C selected, clicking **B** made B the baseline, left C selected, offered A and C as tabs, and showed `backoff: Duration` as an addition. [B to C](evidence/r2-three-b-to-c.jpg) **Swap** made C the baseline with B selected and turned `backoff: Duration` into a removal while each card kept its file and letter; a second **Swap** restored the first state. [C to B](evidence/r2-three-swapped-c-to-b.jpg) Removing B left `config_before.rs` as baseline A and `config_variant.rs` as B with a two-file pair label, and **Remove panel** was absent from the menu. [After removal](evidence/r2-three-after-remove.jpg)
