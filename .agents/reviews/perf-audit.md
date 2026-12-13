# Performance Audit (On-Demand)

Run this audit when investigating UI stalls, memory spikes, slow comparisons, or evaluating an optimization proposal. (`delgui` has no ML/tensor pipelines; this checklist targets Rust GUI, parsing, slicing, and subprocess performance.)

## Mandatory Evidence Gate (Stop if Missing)

Do **not** propose low-level micro-optimizations without measured baseline data. Require:
1. Release timing output from `just bench-probes` (`many_hunks_frame_cost`, `editor_frame_cost`, `panel_update_frame_cost`) **or** a `--release` profiler trace (`samply`, macOS Instruments, `cargo flamegraph`).
2. Exact workload parameters: panel byte sizes, line lengths (ordinary vs. single long line), diff density / hunk count, column width, and AccessKit off vs. on.
3. Hot functions or subprocess phases accounting for the measured time or memory.

## Checklist

1. **Algorithmic flow & redundant work first**
   - Eliminate redundant `git diff` / `delta` spawns (check `RenderKey`, `Options::fingerprint()`, debounce, single-flight cancellation, and identical-byte reload short-circuiting).
   - Eliminate repeated O(N) scans on the UI thread (language detection, line counting, AccessKit registration for off-screen chunks).
2. **Core & rendering hot paths**
   - **Subprocesses (`delgui-core/src/process.rs`, `delta.rs`):** pipe buffer/pump contention, timeout scaling (`ProcessLimits::for_input`), patch size vs. context width.
   - **Parsing & merging (`ansi.rs`, `merge.rs`):** per-escape allocations, `memchr` boundary scans, unnecessary copies of `Vec<Line>` / `patch`.
   - **Layout & editing (`render.rs`, `app.rs`):** arithmetic row layout, 192-row viewport chunk shaping/eviction, culled hunk controls, `epaint` paragraph cache invalidation on long lines.
3. **Memory & ownership**
   - Verify multi-MB buffers share `Arc<[Line]>` / `Box<[u8]>` / borrows instead of cloning per frame; verify undo history caps (`UNDO_DEPTH`, `UNDO_BYTES`) and panel size caps hold.
4. **Correctness & fidelity guardrails**
   - Any proposed speedup must preserve exact `delta` ANSI fidelity (`fidelity` tests), exact glyph/cursor/wrap positioning (see the rejected long-line prototype in [docs/coverage-and-performance-plan.md](../../docs/coverage-and-performance-plan.md#long-line-prototype)), AccessKit navigation, and `just check`.

## Output Format

Report ranked opportunities (`Hot Path | Baseline Measurement | Bottleneck | Proposed Algorithmic/Code Change | Required Verification Probes & Invariants`). Separate component timings from end-to-end timings.
