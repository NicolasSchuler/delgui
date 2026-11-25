# Capture three query revisions from another application

**High — The advertised fresh-panel shortcut pasted into the baseline.** I copied the second SQL query in TextEdit, focused delgui's A editor, and pressed `⌘⇧V`. The second query appeared immediately after the first in A. B remained empty and the window still said **Pasted text vs Empty**. I restored A and repeated the shortcut after activating Compare. The text again went into A, which still had keyboard focus. A user who trusts the shortcut can alter the reference they mean to preserve. [Two queries in A with B empty](evidence/clipboard-fallback-in-editor.jpg)

The behavior is consistent with the locked native input backend. Delgui binds the fresh-panel action to a Shift-modified V key event. In egui-winit 0.36.1, `is_paste_command` accepts Command+V even when Shift is held. The input handler emits a paste and returns before emitting the key-press event. [Delgui key binding](../../crates/delgui/src/keys.rs) · [Locked dependency](../../Cargo.lock)

**Proposed fix and check.** Give fresh-panel paste a shortcut the native backend can distinguish from ordinary paste, or handle the distinction before text insertion. With A focused, B empty, and the second query on the system clipboard, verify that the shortcut fills B, selects the A/B comparison, and preserves A byte for byte. Repeat with text selected in A and then with B occupied to exercise creation of C.

**Outcome and limits.** Launching with `--paste --hotkey` put the original query in A. Help listed the global `⌘⇧D` shortcut. I sent it from TextEdit twice through the window-targeted desktop controller. I saw no new panel and could not establish whether macOS received a system-wide keystroke. The global route needs a physical-keyboard check. The in-app `⌘⇧V` behavior above was independently reproducible.

I recovered by explicitly pasting into B, adding C, and pasting there. A/B showed `> 2` becoming `>= 2`. A/C showed `> 2` versus `>= 3`. Returning to B let me read the inclusive two-attempt proposal again. Its chip already showed `sql` through automatic detection. In a separate check with distinguishable labels, I changed a Rust panel's chip from `rs` to `sql`, reopened the control to verify the stored override, then chose **Detect automatically** and saw `rs` return. [Recovered three-query comparison](evidence/clipboard-recovered.jpg) · [Scenario walkthrough](../gui-scenarios/capture-from-another-app.md)

## Second round, 25 November 2026

Rerun after the dependency update on macOS 27.2.1 with the delgui 0.2.0 release build of the working tree at `0053011`, delta 0.22.0, Git 2.56.1 and a disposable profile. **Status: blocked for both capture routes, completed with a deviation for the rest.** The window was driven in the background, through accessibility presses and synthetic input addressed to the delgui window alone. That controller refuses every paste chord and cannot post a system-wide keystroke, so neither `⌘⇧V` on egui-winit 0.36.2 nor delivery of `⌘⇧D` was exercised. Both remain the first things to check by hand.

### Findings

- **Low — The "capture unavailable" notice shows internal debug text.** With one `delgui --hotkey` running, a second one started the same way showed this in the window, at the foot of the keyboard overlay and on stderr: `Global capture unavailable (HotKey already registered: HotKey { mods: Modifiers(META | SHIFT), key: KeyD, id: 37748758 }). In delgui, use ⌘⇧V to paste into a fresh panel.` The fallback instruction is right, but the reason is a Rust debug dump and never says that `⌘⇧D` is held by another application, most likely another delgui window. Map the "already registered" error to a sentence such as "`⌘⇧D` is already in use, possibly by another delgui window". Check by starting two instances with `--hotkey` and reading the notice and the overlay in the second. [Notice in the second window](evidence/r2-capture-shortcut-taken-notice.jpg)
- **Low — The keyboard overlay cuts long lines off at its right edge.** The same message loses the end of its first line in the overlay ("… Modifiers(META | SH"), and the row for clicking a panel letter ends in "compared ag". Wrap these rows inside the overlay. Check at the default window size with capture unavailable. [Clipped overlay](evidence/r2-capture-help-unavailable-clipped.jpg)

### Outcome

`--paste --hotkey` put the original query in A, so reading the clipboard through arboard 3.7 works. With no competing application, registration on global-hotkey 0.10 succeeded: the overlay ended with "⌘⇧D pastes into delgui from anywhere while it runs", and this machine does not report the shortcut as taken. [Registered](evidence/r2-capture-help-shortcut-registered.jpg) The conflict case is described above: the second instance kept working, printed the notice, and showed it in both places the handoff names.

Sending `⌘⇧D` to the TextEdit scratch window left B empty, as in the first review. The chord reached TextEdit's window and not the system shortcut handler, so this says nothing about delivery.

I then typed the second and third queries into B and a new panel C instead of capturing them (deviation). A/B showed `> 2` against `>= 2`. Typing `sql` into B's syntax chip kept the chip at `sql`, and **Detect automatically** left it at `sql` as well, because detection already recognises the query. [Three queries](evidence/r2-capture-three-queries-typed.jpg)

Five screenshots named `r2-capture-global-shortcut-*`, `r2-capture-language-override` and `r2-capture-help-shortcut-unavailable` were already in the evidence folder from an earlier, unfinished session on the same day. They appear to show B and C filled by the global shortcut. I did not produce them and cannot vouch for them.
