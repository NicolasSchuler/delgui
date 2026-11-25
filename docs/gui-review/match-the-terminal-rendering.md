# Make the diff look like delta in my terminal

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile holding the scenario's gitconfig, driven in the background. [Scenario walkthrough](../gui-scenarios/match-the-terminal-rendering.md)

**Status: completed with deviations; step 5 not run.** The gitconfig and its presets arrive and can be changed from the window. Two issues: the toolbar and the diff can end up disagreeing, and a gitconfig that names an unknown theme produces a diff nobody can read.

## Findings

- **Medium — An unknown syntax theme in the gitconfig gives an unreadable diff and no message.** With `syntax-theme = no-such-theme` in the `plain` preset, the light window drew the code in very pale text on the light change backgrounds; most of it could not be read. No notice appeared. delta itself prints "[bat warning]: Unknown theme 'no-such-theme', using default." on stderr and carries on with its default theme, which is a dark one, while delgui tells it the window is light. delgui drops that warning because the render succeeded. Show delta's stderr warnings as a notice, or check a configured `syntax-theme` against `delta --list-syntax-themes` at startup. Check: the gitconfig above, light appearance, any two files. [Unreadable render](evidence/r2-terminal-unknown-theme-unreadable.jpg)
- **Medium — Re-enabling the gitconfig leaves the toolbar, a notice and the presets out of step with the diff.** This confirms the suspicion in the handoff. After the toolbar turned **Side by side** off (step 8), ticking **Use my [delta] gitconfig** again brought the diff back to two columns, because the gitconfig says `side-by-side = true`. The toolbar's **Side by side** stayed off. The notice "The view controls now override your gitconfig; config inheritance was turned off." stayed on screen although it was no longer true. The preset boxes went back to the gitconfig's own selection (`plain` ticked, `blue-additions` unticked), discarding what I had chosen in step 3. When inheritance is switched back on, set the toolbar buttons from what the gitconfig will produce, clear the notice, and keep the user's preset choice. Check with steps 8 and 9. [Toolbar off, two columns](evidence/r2-terminal-toolbar-disagrees-with-diff.jpg)

## Outcome

| Step | Result |
| --- | --- |
| 1 | Side by side, no syntax colours, only the red and green backgrounds with the changed characters emphasised. |
| 2 | **Use my [delta] gitconfig** ticked. Under *features from your gitconfig*: `blue-additions` unticked, `plain` ticked, and the path of the profile's `.gitconfig`. The tooltips were not read; the controller cannot hover. `⌘,` could not be sent either, so Settings was opened with its button. |
| 3 | Unticking `plain` brought syntax colours. Ticking `blue-additions` turned added lines dark blue with lighter blue on the changed characters. In the light window that left dark text on dark blue, which is what this preset asks for; it is written for a dark terminal. [Blue additions](evidence/r2-terminal-blue-additions.jpg) |
| 4 | The theme list starts with *from your gitconfig* and labels every entry dark or light. Choosing `Dracula` in the light window showed "Dracula is a dark theme." with **Switch to dark**. The button turned the window and the diff dark together, and **Appearance → Theme** showed **Dark**. [After the switch](evidence/r2-terminal-dracula-dark-after-switch.jpg) |
| 5 | Not run. It changes the operating system's appearance, which the owner's desktop was not to be touched for. |
| 6 | **Characters** emphasised the differing characters in `"hi"` and `"hello"`, **Words** the whole word, **Whole lines** nothing inside the line. With **Whole lines** the two rows were also no longer paired side by side. |
| 7 | **Hunk headers** on drew a boxed "1:" row above the difference; off removed it. |
| 8 | Turning **Side by side** off showed "The view controls now override your gitconfig; config inheritance was turned off." The diff became one column, additions were green again, **Use my [delta] gitconfig** was unticked, and Settings said "Gitconfig inheritance is off. Config-defined feature presets are disabled." |
| 9 | See the second finding. |
| 10 | The copied pipeline, with inheritance back on and the toolbar still off: |

```text
git '--no-pager' 'diff' '--no-index' '--no-color' '--no-ext-diff' '--no-textconv' '--unified=3' '/dev/fd/N' '/dev/fd/N' | delta '--paging=never' '--width=104' '--file-style=omit' '--line-numbers' '--wrap-max-lines=unlimited' '--hunk-header-style=line-number' '--hunk-header-decoration-style=none' '--hunk-label=␟' '--syntax-theme=Dracula' '--dark' '--default-language=rs' '--word-diff-regex=.' '--features=plain'
```

It matches the settings on screen. It has no `--side-by-side`, which is why the gitconfig's own value decided the layout in step 9.

Step 11: `HOME="$profile" delta --width 104 examples/config_before.rs examples/config_after.rs` drew the same two columns with line numbers, the same pairing, and no syntax colours under the `plain` preset: the greeting line carried background codes only, with a stronger background on `hi` and `hello`. The terminal adds a file header and a boxed hunk header, which delgui leaves out by default. No gitconfig setting failed to reach the window.

In the single-column view of step 8 the line-number gutter showed the empty boxes reported in [read-a-diff-in-a-narrow-window](read-a-diff-in-a-narrow-window.md).
