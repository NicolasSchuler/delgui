# Use delgui on a Linux desktop

**Task.** You moved from a Mac to a Linux workstation. Run the everyday comparison there and check the places where the platforms differ: how shortcuts are written and delivered, clipboard capture from other applications, file dialogs, and where preferences are kept.

**Set up.** Use a Linux desktop with delta, Git 2.42 or newer (with named pipe support) and the delgui build under review on `PATH`. Run the scenario once in an X11 session and once in a Wayland session, and note which is which with `echo "$XDG_SESSION_TYPE"`. Work from the repository root. The [December checks](../coverage-and-performance-plan.md#native-validation) used Xvfb with Openbox and headless Weston. Record any differences on a physical desktop.

## Walkthrough

1. Run `delgui --help`. Every chord should be written with `Ctrl`, `Alt` and `Shift`, and the capture shortcut as `Super+Shift+D`. No macOS key symbol should appear.
2. Run `delgui --hotkey examples/config_before.rs examples/config_after.rs`. In a Wayland session, a notice in the window and a line in the terminal should say that global capture is unavailable because an X11 desktop is required, and name `Ctrl+Shift+V` as the way to paste into a fresh panel. The keyboard overlay, opened with `Ctrl+/`, should carry the same explanation for as long as the window is open.
3. In an X11 session, the same launch should register the shortcut. Copy a line of text in another application and press `Super+Shift+D` while that application has focus. delgui should come forward with the text in a new panel C. If the desktop or another program already owns the chord, delgui should say so in the window instead.
4. Open the keyboard overlay and read every row. Chords should be spelled out in words, and no label in the overlay, toolbar or menus should contain an empty box where a symbol is missing.
5. Press `Ctrl+Alt+Down` and `Ctrl+Alt+Up`. **Observe.** Many desktops reserve these for switching workspaces. Record whether delgui received them. Confirm that the **Previous difference** and **Next difference** buttons walk the differences either way.
6. Use B's **⋯ → Open…** and load `examples/config_variant.rs`. The desktop's own file dialog should open, and after choosing the file B should hold it. Then choose **Combine…**, start from A, take one difference and press `Ctrl+S`. The save dialog should open in the `examples` folder. Save under a new name in a scratch location.
7. Choose **Copy** on the result and paste into another application. Then quit delgui. It should not ask anything, because the result was copied. **Observe.** Paste again after it has exited and record whether the clipboard still holds the text.
8. Start `delgui` again and change **App theme** in Settings. Quit, and check that `~/.local/share/delgui/app.ron` exists, or `$XDG_DATA_HOME/delgui/app.ron` if that variable is set. Start once more and confirm the theme was kept.
9. Open two files with `delgui --watch`, then edit and save one of them three times in a row with an editor that replaces the file on save, such as Vim or gedit. The diff should follow all three saves, with the panel header saying **following** throughout.
10. On a display with fractional scaling, scroll through a diff with coloured backgrounds on consecutive lines. The backgrounds should meet without hairline gaps, and text should be sharp.
11. Start `delgui` and drag two files from the file manager over the window. In the X11 session, A and B should be outlined and a line in the diff area should say that the files will open there. In the Wayland session, nothing in the window should mention dropping a file.

**Evidence to keep.** Record the distribution, desktop environment, session type and scale factor for each run. Capture the capture-unavailable notice, the keyboard overlay and one diff. List every chord the desktop intercepted before delgui saw it.
