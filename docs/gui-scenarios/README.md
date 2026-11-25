# End-to-end GUI review scenarios

Each scenario starts with a task to give the person using delgui. Let them try it before showing the walkthrough. The numbered steps give the reviewer a repeatable route and expected checkpoints. Record what actually happened, where the user needed a hint, and which label or visible change helped them continue.

| Scenario | Question the user should be able to answer |
| --- | --- |
| [Compare two pasted notes](compare-pasted-text.md) | Which delivery instruction changed, and can I copy the comparison? |
| [Find a behavior change](find-a-meaningful-change.md) | Is this configuration edit only formatting? |
| [Compare three versions](compare-three-versions.md) | What does the second proposal add beyond the first, and what would reverting it remove? |
| [Follow a changing file](follow-a-changing-file.md) | Am I seeing the latest disk version, my own draft, or the last readable copy? |
| [Combine two versions and save](combine-and-save.md) | Can I take one proposed change, undo another, and save the exact result I want? |
| [Read a diff in a narrow window](read-a-diff-in-a-narrow-window.md) | Can I read the decisive character at a comfortable size and keep my reading preferences? |
| [Capture from another application](capture-from-another-app.md) | Can I collect successive clipboard revisions without losing the original? |
| [Compare large exports](compare-large-exports.md) | How do I get a current comparison after editing a large input or opening a file that is too large? |
| [Review a Git changeset](review-a-git-changeset.md) | Do the implementation and operator notes agree across both difftool windows? |
| [Resolve a Git conflict](resolve-a-git-conflict.md) | Can I leave a conflict unresolved, return to it, and tell when Git has staged my resolution? |

The ten scenarios above have been run and retested on macOS; the [review](../gui-review/README.md) records what happened. The sixteen below extend the set to the rest of the application and have not been run yet. Their expected results come from the source and from the same Git and delta commands delgui runs, so a mismatch is either a defect or a scenario to correct.

| Scenario | Question the user should be able to answer |
| --- | --- |
| [Start on a machine that is not ready](start-without-delta.md) | Does delgui tell me what to install when delta or Git is missing or too old? |
| [Launch from the command line](launch-from-the-command-line.md) | Did every file and flag I typed end up where I meant, and was a mistake reported? |
| [Make the diff look like my terminal](match-the-terminal-rendering.md) | Are my `[delta]` settings and presets in effect, and what happens when a toolbar choice contradicts them? |
| [Ignore the noise a generator adds](ignore-expected-noise.md) | Did anything change besides timestamps, blank lines and line endings? |
| [Compare pasted code, then prose](compare-pasted-code-and-prose.md) | Is pasted code highlighted as the right language, and is prose left alone? |
| [Compare text that must not be written anywhere](compare-confidential-text.md) | Does my text exist only in the window and in the file I chose to save? |
| [Work without the mouse](work-from-the-keyboard.md) | Can I compare, navigate, combine and save from the keyboard, with ordinary editing keys intact? |
| [Review a long diff](review-a-long-diff.md) | Can I count, search and scroll 900 changes without the window stalling? |
| [Assemble a result from three drafts](assemble-a-result-from-three-drafts.md) | Can I build one text from two candidates, and what protects my inputs and my saved file? |
| [Review added, deleted and binary files](review-added-deleted-and-binary-files.md) | Can I tell an absent file from an empty one, and a binary file from a failure? |
| [Resolve conflicts off the simple path](resolve-an-awkward-conflict.md) | Does Git only ever receive a resolution I actually saved? |
| [Fill all six panels](fill-all-six-panels.md) | What happens to the next paste, drop or result when no panel is free? |
| [Choose fonts for several scripts](choose-fonts-for-mixed-scripts.md) | Which fonts keep the two columns aligned, and am I warned when one does not? |
| [Come back after my setup changed](return-after-my-setup-changed.md) | Which preferences survived, and was I told about the ones that could not? |
| [Use delgui on Linux](use-delgui-on-linux.md) | Do shortcuts, clipboard capture, dialogs and preferences behave on X11 and Wayland? |
| [Watch generated output](watch-generated-output.md) | Is the diff the latest readable version after a burst of rebuilds or a deleted file? |

## What each scenario exercises

Use this to pick the scenarios to rerun after a change, and to see what no scenario reaches.

| Area | Scenarios |
| --- | --- |
| Startup requirements, flags and exit statuses | start-without-delta, launch-from-the-command-line |
| Pasting, typing and live comparison | compare-pasted-text, compare-pasted-code-and-prose, review-a-long-diff |
| Opening and dropping files, load errors, size limits | compare-three-versions, compare-large-exports, launch-from-the-command-line, fill-all-six-panels |
| Baseline, candidates, swap, adding and removing panels | compare-three-versions, fill-all-six-panels, work-from-the-keyboard |
| Difference navigation, find, copy diff, selecting text | find-a-meaningful-change, compare-pasted-text, review-a-long-diff |
| Context and the four ignore options | find-a-meaningful-change, ignore-expected-noise |
| Layout, wrapping, sizes, fonts and theme | read-a-diff-in-a-narrow-window, choose-fonts-for-mixed-scripts, match-the-terminal-rendering |
| Gitconfig inheritance, presets, syntax theme, highlight granularity | match-the-terminal-rendering, return-after-my-setup-changed |
| Syntax detection and the language chip | capture-from-another-app, compare-pasted-code-and-prose |
| Following files on disk, reload, discard | follow-a-changing-file, watch-generated-output |
| Building a result: take, undo, redo, placement, save | combine-and-save, assemble-a-result-from-three-drafts, work-from-the-keyboard |
| Git difftool | review-a-git-changeset, review-added-deleted-and-binary-files |
| Git mergetool | resolve-a-git-conflict, resolve-an-awkward-conflict |
| Clipboard capture and the global shortcut | capture-from-another-app, use-delgui-on-linux |
| Unsaved-work confirmations and quitting | compare-pasted-text, fill-all-six-panels, work-from-the-keyboard |
| What is persisted and what never is | read-a-diff-in-a-narrow-window, compare-confidential-text, return-after-my-setup-changed |
| Keyboard access and screen readers | work-from-the-keyboard |
| Responsiveness with large input | compare-large-exports, review-a-long-diff |

No scenario yet covers a render that outruns its timeout or output cap, the take history limit of 100 takes or 64 MB, or a comparison whose take controls are withheld because the diff could not be verified, because none of these has a small repeatable trigger. Physical delivery of the global shortcut and the hover feedback of a drag from the file manager are part of existing scenarios but could not be confirmed by the tooling used in the first review.

## Running a scenario later

Use a macOS or Linux desktop with Git, delta 0.18 or newer, and the delgui build under review. From a source checkout, `cargo build --release` produces `target/release/delgui`. To use that build for the commands here, including programs started by Git, run `export PATH="$PWD/target/release:$PATH"` from the checkout root before changing directories.

Start each scenario in its own session. Use the supplied sample text and disposable files. For comparable results, begin with exact whitespace, ignore options off, and an empty ignore pattern unless the scenario specifies different settings. Note and restore any personal preferences changed during a run.

Alongside the scenario-specific evidence, record the platform, delgui and delta versions, and whether the task was completed unaided, completed with a hint, or blocked. If blocked, keep the last visible state and the action the user expected to take next.

A step marked **Observe** has no settled expected result. Record what happened and whether it was what the user would want; the answer decides whether the behaviour becomes a checkpoint or a change request.

### Disposable profile

Some scenarios need a known gitconfig or a preferences directory that can be inspected and thrown away. delgui, Git and delta all find their per-user files through the home directory, so pointing `HOME` at a scratch directory isolates all three.

```sh
profile=$(mktemp -d "${TMPDIR:-/tmp}/delgui-profile.XXXXXX")
delgui_profile() { env -u XDG_CONFIG_HOME -u XDG_DATA_HOME HOME="$profile" delgui "$@"; }
```

Preferences then live in `$profile/Library/Application Support/delgui/app.ron` on macOS and `$profile/.local/share/delgui/app.ron` on Linux, and `$profile/.gitconfig` is the only gitconfig in effect. Fonts installed for your own account may be missing from the font lists while the profile is in use. Remove `$profile` when the scenario is finished.
