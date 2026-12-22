//! The editable result survives leaving Take mode. Its document identity
//! also identifies the history generation, so a restart invalidates old takes.

use std::collections::VecDeque;

use delgui_core::merge::{self, Hunk};

use super::{DocumentId, MAX_PANEL_BYTES, Panel, UNDO_BYTES, UNDO_DEPTH};

/// Why a difference was not written into the result.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum NotTaken {
    /// It no longer describes what the panels hold.
    Outdated,
    /// The result would be larger than a panel may be.
    TooLarge,
}

struct Take {
    document: DocumentId,
    before: String,
    after: String,
}

impl Take {
    fn bytes(&self) -> usize {
        self.before.len() + self.after.len()
    }
}

#[derive(Default)]
pub(super) struct ResultState {
    pub(super) building: bool,
    seed: Option<String>,
    matches_seed: bool,
    undo: VecDeque<Take>,
    redo: Vec<Take>,
    undo_bytes: usize,
    cleared_by_edit: bool,
}

impl ResultState {
    pub(super) fn start(&mut self, panel: &mut Panel, text: String, language: Option<String>, git: bool) {
        *self = Self {
            building: true,
            seed: git.then(|| text.clone()),
            matches_seed: git,
            ..Self::default()
        };
        panel.replace(text);
        panel.result = true;
        panel.dirty = !panel.text.is_empty();
        panel.language = language;
    }

    pub(super) fn changed(&mut self, panel: &Panel) {
        self.matches_seed = self.seed.as_deref() == Some(panel.text.as_str());
    }

    pub(super) fn untouched(&self) -> bool {
        self.matches_seed && self.undo.is_empty()
    }

    pub(super) fn needs_confirmation(&self, panel: &Panel) -> bool {
        panel.saved_to.is_none() && self.undo.is_empty() && self.seed.as_deref() == Some(&panel.text)
    }

    pub(super) fn replace_text(&mut self, panel: &mut Panel, text: String) {
        panel.text = text;
        Self::mark_dirty(panel);
    }

    fn mark_dirty(panel: &mut Panel) {
        panel.resniff();
        panel.dirty = true;
        panel.edited = panel.path.is_some();
    }

    pub(super) fn typed(&mut self, panel: &mut Panel) {
        Self::mark_dirty(panel);
        self.cleared_by_edit |= !self.undo.is_empty() || !self.redo.is_empty();
        self.clear_history();
    }

    pub(super) fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.undo_bytes = 0;
    }

    pub(super) fn reset_history(&mut self) {
        self.clear_history();
        self.cleared_by_edit = false;
    }

    pub(super) fn take(&mut self, panel: &Panel, candidate: &Panel, hunk: &Hunk) -> Result<String, NotTaken> {
        let text = merge::take(&panel.text, &candidate.text, hunk).ok_or(NotTaken::Outdated)?;
        if text.len() > MAX_PANEL_BYTES {
            return Err(NotTaken::TooLarge);
        }
        let entry = Take { document: panel.id(), before: panel.text.clone(), after: text.clone() };
        self.undo_bytes += entry.bytes();
        self.undo.push_back(entry);
        self.redo.clear();
        self.cleared_by_edit = false;
        while self.undo.len() > UNDO_DEPTH || self.undo_bytes > UNDO_BYTES {
            let Some(dropped) = self.undo.pop_front() else { break };
            self.undo_bytes -= dropped.bytes();
        }
        Ok(text)
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[cfg(test)]
    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub(super) fn undo_unavailable_reason(&self) -> &'static str {
        if self.cleared_by_edit {
            "Editing the result cleared the take history"
        } else {
            "Nothing taken yet"
        }
    }

    pub(super) fn undo(&mut self, panel: &Panel) -> Result<Option<String>, &'static str> {
        let Some(entry) = self.undo.pop_back() else { return Ok(None) };
        self.undo_bytes -= entry.bytes();
        if entry.document != panel.id() || panel.text != entry.after {
            self.clear_history();
            return Err("Undo was cleared because the result changed after that take. Your newer edits were kept.");
        }
        let before = entry.before.clone();
        self.redo.push(entry);
        Ok(Some(before))
    }

    pub(super) fn redo(&mut self, panel: &Panel) -> Result<Option<String>, &'static str> {
        let Some(entry) = self.redo.pop() else { return Ok(None) };
        if entry.document != panel.id() || panel.text != entry.before {
            self.clear_history();
            return Err("Redo was cleared because the result changed. Your newer edits were kept.");
        }
        let after = entry.after.clone();
        self.undo_bytes += entry.bytes();
        self.undo.push_back(entry);
        Ok(Some(after))
    }
}
