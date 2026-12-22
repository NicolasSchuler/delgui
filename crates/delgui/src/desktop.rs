//! What delgui asks the desktop for while it runs: a file to open, a place to
//! save to, and the clipboard's text.
//!
//! In one place so that tests can answer. Under `cfg(test)` nothing here opens
//! a dialog or reads the clipboard of whoever runs the suite: a test queues its
//! answers in [`answers`], and a question nobody expected is answered the way
//! Cancel answers it.

#[cfg(not(test))]
use std::path::PathBuf;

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
/// Every failure folds into `None` because both callers -- `--paste` at launch
/// and pasting into a fresh panel -- have the same answer to all of them: there
/// is nothing to paste. Both say so; the second points at dropping a file.
#[cfg(not(test))]
pub fn clipboard_text() -> Option<String> {
    pasteable(arboard::Clipboard::new().ok()?.get_text().ok()?)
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
pub use answers::{choose_destination, choose_file, clipboard_text};

/// The desktop as a test sets it up, one per test thread.
#[cfg(test)]
pub mod answers {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::path::PathBuf;

    thread_local! {
        static PATHS: RefCell<VecDeque<PathBuf>> = const { RefCell::new(VecDeque::new()) };
        static CLIPBOARD: RefCell<String> = const { RefCell::new(String::new()) };
        static PROPOSED: RefCell<Vec<(String, Option<PathBuf>)>> = const { RefCell::new(Vec::new()) };
    }

    /// The next file dialog, to open or to save, answers with this path.
    pub fn next_path(path: impl Into<PathBuf>) {
        PATHS.with_borrow_mut(|paths| paths.push_back(path.into()));
    }

    /// Put text on the clipboard that `clipboard_text` reads.
    pub fn copy(text: &str) {
        CLIPBOARD.with_borrow_mut(|clipboard| text.clone_into(clipboard));
    }

    /// The name and folder every save dialog so far has proposed.
    pub fn proposed() -> Vec<(String, Option<PathBuf>)> {
        PROPOSED.with_borrow(Clone::clone)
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
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_emptied_clipboard_holds_no_text_to_paste() {
        assert_eq!(super::pasteable(String::new()), None);
        assert_eq!(super::pasteable(" \n".into()).as_deref(), Some(" \n"));
    }
}
