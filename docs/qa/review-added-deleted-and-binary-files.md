# Review a changeset with added, deleted and binary files

**Task.** A commit you are about to push adds one file, deletes another, edits a third and replaces an image. Walk through it with `git difftool` and check that every window says which side is missing or unreadable, so that an empty panel is never mistaken for an empty file.

**Set up.** Use a terminal with Git, delta and the delgui build under review on `PATH`. The commands create a disposable repository with all four changes staged.

```sh
changes_dir=$(mktemp -d "${TMPDIR:-/tmp}/delgui-changes.XXXXXX")
cd "$changes_dir" || exit 1
git init -q
git config --local user.name "GUI Review"
git config --local user.email "delgui-qa@example.invalid"
git config --local commit.gpgsign false
git config --local difftool.delgui.cmd 'delgui -- "$LOCAL" "$REMOTE"'

printf 'retries = 2\n' > kept.toml
printf 'legacy = true\n' > removed.toml
printf '\211PNG\r\n\032\n\377\376old' > logo.png
git add -- . && git commit -qm "Record the starting files"

printf 'retries = 4\n' > kept.toml
printf 'feature = "beta"\n' > added.toml
printf '\211PNG\r\n\032\n\377\376new' > logo.png
git rm -q removed.toml
git add -- .
git status --short
```

**Checkpoint.** Git lists `added.toml` as added, `kept.toml` and `logo.png` as modified, and `removed.toml` as deleted.

## Walkthrough

1. Run `git difftool --cached --tool=delgui --no-prompt`. The first window is for `added.toml`. A should be empty and labelled **Absent before · added.toml**. B should be labelled **After · added.toml** and hold the new line, which the diff shows as an addition. Close the window.
2. The next window is for `kept.toml`. The panels should be labelled **Before** and **After** beside the file name, and the diff should show `2` becoming `4`. Close the window.
3. The next window is for `logo.png`. The panels should keep their labels, **Before · logo.png** and **After · logo.png**, each with a **not text** tag, and the diff area should be headed **Not a text file** and say that `logo.png` is not text, that Git reports it as changed, and that delgui compares text and cannot show it. Record whether it is clear that the image changed without being displayed. Close the window.
4. The last window is for `removed.toml`. A should be labelled **Before · removed.toml** and hold the old line. B should be empty and labelled **Absent after · removed.toml**. The diff shows the line as a removal. Close the window.
5. Back in the terminal, run `echo "$?"` at once. The status should be 0, and `git status --short` should list the same four staged changes as before.
6. Run `git difftool --cached --dir-diff --tool=delgui`. Git now passes two directories instead of two files. An error should say that both arguments are folders, that delgui compares one pair of files at a time, and that from Git you run `git difftool` without `--dir-diff`. Close the window and remove `$changes_dir`.

**Evidence to keep.** Capture the added, deleted and binary windows. Record the labels on both panels in each, the order Git presented the files, and the final exit status.
