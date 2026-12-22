//! Positions belong to an ordered pair of documents. Navigation commands
//! waiting for the next layout must never be replayed against a different pair.

use std::collections::HashMap;
use std::ops::Range;

use super::{DocumentId, Panel, moved_cursor};

type Pair = (DocumentId, DocumentId);

/// Lines that the user was led to, for the editor that shows them.
pub(super) struct Place {
    /// The version of the panel's text. An edit makes it another one, and the
    /// place is forgotten.
    pub(super) version: (DocumentId, u64),
    /// An empty range is the place between two lines.
    pub(super) lines: Range<usize>,
    /// The characters of the text that Find was looking for.
    pub(super) found: Option<Range<usize>>,
    /// The editor still has to go there.
    pub(super) reveal: bool,
}

/// Lines of the baseline to go to, once an up-to-date comparison can say which
/// difference is there.
pub(super) struct Wanted {
    pub(super) lines: Range<usize>,
    /// Without a difference in these very lines, go to the nearest one. Otherwise stay.
    pub(super) or_near: bool,
}

#[derive(Default)]
pub(super) struct Navigation {
    active: Option<Pair>,
    positions: HashMap<Pair, (usize, usize)>,
    pub(super) hunk_cursor: usize,
    pub(super) find_cursor: usize,
    pub(super) reveal_hunk: bool,
    pub(super) wanted: Option<Wanted>,
    /// After a take, go on with the next change as soon as the new comparison
    /// can say which one that is.
    pub(super) moving_on: bool,
    /// Where the difference that was gone to is in its two texts.
    pub(super) places: Vec<Place>,
    pub(super) pending_find_move: isize,
    pub(super) find_jump: bool,
    pub(super) diff_offset: f32,
    pub(super) pending_offset: Option<f32>,
    pub(super) restore_offset: Option<f32>,
}

impl Navigation {
    pub(super) fn select(&mut self, panels: &[Panel], reference: usize, shown: usize) -> bool {
        let pair = (panels[reference].id(), panels[shown].id());
        let Some(old) = self.active.replace(pair) else { return false };
        if old == pair {
            return false;
        }
        let mut positions = std::mem::take(&mut self.positions);
        positions.insert(old, (self.hunk_cursor, self.find_cursor));
        let present = |id| panels.iter().any(|panel| panel.id() == id);
        positions.retain(|&(left, right), _| present(left) && present(right));
        let (hunk_cursor, find_cursor) = positions.remove(&pair).unwrap_or_default();
        *self = Self { active: Some(pair), positions, hunk_cursor, find_cursor, ..Default::default() };
        true
    }

    pub(super) fn move_change(&mut self, count: usize, direction: isize) {
        if count > 0 {
            self.hunk_cursor = moved_cursor(self.hunk_cursor, count, direction);
            self.reveal_hunk = true;
        }
    }

    pub(super) fn query_changed(&mut self) {
        for (_, cursor) in self.positions.values_mut() {
            *cursor = 0;
        }
        self.find_cursor = 0;
        self.find_jump = true;
    }

    /// The new scroll offset is only valid after the post-take render lands.
    pub(super) fn took(&mut self, top: f32, height: f32) {
        if self.diff_offset > top {
            self.pending_offset = Some((self.diff_offset - height).max(top));
        }
    }
}
