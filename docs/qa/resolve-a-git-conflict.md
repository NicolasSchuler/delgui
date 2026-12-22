# Resolve a conflict launched by Git

Two branches independently changed a rollout configuration. Git can combine the current branch's retry limit with the incoming branch's log level by itself, but both changed the timeout. Use 45 seconds as a compromise, then return control to Git with the resolution staged. First check that you can leave the conflict open for a later attempt.

## Setup

Use the `delgui` build under review, Git, and delta on `PATH`. Run this in a terminal. It creates a disposable repository and configures the merge tool for that repository only.

```sh
merge_dir=$(mktemp -d "${TMPDIR:-/tmp}/delgui-mergetool.XXXXXX")
(
  set -eu
  export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
  cd "$merge_dir"
  git init -q -b main
  git config --local user.name 'GUI Review'
  git config --local user.email 'delgui-qa@example.invalid'
  git config --local mergetool.delgui.cmd \
    'delgui --mergetool "$BASE" "$LOCAL" "$REMOTE" "$MERGED"'
  git config --local mergetool.delgui.trustExitCode true
  git config --local mergetool.keepBackup false
  git config --local mergetool.delgui.hideResolved false

  cat > rollout.conf <<'EOF'
region=eu-west
timeout_seconds=30
endpoint=internal
retries=2
format=json
log_level=info
EOF
  git add rollout.conf
  git commit -qm 'Set baseline rollout configuration'
  git branch incoming
  git show HEAD:rollout.conf | sed -e 's/timeout_seconds=30/timeout_seconds=60/' \
    -e 's/retries=2/retries=4/' > rollout.conf
  git commit -qam 'Increase timeout and retries'
  git switch -q incoming
  git show HEAD:rollout.conf | sed -e 's/timeout_seconds=30/timeout_seconds=15/' \
    -e 's/log_level=info/log_level=debug/' > rollout.conf
  git commit -qam 'Shorten timeout and enable debug logging'
  git switch -q main
  git merge incoming || :
  test "$(git diff --name-only --diff-filter=U)" = rollout.conf
  git status --short
  cp rollout.conf .git/conflict-before
)
```

Expect `UU rollout.conf`. Use this command to launch each attempt. Capture the status before running another command.

```sh
GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 \
  git -C "$merge_dir" mergetool --tool=delgui --no-prompt -- rollout.conf
printf 'Git mergetool exit status: %s\n' "$?"
```

## Walkthrough

1. Launch the first attempt. Expect panel A (ancestor) to show a 30-second timeout, B (your branch) to show 60, and C (incoming) to show 15. The result should already have `retries=4` from B and `log_level=debug` from C, still the ancestor's 30 seconds, and no conflict markers. It should say **1 conflict left · not saved** and **Git merged 2 changes by itself**. The timeout should be marked in the result and in B. The **Git target** should be `rollout.conf`.
2. Click **Save** before making any changes. Expect **Save an unfinished merge?** and the sentence "Line 2 is still the original text. B and C both changed it." Choose **Go back**, then close the window. At **Git merge is not saved**, choose **Quit unresolved**. Back in the terminal, expect a nonzero status and `UU rollout.conf` from `git -C "$merge_dir" status --short`. This should also succeed silently: `cmp "$merge_dir/rollout.conf" "$merge_dir/.git/conflict-before"`.
3. Launch the same command again. Select C. Its button above the retry limit should read **Restore the original text**, because C never changed that line. Leave it. Change the timeout directly in the result to `timeout_seconds=45`. The result should now show all three decisions and say **no conflict left · save to finish**.
4. Click **Save and return to Git**. It should write to Git's target without a question and close the window. Expect Git to return status 0.

## Completion

Run these commands. The first should list no unmerged entries. The next two should print identical contents with `timeout_seconds=45`, `retries=4`, and `log_level=debug`, alongside the original `region`, `endpoint`, and `format` lines. The final command should report `M  rollout.conf`, with the change staged and ready for Git's merge commit.

```sh
git -C "$merge_dir" ls-files -u -- rollout.conf
git -C "$merge_dir" show :rollout.conf
cat "$merge_dir/rollout.conf"
git -C "$merge_dir" status --short
```

Capture the question before the save, the unresolved quit choice and both terminal outcomes. Note whether the source identities, save destination, and return to Git were clear.
