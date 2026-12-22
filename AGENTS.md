# AGENTS.md

`delgui` is a Rust desktop GUI (`egui`/`eframe`) for the **real `delta` binary** (`>= 0.18`) and `git` (`>= 2.42`). Both are hard runtime dependencies — never add a substitute diff renderer.

## Read on Demand

- [ARCHITECTURE.md](ARCHITECTURE.md) — module boundaries, allowed dependencies, axes of change, and core invariants.
- [docs/design-constraints.md](docs/design-constraints.md) — load-bearing `/dev/fd` pipe, `delta`, layout, watch, merge/Git, and macOS Quit constraints. Read before editing any of those paths.
- [docs/research.md](docs/research.md) — measurements backing non-obvious decisions.
- [CONTRIBUTING.md](CONTRIBUTING.md) — focused tests, screenshot regeneration (`scripts/showcase.sh`), and deliberately pinned dependencies.

## Repo Non-Negotiables & Commands

- **Do not run `cargo fmt`.** The tree is hand-formatted in a compact style with no `rustfmt.toml`; match surrounding layout by hand.
- **Do not hand-edit generated files.** Update `docs/reference.md` by editing `crates/delgui/src/docs.rs` and running `just bless-docs`; update `.github/workflows/release.yml` via `dist-workspace.toml` and `dist generate`.
- **Subagents & worktrees:** Never share `CARGO_TARGET_DIR` across concurrent subagents/worktrees (`rust-lang/cargo#17312`). Create/seed isolated worktrees with `scripts/worktree-seed.sh` and `source scripts/agent-env.sh`. Remove worktrees when done.
- **Key commands:**
  - `just check` — single pre-finish verification gate (strict Clippy, `cargo doc -D warnings`, binary build, `cargo-nextest`, doctests, offline `lychee` link check).
  - `just check-fast` — inner-loop Clippy + nextest.
  - `just bless-docs` — regenerate `docs/reference.md`.
  - `just deps` — unused deps (`cargo-machete`), advisories/licenses/sources (`cargo-deny`), and outdated root deps.
  - `just clippy-pedantic` — opt-in pedantic audit (not part of `just check`).
  - `cargo run -- examples/config_before.rs examples/config_after.rs` — manual smoke test.

## Interface-First Design Gate

Before editing code for changes touching multiple modules, public `delgui-core` APIs, `app/*` contracts, or new capabilities, write a **≤15-line proposal** stating:
1. Affected modules and dependency direction (must obey [ARCHITECTURE.md](ARCHITECTURE.md)).
2. Exact new or changed signatures and types.
3. How a second variant plugs in later (if on a declared axis of change).
4. Key behavioral tests to add or update.

## Architectural Triggers

- **Branching:** Extract a `trait` (open extension seam) or closed `enum` (bounded internal variants) on the 3rd `if/else if` or `match` dispatch switching on a mode, backend, or strategy.
- **Boundary:** Keep `delgui-core` free of GUI (`egui`/`eframe`), `serde`, and CLI dependencies. Keep its pure domain modules (`ansi`, `merge`, `markers`, `language`, `fit`) free of subprocess, filesystem, or OS I/O; wire I/O and UI adapters at the composition root (`main.rs`, `app.rs`, `process.rs`).
- **Data clumps:** Group 3+ recurring co-traveling parameters into a cohesive domain struct.
- **Visibility:** Default to private, then `pub(super)` / `pub(crate)`; expose `pub` only on `delgui-core`'s documented API or intentional crate boundaries.
- **Anti-bloat:** Do not introduce speculative traits, wrappers, or abstractions outside the extension axes declared in [ARCHITECTURE.md](ARCHITECTURE.md).

## Rust Data-Type & Ownership Conventions

- Use newtypes for domain IDs, units, and handles (e.g., `DocumentId(u64)`, `Cancel`).
- Use closed `enum`s with exhaustive `match` (avoid catch-all `_` on owned enums) for bounded internal variants; reserve `trait`s for true extension seams.
- Use structured error enums (`DeltaError`, `HunkUnavailable`, `ReadFailure`) across boundaries rather than opaque strings.
- Keep ownership explicit: borrow (`&str`, `&[u8]`, `Arc<[Line]>`, `Cow`) across read boundaries and avoid reflexive `.clone()`.

## Behavioral Testing

- Test observable contracts, invariants, edge cases, and failure modes through public APIs and headless `App` transitions rather than brittle mock-heavy internal tests.
- Tests run against the **real installed `delta` and `git`** and real OS filesystem events (macOS `FSEvents` serialized via `.config/nextest.toml`). Never stub away delta fidelity regressions.
- Keybindings live once in `keys::bindings()` (rendered via `keys::chord()`, handled in `App::handle_keys`); `keys` and `docs::tests` enforce uniqueness, text-editing safety, and `<kbd>` validity in docs.

## Performance

- Prioritize algorithmic clarity and sound complexity first.
- Require benchmark or profiler evidence (`just bench-probes`, `samply`, Instruments, or release flamegraphs) before micro-optimizations, and verify layout, cursor, AccessKit, and delta fidelity invariants hold.

## Dependencies & Changelogs

- Prefer `std` or dependencies already in `Cargo.lock`; run `just deps` whenever changing `Cargo.toml`.
- Respect intentionally held-back crates (`egui`/`eframe` 0.36, `notify` 8, `read-fonts` 0.41 — see [CONTRIBUTING.md](CONTRIBUTING.md#house-rules)).
- When upgrading major versions of core crates or `delta`/`git` minimums, inspect changelogs for breaking changes and newly available idioms or optimizations we should adopt.

## Documentation & Presentation

- In the **same change** as any public API, module boundary, CLI flag, keybinding, or setting change: update `///` doc comments (enforced by `[workspace.lints]` in `Cargo.toml`), `crates/delgui/src/docs.rs` + `just bless-docs`, [ARCHITECTURE.md](ARCHITECTURE.md), `README.md`/`docs/*` examples, and [CHANGELOG.md](CHANGELOG.md) (`[Unreleased]`).
- Comments and commit messages explain *why* (especially measured `delta`/platform findings), not *what*.

## Verification Gate

- Run `just check` before finishing any change (and `just bless-docs` first if flags, options, or keybindings changed).
- **Build artifact cleanup:** Run `just clean` when finishing work and local build artifacts are no longer needed (global `sccache` keeps rebuilds fast), or `just cache-sweep` to trim stale Cargo artifacts during active multi-turn iteration.
