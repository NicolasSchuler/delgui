# Review a Git changeset in delgui

A teammate increased an HTTP client's timeout and updated its operator notes. Use
`git difftool` to check that both files agree on the new timeout. The review is
complete when you have inspected both comparisons and Git has returned control
to the terminal.

## Set up the changeset

Use a terminal with Git, delta, and the `delgui` build under review on `PATH`.
Run these commands in a fresh shell. They create a disposable repository and
configure the difftool for that repository.

```sh
fixture=$(mktemp -d "${TMPDIR:-/tmp}/delgui-difftool.XXXXXX")
cd "$fixture" || exit 1
git init -q
git config --local user.name "GUI Review"
git config --local user.email "delgui-qa@example.invalid"
git config --local commit.gpgsign false
git config --local difftool.delgui.cmd 'delgui -- "$LOCAL" "$REMOTE"'

printf '[client]\ntimeout_seconds = 5\n' > client.toml
printf 'The client times out after 5 seconds.\n' > operations.md
git add -- client.toml operations.md
git commit -qm "Record the existing client timeout"

printf '[client]\ntimeout_seconds = 15\n' > client.toml
printf 'The client times out after 15 seconds.\n' > operations.md
git status --short
```

**Checkpoint.** Git lists `client.toml` and `operations.md` as unstaged
modifications.

## Review the two files

1. Run `git difftool --tool=delgui --no-prompt -- client.toml operations.md`.
   Identify the first file from its content and check which value was removed
   and which was added. **Checkpoint.** One delgui window opens with one
   comparison, showing a change from 5 to 15 seconds. The terminal command
   is still running.
2. Close the delgui window using its window close control. Review the
   comparison that opens next. **Checkpoint.** Git opens delgui for the
   other file without asking for terminal input. The second comparison
   also shows a change from 5 to 15 seconds.
3. Close the second window. Once the terminal prompt returns, run
   `echo "$?"` immediately, then `git status --short`.
   **Checkpoint.** The exit status is `0`, no further comparison opens, and
   Git still lists both files as unstaged modifications.

## Record what happened

Record the order of the files and the old and new value shown for each.
Note whether closing each window advanced the review as expected, and capture
any unexpected window, prompt, or terminal error at the step where it appeared.
