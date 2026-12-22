//! The editable result survives leaving Take mode. Its document identity
//! also identifies the history generation, so a restart invalidates old takes.

use std::collections::VecDeque;

use delgui_core::merge::{self, Hunk, Side};

use super::{DocumentId, MAX_PANEL_BYTES, Panel, TextStamp, UNDO_BYTES, UNDO_DEPTH};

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

/// What a result was started from.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Start {
    #[default]
    Nothing,
    /// This version of a panel. What a take does is told by it for as long as
    /// a panel still holds that version.
    Panel(DocumentId, u64),
    /// What Git merges by itself.
    Merge,
}

/// What a result begins with, which is nothing by default.
#[derive(Default)]
pub(super) struct Beginning {
    pub(super) text: String,
    pub(super) language: Option<String>,
    pub(super) start: Start,
    /// Someone typed or edited that text here, so the result can be the last to hold it.
    pub(super) made_here: bool,
}

#[derive(Default)]
pub(super) struct ResultState {
    pub(super) building: bool,
    pub(super) start: Start,
    /// The text it was started from.
    seed: Option<TextStamp>,
    seed_made_here: bool,
    matches_seed: bool,
    /// The text that **Copy** put on the clipboard, until the result changes.
    copied: Option<TextStamp>,
    undo: VecDeque<Take>,
    redo: Vec<Take>,
    undo_bytes: usize,
    cleared_by_edit: bool,
}

impl ResultState {
    pub(super) fn start(&mut self, panel: &mut Panel, beginning: Beginning) {
        let Beginning { text, language, start, made_here } = beginning;
        *self = Self {
            building: true,
            start,
            seed: Some(TextStamp::of(&text)),
            seed_made_here: made_here,
            matches_seed: true,
            ..Self::default()
        };
        panel.replace(text);
        panel.result = true;
        panel.dirty = !panel.text.is_empty();
        panel.language = language;
    }

    /// Another panel was read again, compared again or edited. If it still has the text
    /// that the result was started from, or has it back, it is what a take is told by.
    pub(super) fn recognise(&mut self, panel: &Panel) {
        if let Start::Panel(id, revision) = &mut self.start
            && id.source() == panel.id().source()
            && self.seed.is_some_and(|seed| seed.matches(&panel.text))
        {
            (*id, *revision) = panel.version();
        }
    }

    pub(super) fn changed(&mut self, panel: &Panel) {
        self.matches_seed = self.seed.is_some_and(|seed| seed.matches(&panel.text));
        // For good, even if the next change brings the copied text back.
        self.copied = self.copied.filter(|copied| copied.matches(&panel.text));
    }

    /// **Copy** put all of the text on the clipboard.
    pub(super) fn copied(&mut self, panel: &Panel) {
        self.copied = Some(TextStamp::of(&panel.text));
    }

    /// Another clipboard write happened inside delgui: withdraw the safety
    /// credit for the result unless the clipboard still holds the same text.
    pub(super) fn clipboard_replaced(&mut self, copied: Option<TextStamp>) {
        if self.copied.is_some() && self.copied != copied {
            self.copied = None;
        }
    }

    /// Whether the result holds work that no file has: a difference was taken or something
    /// typed, and it was not saved since. A save counts while the file still holds it.
    pub(super) fn made_here(&self, panel: &Panel) -> bool {
        let saved = panel.saved_to.as_deref().is_some_and(|path| panel.saved_at(path));
        // After a save, going back to the beginning is a change: the file has another version.
        let as_started = self.matches_seed && !self.seed_made_here && panel.saved_to.is_none();
        !as_started && !saved
    }

    /// Whether that work is nowhere else, which is what closing the window asks about.
    /// Copy counts until the result changes. A merge for Git is asked about by a
    /// stricter rule, `App::unsaved_panels`.
    pub(super) fn only_here(&self, panel: &Panel) -> bool {
        self.made_here(panel) && self.copied.is_none()
    }

    pub(super) fn replace_text(&mut self, panel: &mut Panel, text: String) {
        panel.text = text;
        Self::mark_dirty(panel);
    }

    fn mark_dirty(panel: &mut Panel) {
        panel.resniff();
        panel.dirty = panel.saved_snapshot.as_deref() != Some(panel.text.as_str());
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
        self.record(panel, merge::take(&panel.text, &candidate.text, hunk))
    }

    /// Take several differences in one step.
    pub(super) fn take_all(&mut self, panel: &Panel, candidate: &Panel, hunks: &[Hunk]) -> Result<String, NotTaken> {
        self.record(panel, merge::take_all(&panel.text, &[Side { text: &candidate.text, hunks }]))
    }

    fn record(&mut self, panel: &Panel, taken: Option<String>) -> Result<String, NotTaken> {
        let text = taken.ok_or(NotTaken::Outdated)?;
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
