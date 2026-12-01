# shellcheck shell=bash
# Concurrency- and sandbox-safe environment settings for local shells and
# parallel coding subagents (Antigravity, Claude Code, Codex CLI, git worktrees).
#
# Usage:
#   source scripts/agent-env.sh

_delgui_sourced=0
if [ -n "${ZSH_EVAL_CONTEXT:-}" ]; then
    case "$ZSH_EVAL_CONTEXT" in *:file*) _delgui_sourced=1 ;; esac
elif [ -n "${BASH_SOURCE[0]:-}" ] && [ "${BASH_SOURCE[0]}" != "$0" ]; then
    _delgui_sourced=1
fi
if [ "$_delgui_sourced" -ne 1 ]; then
    printf 'scripts/agent-env.sh must be sourced: source scripts/agent-env.sh\n' >&2
    unset _delgui_sourced
    exit 2
fi

_delgui_user="${USER:-$(id -un)}"
_delgui_root="$(git rev-parse --show-toplevel 2>/dev/null || pwd -P)"
_delgui_target="${CARGO_TARGET_DIR:-$_delgui_root/target}"

# --- Rust / Cargo subagent concurrency & optional sccache ---
# Never share a single `CARGO_TARGET_DIR` across concurrent subagents: Cargo's
# `.cargo-lock` stalls parallel builds and cross-worktree mtimes can skip rebuilds
# (`rust-lang/cargo#17312`). Seed `./target` via `scripts/worktree-seed.sh` instead.
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
export NEXTEST_TEST_THREADS="${NEXTEST_TEST_THREADS:-4}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-4}"

# If no warm target directory exists and `sccache` is installed (and no wrapper
# is already configured), route through a Unix domain socket in `/tmp` so
# network-restricted sandboxes still reach the daemon.
if [ ! -d "$_delgui_target" ] && [ -z "${RUSTC_WRAPPER:-}" ] && command -v sccache >/dev/null 2>&1; then
    export RUSTC_WRAPPER="sccache"
    export CARGO_INCREMENTAL=0
    export SCCACHE_SERVER_UDS="${SCCACHE_SERVER_UDS:-/tmp/sccache-${_delgui_user}.sock}"
    export _DELGUI_AGENT_SCCACHE=1
elif [ -d "$_delgui_target" ] && [ "${_DELGUI_AGENT_SCCACHE:-0}" = "1" ]; then
    unset RUSTC_WRAPPER CARGO_INCREMENTAL _DELGUI_AGENT_SCCACHE
fi

unset _delgui_sourced _delgui_user _delgui_root _delgui_target
