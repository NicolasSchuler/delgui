//! Optional system-wide hotkey.
//!
//! On macOS this goes through Carbon's `RegisterEventHotKey`, which needs no
//! accessibility permission. It only works while delgui is running --
//! *launching* the app from a hotkey is a job for launchd, Raycast or a
//! keyboard tool, not something an application can arrange for itself.

use std::sync::{Arc, mpsc};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

#[cfg(any(target_os = "linux", test))]
mod linux;

/// The capture shortcut in both spellings, macOS first. Both, for the reason
/// `keys::Binding` keeps both: the hand-written docs are checked against them
/// on every platform. Not a `keys::Binding`, because it is not a key the window
/// sees -- the system delivers it while another app has focus.
pub const CHORD: (&str, &str) = ("⌘⇧D", "Super+Shift+D");

/// The capture shortcut as this platform writes it.
pub const LABEL: &str = if cfg!(target_os = "macos") { CHORD.0 } else { CHORD.1 };

pub fn unavailable_message(reason: &str) -> String {
    format!("Global capture unavailable ({reason}). In delgui, use {} to paste into a fresh panel.",
        crate::keys::paste_panel_label())
}

/// Why registering the shortcut failed, as words for [`unavailable_message`].
///
/// The collision is the failure people actually meet -- a second delgui started
/// with `--hotkey` -- and global-hotkey formats it as a `Debug` dump of the
/// chord, `HotKey { mods: Modifiers(META | SHIFT), key: KeyD, id: … }`, which
/// never says that the shortcut is simply taken.
fn describe(error: &global_hotkey::Error) -> String {
    match error {
        global_hotkey::Error::AlreadyRegistered(_) => {
            format!("{LABEL} is already in use, possibly by another delgui window")
        }
        other => other.to_string(),
    }
}

pub struct Hotkey {
    _manager: GlobalHotKeyManager,
    _target: Arc<CaptureTarget>,
    pub captures: mpsc::Receiver<Option<String>>,
}

struct CaptureTarget {
    id: u32,
    ctx: egui::Context,
    sender: mpsc::Sender<Option<String>>,
}

impl CaptureTarget {
    fn handle(&self, event: GlobalHotKeyEvent, clipboard: impl FnOnce() -> Option<String>) {
        if event.id == self.id && event.state == HotKeyState::Pressed {
            // A later UI frame may see a different clipboard. Queue this press's
            // text first so the frame we wake can immediately consume it.
            if self.sender.send(clipboard()).is_ok() {
                self.ctx.request_repaint();
            }
        }
    }
}

impl Hotkey {
    /// Register the system-wide capture shortcut while this window is alive.
    pub fn register(cc: &eframe::CreationContext<'_>) -> Result<Self, String> {
        let hotkey = HotKey::new(Some(Modifiers::META | Modifiers::SHIFT), Code::KeyD);
        let (sender, captures) = mpsc::channel();
        let target = Arc::new(CaptureTarget {
            id: hotkey.id(),
            ctx: cc.egui_ctx.clone(),
            sender,
        });
        // global-hotkey chooses its process-wide handler on the first event.
        // Install it before registering the key. A failed registration or a
        // closed window must not keep the GUI alive or keep reading the clipboard.
        let window = Arc::downgrade(&target);
        GlobalHotKeyEvent::set_event_handler(Some(move |event| {
            if let Some(target) = window.upgrade() {
                target.handle(event, crate::clipboard_text);
            }
        }));

        #[cfg(target_os = "linux")]
        let manager = linux::register(cc, hotkey)?;
        #[cfg(not(target_os = "linux"))]
        let manager = {
            let manager = GlobalHotKeyManager::new().map_err(|e| describe(&e))?;
            manager.register(hotkey).map_err(|e| describe(&e))?;
            manager
        };
        Ok(Self { _manager: manager, _target: target, captures })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_presses_wake_an_idle_window_with_each_clipboard_snapshot() {
        let ctx = egui::Context::default();
        for _ in 0..3 {
            ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        }
        let (wake, woken) = mpsc::channel();
        ctx.set_request_repaint_callback(move |_| { wake.send(()).unwrap(); });
        let (sender, captures) = mpsc::channel();
        let target = CaptureTarget { id: 7, ctx, sender };

        for event in [
            GlobalHotKeyEvent { id: 7, state: HotKeyState::Released },
            GlobalHotKeyEvent { id: 8, state: HotKeyState::Pressed },
        ] {
            target.handle(event, || panic!("only our press should read the clipboard"));
        }
        assert!(woken.try_recv().is_err());
        let press = GlobalHotKeyEvent { id: 7, state: HotKeyState::Pressed };
        target.handle(press, || Some("first proposal".into()));
        assert!(woken.try_recv().is_ok(), "the press must wake an idle event loop");
        target.handle(press, || Some("second proposal".into()));
        target.handle(press, || None);
        assert_eq!(captures.try_iter().collect::<Vec<_>>(),
            [Some("first proposal".into()), Some("second proposal".into()), None]);
    }

    /// The notice used to quote global-hotkey's own text for a collision, which
    /// is a `Debug` dump of the chord.
    #[test]
    fn a_taken_shortcut_is_explained_in_words_and_keeps_the_fallback() {
        let taken = global_hotkey::Error::AlreadyRegistered(HotKey::new(
            Some(Modifiers::META | Modifiers::SHIFT), Code::KeyD,
        ));
        let message = unavailable_message(&describe(&taken));
        assert!(message.contains(&format!("{LABEL} is already in use")), "{message}");
        assert!(message.contains("another delgui window"), "{message}");
        assert!(!message.contains("HotKey") && !message.contains("Modifiers"), "{message}");
        assert!(message.contains(crate::keys::paste_panel_label()), "{message}");
        // Any other failure keeps the library's own sentence.
        let other = global_hotkey::Error::FailedToRegister("no display".into());
        assert_eq!(describe(&other), other.to_string());
    }
}
