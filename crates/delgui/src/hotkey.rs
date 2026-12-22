//! Optional system-wide hotkey.
//!
//! On macOS this goes through Carbon's `RegisterEventHotKey`, which needs no
//! accessibility permission. It only works while delgui is running --
//! *launching* the app from a hotkey is a job for launchd, Raycast or a
//! keyboard tool, not something an application can arrange for itself.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

use crate::app::{MAX_PANEL_BYTES, MAX_PANELS};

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

/// A press-time snapshot, an empty clipboard, or a notice explaining a skipped capture.
pub(crate) type Capture = Result<Option<String>, String>;

// Keep at most one press per possible panel, plus a single overflow notice.
const CAPTURE_SLOTS: usize = MAX_PANELS + 1;

pub struct Hotkey {
    _manager: GlobalHotKeyManager,
    target: Arc<CaptureTarget>,
    captures: mpsc::Receiver<Capture>,
}

struct CaptureTarget {
    id: u32,
    ctx: egui::Context,
    sender: mpsc::SyncSender<Capture>,
    /// Includes reads still in progress. The channel itself cannot reserve a
    /// slot before the potentially large clipboard text has been allocated.
    occupied: AtomicUsize,
}

impl CaptureTarget {
    fn new(id: u32, ctx: egui::Context) -> (Self, mpsc::Receiver<Capture>) {
        let (sender, captures) = mpsc::sync_channel(CAPTURE_SLOTS);
        (Self { id, ctx, sender, occupied: AtomicUsize::new(0) }, captures)
    }

    fn handle(&self, event: GlobalHotKeyEvent, clipboard: impl FnOnce() -> Option<String>) {
        if event.id != self.id || event.state != HotKeyState::Pressed {
            return;
        }
        // A later UI frame may see a different clipboard. Reserve first so
        // repeated presses against a full queue never wait or read it again.
        // The channel synchronises the snapshots themselves.
        let Ok(slot) = self.occupied.try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
            (used < CAPTURE_SLOTS).then_some(used + 1)
        }) else {
            return;
        };
        let capture = if slot == MAX_PANELS {
            Err(format!(
                "The capture queue was full after {MAX_PANELS} presses. Check the panels and try again."
            ))
        } else {
            match clipboard() {
                Some(text) if text.len() > MAX_PANEL_BYTES => Err(format!(
                    "Clipboard text exceeds the {} MB panel limit. Copy less text and try again.",
                    MAX_PANEL_BYTES / 1_000_000,
                )),
                text => Ok(text),
            }
        };
        if self.sender.try_send(capture).is_ok() {
            self.ctx.request_repaint();
        } else {
            self.occupied.fetch_sub(1, Ordering::Relaxed);
        }
    }

    fn drain(&self, receiver: &mpsc::Receiver<Capture>) -> Vec<Capture> {
        // Release slots once per batch. A stream of presses cannot keep this
        // frame draining indefinitely or grow its vector beyond the bound.
        let captures: Vec<_> = receiver.try_iter().collect();
        if !captures.is_empty() {
            self.occupied.fetch_sub(captures.len(), Ordering::Relaxed);
        }
        captures
    }
}

impl Hotkey {
    /// Take the queued snapshots and any skipped-capture notices in arrival order.
    pub(crate) fn take_captures(&self) -> Vec<Capture> {
        self.target.drain(&self.captures)
    }

    /// Register the system-wide capture shortcut while this window is alive.
    pub fn register(cc: &eframe::CreationContext<'_>) -> Result<Self, String> {
        let hotkey = HotKey::new(Some(Modifiers::META | Modifiers::SHIFT), Code::KeyD);
        let (target, captures) = CaptureTarget::new(hotkey.id(), cc.egui_ctx.clone());
        let target = Arc::new(target);
        // global-hotkey chooses its process-wide handler on the first event.
        // Install it before registering the key. A failed registration or a
        // closed window must not keep the GUI alive or keep reading the clipboard.
        let window = Arc::downgrade(&target);
        GlobalHotKeyEvent::set_event_handler(Some(move |event| {
            if let Some(target) = window.upgrade() {
                target.handle(event, crate::desktop::clipboard_text);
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
        Ok(Self { _manager: manager, target, captures })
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
        let (target, captures) = CaptureTarget::new(7, ctx);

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
        assert_eq!(target.drain(&captures),
            [Ok(Some("first proposal".into())), Ok(Some("second proposal".into())), Ok(None)]);
    }

    #[test]
    fn full_capture_queue_skips_clipboard_reads_and_recovers_after_draining() {
        let (target, captures) = CaptureTarget::new(7, egui::Context::default());
        let press = GlobalHotKeyEvent { id: 7, state: HotKeyState::Pressed };
        for index in 0..MAX_PANELS {
            target.handle(press, || Some(index.to_string()));
        }
        for _ in 0..100 {
            target.handle(press, || panic!("a full queue must skip the clipboard"));
        }

        let mut batch = target.drain(&captures);
        assert_eq!(batch.len(), MAX_PANELS + 1);
        let notice = batch.pop().unwrap().unwrap_err();
        assert!(notice.contains("queue was full"), "{notice}");
        for (index, capture) in batch.into_iter().enumerate() {
            assert_eq!(capture, Ok(Some(index.to_string())));
        }
        assert!(target.drain(&captures).is_empty());
        target.handle(press, || Some("next".into()));
        assert_eq!(target.drain(&captures), [Ok(Some("next".into()))]);
    }

    #[test]
    fn clipboard_limit_counts_bytes_and_oversized_text_never_enters_the_queue() {
        let (target, captures) = CaptureTarget::new(7, egui::Context::default());
        let press = GlobalHotKeyEvent { id: 7, state: HotKeyState::Pressed };
        target.handle(press, || Some("x".repeat(MAX_PANEL_BYTES)));
        let mut oversized = "private".to_owned();
        oversized.push_str(&"x".repeat(MAX_PANEL_BYTES - 1 - oversized.len()));
        oversized.push('é'); // MAX_PANEL_BYTES characters, one extra UTF-8 byte.
        target.handle(press, || Some(oversized));
        target.handle(press, || Some("later".into()));

        let mut batch = target.drain(&captures).into_iter();
        let exact = batch.next().unwrap().unwrap().unwrap();
        assert_eq!(exact.len(), MAX_PANEL_BYTES);
        let notice = batch.next().unwrap().unwrap_err();
        assert!(notice.contains("panel limit") && !notice.contains("private"), "{notice}");
        assert_eq!(batch.next(), Some(Ok(Some("later".into()))));
        assert!(batch.next().is_none());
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
