# Make the diff look like delta in my terminal

**Task.** You have tuned delta in your gitconfig and expect delgui to draw the same thing. Check that your `[delta]` settings and presets arrive, change the ones you want from the window, and find out what happens when a toolbar choice contradicts the gitconfig.

**Set up.** Use a [disposable profile](README.md#disposable-profile) so that the gitconfig is known. From the repository root:

```sh
profile=$(mktemp -d "${TMPDIR:-/tmp}/delgui-profile.XXXXXX")
cat > "$profile/.gitconfig" <<'EOF'
[delta]
    side-by-side = true
    features = plain
[delta "plain"]
    syntax-theme = none
[delta "blue-additions"]
    plus-style = syntax "#003366"
    plus-emph-style = syntax "#0055aa"
[delta "other-background"]
    syntax-theme = GitHub
EOF
delgui_profile() { env -u XDG_CONFIG_HOME -u XDG_DATA_HOME HOME="$profile" delgui "$@"; }
delgui_profile examples/config_before.rs examples/config_after.rs
```

## Walkthrough

1. Read the first render. It should be side by side, and the Rust code should carry no syntax colours, only the red and green change backgrounds. That is the `plain` preset from the gitconfig at work.
2. Open Settings with `⌘,` on macOS or `Ctrl+,` on Linux and scroll to **delta**. **Use my [delta] gitconfig** should be ticked. Under *features from your gitconfig* there should be three checkboxes, `plain` ticked, `blue-additions` and `other-background` unticked, and the path of `$profile/.gitconfig` below them. Hover each preset and check that the tooltip lists its settings.
3. Untick `plain`. Syntax colours should appear in the diff. Tick `blue-additions`. Added lines should turn from green to blue, with the changed characters in a lighter blue.
4. Under **syntax**, open **Syntax theme**. Each entry should be labelled light or dark, and the first entry should read *from your gitconfig*. Pick a theme built for the other appearance, `GitHub` in a dark window or `Dracula` in a light one. A warning should name the theme and say which appearance it is for, with a **Switch to light** or **Switch to dark** button. Use the button. The window and the diff should change together, and **Appearance → App theme** should show the new choice.
5. Set **Appearance → App theme** to **System**, then change the operating system's appearance while delgui stays open. The window chrome and the diff backgrounds should both follow, with no relaunch.
6. Return the syntax theme to *from your gitconfig*, make the window dark and tick `other-background`. A line under **syntax** should say that your gitconfig asks for GitHub, a light theme, which default the window uses instead and how to use GitHub anyway. The code should stay easy to read. Make the window light: the line should go. Untick `other-background` and return to the appearance you had.
7. Under **delta**, try each **Highlight** choice on the line where `"hi"` becomes `"hello"`. **Characters** should mark only the characters that differ, **Words** the whole word, and **Whole lines** nothing inside the line.
8. Turn **Hunk headers** on. A header row should appear above each difference. Turn it off again.
9. Close Settings and turn **Side by side** off in the toolbar. The gitconfig asks for side by side, so delgui has to stop inheriting it: a notice should say that the view controls now override your gitconfig and that config inheritance was turned off. The diff should become a single column and additions should be green again. In Settings, **Use my [delta] gitconfig** should be unticked, with a line saying that config-defined feature presets are disabled.
10. Tick **Use my [delta] gitconfig** again while the toolbar's **Side by side** is still off. The diff should return to two columns and the toolbar's **Side by side** should turn on to match it. The override notice should go, and the presets should be as you left them in step 3: `plain` unticked, `blue-additions` ticked, with additions blue again.
11. Scroll to the end of Settings, open **Diagnostics**, choose **Copy pipeline shape** and paste it into a scratch note. It should read `git … diff --no-index … | delta …`, with `/dev/fd/N` standing in for the two inputs, and the delta flags should match the toolbar and settings on screen.
12. In a terminal about as wide as the diff, run `HOME="$profile" delta examples/config_before.rs examples/config_after.rs` and compare it with the window. Colours, word-level highlighting and layout should correspond, apart from the colours of the line numbers and the settings you changed in the window. Close delgui and remove `$profile`.

**Evidence to keep.** Capture the first render, the blue-additions render, the theme mismatch warning and the override notice. Keep the pasted pipeline and a terminal capture of the same pair. Note any setting from the gitconfig that the window did not reflect.
