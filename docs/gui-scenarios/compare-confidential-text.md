# Compare text that must not be written anywhere

**Task.** You need to compare two versions of a credentials file that you would never paste into a web diff tool. Use delgui for it, then verify that the text exists only where you put it: in the window while it is open, and in the one file you chose to save.

**Set up.** Use a [disposable profile](README.md#disposable-profile), so that everything delgui persists is in one directory you can search. The marker `CANARY-7f3a91` stands for the secret. Put the text on the clipboard from the terminal, because a document editor may keep its own drafts on disk.

```sh
profile=$(mktemp -d "${TMPDIR:-/tmp}/delgui-profile.XXXXXX")
mkdir "$profile/out"
touch "$profile/started"
delgui_profile() { env -u XDG_CONFIG_HOME -u XDG_DATA_HOME HOME="$profile" delgui "$@"; }
copy() { if command -v pbcopy >/dev/null; then pbcopy; elif command -v wl-copy >/dev/null; then wl-copy; else xclip -selection clipboard; fi; }
old_text='user=deploy\ntoken=CANARY-7f3a91-old\nscope=read\n'
new_text='user=deploy\ntoken=CANARY-7f3a91-new\nscope=read,write\n'
delgui_profile &
```

## Walkthrough

1. Run `printf "$old_text" | copy` and paste into A. Run `printf "$new_text" | copy` and paste into B. Choose **Compare**. The diff should show the token and the scope as changed.
2. With the diff on screen, search the process list and the temporary directories for the marker.

   ```sh
   ps -axww -o args | grep -c '[C]ANARY-7f3a91'
   find "${TMPDIR:-/tmp}" /tmp -newer "$profile/started" -type f -exec grep -l 'CANARY-7f3a91' {} + 2>/dev/null
   ```

   The count should be 0 and the `find` should print nothing. Panel contents reach Git and delta through pipes, never through arguments or temporary files.
3. Open Settings, change **Diff size** by one step, and close Settings. Open Find with `⌘F` or `Ctrl+F` and search for `CANARY`. Wait 40 seconds, which is longer than the preferences autosave interval, then run `grep -rl 'CANARY-7f3a91' "$profile"`. It should print nothing while the window is still open.
4. Choose **Copy diff**. This is the one deliberate copy: the clipboard should now hold the diff, marker included. Overwrite the clipboard afterwards with `printf 'cleared' | copy`.
5. Choose **Combine…**, start the result from A, and take the token difference from B. Save the result as `result.txt` inside `$profile/out`. Then run `ls -a "$profile/out"`. The directory should contain `result.txt` and nothing else, with no leftover partial file beside it.
6. Close the window. A dialog should say that panels contain text that exists only in delgui. Choose **Discard and quit**, then run `grep -rl 'CANARY-7f3a91' "$profile"`. The only file listed should be `out/result.txt`.
7. Run `delgui_profile` again. Both panels and the find field should be empty, and the diff size you chose should have been kept. Quit and remove `$profile`.

**Evidence to keep.** Keep the output of each search command with the step it belongs to. If the marker turns up anywhere unexpected, keep the path and note what you had just done in the window.
