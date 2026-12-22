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

#[derive(Default)]
pub(super) struct ReaderTree {
    /// Something was reading the tree in the last frame that had one.
    attached: bool,
    /// When this frame goes without: how much longer the pointer has to rest.
    left_out: Option<Duration>,
    /// When the pointer moved last, if nothing else has happened since.
    moved_at: Option<f64>,
}

impl ReaderTree {
    /// Before a frame with this input and this much text in the panels.
    pub(super) fn before_frame(&mut self, ctx: &egui::Context, input: &RawInput, text_bytes: usize) {
        let now = input.time.unwrap_or_else(|| ctx.input(|last| last.time) + f64::from(input.predicted_dt));
        let is_movement = |event: &Event| {
            matches!(event, Event::PointerMoved(_) | Event::MouseMoved(_) | Event::MouseWheel { .. })
        };
        if !input.events.iter().all(is_movement) {
            self.moved_at = None;
        } else if !input.events.is_empty() {
            self.moved_at = Some(now);
        }
        self.left_out = self.moved_at
            .map(|moved_at| moved_at + REST - now)
            .filter(|rest| self.attached && text_bytes > LARGE_TEXT && *rest > 0.0)
            .map(Duration::from_secs_f64);
        if self.left_out.is_some() {
            ctx.disable_accesskit();
        }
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
