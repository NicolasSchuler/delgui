//! The open list a font is chosen from.
//!
//! A computer has hundreds of fonts. So typing narrows the list down, the ones
//! a diff lines up in come first for the diff, and each name is drawn in the
//! font it names. The keyboard stays in the search field all the time: the
//! arrows move a mark through the list, Return takes the marked font.

use std::sync::mpsc::{Receiver, Sender, channel};

use egui::emath::GuiRounding as _;
use egui::{Align, Key, Layout, Modifiers, Rangef, Rect, Sense, TextStyle, TextureHandle, Vec2, pos2};

use crate::fonts::{self, Face, Family, Purpose, Specimen, SpecimenStyle};
use crate::theme::{Tokens, radius};
use crate::ui;

/// How many lines are shown at once, if the window has room for them.
const LINES: usize = 12;
/// Wide enough for the longest names, which the button that opens the list is not.
const WIDTH: f32 = 300.0;
/// The room to the left and right of a name.
const PADDING: f32 = 8.0;
/// How many drawn names are kept: four times what is on screen, so that going
/// back a little shows them at once. One takes up to 200 KB.
const MAX_SPECIMENS: usize = 4 * LINES;

/// One line of the list.
enum Line<'a> {
    /// What the fonts below it are, and what that means for a diff.
    Heading(&'static str, &'static str),
    /// `None` is the font that comes with delgui.
    Font(Option<&'a Family>),
}

impl Line<'_> {
    fn is_font(&self, choice: Option<&Face>) -> bool {
        matches!(self, Self::Font(family) if family.map(|family| &family.regular) == choice)
    }
}

/// How the list was left.
pub(super) enum Left {
    Cancelled,
    /// `None` is the font that comes with delgui.
    Chosen(Option<Family>),
}

/// The state of an open list. It is dropped with the list, and its pictures and
/// its thread with it.
pub(super) struct FontList {
    purpose: Purpose,
    query: String,
    /// The font Return would take. While the search has not found it, or the
    /// scan has not come to it, that is the first one on the list.
    marked: Option<Face>,
    /// The line it was on, and how far the list was scrolled.
    marked_line: Option<usize>,
    scrolled: f32,
    /// Whether the arrows were used since the last letter was typed.
    moved: bool,
    /// Whether the search field has yet to be given the keyboard.
    opening: bool,
    specimens: Option<Specimens>,
}

impl FontList {
    /// A list on which `current` is marked.
    pub(super) fn new(purpose: Purpose, current: Option<Face>) -> Self {
        Self {
            purpose,
            query: String::new(),
            marked: current,
            marked_line: None,
            scrolled: 0.0,
            moved: false,
            opening: true,
            specimens: None,
        }
    }

    pub(super) fn purpose(&self) -> Purpose {
        self.purpose
    }

    /// Draw the list. `ready` says that the scan has filled `catalog`.
    pub(super) fn show(
        &mut self, ui: &mut egui::Ui, catalog: &[Family], ready: bool, current: Option<&Face>,
    ) -> Option<Left> {
        let t = ui::tokens(ui);
        // Taken before the search field gets them, which would lose the
        // keyboard over some. And Esc would go on to the window, and close the
        // find bar behind the list.
        let (steps, pages, home_end, take, cancel) = ui.input_mut(|input| {
            let mut pressed = |key| input.count_and_consume_key(Modifiers::NONE, key) as isize;
            let home_end = if self.query.is_empty() {
                if pressed(Key::Home) > 0 {
                    Some(false)
                } else if pressed(Key::End) > 0 {
                    Some(true)
                } else {
                    None
                }
            } else {
                None
            };
            (
                pressed(Key::ArrowDown) - pressed(Key::ArrowUp),
                pressed(Key::PageDown) - pressed(Key::PageUp),
                home_end,
                // Not the press that has just opened the list.
                pressed(Key::Enter) > 0 && !self.opening,
                pressed(Key::Escape) > 0,
            )
        });
        if cancel {
            ui.close();
            return Some(Left::Cancelled);
        }

        ui.set_width(WIDTH.max(ui.available_width()));
        let search = ui.add(
            egui::TextEdit::singleline(&mut self.query)
                .id_salt("font-search")
                .hint_text("Search fonts")
                .margin(Vec2::new(PADDING, 4.0))
                .desired_width(f32::INFINITY)
                // The next control is behind the list.
                .lock_focus(true),
        );
        ui.ctx().accesskit_node_builder(search.id, |node| node.set_label("Search fonts"));
        if self.opening || ui.memory(|memory| memory.focused().is_none()) {
            search.request_focus();
            self.opening = false;
        }

        let line_height = (ui.text_style_height(&TextStyle::Body) + 8.0).round_ui();
        let room = (ui.ctx().content_rect().height() / 2.0 / line_height).floor().clamp(3.0, LINES as f32);
        let height = room * line_height;

        let default_family = (self.purpose == Purpose::Interface)
            .then(fonts::default_ui_face)
            .flatten()
            .map(|regular| Family { regular, strong: None, fixed_pitch: false });
        let lines = matching(self.purpose, catalog, default_family.as_ref(), &self.query);
        let fonts: Vec<usize> = (0..lines.len()).filter(|&line| matches!(lines[line], Line::Font(_))).collect();
        let from = if search.changed() {
            0
        } else {
            fonts.iter().position(|&line| lines[line].is_font(self.marked.as_ref())).unwrap_or(0)
        };
        let to = match home_end {
            Some(false) => 0,
            Some(true) => fonts.len().saturating_sub(1),
            None => from.saturating_add_signed(steps + pages * (room as isize - 1)).min(fonts.len().saturating_sub(1)),
        };
        let marked = fonts.get(to).copied();
        if (search.changed() || to != from) && let Some(Line::Font(family)) = marked.map(|line| &lines[line]) {
            self.marked = family.map(|family| family.regular.clone());
        }
        if take && let Some(Line::Font(family)) = marked.map(|line| &lines[line]) {
            ui.close();
            return Some(Left::Chosen(family.cloned()));
        }
        let used_arrows = steps != 0 || pages != 0 || home_end.is_some();
        self.moved = used_arrows || self.moved && !search.changed();

        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut area = egui::ScrollArea::vertical()
            .id_salt("font-list").auto_shrink([false, false]).max_height(height).min_scrolled_height(height);
        // Only when it has moved, or the wheel could not leave it.
        if used_arrows || marked != self.marked_line {
            let line = marked.unwrap_or(0) as f32;
            // With a line above and below, which are half hidden at the edges.
            // For the first font, that is its heading.
            let line = Rangef::new((line - 1.0) * line_height, (line + 2.0) * line_height);
            if let Some(offset) = scrolled_to(line, self.scrolled, height) {
                let end = (lines.len() as f32 * line_height - height).max(0.0);
                area = area.vertical_scroll_offset(offset.clamp(0.0, end));
            }
        }
        self.marked_line = marked;

        let (mut on_screen, mut chosen, mut marked_id) = (Vec::new(), None, None);
        let out = area.show_rows(ui, line_height, lines.len(), |ui, range| {
            for line in range {
                match lines[line] {
                    Line::Heading(title, note) => heading(ui, &t, line_height, title, note),
                    Line::Font(family) => {
                        let choice = family.map(|family| &family.regular);
                        let response = self.font_line(ui, &t, line_height, choice, marked == Some(line), choice == current);
                        if response.clicked() {
                            chosen = Some(Left::Chosen(family.cloned()));
                        }
                        if marked == Some(line) {
                            marked_id = Some(response.id);
                        }
                        on_screen.push(choice.cloned());
                    }
                }
            }
            if lines.is_empty() {
                ui.add_space(PADDING);
                ui.label("No fonts match");
            }
        });
        self.scrolled = out.state.offset.y;
        if !ready {
            ui.add_space(6.0);
            ui.label(ui::small("Looking for installed fonts…"));
        }
        // The keyboard is in the search field, so a screen reader has to be told
        // which font the arrows have come to. While typing it reads the letters.
        if self.moved && let Some(id) = marked_id {
            ui.ctx().accesskit_node_builder(search.id, |node| node.set_active_descendant(id.accesskit_id()));
        }

        let _ = out;
        if !ui.is_sizing_pass() {
            // Keep `max_width` independent of whether the scrollbar is present so
            // filtering across the 12-row threshold does not drop cached previews
            // or restart the worker.
            let max_width = (WIDTH - 2.0 * PADDING - ui.spacing().icon_width - ui.spacing().scroll.bar_width).max(1.0);
            let style = SpecimenStyle {
                size: TextStyle::Body.resolve(ui.style()).size,
                max_width,
                pixels_per_point: ui.pixels_per_point(),
                options: ui.visuals().text_options,
            };
            let specimens = self.specimens.get_or_insert_with(|| Specimens::new(ui.ctx(), self.purpose, style));
            specimens.set_style(style);
            specimens.update(ui.ctx(), on_screen);
        }
        if chosen.is_some() {
            ui.close();
        }
        chosen
    }

    /// One font of the list, in its own letters as soon as there is a picture of
    /// them. Not a stop for the Tab key: the keyboard stays in the search field.
    fn font_line(
        &self, ui: &mut egui::Ui, t: &Tokens, height: f32, choice: Option<&Face>, marked: bool, current: bool,
    ) -> egui::Response {
        let name = self.purpose.name_of(choice);
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
        let response = ui.interact(rect, ui.id().with(name), Sense::CLICK);
        response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, current, name));
        let visuals = ui.style().interact_selectable(&response, marked);
        if marked || response.hovered() {
            ui.painter().rect_filled(rect, radius::CONTROL, visuals.weak_bg_fill);
        }
        let painter = ui.painter_at(rect);
        let font = TextStyle::Body.resolve(ui.style());
        let inner = rect.shrink2(Vec2::new(PADDING, 0.0));
        let label = painter.layout_no_wrap(name.to_owned(), font.clone(), visuals.text_color());
        let start = pos2(inner.left(), inner.center().y - label.size().y / 2.0);
        match self.specimens.as_ref().and_then(|specimens| specimens.of(choice)) {
            Some(Picture { texture, offset }) => {
                let baseline = label.rows.first().and_then(|row| row.glyphs.first()).map_or(0.0, |glyph| glyph.pos.y);
                let corner = (start + Vec2::new(0.0, baseline) + *offset).round_to_pixels(ui.pixels_per_point());
                let size = texture.size_vec2() / ui.pixels_per_point();
                let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.image(texture.id(), Rect::from_min_size(corner, size), whole, visuals.text_color());
            }
            None => {
                painter.galley(start, label, visuals.text_color());
            }
        }
        if current {
            // Draw a vector checkmark rather than `✓` (U+2713), which is absent
            // from egui's bundled fonts and renders as tofu on Linux.
            let right = inner.right() - 1.0;
            let cy = inner.center().y;
            let points = [
                pos2(right - 9.0, cy + 0.5),
                pos2(right - 5.5, cy + 4.0),
                pos2(right, cy - 3.5),
            ];
            painter.add(egui::Shape::line(points.to_vec(), egui::Stroke::new(1.75, t.accent)));
        }
        response
    }
}

fn heading(ui: &mut egui::Ui, t: &Tokens, height: f32, title: &str, note: &str) {
    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), height), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(height);
        ui.add_space(PADDING);
        ui.label(ui::micro(ui, title).color(t.text_muted));
        ui.label(ui::small(note).color(t.text_muted));
    });
}

/// What the list consists of while `query` is typed in: the fonts whose names
/// have all of its words.
fn matching<'a>(
    purpose: Purpose,
    catalog: &'a [Family],
    default_family: Option<&'a Family>,
    query: &str,
) -> Vec<Line<'a>> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let matches = |name: &str| {
        let name = name.to_lowercase();
        words.iter().all(|word| name.contains(word))
    };
    let bundled = matches(purpose.name_of(None)).then_some(Line::Font(None));
    let found = catalog.iter().filter(|family| matches(family.name()));
    match purpose {
        Purpose::Interface => {
            let default = default_family.map(|family| &family.regular);
            let (first, others): (Vec<_>, Vec<_>) = found.partition(|family| Some(&family.regular) == default);
            let line = |family| Line::Font(Some(family));
            let leading: Vec<_> = if !first.is_empty() {
                first.into_iter().map(line).collect()
            } else {
                default_family
                    .filter(|family| matches(family.name()))
                    .map(line)
                    .into_iter()
                    .collect()
            };
            leading.into_iter().chain(bundled).chain(others.into_iter().map(line)).collect()
        }
        Purpose::Diff => {
            let (fixed, others): (Vec<_>, Vec<_>) = found.partition(|family| family.fixed_pitch);
            let line = |family| Line::Font(Some(family));
            let fixed: Vec<Line<'_>> = bundled.into_iter().chain(fixed.into_iter().map(line)).collect();
            let others: Vec<Line<'_>> = others.into_iter().map(line).collect();
            let groups = [("fixed width", "", fixed), ("other fonts", "The diff does not line up in these.", others)];
            groups.into_iter()
                .filter(|(_, _, fonts)| !fonts.is_empty())
                .flat_map(|(title, note, fonts)| std::iter::once(Line::Heading(title, note)).chain(fonts))
                .collect()
        }
    }
}

/// How far a list of `height` that is `scrolled` has to be scrolled instead to
/// show `line`, if it does not. No further than needed, unless that is far.
fn scrolled_to(line: Rangef, scrolled: f32, height: f32) -> Option<f32> {
    let (above, below) = (scrolled - line.min, line.max - (scrolled + height));
    if above <= 0.0 && below <= 0.0 {
        return None;
    }
    Some(if above.max(below) > height {
        line.center() - height / 2.0
    } else if above > 0.0 {
        line.min
    } else {
        line.max - height
    })
}

/// A [`Specimen`] that egui can draw.
struct Picture {
    texture: TextureHandle,
    offset: Vec2,
}

/// The names on screen, each drawn in the font it names.
///
/// By a thread, because that takes reading the font, and only the ones on
/// screen, because all of them would take reading gigabytes.
struct Specimens {
    style: SpecimenStyle,
    generation: u64,
    wishes: Sender<(u64, SpecimenStyle, Vec<Option<Face>>)>,
    finished: Receiver<(u64, Option<Face>, Option<Specimen>)>,
    on_screen: Vec<Option<Face>>,
    /// The oldest first. `None` for a font that cannot write its own name.
    drawn: Vec<(Option<Face>, Option<Picture>)>,
}

impl Specimens {
    fn new(ctx: &egui::Context, purpose: Purpose, style: SpecimenStyle) -> Self {
        let (wishes, wished) = channel::<(u64, SpecimenStyle, Vec<Option<Face>>)>();
        let (finish, finished) = channel();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let mut generation = 0u64;
            let mut active_style = style;
            let mut open = Vec::new();
            loop {
                // The last list counts: what was scrolled past needs no picture.
                let newer = if open.is_empty() {
                    wished.recv().ok()
                } else {
                    match wished.try_recv() {
                        Ok(first) => Some(wished.try_iter().last().unwrap_or(first)),
                        Err(std::sync::mpsc::TryRecvError::Empty) => None,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                    }
                };
                match newer {
                    Some((batch_gen, next_style, list)) => {
                        generation = batch_gen;
                        active_style = next_style;
                        open = list.into_iter().rev().collect();
                    }
                    None if open.is_empty() => return,
                    None => {}
                }
                let Some(choice) = open.pop() else { continue };
                // Isolate panics in a malformed font so later previews still draw.
                let specimen = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    Specimen::of_name(purpose, choice.as_ref(), &active_style)
                }))
                .ok()
                .flatten();
                if finish.send((generation, choice, specimen)).is_err() {
                    return; // the list was closed
                }
                repaint.request_repaint();
            }
        });
        Self { style, generation: 0, wishes, finished, on_screen: Vec::new(), drawn: Vec::new() }
    }

    fn set_style(&mut self, style: SpecimenStyle) {
        if self.style != style {
            self.style = style;
            self.generation += 1;
            self.drawn.clear();
            self.on_screen.clear();
        }
    }

    fn of(&self, choice: Option<&Face>) -> Option<&Picture> {
        self.drawn.iter().find(|(drawn, _)| drawn.as_ref() == choice)?.1.as_ref()
    }

    /// Take what was drawn since the last frame, and ask for what is missing.
    fn update(&mut self, ctx: &egui::Context, on_screen: Vec<Option<Face>>) {
        for (batch_gen, choice, specimen) in self.finished.try_iter() {
            if batch_gen != self.generation {
                continue;
            }
            let label = choice.as_ref().map_or("font-bundled", |face| face.family.as_str());
            let picture = specimen.map(|Specimen { image, offset }| {
                Picture {
                    texture: ctx.load_texture(format!("font-name:{label}"), image, egui::TextureOptions::NEAREST),
                    offset,
                }
            });
            self.drawn.retain(|(drawn, _)| *drawn != choice);
            self.drawn.push((choice, picture));
        }
        while self.drawn.len() > MAX_SPECIMENS
            && let Some(gone) = self.drawn.iter().position(|(choice, _)| !on_screen.contains(choice))
        {
            self.drawn.remove(gone);
        }
        if on_screen != self.on_screen {
            let missing = on_screen.iter().filter(|choice| !self.drawn.iter().any(|(drawn, _)| drawn == *choice));
            let _ = self.wishes.send((self.generation, self.style, missing.cloned().collect()));
            self.on_screen = on_screen;
        }
    }
}

/// The pictures of names, for the tests.
#[cfg(test)]
impl FontList {
    pub(super) fn drawn_names(&self) -> usize {
        self.specimens.as_ref().map_or(0, |specimens| specimens.drawn.iter().filter(|(_, picture)| picture.is_some()).count())
    }

    /// Whether every name on screen has been drawn.
    pub(super) fn is_drawn(&self) -> bool {
        self.specimens.as_ref().is_some_and(|specimens| {
            let drawn = |choice| specimens.drawn.iter().any(|(drawn, _)| drawn == choice);
            !specimens.on_screen.is_empty() && specimens.on_screen.iter().all(drawn)
        })
    }
}

#[cfg(test)]
pub(super) const DRAWN_NAMES_LIMIT: usize = MAX_SPECIMENS;
