# Launch from the command line, including the mistakes

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. [Scenario walkthrough](../gui-scenarios/launch-from-the-command-line.md)

**Status: completed as written.** Every launch put its inputs where the command line said, and every mistake was reported. Two small things about what the terminal and the window say.

## Findings

- **Low — Every render writes two lines to the terminal.** A window started from a shell prints "delgui: rendering panel B against A (45 bytes, 157 columns)" and "delgui: render completed in 54 ms (2 rows, 1 differences)" on stderr for each render, including one per pause in typing. Under `git difftool` these lines land between Git's own messages, and a save adds "delgui: saved the result (57 bytes)". They are useful when diagnosing and noise otherwise. Print them only when asked, for example with a `--verbose` flag or an environment variable. Check: run step 2 and type in a panel.
- **Low — `--paste` with nothing on the clipboard is silently dropped.** With an empty clipboard, `delgui --paste v2.txt` opened "v2.txt vs Empty" with no notice. This is the documented behaviour, and the scenario asks to note any launch that ignored part of the command line without saying so. A one-line notice ("The clipboard held no text, so --paste was skipped") would explain why the file is in A.

## Outcome

| Launch | Panels | Where the error appeared |
| --- | --- | --- |
| `--wach v1.txt v2.txt` | no window | terminal: `delgui: unknown option --wach`, the usage text, `exit=2` |
| `v1.txt v2.txt` | A `v1.txt` (baseline), B `v2.txt`, compared at once, `version 1` becoming `version 2` | — |
| `v1.txt missing.txt` | A `v1.txt`, B empty | window: "Could not read missing.txt as text: No such file or directory (os error 2). delgui compares text." |
| `v1.txt folder` | A `v1.txt`, B empty | window: "Could not read folder as text: it is not a regular file." |
| `v1.txt image.bin` | A `v1.txt`, B empty | window: "Could not read image.bin as text: invalid utf-8 sequence of 1 bytes from index 0. delgui compares text." |
| seven files | A to F hold the first six, tabs B to F | window: "Only 6 panels can be opened; remaining files were not loaded." (seen in [fill-all-six-panels](fill-all-six-panels.md)) |
| `--paste v2.txt`, text on the clipboard | A **Pasted text** `clipboard draft`, B `v2.txt`, compared at once | — |
| `--paste v2.txt`, empty clipboard | A `v2.txt`, B empty | nowhere |
| `--combine v1.txt v2.txt` | result band with the text of `v1.txt`, one **Use B's version** control for the `version` line | — |
| `--watch v1.txt v2.txt` | both headers **FOLLOWING**; rewriting `v2.txt` to `version 2b` updated B and the diff unaided | — |
| `--mergetool v1.txt v2.txt` | no window | terminal: "delgui: --mergetool needs exactly four files — BASE LOCAL REMOTE MERGED, which is what git passes.", the usage text, `exit=2` |

The in-window errors for a missing file and a folder are not echoed to the terminal, so someone who starts delgui from a script sees them only in the window. For a missing file, "as text … delgui compares text" is beside the point; the cause is the path.
