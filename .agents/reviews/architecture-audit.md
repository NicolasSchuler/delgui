# Architecture Audit (On-Demand)

Run this audit periodically or after multi-module refactors. Keep token usage low by inspecting **structure, public signatures, and imports** — only read function bodies when a boundary violation or abstraction smell appears.

## Inputs to Collect First

1. Read [ARCHITECTURE.md](../../ARCHITECTURE.md) and root [Cargo.toml](../../Cargo.toml).
2. Inspect public API surfaces (not bodies):
   - `grep -rnE '^\s*pub(\([^)]*\))? (trait|struct|enum|type|fn) ' crates/delgui-core/src/`
   - `grep -rnE '^\s*pub(\([^)]*\))? (trait|struct|enum|type|fn) ' crates/delgui/src/app/`
3. Inspect the module import graph:
   - `grep -rnE '^\s*(pub(\([^)]*\))? )?use (crate|super|delgui_core)::' crates/`
4. Check module sizes (`wc -l crates/delgui-core/src/*.rs crates/delgui/src/*.rs crates/delgui/src/app/*.rs`).

## Checklist

1. **Crate & layer boundaries**
   - `delgui-core` remains free of GUI (`egui`/`eframe`), `serde`, and CLI dependencies.
   - Pure core modules (`ansi`, `merge`, `markers`, `language`) do not import `process`, `delta`, `config`, or `watch`.
   - Presentation leaves (`theme`, `ui`, `render`, `keys`, `fonts`, `cli`) do not depend on `app` state.
   - `app/*` state owners do not absorb egui widget layout (`app.rs`, `ui.rs`, `render.rs`).
2. **Cohesion & `app.rs` growth**
   - Flag newly added state machines or dialog logic in `crates/delgui/src/app.rs` that belong in an existing or cohesive new `app/*` submodule.
3. **Extension axes vs. speculative abstractions**
   - Flag 3+ `if/else if` or `match` chains switching on a mode, backend, or strategy that warrant a closed `enum` or `trait`.
   - Flag speculative traits/wrappers outside the declared axes of change or inside non-extension points in [ARCHITECTURE.md](../../ARCHITECTURE.md).
4. **Visibility & domain types**
   - Flag unnecessary `pub` exposure, raw primitive IDs where newtypes belong, stringly-typed errors across boundaries, or 3+ co-traveling parameters missing a domain struct.
5. **Living documentation parity**
   - Verify [ARCHITECTURE.md](../../ARCHITECTURE.md) and [docs/design-constraints.md](../../docs/design-constraints.md) still match reality.

## Output Format

Report findings ordered by severity (`High` / `Medium` / `Low`) with exact `file:line` citations, violated rule, and a ≤5-line concrete recommendation. Do not refactor without explicit approval.
