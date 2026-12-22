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
#[derive(Clone)]
pub(super) struct Wanted {
    pub(super) lines: Range<usize>,
    /// Without a difference in these very lines, go to the nearest one. Otherwise stay.
    pub(super) or_near: bool,
}

#[derive(Default)]
pub(super) struct Navigation {
    active: Option<Pair>,
    positions: HashMap<Pair, (usize, usize)>,
    /// The current difference: the one that is marked, and that the keyboard takes.
    pub(super) hunk_cursor: usize,
    /// The differences that had a row on screen when the diff was last drawn.
    pub(super) in_view: Range<usize>,
    /// The part of the diff that was on screen then, in points from its top.
    view: Option<Range<f32>>,
    /// The current difference may be out of view: it has the place of one that was
    /// taken, and work goes on there, or its button has just got the keyboard. Only
    /// until the diff is scrolled.
    waits: bool,
    /// Tab was pressed on the diff: the take button of the current difference gets the
    /// keyboard as soon as it can be used.
    pub(super) enters: bool,
    /// The difference whose take button has the keyboard.
    on_button: Option<usize>,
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
    /// How far the diff is scrolled to the side. Only one column can be wider than the view.
    pub(super) diff_sideways: f32,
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
        if count == 0 {
            return;
        }
        // The one a take has left out of view has not been looked at yet.
        let ahead = if direction < 0 { self.hunk_cursor < self.in_view.start } else { self.hunk_cursor >= self.in_view.end };
        if !(self.waits && ahead) {
            self.hunk_cursor = moved_cursor(self.hunk_cursor, count, direction);
        }
        self.reveal_hunk = true;
    }

    /// `view` is the part of the diff that is on screen. If it leaves out the current
    /// difference, the nearest one in it takes over, so that the keyboard acts on what is seen.
    ///
    /// `boxes` says where each difference starts and how high it is. The first `gap`
    /// points of that are for its take button, and the rest is rows as high as `row`.
    pub(super) fn drawn(
        &mut self,
        view: Range<f32>,
        boxes: &[(f32, f32)],
        gap: f32,
        row: f32,
        programmatic_scroll: bool,
    ) {
        self.waits &= programmatic_scroll
            || self.view.as_ref().is_some_and(|before| before.start == view.start);
        // Less than half a row does not show what it says.
        let least = (row / 2.0).min(view.end - view.start);
        self.in_view = boxes.partition_point(|(top, height)| top + height < view.start + least)
            ..boxes.partition_point(|(top, _)| top + gap <= view.end - least);
        if !self.waits && !self.in_view.contains(&self.hunk_cursor) {
            let whole = boxes.partition_point(|(top, _)| *top < view.start)
                ..boxes.partition_point(|(top, height)| top + height <= view.end);
            let near = if whole.is_empty() { &self.in_view } else { &whole };
            let last = near.end.saturating_sub(1).max(near.start);
            self.hunk_cursor = self.hunk_cursor.clamp(near.start, last).min(boxes.len().saturating_sub(1));
        }
        self.view = Some(view);
    }

    /// What the keyboard goes to becomes the current difference, and stays it until
    /// Previous, Next or the view moves on. Asked for in every frame after [`Self::drawn`],
    /// because egui moves the focus backwards only after the button has been drawn.
    pub(super) fn keyboard_is_on(&mut self, button: Option<usize>) {
        if let Some(n) = button.filter(|_| button != self.on_button) {
            self.hunk_cursor = n;
            self.enters = false;
            // A button at the lower edge has its lines below the view.
            if !self.in_view.contains(&n) {
                self.waits = true;
                self.reveal_hunk = true;
            }
        }
        self.on_button = button;
    }

    /// Something else is shown in place of the diff.
    pub(super) fn not_drawn(&mut self) {
        self.view = None;
        self.in_view = 0..0;
    }

    /// Whether the diff was on screen when the window was last drawn.
    pub(super) fn is_drawn(&self) -> bool {
        self.view.is_some()
    }

    /// Whether the top of the current difference was on screen then, down to the end
    /// of the row with its take button.
    pub(super) fn shows_button(&self, boxes: &[(f32, f32)], gap: f32) -> bool {
        boxes.get(self.hunk_cursor).zip(self.view.as_ref())
            .is_some_and(|(&(top, _), view)| view.start <= top && top + gap <= view.end)
    }

    pub(super) fn query_changed(&mut self) {
        for (_, cursor) in self.positions.values_mut() {
            *cursor = 0;
        }
        self.find_cursor = 0;
        self.find_jump = true;
    }

    /// Difference `index` was taken. The next comparison has the one after it in its place.
    pub(super) fn took(&mut self, index: usize, boxes: &[(f32, f32)]) {
        self.hunk_cursor = index;
        self.waits = true;
        // The new scroll offset is only valid after the post-take render lands.
        if let Some(&(top, height)) = boxes.get(index) && self.diff_offset > top {
            self.pending_offset = Some((self.diff_offset - height).max(top));
        }
    }
}
