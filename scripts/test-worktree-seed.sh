#!/usr/bin/env bash
# Only dummy repositories and overrides. No build artifacts or Cargo commands.
set -euo pipefail
unset CDPATH

seed="$(cd -- "$(dirname -- "$0")" && pwd -P)/worktree-seed.sh"
fixture="$(mktemp -d "${TMPDIR:-/tmp}/delgui-worktrees.XXXXXXXX")"
trap 'rm -rf "$fixture"' EXIT
unset GIT_DIR GIT_COMMON_DIR GIT_WORK_TREE GIT_INDEX_FILE CARGO_SEED_DIR
export HOME="$fixture" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null

source_repo="$fixture/source"
linked="$fixture/linked checkout"
other="$fixture/unrelated"
git init -q "$source_repo"
git init -q "$other"
git -C "$source_repo" worktree add -q --orphan -b linked "$linked"
for dir in "$source_repo" "$linked" "$other"; do
    touch "$dir/Cargo.toml"
done
printf 'dummy source\n' >"$source_repo/.env"
printf 'dummy local\n' >"$source_repo/.env.local"
printf 'dummy foreign\n' >"$other/.env.local"
cd "$source_repo"

# A fresh worktree gets build artifacts only, even when both overrides exist.
"$seed" seed "$linked"
test ! -e "$linked/.env"
test ! -e "$linked/.env.local"

reject_unrelated() {
    if "$seed" seed "$@" 2>"$fixture/error"; then
        printf 'Unexpectedly accepted unrelated checkout\n' >&2
        exit 1
    fi
    grep -q 'worktree of this repository' "$fixture/error"
}
reject_unrelated "$other"
reject_unrelated --copy-env "$other"
test ! -e "$other/.env"
reject_unrelated --copy-env "$linked" "$other"
test ! -e "$linked/.env.local"

# Git can discover the parent checkout through an empty .git directory, or a
# copied gitfile can point at this repository without being registered.
mkdir -p nested/.git forged
touch nested/Cargo.toml forged/Cargo.toml
printf 'gitdir: %s/.git\n' "$source_repo" >forged/.git
reject_unrelated --copy-env nested
test ! -e nested/.env
reject_unrelated --copy-env forged
test ! -e forged/.env

# Inherited CDPATH or GIT_DIR must not break worktree identification.
CDPATH=".:$fixture" GIT_DIR="$other/.git" "$seed" seed "$linked"
test ! -e "$linked/.env"

# Explicit copying preserves existing overrides and dangling symlinks, and skips
# symlinked source overrides.
printf 'keep this\n' >"$linked/.env.local"
ln -s "$fixture/unrelated-file" "$linked/.env"
"$seed" seed --copy-env "$linked"
test ! -e "$fixture/unrelated-file"
test -L "$linked/.env"
test "$(cat "$linked/.env.local")" = 'keep this'
unlink "$linked/.env"
"$seed" seed --copy-env "$linked" "$source_repo"
cmp "$source_repo/.env" "$linked/.env"
test "$(cat "$linked/.env.local")" = 'keep this'

rm -f "$source_repo/.env" "$linked/.env"
ln -s "$fixture/secret" "$source_repo/.env"
printf 'secret\n' >"$fixture/secret"
"$seed" seed --copy-env "$linked" "$source_repo"
test ! -e "$linked/.env" && test ! -L "$linked/.env"

# A symlinked seed target is resolved before cloning so the source target is
# never cleaned in place, and a dangling destination target symlink is kept.
real_target="$fixture/shared-target"
mkdir -p "$real_target"
printf 'lock\n' >"$real_target/.cargo-lock"
ln -s "$real_target" "$fixture/target-link"
CARGO_SEED_DIR="$fixture/target-link" "$seed" seed "$linked" 2>/dev/null
test -f "$real_target/.cargo-lock"
test ! -e "$linked/target" && test ! -L "$linked/target"

ln -s "$fixture/absent-target" "$linked/target"
CARGO_SEED_DIR="$real_target" "$seed" seed "$linked"
test -L "$linked/target"
test -z "$(find "$linked" -maxdepth 1 -name '.target.seed.*')"
unlink "$linked/target"

# Exercise create and remove from a committed checkout.
git -C "$source_repo" config user.name test
git -C "$source_repo" config user.email test@example.invalid
git -C "$source_repo" add Cargo.toml
git -C "$source_repo" commit -q -m init
created="$fixture/created wt"
"$seed" create "$created" >/dev/null
test -f "$created/Cargo.toml"
test ! -e "$created/.env.local"
"$seed" remove "$created"
test ! -e "$created"
