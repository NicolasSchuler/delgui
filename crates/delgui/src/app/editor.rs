//! The text editor that the input panels and the result share.

use std::borrow::Cow;

use egui::text::{CCursor, CCursorRange, CharIndex};
use egui::text_edit::TextEditState;
use egui::{AtomExt as _, TextBuffer};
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

/// A text whose edits keep its line ends.
///
/// egui takes the `\r` of a Windows line end for a character of its own that has no width.
/// A click at the end of a line puts the cursor behind it, so what was typed there broke the
/// line end in two, and a new line was only a `\n`.
struct Lines<'a>(Cow<'a, str>);

impl Lines<'_> {
    /// Whether this place is between the two characters of a line end.
    fn splits_line_end(&self, at: CharIndex) -> bool {
        let at = self.byte_index_from_char_index(at).0;
        self.0[..at].ends_with('\r') && self.0[at..].starts_with('\n')
    }

    /// The cursor and the other end of the selection with neither of them in the middle of a
    /// line end, or an arrow key would stay where it is and a selection would hold a `\r` that
    /// nobody sees. `onwards` is where the cursor was, if a key took it on by one character.
    fn whole_line_ends(&self, mut range: CCursorRange, onwards: Option<CCursor>) -> CCursorRange {
        for place in [&mut range.primary, &mut range.secondary] {
            if self.splits_line_end(place.index) {
                *place = if onwards.is_some_and(|from| from.index < place.index) { *place + 1 } else { *place - 1 };
            }
        }
        range
    }
}

impl TextBuffer for Lines<'_> {
    fn is_mutable(&self) -> bool {
        true
    }

    fn as_str(&self) -> &str {
        &self.0
    }

    fn insert_text(&mut self, text: &str, at: CharIndex) -> usize {
        if text.is_empty() {
            return 0;
        }
        let at = if self.splits_line_end(at) { CharIndex(at.0 - 1) } else { at };
        let at = self.byte_index_from_char_index(at).0;
        let (before, after) = self.0.split_at(at);
        // As the line ends that it goes into, or the one before it if that is the last one.
        let windows = match (after.find('\n'), before.rfind('\n')) {
            (Some(end), _) => after[..end].ends_with('\r'),
            (None, Some(end)) => before[..end].ends_with('\r'),
            (None, None) => false,
        };
        let text = if windows { text.replace("\r\n", "\n").replace('\n', "\r\n").into() } else { Cow::Borrowed(text) };
        self.0.to_mut().insert_str(at, &text);
        text.chars().count()
    }

    fn delete_char_range(&mut self, range: Range<CharIndex>) {
        let [start, end] = [range.start, range.end].map(|at| self.byte_index_from_char_index(at).0);
        self.0.to_mut().drain(start..end);
    }

    /// egui has every deletion go through here: of a selection, a character, a word or a line.
    /// So does everything it inserts, to go to the place that this returns. Without a selection
    /// that is only the cursor, which is in the middle of a line end if the text around it was
    /// replaced from elsewhere.
    fn delete_selected_ccursor_range(&mut self, [min, max]: [CCursor; 2]) -> CCursor {
        let (mut start, mut end) = (min.index, max.index);
        let selected = start < end;
        if self.splits_line_end(start) {
            start.0 -= 1;
        }
        if selected {
            if self.splits_line_end(end) {
                // Behind other text the line end was not meant, however it looks to egui.
                end.0 = if end.0 == start.0 + 1 { end.0 + 1 } else { end.0 - 1 };
            }
            self.delete_char_range(start..end);
        }
        CCursor { index: start, prefer_next_row: true }
    }

    fn delete_previous_char(&mut self, at: CCursor) -> CCursor {
        // Behind the `\r` is the end of the line, as in front of it.
        let end = if self.splits_line_end(at.index) { at - 1 } else { at };
        if end.index.0 == 0 { end } else { self.delete_selected_ccursor_range([end - 1, end]) }
    }

    fn delete_surrounding_chars(
        &mut self,
        cursor_range: CCursorRange,
        before_chars: usize,
        after_chars: usize,
    ) -> CCursorRange {
        let [min, max] = cursor_range.sorted_cursors();
        let len = self.as_str().chars().count();
        if after_chars > 0 {
            let end = CCursor::new(max.index.0.saturating_add(after_chars).min(len));
            self.delete_selected_ccursor_range([max, end]);
        }
        if before_chars > 0 {
            let start = CCursor::new(min.index.0.saturating_sub(before_chars));
            let after_del = self.delete_selected_ccursor_range([start, min]);
            let removed = min.index.0.saturating_sub(after_del.index.0);
            return CCursorRange::two(
                CCursor::new(cursor_range.secondary.index.0.saturating_sub(removed)),
                CCursor::new(cursor_range.primary.index.0.saturating_sub(removed)),
            );
        }
        cursor_range
    }

    fn type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<Lines<'static>>()
    }
}

impl App {
    /// Panel `i`'s text in an editor that fills the space left in `ui`.
    ///
    /// Also says whether the panel's text is another one now. The response does
    /// not: it reports a change for an edit that was too large as well.
    pub(super) fn editor(&mut self, ui: &mut egui::Ui, i: usize, name: String, hint: &str) -> (egui::Response, bool) {
        let t = ui::tokens(ui);
        let id = self.panels[i].editor_id();
        let area = ui.available_rect_before_wrap();
        // Of a text that just fits vertically, the margin under the last row is out of view.
        let fits = |field: egui::Rect| {
            let expanded = area.expand(EDITOR_PAD);
            field.top() >= expanded.top() && field.bottom() <= expanded.bottom()
        };
        limit_undo(ui.ctx(), id, &self.panels[i].text);
        let pre_edit_state = egui::TextEdit::load_state(ui.ctx(), id);
        let version = self.panels[i].version();
        let place = self.navigation.places.iter_mut().find(|place| place.version == version);
        // Somebody who is typing here is not taken anywhere.
        let typing = ui.memory(|memory| memory.has_focus(id));
        let reveal = place.as_ref().is_some_and(|place| place.reveal && !typing);
        let copied_before = ui.ctx().output(|output| output.commands.len());
        let marked = place.map(|place| {
            place.reveal = false;
            (place.lines.clone(), place.found.clone())
        });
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
                let mut text = Lines(Cow::Borrowed(self.panels[i].text.as_str()));
                // Lines held at another width than the view's get a space of
                // their own, or the view would scroll sideways to their end.
                let mut page = ui.max_rect();
                page.set_width(wrap_width(ui, id, view.width(), text.0.len()));
                let margin = Margin::symmetric(8, EDITOR_PAD as i8);
                // As high as the view and no higher: there is no text yet to scroll
                // through. Where that is one row, the hint is shortened to it.
                let room = (view.size() - margin.sum()).max(Vec2::ZERO);
                let one_row = view.height() - EDITOR_PAD < 1.5 * ui.text_style_height(&TextStyle::Monospace);
                let hint = hint.atom_size(room).atom_max_width(if one_row { room.x } else { f32::INFINITY });
                let field = egui::TextEdit::multiline(&mut text)
                    // Addressable, so a take can clear the field's own undo
                    // history rather than leave it describing a text that no
                    // longer exists.
                    .id(id)
                    .font(TextStyle::Monospace)
                    .frame(Frame::new().inner_margin(margin))
                    .desired_width(f32::INFINITY)
                    .desired_rows(1)
                    // Down to the end of the view, so that a click under a short text lands in it.
                    .min_size(Vec2::new(0.0, view.height()))
                    .hint_text(hint);
                // Drawn before the text, but only the laid out text says where.
                let below = ui.painter().add(egui::Shape::Noop);
                let before = pre_edit_state.as_ref().and_then(|state| state.cursor.char_range());
                let mut output = field.show(&mut ui.new_child(egui::UiBuilder::new().max_rect(page)));
                if let Some(range) = output.cursor_range.filter(|range| Some(*range) != before) {
                    let onwards = before.map(|range| range.primary).filter(|_| ui.input(goes_on_by_one));
                    let adjusted = text.whole_line_ends(range, onwards);
                    if adjusted != range {
                        output.state.cursor.set_char_range(Some(adjusted));
                        output.state.store(ui.ctx(), id);
                        ui.ctx().request_repaint();
                    }
                }
                let response = output.response.response;
                if let Some((lines, found)) = &marked {
                    let start = mark_place(ui, &t, below, &output.galley, output.galley_pos, lines);
                    if let Some(found) = found {
                        outline_found(ui, &t, &output.galley, output.galley_pos, found);
                    }
                    if reveal {
                        go_to(ui, view.height(), start);
                    }
                }
                let height = if fits(response.rect) { view.height() } else { response.rect.height() };
                ui.advance_cursor_after_rect(egui::Rect::from_min_size(response.rect.min, Vec2::new(view.width(), height)));
                let edited = match text.0 {
                    Cow::Owned(text) if response.changed() => Some(text),
                    _ => None,
                };
                (response, edited)
            })
            .inner;
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_label(name);
            if let Some((lines, _)) = &marked {
                node.set_description(format!("Marked at line {}", lines.start + 1));
            }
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
        // Before the edit: what was cut out belongs to the text it was cut out of.
        let copied = ui.ctx().output(|output| output.commands.iter().skip(copied_before).find_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(TextStamp::of_copy(text)),
            _ => None,
        }));
        if let Some(copied) = copied {
            if self.made_here(i) {
                self.copied_here = Some(copied);
            }
            self.result.clipboard_replaced(Some(copied));
        }
        let changed = edited.is_some_and(|text| match self.panels[i].accept_edit(text) {
            Ok(()) => true,
            Err(TooLarge) => {
                self.messages.too_large();
                // Restore the pre-edit state (undo history, cursor, IME state)
                // instead of wiping undo history when an oversized edit is refused.
                if let Some(state) = pre_edit_state {
                    state.store(ui.ctx(), id);
                } else {
                    forget_text_undo(ui.ctx(), id);
                }
                ui.ctx().request_repaint();
                false
            }
        });
        (response, changed)
    }

    /// Go to the next place in the result that has the text to find, from the cursor on.
    ///
    /// The keyboard stays where it is. In the result, the Return that goes to the next
    /// match in the diff would put a line break into the text.
    pub(super) fn find_in_result(&mut self, ctx: &egui::Context) {
        let Some(i) = self.result_panel() else { return };
        let (text, query, id) = (&self.panels[i].text, &self.find_query, self.panels[i].editor_id());
        if query.is_empty() {
            return;
        }
        let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        let cursor = state.cursor.char_range().map_or(0, |range| range.primary.index.0);
        let after = text.char_indices().nth(cursor).map_or(text.len(), |(at, _)| at);
        // From the top again after the last one.
        let Some(at) = text[after..].find(query).map(|at| after + at).or_else(|| text.find(query)) else { return };
        let start = text[..at].chars().count();
        let found = start..start + query.chars().count();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(found.end))));
        state.store(ctx, id);
        let line = text[..at].matches('\n').count();
        let version = self.panels[i].version();
        self.navigation.places = vec![Place { version, lines: line..line + 1, found: Some(found), reveal: true }];
        ctx.request_repaint();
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

/// Whether a key takes the cursor one character on.
fn goes_on_by_one(input: &egui::InputState) -> bool {
    input.events.iter().any(|event| match event {
        egui::Event::Key { key: Key::ArrowRight, pressed: true, modifiers, .. } => !modifiers.command && !modifiers.ctrl,
        egui::Event::Key { key: Key::F, pressed: true, modifiers, .. } => modifiers.ctrl && !modifiers.command,
        _ => false,
    })
}

/// The height that lines of a text take, from the top of the first to the bottom
/// of the last. The place between two lines has none.
fn drawn_rows(galley: &egui::Galley, lines: &Range<usize>) -> egui::Rangef {
    let (mut line, mut top, mut bottom) = (0, None, None);
    for row in &galley.rows {
        if line >= lines.start && top.is_none() {
            top = Some(row.rect().top());
        }
        if line >= lines.end {
            break;
        }
        bottom = Some(row.rect().bottom());
        line += usize::from(row.ends_with_newline);
    }
    let top = top.or(bottom).unwrap_or(galley.rect.top());
    egui::Rangef::new(top, bottom.unwrap_or(top).max(top))
}

/// Tint the rows of a place under its text, write a line number beside them, and return
/// where the rows start. A place between two lines is drawn as a line itself.
fn mark_place(
    ui: &egui::Ui, t: &Tokens, below: egui::layers::ShapeIdx, galley: &egui::Galley, text_at: egui::Pos2, lines: &Range<usize>,
) -> f32 {
    let view = ui.clip_rect();
    let rows = drawn_rows(galley, lines);
    let (top, bottom) = (rows.min + text_at.y, rows.max + text_at.y);
    let bar = egui::Rect::from_x_y_ranges(view.left()..=view.left() + 3.0, top..=bottom);
    if bottom > top {
        let tint = egui::Rect::from_x_y_ranges(view.x_range(), top..=bottom);
        ui.painter().set(below, vec![
            egui::Shape::rect_filled(tint, 0.0, t.accent_quiet),
            egui::Shape::rect_filled(bar, 0.0, t.accent),
        ]);
    } else {
        ui.painter().hline(view.x_range(), top, Stroke::new(1.0, t.accent));
    }
    let name = |line: usize| {
        let name = format!("line {}", line + 1);
        ui.painter().layout_no_wrap(name, TextStyle::Small.resolve(ui.style()), t.text_secondary)
    };
    let end = view.right() - ui.spacing().scroll.bar_width - 8.0;
    // Beside the text of the first row in view that is short enough, or over the end of
    // the first one if all of them are full.
    let room = end - name(lines.end.saturating_sub(1).max(lines.start)).size().x - 12.0 - text_at.x;
    let mut next_line = 0;
    let marked: Vec<(usize, egui::Rect)> = galley.rows.iter().filter_map(|row| {
        let line = next_line;
        next_line += usize::from(row.ends_with_newline);
        let (row, y) = (row.rect(), row.rect().center().y);
        (rows.contains(y) && view.y_range().contains(y + text_at.y)).then_some((line, row))
    }).collect();
    let row = marked.iter().find(|(_, row)| row.right() <= room).or(marked.first());
    let (line, middle) = row.map_or((lines.start, top), |(line, row)| (*line, row.center().y + text_at.y));
    let name = name(line);
    let half = name.size().y / 2.0;
    let clamped_middle = if view.height() >= name.size().y {
        middle.clamp(view.top() + half, view.bottom() - half)
    } else {
        middle
    };
    let at = egui::Align2::RIGHT_CENTER.anchor_size(egui::pos2(end, clamped_middle), name.size()).expand2(Vec2::new(4.0, 0.0));
    ui.painter().rect(at, radius::CHIP, t.surface_overlay, Stroke::new(1.0, t.border_strong), egui::StrokeKind::Inside);
    ui.painter().galley(at.min + Vec2::new(4.0, 0.0), name, t.text_secondary);
    top
}

/// Outline a search match in the result editor, drawing one box per visual row
/// when the match wraps across multiple lines.
fn outline_found(ui: &egui::Ui, t: &Tokens, galley: &egui::Galley, galley_pos: egui::Pos2, found: &Range<usize>) {
    let start_c = egui::text::CCursor::new(found.start);
    let end_c = egui::text::CCursor::new(found.end);
    let start_pos = galley.pos_from_cursor(start_c);
    let end_pos = galley.pos_from_cursor(end_c);
    if (start_pos.top() - end_pos.top()).abs() < 0.5 {
        let around = start_pos
            .union(end_pos)
            .translate(galley_pos.to_vec2())
            .expand2(Vec2::new(1.0, 0.0));
        ui.painter().rect_stroke(around, 2.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Outside);
        return;
    }
    let first_y = start_pos.center().y;
    let last_y = end_pos.center().y;
    for row in &galley.rows {
        let rect = row.rect();
        if rect.bottom() < first_y || rect.top() > last_y {
            continue;
        }
        let left = if rect.y_range().contains(first_y) { start_pos.left() } else { rect.left() };
        let right = if rect.y_range().contains(last_y) { end_pos.left() } else { rect.right() };
        let band = egui::Rect::from_x_y_ranges(left..=right.max(left), rect.y_range())
            .translate(galley_pos.to_vec2())
            .expand2(Vec2::new(1.0, 0.0));
        ui.painter().rect_stroke(band, 2.0, Stroke::new(1.0, t.accent), egui::StrokeKind::Outside);
    }
}

/// Scroll so that a row is in view, with up to three rows of what comes before it.
fn go_to(ui: &egui::Ui, view_height: f32, top: f32) {
    let scale = ui.ctx().pixels_per_point();
    let row = (ui.text_style_height(&TextStyle::Monospace) * scale).round() / scale;
    let visible = ((view_height - EDITOR_PAD) / row).floor().max(1.0);
    let before = ((visible - 1.0) / 2.0).floor().clamp(0.0, 3.0);
    // Keep `EDITOR_PAD` above the first visible row so the viewport (`whole_rows`)
    // ends on a whole row instead of exposing the top sliver of the next line.
    // egui leaves its usual gap over what it scrolls to, so add `gap.y` to cancel it.
    let gap = ui.spacing().item_spacing;
    let view = ui.clip_rect();
    let start = egui::pos2(view.left() + gap.x, top - before * row - EDITOR_PAD + gap.y);
    ui.scroll_to_rect(egui::Rect::from_min_size(start, view.size()), Some(Align::Min));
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
        // The number of steps is fixed once a history is made, so move up to
        // `allowed` recent steps into the new one without walking older ones.
        let mut old = state.undoer();
        state.clear_undoer();
        let mut steps = vec![(state.cursor.char_range().unwrap_or_default(), text.to_owned())];
        while steps.len() < allowed && let Some(before) = old.undo(&steps[steps.len() - 1]) {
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
