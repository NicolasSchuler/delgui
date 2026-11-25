# Start delgui on a machine that is not ready

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile. [Scenario walkthrough](../gui-scenarios/start-without-delta.md)

**Status: completed with a deviation.** Each message says what to install or upgrade, and the dialog and the terminal agree. The dialog itself is the problem: it is a system alert, and it is shown even when delgui was started from a terminal that already has the message.

## Findings

- **Medium — The startup error is a system-wide alert that takes the keyboard, wherever delgui was started from.** On rfd 0.18 the dialog is drawn by macOS's notification agent (the window belongs to `UserNotificationCenter`, not to delgui), appears on whichever display is active, and takes key focus from the application in use. During this review the owner was typing elsewhere; a Return meant for another window dismissed the alert four times within one or two seconds, and the alerts kept interrupting until the owner asked for them to stop. The comment above `cannot_start` says the dialog is for "someone who double-clicked it". From a shell the same text is already on stderr, and under `git difftool` there would be one alert per file. Show the dialog only when stderr is not a terminal, or when delgui was not started from a shell. Check: start with delta off `PATH` from a terminal and expect the message and exit status 1 with no alert; start the same way through `open` and expect the alert. I cannot say whether rfd 0.17.2 drew this differently.
- **Low — The version message repeats the word "delta".** With the stand-in old delta the text was "found delta delta 0.17.0, but delgui needs at least 0.18", in the terminal and in the dialog as the owner read it back. `delta --version` prints "delta 0.17.0" and the message adds its own "delta" in front. Print the version number alone. Check with step 3.

## Outcome

| Step | Terminal | Dialog | Exit |
| --- | --- | --- | --- |
| 1, `--version` and `--help` without delta | `delgui 0.2.0`; the first five usage lines | none | 0 and 0 |
| 2, no delta | "delgui: \`delta\` was not found on PATH. delgui renders diffs with the real delta binary and does not substitute its own renderer." followed by `brew install git-delta` and `cargo install git-delta` | same text, as read back by the owner | 1 |
| 3, delta 0.17.0 | "delgui: found delta delta 0.17.0, but delgui needs at least 0.18" | same text, as read back by the owner | 1, after the alert was dismissed 9 s later |
| 4, no Git | "delgui: \`git\` was not found on PATH. delgui runs \`git diff --no-index\` before every delta render, so it needs Git too." | an alert appeared and was dismissed after 3 s; its text was not read back | 1 |
| 5, normal start | — | — | Confirmed by every other scenario in this round: the window opens with two empty panels. |

No comparison window opened in steps 2 to 4. In every case the message alone was enough to know what to install or upgrade.

## Deviations

The background controller cannot see or dismiss an alert owned by the system, so there is no screenshot of any dialog, and the dialog's title was not confirmed. The dialog text in the table is what the owner pasted into the session. Step 2 was run five times instead of once while I worked out why the process appeared to exit without waiting; the cause was the stray Return described above.
