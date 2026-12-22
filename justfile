# Task runner for delgui.
# Note: The tree is deliberately hand-formatted with no `rustfmt.toml`, so
# `cargo fmt` is intentionally omitted from every recipe.

# delta takes its syntax theme from this variable even under `--no-gitconfig`,
# and warns when it does not know the theme. The tests, the probes and coverage
# must see the same delta in every shell.
unexport BAT_THEME

# List available recipes.
default:
    @just --list

# Single deterministic verification gate (mirrors .github/workflows/ci.yml).
check:
    CARGO_BUILD_WARNINGS=deny cargo clippy --locked --workspace --all-targets
    RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps
    cargo build --locked -p delgui --bin delgui
    cargo nextest run --locked --workspace --all-targets
    cargo test --locked --workspace --doc
    lychee --offline --include-fragments --no-progress --exclude-path '^target/' './**/*.md'
    cat llm.txt llms.txt | lychee --offline --no-progress --default-extension md --base-url "file://$PWD/" -

# Faster inner-loop gate (Clippy + nextest).
check-fast:
    CARGO_BUILD_WARNINGS=deny cargo clippy --locked --workspace --all-targets
    cargo nextest run --locked --workspace --all-targets

# Regenerate docs/reference.md from crates/delgui/src/docs.rs.
bless-docs:
    DELGUI_BLESS=1 cargo test --locked -p delgui docs::

# Build the searchable user manual, workspace rustdoc, and local Markdown links for assistants.
docs:
    mdbook build
    cp llm.txt llms.txt target/manual/
    mkdir -p target/manual/docs
    cp -R docs/images target/manual/docs/
    for chapter in docs/*.md; do \
        if grep -Fq "($(basename "$chapter"))" docs/SUMMARY.md; then cp "$chapter" target/manual/docs/; fi; \
    done
    rm -rf target/doc target/manual/api
    RUSTDOCFLAGS="-D warnings" cargo doc --locked --workspace --no-deps
    mkdir -p target/manual/api
    cp -R target/doc/. target/manual/api/
    rm -f target/manual/api/.lock
    cp theme/api-index.html target/manual/api/index.html

# Check rendered links too. mdBook rewrites file names and heading fragments.
docs-check: docs
    lychee --offline --include-fragments --no-progress --root-dir "$PWD/target/manual" 'target/manual/*.html' 'target/manual/docs/*.md' 'target/manual/api/index.html'
    cat target/manual/llm.txt target/manual/llms.txt | lychee --offline --no-progress --default-extension md --base-url "file://$PWD/target/manual/" -

# Dependency hygiene audit (unused deps, advisories/licenses/sources, outdated roots).
deps:
    cargo machete
    cargo deny check
    cargo outdated --root-deps-only

# Opt-in pedantic Clippy audit (pre-existing warnings stay outside `just check`).
clippy-pedantic:
    cargo clippy --locked --workspace --all-targets -- -W clippy::pedantic

# Generate local HTML line-coverage report via cargo-llvm-cov + nextest.
cov:
    cargo llvm-cov nextest --locked --workspace --all-targets --html

# Run opt-in release timing probes on an idle machine.
bench-probes:
    cargo test --release --locked -p delgui --bin delgui many_hunks_frame_cost -- --ignored --nocapture
    cargo test --release --locked -p delgui --bin delgui editor_frame_cost -- --ignored --nocapture
    cargo test --release --locked -p delgui --bin delgui panel_update_frame_cost -- --ignored --nocapture
    cargo test --release --locked -p delgui --bin delgui large_diff_frame_cost -- --ignored --nocapture

# Build target/delgui.app for this Mac, to start from Finder, the Dock or Spotlight.
[macos]
app:
    cargo build --release --locked -p delgui --bin delgui
    scripts/macos-app.sh target/release/delgui target/delgui.app

# Trim stale Cargo build artifacts without a full `cargo clean`.
cache-sweep days="3" max_size="2GB":
    @target_dir="${CARGO_TARGET_DIR:-target}"; \
    if [ -d "$target_dir" ]; then \
        find "$target_dir" -mindepth 3 -maxdepth 3 -path "$target_dir/*/incremental/*" -type d -mtime "+{{days}}" -exec rm -rf -- {} + 2>/dev/null || true; \
    fi
    @if command -v cargo-sweep >/dev/null 2>&1; then \
        cargo sweep --time "{{days}}"; \
        cargo sweep --maxsize "{{max_size}}"; \
    fi

# Remove all local Cargo build and coverage artifacts.
clean:
    cargo clean
    rm -rf *.profraw *.profdata
