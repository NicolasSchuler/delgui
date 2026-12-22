//! Git keeps one destination even when the user discards and rebuilds the result.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::files::{atomic_write, matches_snapshot, paths_refer_to_same_file, save_destination, target_bytes};
use super::{MergeTool, Panel};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SaveAction {
    Save,
    SaveAs,
    Export,
}

/// How a request to save the result ended.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum SaveOutcome {
    Saved,
    /// The file dialog was closed without choosing a file.
    Cancelled,
    /// A question came up that has to be answered first. It is on screen now.
    NeedsConfirmation,
    /// Nothing was written, for this reason.
    Refused(String),
}

enum Expected {
    Missing,
    Initial(Vec<u8>),
    Written(Arc<str>),
    Unreadable(String),
}

pub(super) struct MergeSession {
    pub(super) merged: PathBuf,
    resolved: Arc<AtomicBool>,
    expected: Expected,
}

// A dangling symlink is an existing entry and rename would replace it.
fn entry_missing(path: &Path) -> bool {
    path.symlink_metadata().is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

impl MergeSession {
    pub(super) fn open(tool: MergeTool) -> Self {
        let expected = match target_bytes(&tool.merged) {
            Ok(bytes) => Expected::Initial(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound && entry_missing(&tool.merged) => Expected::Missing,
            Err(error) => Expected::Unreadable(error.to_string()),
        };
        Self { merged: tool.merged, resolved: tool.resolved, expected }
    }

    pub(super) fn record_save(&mut self, snapshot: Arc<str>) {
        self.expected = Expected::Written(snapshot);
    }

    pub(super) fn has_written(&self) -> bool {
        matches!(self.expected, Expected::Written(_))
    }

    pub(super) fn is_saved(&self, result: Option<&Panel>) -> bool {
        self.has_written() && result.is_some_and(|panel| panel.saved_at(&self.merged))
    }

    pub(super) fn publish(&self, result: Option<&Panel>) -> bool {
        let resolved = self.is_saved(result);
        self.resolved.store(resolved, Ordering::Relaxed);
        resolved
    }

    pub(super) fn published(&self) -> bool {
        self.resolved.load(Ordering::Relaxed)
    }

    fn unchanged(&self) -> io::Result<bool> {
        let result = match &self.expected {
            Expected::Missing => return Ok(entry_missing(&self.merged)),
            Expected::Initial(bytes) => matches_snapshot(&self.merged, bytes),
            Expected::Written(text) => matches_snapshot(&self.merged, text.as_bytes()),
            Expected::Unreadable(error) => return Err(io::Error::other(error.clone())),
        };
        match result {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            other => other,
        }
    }

    pub(super) fn overwrite_refusal(&self) -> Option<String> {
        let target = self.merged.display();
        let problem = match self.unchanged() {
            Ok(true) => return None,
            Ok(false) => format!("{target} changed outside delgui."),
            Err(error) => format!("Could not verify {target} before saving. {error}"),
        };
        Some(format!(
            "{problem} Nothing was overwritten. Use Export copy… to keep the result separately, \
             or choose Git's exact target there to confirm replacing it."
        ))
    }

    /// Save the version another program wrote before Git can restore its backup.
    pub(super) fn preserve_disk_copy(&self, destination: &Path) -> io::Result<()> {
        if paths_refer_to_same_file(destination, &self.merged) {
            return Err(io::Error::other("Choose a separate file for the disk copy."));
        }
        let bytes = target_bytes(&self.merged)?;
        atomic_write(&save_destination(destination, Some(&self.merged))?, &bytes)
    }
}
