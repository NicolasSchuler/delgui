//! What delgui asks the desktop for while it runs: a file to open, a place to
//! save to, the clipboard's text, and where a drag is.
//!
//! In one place so that tests can answer. Under `cfg(test)` nothing here opens
//! a dialog or reads the clipboard of whoever runs the suite: a test queues its
//! answers in `answers`, and a question nobody expected is answered the way
//! Cancel answers it.

use std::ffi::OsString;
#[cfg(not(test))]
use std::path::PathBuf;
#[cfg(all(not(test), target_os = "linux"))]
use std::sync::Mutex;

/// Where the pointer is while files are dragged over the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DragAt {
    /// Inside the window's content area, in physical-independent points from its top left.
    At(egui::Pos2),
    /// The desktop reported that the pointer is outside the window's content area
    /// (for example over the macOS title bar).
    #[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
    Outside,
    /// The desktop does not report pointer positions during a drag (e.g. X11).
    Unknown,
}

/// The file picked in the system's open dialog, or `None` for Cancel.
#[cfg(not(test))]
pub fn choose_file() -> Option<PathBuf> {
    rfd::FileDialog::new().pick_file()
}

/// The path picked in the system's save dialog, or `None` for Cancel. It
/// proposes `name`, and starts in `folder` if there is one.
#[cfg(not(test))]
pub fn choose_destination(name: String, folder: Option<PathBuf>) -> Option<PathBuf> {
    let dialog = rfd::FileDialog::new().set_file_name(name);
    match folder {
        Some(folder) => dialog.set_directory(folder),
        None => dialog,
    }
    .save_file()
}

/// The clipboard's contents as text, or `None` if the clipboard cannot be
/// opened or holds no text.
///
/// Every failure folds into `None`, because all callers have the same answer to
/// all of them: there is nothing to paste.
#[cfg(not(test))]
pub fn clipboard_text() -> Option<String> {
    pasteable(arboard::Clipboard::new().ok()?.get_text().ok()?)
}

/// Write `text` to the system clipboard, returning an error if the clipboard
/// cannot be accessed or updated.
#[cfg(not(test))]
pub fn copy_text(ctx: &egui::Context, text: String) -> Result<(), String> {
    // On Wayland, `egui-winit`'s smithay-clipboard owns the focused display
    // connection; `arboard` without `wayland-data-control` only speaks X11.
    if cfg!(target_os = "linux") && on_wayland(|name| std::env::var_os(name)) {
        ctx.copy_text(text);
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        // Keep one X11 clipboard owner alive for the process lifetime so the
        // selection does not vanish when a temporary `arboard::Clipboard` drops.
        static X11_CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
        let mut guard = X11_CLIPBOARD.lock().unwrap_or_else(|poison| poison.into_inner());
        if guard.is_none() {
            *guard = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
        }
        if let Some(clipboard) = guard.as_mut() {
            if let Err(first_err) = clipboard.set_text(text.clone()) {
                // Reconnect once in case the X11 clipboard handle went stale.
                match arboard::Clipboard::new() {
                    Ok(mut fresh) => {
                        let res = fresh.set_text(text).map_err(|e| e.to_string());
                        *guard = Some(fresh);
                        return res;
                    }
                    Err(_) => return Err(first_err.to_string()),
                }
            }
            return Ok(());
        }
        Err("clipboard unavailable".into())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = ctx;
        arboard::Clipboard::new()
            .and_then(|mut clipboard| clipboard.set_text(text))
            .map_err(|e| e.to_string())
    }
}

/// Where the pointer is while files are dragged over the window, in points from its
/// top left corner. `DragAt::Unknown` if the desktop does not say, and only macOS
/// reports it: on X11 winit learns the position and keeps it to itself.
#[cfg(not(test))]
pub fn dragging_at() -> DragAt {
    #[cfg(target_os = "macos")]
    let at = match crate::pointer::in_window() {
        crate::pointer::Found::At(pos) => DragAt::At(pos),
        crate::pointer::Found::Outside => DragAt::Outside,
        crate::pointer::Found::Unknown => DragAt::Unknown,
    };
    #[cfg(not(target_os = "macos"))]
    let at = DragAt::Unknown;
    at
}

/// Whether a file can be dropped on the window. winit has no drag and drop on
/// Wayland, so nothing may invite to it there.
#[cfg(not(test))]
pub fn takes_drops() -> bool {
    !(cfg!(target_os = "linux") && on_wayland(|name| std::env::var_os(name)))
}

/// Whether winit opens its windows on Wayland, by the rule it uses itself. It
/// prefers Wayland to X11 where there are both.
pub(crate) fn on_wayland(variable: impl Fn(&str) -> Option<OsString>) -> bool {
    ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"].into_iter().any(|name| variable(name).is_some_and(|value| !value.is_empty()))
}

/// Text worth pasting, which the empty string is not.
///
/// An emptied clipboard does not read as "no text": arboard answers
/// `Ok("")` after `pbcopy </dev/null`. Passed on as text, that skipped the
/// paste without the notice that says it was skipped.
fn pasteable(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
pub use answers::{choose_destination, choose_file, clipboard_text, copy_text, dragging_at, takes_drops};

/// The desktop as a test sets it up, one per test thread.
#[cfg(test)]
pub mod answers {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::path::PathBuf;

    use super::DragAt;

    thread_local! {
        static PATHS: RefCell<VecDeque<PathBuf>> = const { RefCell::new(VecDeque::new()) };
        static CLIPBOARD: RefCell<String> = const { RefCell::new(String::new()) };
        static COPY_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
        static PROPOSED: RefCell<Vec<(String, Option<PathBuf>)>> = const { RefCell::new(Vec::new()) };
        static DRAGGING_AT: Cell<DragAt> = const { Cell::new(DragAt::Unknown) };
        static TAKES_DROPS: Cell<bool> = const { Cell::new(true) };
    }

    /// Reset all queued desktop answers on this test thread.
    pub fn clear() {
        PATHS.with_borrow_mut(VecDeque::clear);
        CLIPBOARD.with_borrow_mut(String::clear);
        COPY_ERROR.with_borrow_mut(|err| *err = None);
        PROPOSED.with_borrow_mut(Vec::clear);
        DRAGGING_AT.set(DragAt::Unknown);
        TAKES_DROPS.set(true);
    }

    /// The next file dialog, to open or to save, answers with this path.
    pub fn next_path(path: impl Into<PathBuf>) {
        PATHS.with_borrow_mut(|paths| paths.push_back(path.into()));
    }

    /// Put text on the clipboard that `clipboard_text` reads.
    pub fn copy(text: &str) {
        CLIPBOARD.with_borrow_mut(|clipboard| text.clone_into(clipboard));
    }

    /// Make `copy_text` fail with this error until cleared with `None`.
    pub fn fail_copy(error: Option<&str>) {
        COPY_ERROR.with_borrow_mut(|slot| *slot = error.map(str::to_owned));
    }

    /// The name and folder every save dialog so far has proposed.
    pub fn proposed() -> Vec<(String, Option<PathBuf>)> {
        PROPOSED.with_borrow(Clone::clone)
    }

    /// Say from now on where a drag is (or whether it is outside or unknown).
    pub fn drag_at(at: DragAt) {
        DRAGGING_AT.set(at);
    }

    /// Be a desktop on which nothing can be dropped on the window.
    pub fn refuse_drops() {
        TAKES_DROPS.set(false);
    }

    pub fn dragging_at() -> DragAt {
        DRAGGING_AT.get()
    }

    pub fn takes_drops() -> bool {
        TAKES_DROPS.get()
    }

    pub fn choose_file() -> Option<PathBuf> {
        PATHS.with_borrow_mut(VecDeque::pop_front)
    }

    pub fn choose_destination(name: String, folder: Option<PathBuf>) -> Option<PathBuf> {
        PROPOSED.with_borrow_mut(|proposed| proposed.push((name, folder)));
        PATHS.with_borrow_mut(VecDeque::pop_front)
    }

    pub fn clipboard_text() -> Option<String> {
        super::pasteable(CLIPBOARD.with_borrow(Clone::clone))
    }

    pub fn copy_text(ctx: &egui::Context, text: String) -> Result<(), String> {
        if let Some(err) = COPY_ERROR.with_borrow(Clone::clone) {
            return Err(err);
        }
        CLIPBOARD.with_borrow_mut(|clipboard| text.clone_into(clipboard));
        ctx.copy_text(text);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_emptied_clipboard_holds_no_text_to_paste() {
        assert_eq!(super::pasteable(String::new()), None);
        assert_eq!(super::pasteable(" \n".into()).as_deref(), Some(" \n"));
    }

    #[test]
    fn wayland_is_used_wherever_it_is_offered() {
        for (display, socket, wayland) in [
            (Some("wayland-0"), None, true), (None, Some("3"), true), (Some(""), Some("3"), true),
            (None, None, false), (Some(""), Some(""), false),
        ] {
            let answer = super::on_wayland(|name| match name {
                "WAYLAND_DISPLAY" => display.map(Into::into),
                "WAYLAND_SOCKET" => socket.map(Into::into),
                other => panic!("winit does not look at {other}"),
            });
            assert_eq!(answer, wayland, "{display:?}, {socket:?}");
        }
    }
}
