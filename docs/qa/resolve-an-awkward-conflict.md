# Resolve conflicts that do not follow the simple path

**Task.** A merge left two conflicted files. One was added on both branches, so there is no common ancestor. While resolving them you export a copy for a colleague, keep editing after saving, and another program touches Git's file. Check that Git only ever receives a resolution you actually saved.

**Set up.** Use the delgui build under review, Git and delta on `PATH`. The commands create a disposable repository in which both branches add `notes.txt` and change `rollout.conf`.

```sh
awkward_dir=$(mktemp -d "${TMPDIR:-/tmp}/delgui-awkward.XXXXXX")
(
  set -eu
  export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
  cd "$awkward_dir"
  git init -q -b main
  git config --local user.name 'GUI Review'
  git config --local user.email 'delgui-qa@example.invalid'
  git config --local mergetool.delgui.cmd \
    'delgui --mergetool "$BASE" "$LOCAL" "$REMOTE" "$MERGED"'
  git config --local mergetool.delgui.trustExitCode true
  git config --local mergetool.keepBackup false
  git config --local mergetool.delgui.hideResolved false

  printf 'region=eu-west\ntimeout_seconds=30\n' > rollout.conf
  git add rollout.conf
  git commit -qm 'Set baseline rollout configuration'
  git branch incoming
  printf 'Owner: platform team\nReview: weekly\n' > notes.txt
  printf 'region=eu-west\ntimeout_seconds=60\n' > rollout.conf
  git add . && git commit -qm 'Add notes and raise the timeout'
  git switch -q incoming
  printf 'Owner: platform team\nReview: monthly\nEscalation: on-call\n' > notes.txt
  printf 'region=eu-west\ntimeout_seconds=15\n' > rollout.conf
  git add . && git commit -qm 'Add notes and lower the timeout'
  git switch -q main
  git merge incoming || :
  git status --short
)
```

Expect `AA notes.txt` and `UU rollout.conf`. Launch each attempt with this command.

```sh
GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 \
  git -C "$awkward_dir" mergetool --tool=delgui --no-prompt
printf 'Git mergetool exit status: %s\n' "$?"
```

## Walkthrough

1. Launch. The first window is for `notes.txt`. Panel A, the ancestor, should be empty, because neither branch started from a shared file. B should hold your branch's notes and C the incoming ones. The result should be empty and say **1 conflict left · not saved**, and its **Git target** should be `notes.txt`. No banner should repeat any of this above the diff.
2. With B shown, take the single difference, which is the whole of B. Switch to C. A note beside the button of the one remaining difference should say that it **replaces the change from B**. Take it: the monthly review replaces the weekly one, and the escalation line is added. The result should read owner, monthly review, escalation, and say **no conflict left · save to finish**.
3. Open the result's **⋯** menu and choose **Export copy…**. Save it as `notes-proposal.txt` outside the repository, for example in your Downloads folder. A confirmation should say a copy was exported. The result should still ask to be saved, and `git -C "$awkward_dir" status --short` in another terminal should still show `AA notes.txt`.
4. Press `⌘S` on macOS or `Ctrl+S` on Linux. The banner should say that `notes.txt` is saved and that closing the window returns to Git, and offer **Close window**.
5. Add a fourth line to the result, `Status: draft`. The banner should go away, and the result should say **no conflict left · save to finish** again. Close the window. A dialog titled **Git merge is not saved** should offer to save a disk copy, to save and return to Git, to quit unresolved, or to keep working. Choose **Save and return to Git**.
6. Git should open the second window, for `rollout.conf`, without asking anything in the terminal. Take the 60-second timeout from B and save.
7. Touch Git's file from another terminal: `printf '# edited elsewhere\n' >> "$awkward_dir/rollout.conf"`. The banner should say that Git's target changed on disk. Press the save chord. delgui should refuse, say that nothing was overwritten, and point to **Export copy…**. Use **⋯ → Export copy…**, choose `rollout.conf` in the repository itself, and accept the overwrite question. The result should say **saved** again. Close the window.
8. The terminal should report exit status 0. `git -C "$awkward_dir" ls-files -u` should print nothing. `cat "$awkward_dir/notes.txt"` should show the three lines from step 2 followed by `Status: draft`, and `cat "$awkward_dir/rollout.conf"` should show the 60-second timeout without the `# edited elsewhere` line.
9. Check the abandoned path. Run `git -C "$awkward_dir" merge --abort`, then `git -C "$awkward_dir" merge incoming`, and launch again. Close the first window without saving and choose **Quit unresolved**. Git should ask in the terminal whether to continue merging the other unresolved paths. Answer `n`. The exit status should be nonzero and `git -C "$awkward_dir" status --short` should still show both conflicts.
10. Check an unreadable input. Run `delgui --mergetool /nonexistent/base "$awkward_dir/rollout.conf" "$awkward_dir/rollout.conf" "$awkward_dir/merged-probe"; echo "exit=$?"`. The window should say that the Git merge is unavailable because an input could not be read. **Combine…** should be disabled and saving should be refused. After closing, the exit status should be 1 and `merged-probe` should not exist. Remove `$awkward_dir` and the exported copy.

**Evidence to keep.** Record what the result says after steps 1, 2 and 5, the banner text after steps 4 and 7, the exit status of every launch, and the Git status after steps 3, 8 and 9. Note any moment when the window suggested the conflict was resolved while Git's file did not hold your result.
