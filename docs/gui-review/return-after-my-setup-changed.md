# Come back after my setup changed

First run on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile, driven in the background. [Scenario walkthrough](../gui-scenarios/return-after-my-setup-changed.md)

**Status: completed as written.** Preferences survive, the text compared last time does not, and the two changes delgui has to make to a saved choice are announced. Three smaller changes are made without a word.

## Findings

- **Low — Out-of-range sizes and an unreadable settings file are corrected silently.** With `ui_pt:2.0` and `mono_pt:200.0` the window opened at 10 pt and 24 pt, which is the documented clamp, and showed no notice. With the file replaced by `not a settings file`, delgui opened with every preference at its default, showed no notice, and on quit wrote a valid default file over the unreadable one, so the earlier preferences are gone with no copy kept. Say once that the saved preferences could not be read and were reset, and keep the unreadable file beside the new one. Check with steps 5 and 6.
- **Low — The "feature disabled" notice does not name the feature.** After the `quiet` preset was removed from the gitconfig the notice read "A saved delta feature is no longer defined by your gitconfig, so it was disabled." Name it: with several presets the user cannot tell which one went.
- **Low — With two windows open, the one closed last overwrites the other's preferences.** I set **Theme** to **Light** in the first instance and closed it; the settings file then held `theme:Light`. I set **Diff size** to 20 pt in the second and closed it; the file then held `theme:System` and `mono_pt:20.0`. The first change was lost. Each window writes its whole view of the preferences on exit. Merge only the fields that changed in this session, or reread the file before writing. Check with step 7.

## Outcome

| Start | Notice | State of Settings |
| --- | --- | --- |
| Step 2, no files | none | Dark, 16 pt diff, **Whole file**, **Ignore amount**, **Words**, `Dracula`, `quiet` ticked, **Numbers** off, drawer open and scrolled where I left it. Both panels empty, no find bar, and the settings file contains neither `greeting` nor a file name. |
| Step 3, empty gitconfig | "A saved delta feature is no longer defined by your gitconfig, so it was disabled." | "No [delta] section in your gitconfig, so delgui is using delta's own defaults." |
| Step 4, `NoSuchTheme` | "The saved delta syntax theme is no longer available, so delgui returned to your gitconfig." | Theme field at *from your gitconfig*; the file then held `syntax_theme:None`. |
| Step 5, sizes 2 and 200 | none | Interface size 10.00 pt, Diff size 24.00 pt, both sliders at their ends. |
| Step 6, unreadable file | none, and no error dialog | all defaults. After quitting, the file began `{ "app": "(theme:System,ui_font:Some((family:\"System Font\"…`. |
| Step 7, two instances | none | see the third finding |

In step 1, with **Numbers** off and side by side at 16 pt, nothing separates the two columns on unchanged lines: the end of the left text runs straight into the start of the right text. The line-number gutter is what normally draws that boundary.

The settings files from steps 4 and 5 were kept during the run and showed `syntax_theme:Some("NoSuchTheme")` before the start and `syntax_theme:None` after it, and `ui_pt:10.0,mono_pt:24.0` after step 5.
