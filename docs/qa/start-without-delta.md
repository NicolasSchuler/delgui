# Start delgui on a machine that is not ready

**Task.** You installed delgui on a machine where delta may be missing or too old. Find out from delgui itself what has to be installed, without reading its documentation.

**Set up.** Use a machine where delgui, delta and Git all work. The commands below build three stand-in `PATH` directories so that each requirement can be taken away in turn. Nothing is uninstalled.

What `PATH` does not have, delgui looks for in [the usual install folders](../reference.md#requirements-and-errors). Steps 2 and 4 therefore show the message about a missing program only on a machine that has it somewhere else, such as `/usr/bin` on Linux. With Homebrew or Cargo they show that delgui finds it anyway, as it must when a launcher starts it.

```sh
stage=$(mktemp -d "${TMPDIR:-/tmp}/delgui-start.XXXXXX")
delgui_bin=$(command -v delgui)
mkdir "$stage/no-delta" "$stage/old-delta" "$stage/no-git"
ln -s "$(command -v git)" "$stage/no-delta/git"
ln -s "$(command -v git)" "$stage/old-delta/git"
ln -s "$(command -v delta)" "$stage/no-git/delta"
printf '#!/bin/sh\necho "delta 0.17.0"\n' > "$stage/old-delta/delta"
chmod +x "$stage/old-delta/delta"
```

## Walkthrough

1. Ask for the version and the help text with delta out of reach.

   ```sh
   PATH="$stage/no-delta" "$delgui_bin" --version; echo "exit=$?"
   PATH="$stage/no-delta" "$delgui_bin" --help | head -n 5; echo "exit=$?"
   ```

   Both should answer and exit 0. The version line reads `delgui` followed by the version, and no window or dialog appears.
2. Start the app with delta out of reach: `PATH="$stage/no-delta" "$delgui_bin"; echo "exit=$?"`. If delta is in one of the install folders, the window should open as usual. Close it. Otherwise the terminal should print `delgui:` and say that `delta` was not found, naming two install commands, `brew install git-delta` and `cargo install git-delta`. No dialog and no comparison window appear then: started from a terminal, delgui says it there and nowhere else. The exit status is 1.
3. Start it against the stand-in old delta: `PATH="$stage/old-delta" "$delgui_bin"; echo "exit=$?"`. The terminal should say `found delta 0.17.0 at`, the path of the stand-in and `but delgui needs at least 0.18`, naming the version once, even if a newer delta is in one of the install folders. No dialog. Exit status 1.
4. Start it without Git: `PATH="$stage/no-git" "$delgui_bin"; echo "exit=$?"`. If Git is in one of the install folders, the window should open. Close it. Otherwise the terminal should say that `git` was not found and explain that delgui runs `git diff --no-index` before every delta render. No dialog. Exit status 1.
5. Optional, and only with a person at the keyboard: the dialog is for someone who started delgui without a terminal, and it is a system-wide alert that takes the keyboard from whatever is in front. Send stderr to a file so that delgui sees no terminal: `PATH="$stage/old-delta" "$delgui_bin" 2>"$stage/stderr.txt"; echo "exit=$?"`. A dialog titled **delgui can’t start** should carry the same text as `$stage/stderr.txt`. After you dismiss it the exit status is 1.
6. Start `delgui` normally. The window should open with two empty panels, which confirms that the earlier failures came from the stand-in `PATH` alone. Close it and remove `$stage`.

**Evidence to keep.** Capture the terminal output of steps 2 to 4, and the dialog if step 5 was run. For each, record whether the message alone told you what to install or upgrade, and whether a dialog appeared while delgui had a terminal to write to.
