#!/usr/bin/env bash
# Manage isolated git worktrees for parallel subagents with Copy-on-Write
# (`cp -cpR` on macOS APFS / `--reflink=always` on Linux Btrfs/XFS) dependency
# `target/` seeding and safe teardown.
#
# Commands:
#   scripts/worktree-seed.sh create <worktree-dir> [branch-name]
#   scripts/worktree-seed.sh seed   <worktree-dir> [source-repo-dir]
#   scripts/worktree-seed.sh remove [--force] <worktree-dir>

set -euo pipefail

cmd="${1:-}"

usage() {
    cat >&2 <<'EOF'
Usage:
  scripts/worktree-seed.sh create <worktree-dir> [branch-name]
  scripts/worktree-seed.sh seed   <worktree-dir> [source-repo-dir]
  scripts/worktree-seed.sh remove [--force] <worktree-dir>
EOF
    exit 2
}

[ -n "$cmd" ] || usage

resolve_path() {
    local p="$1"
    if [ -d "$p" ]; then
        (cd "$p" && pwd -P)
        return
    fi
    local dir base
    dir="$(dirname "$p")"
    base="$(basename "$p")"
    if [ -d "$dir" ]; then
        printf '%s/%s\n' "$(cd "$dir" && pwd -P)" "$base"
        return
    fi
    case "$p" in
        /*) printf '%s\n' "$p" ;;
        *) printf '%s/%s\n' "$(pwd -P)" "$p" ;;
    esac
}

repo_root="$(git rev-parse --show-toplevel)"
git_common_dir="$(cd "$(git rev-parse --git-common-dir)" && pwd -P)"
tmp_base="${TMPDIR:-/tmp}"
tmp_base="${tmp_base%/}"

clean_workspace_target() {
    local manifest="$1"
    local target_dir="$2"
    local clean_args=(--manifest-path "$manifest" --target-dir "$target_dir" --offline --locked -p delgui -p delgui-core)

    cargo clean "${clean_args[@]}" >/dev/null 2>&1 || return 1
    if [ -d "$target_dir/release" ]; then
        cargo clean "${clean_args[@]}" --release >/dev/null 2>&1 || return 1
    fi
    if [ -d "$target_dir/dist" ]; then
        cargo clean "${clean_args[@]}" --profile dist >/dev/null 2>&1 || return 1
    fi
}

seed_worktree() {
    local dest="$1"
    local src="${2:-$repo_root}"
    local seed_target="${CARGO_SEED_DIR:-$src/target}"

    if [ ! -d "$dest" ] || [ ! -e "$dest/.git" ] || [ ! -f "$dest/Cargo.toml" ]; then
        printf 'worktree-seed.sh: %s is not a valid delgui git worktree\n' "$dest" >&2
        return 1
    fi

    for env_file in .env .env.local; do
        if [ -f "$src/$env_file" ] && [ ! -e "$dest/$env_file" ]; then
            cp -p "$src/$env_file" "$dest/$env_file"
        fi
    done

    # Clone warm third-party dependencies via Copy-on-Write into a staging dir,
    # then clean workspace crates (`delgui`, `delgui-core`) so the worktree
    # always builds its own source revision rather than stale fingerprints.
    if [ -d "$seed_target" ] && [ ! -e "$dest/target" ]; then
        local stage_dir="$dest/.target.seed.$$"
        local cloned=0
        rm -rf "$stage_dir"

        if [ "$(uname -s)" = "Darwin" ]; then
            if [ "$(stat -L -f %d "$seed_target")" = "$(stat -L -f %d "$dest")" ]; then
                if cp -cpR "$seed_target" "$stage_dir" 2>/dev/null; then
                    cloned=1
                else
                    rm -rf "$stage_dir"
                    printf 'worktree-seed.sh: CoW clone failed; falling back to cold target\n' >&2
                fi
            else
                printf 'worktree-seed.sh: skipping CoW seed across filesystems; falling back to cold target\n' >&2
            fi
        else
            if cp --reflink=always -Rp "$seed_target" "$stage_dir" 2>/dev/null; then
                cloned=1
            else
                rm -rf "$stage_dir"
                printf 'worktree-seed.sh: reflink CoW unsupported or failed; falling back to cold target\n' >&2
            fi
        fi

        if [ "$cloned" -eq 1 ]; then
            rm -f "$stage_dir/.cargo-lock"
            if clean_workspace_target "$dest/Cargo.toml" "$stage_dir"; then
                mv "$stage_dir" "$dest/target"
            else
                rm -rf "$stage_dir"
                printf 'worktree-seed.sh: failed to clean workspace artifacts; falling back to cold target\n' >&2
            fi
        fi
    fi
}

case "$cmd" in
    create)
        [ "$#" -ge 2 ] && [ "$#" -le 3 ] || usage
        wt_dir="$2"
        [ -n "$wt_dir" ] || usage
        abs_wt="$(resolve_path "$wt_dir")"

        if [ -n "${3:-}" ]; then
            branch="$3"
        else
            sanitized="$(basename "$abs_wt" | tr -cs '[:alnum:]._-' '-' | sed 's/^[-.]*//; s/[-.]*$//')"
            branch="agent-${sanitized:-worktree}"
        fi
        if ! git check-ref-format --branch "$branch" >/dev/null 2>&1; then
            printf 'worktree-seed.sh: invalid branch name: %s\n' "$branch" >&2
            exit 2
        fi

        if [ ! -d "$tmp_base" ] || [ ! -w "$tmp_base" ]; then
            printf 'worktree-seed.sh: temporary directory not writable: %s\n' "$tmp_base" >&2
            exit 1
        fi
        lock_hash="$(printf '%s\n' "$git_common_dir" | cksum | awk '{print $1}')"
        [ -n "$lock_hash" ] || {
            printf 'worktree-seed.sh: failed to compute lock key\n' >&2
            exit 1
        }
        lock_dir="${tmp_base}/git-wt-lock-${lock_hash}"
        lock_held=0
        trap '[ "$lock_held" -eq 1 ] && rmdir "$lock_dir" 2>/dev/null || true' EXIT INT TERM

        attempts=0
        while ! mkdir "$lock_dir" 2>/dev/null; do
            attempts=$((attempts + 1))
            if [ "$attempts" -ge 200 ]; then
                printf 'worktree-seed.sh: timed out waiting for lock %s\n' "$lock_dir" >&2
                exit 1
            fi
            sleep 0.05
        done
        lock_held=1

        git -C "$repo_root" worktree add -q -b "$branch" "$abs_wt" HEAD
        rmdir "$lock_dir" 2>/dev/null || true
        lock_held=0
        trap - EXIT INT TERM

        seed_worktree "$abs_wt" "$repo_root"
        printf '%s\n' "$abs_wt"
        ;;
    seed)
        [ "$#" -ge 2 ] && [ "$#" -le 3 ] || usage
        wt_dir="$2"
        [ -n "$wt_dir" ] || usage
        abs_wt="$(resolve_path "$wt_dir")"
        abs_src="$(resolve_path "${3:-$repo_root}")"
        seed_worktree "$abs_wt" "$abs_src"
        ;;
    remove)
        force=0
        if [ "${2:-}" = "--force" ]; then
            force=1
            [ "$#" -eq 3 ] || usage
            wt_dir="$3"
        else
            [ "$#" -eq 2 ] || usage
            wt_dir="$2"
        fi
        [ -n "$wt_dir" ] || usage
        abs_wt="$(resolve_path "$wt_dir")"
        if [ "$force" -eq 1 ]; then
            git -C "$repo_root" worktree remove --force "$abs_wt"
        else
            git -C "$repo_root" worktree remove "$abs_wt"
        fi
        ;;
    *)
        usage
        ;;
esac
