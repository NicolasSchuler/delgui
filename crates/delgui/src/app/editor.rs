//! The text editor that the input panels and the result share.

use std::borrow::Cow;

use egui::AtomExt as _;
use egui::text_edit::TextEditState;
use egui::util::undoer::{self, Undoer};

use super::document::TooLarge;
use super::*;

/// Longer texts than this wait for the view's width to rest before they are
/// wrapped again. Below it, wrapping takes a few milliseconds a frame.
const HELD_WRAP_BYTES: usize = 50_000;

/// Fewer steps of undo than this are of little use, however long the text is.
const MIN_UNDO_STEPS: usize = 10;

/// How wide an editor's lines are, how wide its view is, and since when.
#[derive(Clone, Copy)]
struct Wrap {
    width: f32,
    view: f32,
    since: f64,
}

/// How many steps the undo history of an editor may have. Without one it has
/// egui's own number.
#[derive(Clone, Copy)]
pub(super) struct UndoSteps(usize);

impl App {
    /// Panel `i`'s text in an editor that fills the space left in `ui`.
    ///
    /// Also says whether the panel's text is another one now. The response does
    /// not: it reports a change for an edit that was too large as well.
    pub(super) fn editor(&mut self, ui: &mut egui::Ui, i: usize, name: String, hint: &str) -> (egui::Response, bool) {
        let t = ui::tokens(ui);
        let id = self.panels[i].editor_id();
        let area = ui.available_rect_before_wrap();
        // Of a text that just fits, the margin under the last row is out of view.
        let fits = |field: egui::Rect| area.expand(EDITOR_PAD).contains_rect(field);
        limit_undo(ui.ctx(), id, &self.panels[i].text);
        let (response, edited) = egui::ScrollArea::both()
            .id_salt(self.panels[i].id())
            .auto_shrink([false, false])
            // egui's 64 pt default minimum otherwise overrules
            // this compact viewport and pushes the card below its row.
            .min_scrolled_height(0.0)
            .max_height(whole_rows(ui, EDITOR_PAD))
            .show_viewport(ui, |ui, view| {
                // Stage only actual edits. A paste can delete a selection before inserting
                // its replacement, so rejecting just the insertion would lose text.
                let mut text = Cow::Borrowed(self.panels[i].text.as_str());
                // Lines held at another width than the view's get a space of
                // their own, or the view would scroll sideways to their end.
                let mut page = ui.max_rect();
                page.set_width(wrap_width(ui, id, view.width(), text.len()));
                let margin = Margin::symmetric(8, EDITOR_PAD as i8);
                // As high as the view and no higher: there is no text yet to scroll
                // through. Where that is one row, the hint is shortened to it.
                let room = view.size() - margin.sum();
                let one_row = view.height() - EDITOR_PAD < 1.5 * ui.text_style_height(&TextStyle::Monospace);
                let hint = hint.atom_size(room).atom_max_width(if one_row { room.x } else { f32::INFINITY });
                let field = egui::TextEdit::multiline(&mut text)
                    // Addressable, so a take can clear the field's own undo
                    // history rather than leave it describing a text that no
                    // longer exists.
                    .id(id)
                    .font(TextStyle::Monospace)
                    .frame(Frame::new().inner_margin(margin))
                    .background_color(t.surface_sunken)
                    .desired_width(f32::INFINITY)
                    .desired_rows(1)
                    // Down to the end of the view, so that a click under a short text lands in it.
                    .min_size(Vec2::new(0.0, view.height()))
                    .hint_text(hint);
                let response = ui.new_child(egui::UiBuilder::new().max_rect(page)).add(field);
                let height = if fits(response.rect) { view.height() } else { response.rect.height() };
                ui.advance_cursor_after_rect(egui::Rect::from_min_size(response.rect.min, Vec2::new(view.width(), height)));
                let edited = match text {
                    Cow::Owned(text) if response.changed() => Some(text),
                    _ => None,
                };
                (response, edited)
            })
            .inner;
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_label(name);
        });
        if fits(response.rect) {
            // The view ends with a whole row, which leaves up to one more under it.
            // Without more text to scroll to, that rest is the editor's too.
            ui.interact(area.union(response.rect), id, egui::Sense::click_and_drag());
        }
        if self.focus_panel == Some(i) {
            response.request_focus();
            self.focus_panel = None;
        }
        if response.has_focus() {
            self.focused = i;
            // Around the view and not around the text, whose end may be out of it.
            ui.painter().rect_stroke(area, radius::CONTROL, Stroke::new(2.0, t.accent), egui::StrokeKind::Outside);
        }
        let changed = edited.is_some_and(|text| match self.panels[i].accept_edit(text) {
            Ok(()) => true,
            Err(TooLarge) => {
                self.messages.too_large();
                forget_text_undo(ui.ctx(), id);
                ui.ctx().request_repaint();
                false
            }
        });
        (response, changed)
    }

    /// Drop what egui keeps for the editors of documents that are gone. The undo
    /// history of a long text is tens of megabytes, and egui never lets go of it.
    pub(super) fn forget_gone_editors(&self, ctx: &egui::Context) {
        let editors: Vec<egui::Id> = self.panels.iter().map(Panel::editor_id).collect();
        ctx.data_mut(|data| {
            let known = data.get_temp_mut_or_default::<Vec<egui::Id>>(egui::Id::new("editors"));
            let gone: Vec<egui::Id> = known.iter().copied().filter(|id| !editors.contains(id)).collect();
            *known = editors;
            for id in gone {
                data.remove::<TextEditState>(id);
                data.remove::<UndoSteps>(id);
                data.remove::<Wrap>(id);
            }
        });
    }
}

/// The width to wrap a text of so many bytes at, which is the view's.
///
/// Another width lays out the whole text again, 50 ms for 440 KB, and dragging
/// the window's edge brings one with every frame. So the lines of a long text
/// stay as they are until the width has rested, as the diff does.
fn wrap_width(ui: &egui::Ui, id: egui::Id, view: f32, bytes: usize) -> f32 {
    let now = ui.input(|input| input.time);
    let mut wrap = ui.data(|data| data.get_temp(id)).unwrap_or(Wrap { width: view, view, since: now });
    if wrap.view != view {
        wrap = Wrap { view, since: now, ..wrap };
    }
    let wait = RESIZE_DEBOUNCE.as_secs_f64() - (now - wrap.since);
    if wrap.width != view && bytes > HELD_WRAP_BYTES && wait > 0.0 {
        ui.ctx().request_repaint_after(Duration::from_secs_f64(wait));
    } else {
        wrap.width = view;
    }
    ui.data_mut(|data| data.insert_temp(id, wrap));
    wrap.width
}

/// Keep the undo history of an editor within [`UNDO_BYTES`].
///
/// Each step is a copy of the whole text, and egui allows a hundred: 400 MB for
/// one panel of 4 MB. The number only ever goes down, because the copies made of
/// a longer text are still there after most of it was deleted.
fn limit_undo(ctx: &egui::Context, id: egui::Id, text: &str) {
    let allowed = (UNDO_BYTES / text.len().max(1)).clamp(MIN_UNDO_STEPS, UNDO_DEPTH);
    let limit = ctx.data(|data| data.get_temp::<UndoSteps>(id));
    if limit.is_some_and(|UndoSteps(steps)| steps <= allowed) {
        return;
    }
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let mut history = Undoer::with_settings(undoer::Settings { max_undos: allowed, ..Default::default() });
    if limit.is_some() {
        // The number of steps is fixed once a history is made, so they move to a new one.
        let mut old = state.undoer();
        state.clear_undoer();
        let mut steps = vec![(state.cursor.char_range().unwrap_or_default(), text.to_owned())];
        while let Some(before) = old.undo(&steps[steps.len() - 1]) {
            steps.push(before.clone());
        }
        for step in steps.into_iter().rev() {
            history.add_undo(&step);
        }
    }
    state.set_undoer(history);
    state.store(ctx, id);
    ctx.data_mut(|data| data.insert_temp(id, UndoSteps(allowed)));
}
