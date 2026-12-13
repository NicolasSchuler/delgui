# Dependency Upgrade Audit (On-Demand)

Run this audit before bumping dependencies, cutting a release, or reviewing MSRV / external tool minimums.

## Inputs to Collect First

1. Run `just deps` (`cargo machete`, `cargo deny check`, `cargo outdated --root-deps-only`).
2. Read [Cargo.toml](../../Cargo.toml), [crates/delgui-core/Cargo.toml](../../crates/delgui-core/Cargo.toml), [crates/delgui/Cargo.toml](../../crates/delgui/Cargo.toml), [deny.toml](../../deny.toml), and the held-back crate notes in [CONTRIBUTING.md](../../CONTRIBUTING.md#house-rules).
3. Check `rustc --version`, `git --version`, and `delta --version` against `rust-version` (`1.95`) and `delta::MINIMUM_VERSION` (`0.18`).

## Checklist

1. **Hygiene & supply chain**
   - Flag any unused dependencies (`cargo machete`), security advisories, yanked lockfile versions, or license policy mismatches (`cargo deny check`).
2. **Deliberately held-back crates (do NOT auto-bump)**
   - `egui` / `eframe` / `egui_kittest` (`0.36`): inspect upstream changelog for breaking API/rendering changes, porting scope, and MSRV impact before proposing an upgrade.
   - `notify` (`8`): verify whether `notify 9+` still opens ~11 file descriptors per watched directory on macOS against Finder's 256-FD ceiling ([docs/design-constraints.md](../../docs/design-constraints.md)).
   - `read-fonts` (`0.41`): keep aligned with the version `epaint`/`egui` pulls in so pre-validation parses font files identically.
3. **Changelog & new-capability review for upgrades**
   - For every major/minor core upgrade (and `delta` / `git` updates), inspect the upstream changelog for:
     - Breaking changes, deprecations, and platform regressions (macOS & Linux X11/Wayland).
     - Newly available idioms, APIs, or performance improvements `delgui` can adopt (or workarounds in [docs/design-constraints.md](../../docs/design-constraints.md) that can be retired).
4. **Dependency footprint**
   - Confirm `default-features = false` stays tight on GUI/font/image crates and no C-library dependencies (e.g. freetype/fontconfig) or heavy async runtimes entered `delgui-core` or `delgui`.

## Output Format

Provide a table (`Crate | Current -> Latest | Recommendation (Upgrade / Hold / Investigate) | Breaking Changes & New Idioms | Required Verification`) followed by a short prioritized action list. Do not edit `Cargo.toml` or `Cargo.lock` without approval.
