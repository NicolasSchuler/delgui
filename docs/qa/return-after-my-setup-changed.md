# Come back after my setup changed

**Task.** You configured delgui weeks ago. Since then you removed a preset from your gitconfig, a syntax theme went away, and a settings file was edited by hand. Start delgui again and check that it tells you what it had to change, keeps everything else, and never brings back the text you compared last time.

**Set up.** Use a [disposable profile](README.md#disposable-profile) with one feature preset. Run the commands from the repository root.

```sh
profile=$(mktemp -d "${TMPDIR:-/tmp}/delgui-profile.XXXXXX")
printf '[delta "quiet"]\n    syntax-theme = none\n' > "$profile/.gitconfig"
delgui_profile() { env -u XDG_CONFIG_HOME -u XDG_DATA_HOME HOME="$profile" delgui "$@"; }
settings_file() { find "$profile" -name app.ron; }
delgui_profile examples/config_before.rs examples/config_after.rs
```

## Walkthrough

1. Open Settings and change these: **App theme** to **Dark**, **Diff size** to 16 pt, **Show** to **Whole file**, **Whitespace** to **Ignore amount**, **Highlight** to **Words**, **Syntax theme** to `Dracula`, and tick the `quiet` preset. In the toolbar, turn **Numbers** off. Leave Settings open, search for `greeting` in the find bar, and quit.
2. Start `delgui_profile` with no files. Every choice from step 1 should be back, and the settings drawer should be open as you left it. Both panels should be empty, with no trace of the two Rust files, and the find field should be empty. Quit.
3. Remove the preset from the gitconfig with `: > "$profile/.gitconfig"` and start `delgui_profile` again. A notice should say that a saved delta feature is no longer defined by your gitconfig and was disabled. Under **Settings → delta**, a line should say that there is no `[delta]` section and delta's own defaults are in use. Quit.
4. Make the saved syntax theme unknown with `sed -i.bak 's/Dracula/NoSuchTheme/' "$(settings_file)"` and start again. A notice should say that the saved syntax theme is no longer available and what delgui returned to. **Syntax theme** should show the automatic entry. Quit.
5. Set impossible sizes with `sed -i.bak -e 's/ui_pt:[0-9.]*/ui_pt:2.0/' -e 's/mono_pt:[0-9.]*/mono_pt:200.0/' "$(settings_file)"` and start again. A notice should say that the saved text sizes were outside the supported range and give the sizes now in use. The interface should be drawn at the smallest allowed size, 10 pt, and the diff at the largest, 24 pt. Both sliders should show those values and still work. Quit.
6. Save a value that this version does not know with `sed -i.bak 's/context:[A-Za-z]*/context:Everything/' "$(settings_file)"` and start again. A notice should name **Show** and say that your other settings are not affected. **Show** should be at **Some context** and every other setting as before. Quit, and check with `grep -c Everything "$(settings_file)"` that the value is still in the file.
7. Cut the settings file short with `file=$(settings_file); head -c 200 "$file" > "$file.cut" && mv "$file.cut" "$file"`. Start again. A notice should say that part of the saved preferences could not be read and name the copy it kept, `app.unreadable.ron` beside the settings file. **Highlight**, which comes before the cut, should still be **Words**. Quit.
8. Replace the settings file with something unreadable: `printf 'not a settings file' > "$(settings_file)"`. Start again. delgui should open with its default preferences and no error dialog, and a notice should say that the saved preferences could not be read and name the copy it kept, `app.unreadable.2.ron` this time. Quit, then check with `head -c 80 "$(settings_file)"` that a valid file was written in its place.
9. Start two instances with `delgui_profile & delgui_profile &`. Set **App theme** to **Light** in the first and quit it. Set **Diff size** to 20 pt in the second and quit it. Start once more. Both changes should have survived: a window that quits rereads the file and writes back only what it changed itself. Remove `$profile`.

**Evidence to keep.** Record the wording of each notice and the state of Settings after every start. Keep a copy of the settings file from steps 4 to 8. Note any change delgui made to your preferences without telling you.
