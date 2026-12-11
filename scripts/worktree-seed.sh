#!/usr/bin/env bash
# Manage isolated git worktrees for parallel subagents with Copy-on-Write
# (`cp -cpR` on macOS APFS / `--reflink=always` on Linux Btrfs/XFS) dependency
# `target/` seeding and safe teardown.
#
# Commands:
#   scripts/worktree-seed.sh create [--copy-env] <worktree-dir> [branch-name]
#   scripts/worktree-seed.sh seed   [--copy-env] <worktree-dir> [source-repo-dir]
#   scripts/worktree-seed.sh remove [--force] <worktree-dir>

set -euo pipefail
unset CDPATH GIT_DIR GIT_COMMON_DIR GIT_WORK_TREE GIT_INDEX_FILE

cmd="${1:-}"

usage() {
    cat >&2 <<'EOF'
Usage:
  scripts/worktree-seed.sh create [--copy-env] <worktree-dir> [branch-name]
  scripts/worktree-seed.sh seed   [--copy-env] <worktree-dir> [source-repo-dir]
  scripts/worktree-seed.sh remove [--force] <worktree-dir>

Seed build artifacts within this repository. Add --copy-env to copy private
.env and .env.local files too. Existing overrides and symlinks are left alone.
EOF
    exit 2
}

[ -n "$cmd" ] || usage
shift
copy_env=0
if [[ "$cmd" = create || "$cmd" = seed ]] && [ "${1:-}" = --copy-env ]; then
    copy_env=1
    shift
fi

resolve_path() {
    local p="$1"
    if [ -d "$p" ]; then
        (cd -- "$p" && pwd -P)
        return
    fi
    local dir base
    dir="$(dirname -- "$p")"
    base="$(basename -- "$p")"
    if [ -d "$dir" ]; then
        printf '%s/%s\n' "$(cd -- "$dir" && pwd -P)" "$base"
        return
    fi
    case "$p" in
        /*) printf '%s\n' "$p" ;;
        *) printf '%s/%s\n' "$(pwd -P)" "$p" ;;
    esac
}

# A linked checkout has its own git directory. Only the common directory
# identifies the repository, and Git can report it relative to the checkout.
common_dir() (
    cd -- "$1" || exit 1
    local root common
    root="$(git rev-parse --show-toplevel)" || exit 1
    [ "$root" -ef . ] || exit 1
    common="$(git rev-parse --git-common-dir)" || exit 1
    cd -- "$common" && pwd -P
)

is_registered_worktree() {
    local resolved_target line wt
    resolved_target="$(resolve_path "$1")"
    while IFS= read -r line; do
        case "$line" in
            'worktree '*)
                wt="${line#worktree }"
                if [ "$(resolve_path "$wt")" = "$resolved_target" ]; then
                    return 0
                fi
                ;;
        esac
    done < <(git -C "$repo_root" worktree list --porcelain)
    return 1
}

repo_root="$(git rev-parse --show-toplevel)"
git_common_dir="$(common_dir "$repo_root")"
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

    local dir env_file
    for dir in "$src" "$dest"; do
        if [ ! -e "$dir/.git" ] || [ ! -f "$dir/Cargo.toml" ] ||
            [ "$(common_dir "$dir")" != "$git_common_dir" ] ||
            ! is_registered_worktree "$dir"; then
            printf 'worktree-seed.sh: %s is not a Cargo worktree of this repository\n' "$dir" >&2
            return 1
        fi
    done

    if [ "$copy_env" -eq 1 ]; then
        for env_file in .env .env.local; do
            if [ -f "$src/$env_file" ] && [ ! -L "$src/$env_file" ] &&
                [ ! -e "$dest/$env_file" ] && [ ! -L "$dest/$env_file" ]; then
                cp -np "$src/$env_file" "$dest/$env_file"
            fi
        done
    fi

    # Clone warm third-party dependencies via Copy-on-Write into a staging dir,
    # then clean workspace crates (`delgui`, `delgui-core`) so the worktree
    # always builds its own source revision rather than stale fingerprints.
    if [ -d "$seed_target" ] && [ ! -e "$dest/target" ] && [ ! -L "$dest/target" ]; then
        seed_target="$(cd -- "$seed_target" && pwd -P)"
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
        [ "$#" -ge 1 ] && [ "$#" -le 2 ] || usage
        wt_dir="$1"
        [ -n "$wt_dir" ] || usage
        abs_wt="$(resolve_path "$wt_dir")"

        if [ -n "${2:-}" ]; then
            branch="$2"
        else
            sanitized="$(basename -- "$abs_wt" | tr -cs '[:alnum:]._-' '-' | sed 's/^[-.]*//; s/[-.]*$//')"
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
        [ "$#" -ge 1 ] && [ "$#" -le 2 ] || usage
        wt_dir="$1"
        [ -n "$wt_dir" ] || usage
        abs_wt="$(resolve_path "$wt_dir")"
        abs_src="$(resolve_path "${2:-$repo_root}")"
        seed_worktree "$abs_wt" "$abs_src"
        ;;
    remove)
        force=0
        if [ "${1:-}" = "--force" ]; then
            force=1
            [ "$#" -eq 2 ] || usage
            wt_dir="$2"
        else
            [ "$#" -eq 1 ] || usage
            wt_dir="$1"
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
