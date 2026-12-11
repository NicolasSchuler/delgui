# Compare three versions

You are reviewing two candidate changes to a Rust configuration. Compare each one against what shipped, then check which change distinguishes the candidates and what it would look like to revert it.

## Setup

From the repository root, start `delgui examples/config_before.rs examples/config_after.rs` with Git and delta on `PATH`. Open the repository's `examples` folder in the desktop file manager. The bundled inputs can be used directly for this comparison. Use a window wide enough to see all three panel headers and the comparison tabs.

## Walkthrough

1. Verify that A names `config_before.rs` and is the baseline, and that the pair strip points to B, `config_after.rs`. In the diff, confirm that B changes the greeting from `hi` to `hello`, introduces `timeout: Duration`, and adds `cfg.validate()?`.
2. Click **+ Panel**. Drag `config_variant.rs` from the file manager, pause over C to identify the drop target, and release. Check that C names the variant, A is still the baseline, and the pair strip now offers a tab for each of B and C.
3. Select B, then C, then B again. Both comparisons should show the new greeting and timeout. Only C's comparison should show `backoff: Duration` as an addition. Check the selected tab and the diff together after each switch.
4. Select C again, then click the letter **B** in B's panel header to make B the baseline. C should remain selected, and the available tabs should now be A and C. The diff should show `backoff: Duration` as an addition. The greeting, timeout, and validation call should register as unchanged between these candidates.
5. Click **Swap** in the pair strip. The comparison should now read from C to B, the same two files in reverse. `backoff: Duration` should read as a removal, and the editor cards should still hold the same files under the same letters. Click **Swap** again and verify that B is the baseline, C is selected, and `backoff: Duration` reads as an addition again.
6. On the current baseline B, choose **⋯ → Remove panel**. Check that `config_before.rs` in A becomes the baseline and `config_variant.rs` moves from C to B. The candidate tabs should give way to a two-file pair label, and the new comparison should again show the greeting and validation changes as well as the addition of `backoff: Duration`. In either remaining panel, check that **Remove panel** is absent from the menu.

## Success and evidence

At each checkpoint, the baseline label, selected comparison, and displayed changes agree. Capture the B-to-C comparison, its swapped direction, and the two-panel state after removal. Include the filenames and the `backoff` line in those captures so someone else can confirm the direction and content without repeating the run.
