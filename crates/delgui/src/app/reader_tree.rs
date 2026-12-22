//! When a frame goes without its accessibility tree.
//!
//! While a screen reader is attached, egui rebuilds a node for every row of
//! panel text in every frame. With two files of 440 KB that takes about 50 ms,
//! and pointing and scrolling stutter. On macOS any program that asks a window
//! what is under the pointer attaches the same way, and stays until the window
//! closes. Moving the pointer changes no text, so those frames go without a
//! tree. AccessKit keeps the last one, and a complete one follows as soon as
//! the pointer rests.

use std::time::Duration;

use egui::{Event, RawInput};

/// Less text than this is listed in about 3 ms, so it always is.
const LARGE_TEXT: usize = 50 * 1024;

/// How long the pointer rests before the tree is brought up to date, in
/// seconds. egui draws several more frames after a movement by itself.
const REST: f64 = 0.15;

/// Longest continuous span a moving pointer may postpone an AccessKit update,
/// so announcements and scroll-driven updates never stall indefinitely.
const MAX_OMISSION: f64 = 1.0;

#[derive(Default)]
pub(super) struct ReaderTree {
    /// Something was reading the tree in the last frame that had one.
    attached: bool,
    /// When this frame goes without: how much longer the pointer has to rest.
    left_out: Option<Duration>,
    /// When the pointer moved last, if nothing else has happened since.
    moved_at: Option<f64>,
    /// When the current continuous streak of omitted frames began.
    omitting_since: Option<f64>,
}

impl ReaderTree {
    /// Before a frame with this input, this much text in the panels, and whether
    /// non-pointer state changed (e.g. an open dialog, a new message, a finished
    /// comparison, a dropped file or a viewport event).
    pub(super) fn before_frame(
        &mut self,
        ctx: &egui::Context,
        input: &RawInput,
        text_bytes: usize,
        state_changed: bool,
    ) {
        let now = input.time.unwrap_or_else(|| ctx.input(|last| last.time) + f64::from(input.predicted_dt));
        let is_movement = |event: &Event| {
            matches!(event, Event::PointerMoved(_) | Event::MouseMoved(_) | Event::MouseWheel { .. })
        };
        let has_viewport_events = input.viewports.values().any(|viewport| !viewport.events.is_empty());
        let urgent = state_changed
            || !input.dropped_files.is_empty()
            || !input.hovered_files.is_empty()
            || has_viewport_events;
        if urgent || !input.events.iter().all(is_movement) {
            self.moved_at = None;
            self.omitting_since = None;
        } else if !input.events.is_empty() {
            self.moved_at = Some(now);
            self.omitting_since.get_or_insert(now);
        }
        let within_cap = self.omitting_since.is_none_or(|since| now - since < MAX_OMISSION);
        self.left_out = self.moved_at
            .map(|moved_at| moved_at + REST - now)
            .filter(|rest| self.attached && text_bytes > LARGE_TEXT && *rest > 0.0 && within_cap)
            .map(Duration::from_secs_f64);
        if self.left_out.is_some() {
            ctx.disable_accesskit();
        } else if !within_cap {
            self.omitting_since = None;
        }
    }

    /// Whether AccessKit was deliberately paused for the current frame.
    pub(super) fn is_paused(&self) -> bool {
        self.left_out.is_some()
    }

    /// In that frame. egui has read the switch by now, so it goes back at once:
    /// between frames it belongs to the window, which hears who is attached.
    /// It cannot be read, so a reader that leaves right before such a frame is
    /// missed. The tree then stays on, which costs time and nothing else.
    pub(super) fn in_frame(&mut self, ctx: &egui::Context) {
        if let Some(rest) = self.left_out {
            ctx.enable_accesskit();
            ctx.request_repaint_after(rest);
        } else {
            self.attached = ctx.viewport(|viewport| viewport.this_pass.accesskit_state.is_some());
        }
    }
}
