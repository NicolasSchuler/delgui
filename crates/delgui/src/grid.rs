//! Puts the characters of a diff on the columns delta counted.
//!
//! delta fills the left half of a side-by-side diff with spaces up to a number
//! of columns, and it counts two for `中` or an emoji, one for `★` and none for
//! an accent. How wide those come out here is up to the font that has them,
//! which is often not the font around them, so everything after one of them
//! would stand somewhere between two columns.
//!
//! A row is therefore shaped as the text it is, which keeps ligatures, accents
//! and joined scripts right, and its pieces are moved to their columns
//! afterwards. A row of plain ASCII is on them already and is never looked at.
//!
//! Everything else that has to meet from cell to cell is drawn here for the same
//! reason: colours behind the text, and the lines of box-drawing characters,
//! which a font draws only as tall as itself and not as tall as a row.

use std::iter;

use egui::emath::{GuiRounding as _, RectTransform};
use egui::epaint::text::{ByteIndex, FontsView, Glyph, LayoutSection, Row, RowVisuals};
use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Galley, Rangef, Rect, pos2};
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use crate::fonts::Probe;

/// How thick a light line is, in font sizes, which is what Hack draws.
const LIGHT_LINE: f32 = 0.08;

/// The arms of `─` to `╿` that are plain lines, two bits each for left, up,
/// right and down: none, light or heavy. Zero for dashes, double lines, arcs
/// and diagonals.
const ARMS: [u8; 128] = [
    0x11, 0x22, 0x44, 0x88, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x50, 0x60, 0x90, 0xa0,
    0x41, 0x42, 0x81, 0x82, 0x14, 0x24, 0x18, 0x28, 0x05, 0x06, 0x09, 0x0a, 0x54, 0x64, 0x58, 0x94,
    0x98, 0x68, 0xa4, 0xa8, 0x45, 0x46, 0x49, 0x85, 0x89, 0x4a, 0x86, 0x8a, 0x51, 0x52, 0x61, 0x62,
    0x91, 0x92, 0xa1, 0xa2, 0x15, 0x16, 0x25, 0x26, 0x19, 0x1a, 0x29, 0x2a, 0x55, 0x56, 0x65, 0x66,
    0x59, 0x95, 0x99, 0x5a, 0x69, 0x96, 0xa5, 0x6a, 0xa6, 0x9a, 0xa9, 0xaa, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x01, 0x04, 0x10, 0x40, 0x02, 0x08, 0x20, 0x80, 0x21, 0x84, 0x12, 0x48,
];

/// A place on a row, in both counts: the characters before it, and the columns
/// delta gives them.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Edge {
    pub chars: usize,
    pub columns: usize,
}

/// How a [`Mark`] is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MarkKind {
    /// Behind the characters, as tall as the row.
    Background,
    Underline,
    Strikethrough,
}

/// A stretch of a row in one colour that is not a character.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mark {
    pub row: usize,
    pub kind: MarkKind,
    pub from: Edge,
    /// `None` for the right edge of the diff.
    pub to: Option<Edge>,
    pub color: Color32,
}

/// The cells of a diff set in one font.
pub struct Cells {
    probe: Probe,
    /// How many of them the diff is wide.
    columns: usize,
    light_line: f32,
    pixels_per_point: f32,
}

impl Cells {
    /// Measure `font`, which has to be the one the rows are set in.
    pub fn new(fonts: &mut FontsView<'_>, font: &FontId, columns: usize, pixels_per_point: f32) -> Self {
        let light_line = (font.size * LIGHT_LINE * pixels_per_point).round().max(1.0) / pixels_per_point;
        Self { probe: Probe::measure(fonts, font), columns, light_line, pixels_per_point }
    }

    /// Move the characters of `row` to their columns. `text` is what it holds.
    ///
    /// Selecting and pointing go by the box of a character, so that becomes its
    /// cells, and an accent shares the box of the letter under it. In a font
    /// whose own letters differ in width there are no columns to put anything
    /// on, and only box-drawing characters change.
    pub fn place(&self, row: &mut Row, text: &str) {
        let Row { glyphs, visuals, size, .. } = row;
        let height = self.snap(size.y);
        let (mut first, mut column) = (0, 0);
        // Where the shaper was, which a glyph knows only to the pixel, and how
        // far the last piece went from there.
        let (mut cursor, mut moved) = (0.0, 0.0);
        // epaint counts on one glyph for each character, but makes more of a
        // right-to-left word, and of a letter that its font has only in parts.
        let mut spare = glyphs.len().saturating_sub(text.chars().count());
        for Piece { kind, text } in pieces(text) {
            let chars = text.chars().count();
            let shaped = match kind {
                Kind::Word => glyphs[first..].iter().take_while(|glyph| continues_word(glyph.chr)).count(),
                Kind::Cluster if spare > 0 => chars + parts(&glyphs[first..], chars).min(spare),
                Kind::Plain | Kind::Cluster => chars,
            };
            let Some(drawn) = glyphs.get_mut(first..first + shaped) else { return };
            let advance: f32 = drawn.iter().map(|glyph| glyph.advance_width).sum();
            let end = column + text.width();
            let (left, right) = (self.x(column, cursor), self.x(end, cursor + advance));
            let cell = Rect::from_min_max(pos2(self.snap(left), 0.0), pos2(self.snap(right), height));

            if let ([glyph], '─'..='▟') = (&*drawn, drawn[0].chr) {
                self.join(glyph, &mut visuals.mesh, Rangef::new(cursor, cursor + advance), cell);
            } else {
                // Nothing may reach into the next cell, and a character that is
                // narrower than its own looks best in the middle.
                let scale = if advance > right - left + 0.01 { (right - left) / advance } else { 1.0 };
                let inset = if kind == Kind::Cluster { (right - left - advance * scale) / 2.0 } else { 0.0 };
                // egui draws a wide character on a whole pixel, and a narrow one
                // at the fraction the shaper left, which is part of its picture.
                let wide = kind == Kind::Cluster && end > column + 1;
                let from = if wide { drawn[0].pos.x } else { cursor };
                if advance > 0.0 {
                    moved = self.snap(left + inset - from);
                }
                put(drawn, &mut visuals.mesh, from, from + moved, scale);
            }

            match (kind, drawn) {
                (Kind::Cluster, [glyph, accents @ ..]) => {
                    (glyph.pos.x, glyph.advance_width) = (cell.left(), cell.width());
                    for accent in accents {
                        (accent.pos.x, accent.advance_width) = (cell.left(), 0.0);
                    }
                }
                (Kind::Word, [letter, rest @ ..]) => {
                    let mut last = letter;
                    for glyph in rest {
                        if glyph.advance_width > 0.0 {
                            last = glyph;
                        } else {
                            glyph.pos.x = last.pos.x;
                        }
                    }
                    last.advance_width = cell.right() - last.pos.x;
                }
                (Kind::Plain, _) | (Kind::Cluster | Kind::Word, []) => {}
            }
            // They are drawn, and what follows is found by its number again.
            spare -= glyphs.drain(first + chars.min(shaped)..first + shaped).len().min(spare);
            first += chars.min(shaped);
            (cursor, column) = (cursor + advance, end);
        }
        size.x = self.x(column, cursor).round_ui();
        visuals.mesh_bounds = visuals.mesh.calc_bounds();
    }

    /// Draw `marks` on `row`, whose characters have to be in their places.
    pub fn paint(&self, row: &mut Row, marks: &[Mark]) {
        let Row { glyphs, visuals, size, .. } = row;
        let x = |edge: Edge| {
            self.snap(self.x(edge.columns, glyphs.get(edge.chars).map_or(size.x, |glyph| glyph.pos.x)))
        };
        let right_edge = self.snap((self.columns as f32 * self.probe.space).max(size.x));
        let height = self.snap(size.y);
        let area = |mark: &Mark| {
            let y = match mark.kind {
                MarkKind::Background => Rangef::new(0.0, height),
                MarkKind::Underline => Rangef::new(height - self.light_line, height),
                MarkKind::Strikethrough => self.middle(Rangef::new(0.0, height), self.light_line),
            };
            Rect::from_x_y_ranges(x(mark.from)..=mark.to.map_or(right_edge, x), y)
        };

        let characters = visuals.mesh.indices.len();
        for mark in marks.iter().filter(|mark| mark.kind == MarkKind::Background) {
            fill(visuals, area(mark), mark.color);
        }
        // What is behind the characters is drawn before them.
        visuals.mesh.indices.rotate_left(characters);
        visuals.glyph_index_start = visuals.mesh.indices.len() - characters;
        for mark in marks.iter().filter(|mark| mark.kind != MarkKind::Background) {
            fill(visuals, area(mark), mark.color);
        }
    }

    /// Where `column` begins, or `natural` in a font that has no columns.
    fn x(&self, column: usize, natural: f32) -> f32 {
        if self.probe.fixed_pitch { column as f32 * self.probe.space } else { natural }
    }

    /// The nearest whole pixel. Half of one always goes the same way, or the
    /// last bit of a sum would decide it anew on every row.
    fn snap(&self, x: f32) -> f32 {
        (x * self.pixels_per_point - 0.01).round() / self.pixels_per_point
    }

    /// Where a line of that thickness runs in the middle of `span`.
    fn middle(&self, span: Rangef, thickness: f32) -> Rangef {
        let start = self.snap(span.center() - thickness / 2.0);
        Rangef::new(start, start + thickness)
    }

    /// Draw a box-drawing character or a block from edge to edge of `cell`, so
    /// that it meets the one in the next cell and in the next row. `shaped` is
    /// how wide its font made it.
    fn join(&self, glyph: &Glyph, mesh: &mut Mesh, shaped: Rangef, cell: Rect) {
        let mut lines = self.lines(glyph.chr, cell).into_iter().filter(|line| line.is_positive());
        let Some(first) = lines.next() else {
            // Half a pixel larger than the cell: the edges of a picture are soft,
            // and two of them have to overlap to leave no seam.
            let top = glyph.pos.y - glyph.font_face_ascent;
            let drawn = Rect::from_x_y_ranges(shaped, top..=top + glyph.font_face_height)
                .shrink(0.5 / self.pixels_per_point);
            if drawn.is_positive() {
                let stretch = RectTransform::from_to(drawn, cell);
                for vertex in picture(glyph, mesh) {
                    vertex.pos = stretch * vertex.pos;
                }
            }
            return;
        };
        // The character's own quad becomes the first line, so that whoever
        // colours the character colours that too.
        let corners = [first.left_top(), first.right_top(), first.left_bottom(), first.right_bottom()];
        let mut color = Color32::TRANSPARENT;
        for (vertex, corner) in picture(glyph, mesh).iter_mut().zip(corners) {
            color = vertex.color;
            (vertex.pos, vertex.uv) = (corner, WHITE_UV);
        }
        for line in lines {
            mesh.add_colored_rect(line, color);
        }
    }

    /// The lines that `c` consists of, which are empty unless it is made of
    /// plain ones.
    fn lines(&self, c: char, cell: Rect) -> [Rect; 4] {
        let arms = ARMS.get((c as usize).wrapping_sub('─' as usize)).copied().unwrap_or(0);
        let [left, up, right, down] = [0, 2, 4, 6].map(|bit| f32::from(arms >> bit & 3) * self.light_line);
        let across = |x: std::ops::RangeInclusive<f32>, thickness| {
            Rect::from_x_y_ranges(x, self.middle(cell.y_range(), thickness))
        };
        let along = |y: std::ops::RangeInclusive<f32>, thickness| {
            Rect::from_x_y_ranges(self.middle(cell.x_range(), thickness), y)
        };
        // An arm ends at the far side of the line it meets, or there would be a
        // notch in the corner.
        let met_x = self.middle(cell.x_range(), up.max(down).max(self.light_line));
        let met_y = self.middle(cell.y_range(), left.max(right).max(self.light_line));
        let [from_left, from_right] = if left == right {
            [across(cell.left()..=cell.right(), left), Rect::NOTHING]
        } else {
            [across(cell.left()..=met_x.max, left), across(met_x.min..=cell.right(), right)]
        };
        let [from_top, from_bottom] = if up == down {
            [along(cell.top()..=cell.bottom(), up), Rect::NOTHING]
        } else {
            [along(cell.top()..=met_y.max, up), along(met_y.min..=cell.bottom(), down)]
        };
        [from_left, from_right, from_top, from_bottom]
    }
}

fn fill(visuals: &mut RowVisuals, area: Rect, color: Color32) {
    if area.is_positive() {
        visuals.mesh.add_colored_rect(area, color);
        visuals.mesh_bounds |= area;
    }
}

/// How many of `glyphs` after the first `chars` are still parts of the last one
/// of those: accents, which take no room of their own.
fn parts(glyphs: &[Glyph], chars: usize) -> usize {
    let Some((taken, rest)) = glyphs.split_at_checked(chars) else { return 0 };
    let of = taken.last().map(|glyph| glyph.chr);
    rest.iter().take_while(|glyph| glyph.advance_width == 0.0 && Some(glyph.chr) == of).count()
}

/// Draw `glyphs` at `to` instead of `from`, and smaller by `scale`.
fn put(glyphs: &mut [Glyph], mesh: &mut Mesh, from: f32, to: f32, scale: f32) {
    if from == to && scale == 1.0 {
        return;
    }
    let x = |x: f32| to + (x - from) * scale;
    for glyph in glyphs {
        let base = glyph.pos.y;
        for vertex in picture(glyph, mesh) {
            vertex.pos = pos2(x(vertex.pos.x), base + (vertex.pos.y - base) * scale);
        }
        glyph.pos.x = x(glyph.pos.x);
        glyph.advance_width *= scale;
    }
}

/// The four corners of what is drawn for `glyph`, or none for a space.
fn picture<'a>(glyph: &Glyph, mesh: &'a mut Mesh) -> &'a mut [Vertex] {
    let first = glyph.first_vertex as usize;
    let corners = if glyph.uv_rect.is_nothing() { 0 } else { 4 };
    mesh.vertices.get_mut(first..first + corners).unwrap_or_default()
}

/// Take the measurements of `galley` again after its rows have changed.
pub fn remeasure(galley: &mut Galley) {
    (galley.rect, galley.mesh_bounds) = (Rect::ZERO, Rect::NOTHING);
    (galley.num_vertices, galley.num_indices) = (0, 0);
    for placed in &galley.rows {
        let visuals = &placed.row.visuals;
        galley.rect |= placed.rect();
        galley.mesh_bounds |= visuals.mesh_bounds.translate(placed.pos.to_vec2());
        galley.num_vertices += visuals.mesh.vertices.len();
        galley.num_indices += visuals.mesh.indices.len();
    }
}

/// What a [`Piece`] of a row consists of.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// Printable ASCII, a column each.
    Plain,
    /// Letters that are drawn joined or stacked, which only their font can space.
    Word,
    /// One character as a reader sees it, whatever it is made of.
    Cluster,
}

/// Characters of a row that keep their places among each other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Piece<'a> {
    kind: Kind,
    text: &'a str,
}

fn pieces(row: &str) -> impl Iterator<Item = Piece<'_>> {
    let mut rest = row;
    iter::from_fn(move || {
        let (kind, len) = first_piece(rest)?;
        let (text, after) = rest.split_at(len);
        rest = after;
        Some(Piece { kind, text })
    })
}

fn first_piece(text: &str) -> Option<(Kind, usize)> {
    let first = text.chars().next()?;
    if in_word(first) {
        return Some((Kind::Word, text.find(|c| !continues_word(c)).unwrap_or(text.len())));
    }
    let plain = text.bytes().take_while(|byte| matches!(byte, b' '..=b'~')).count();
    // An accent belongs to the letter before it, which leaves the plain ones.
    let plain = plain - usize::from(plain > 0 && text[plain..].chars().next().is_some_and(is_accent));
    if plain > 0 {
        return Some((Kind::Plain, plain));
    }
    let mut end = first.len_utf8();
    // Where the last part begins that has a width. The next one can only join that,
    // and measuring from the first would take minutes in a row of thousands.
    let mut last = 0;
    for next in text[end..].chars() {
        let longer = end + next.len_utf8();
        // Two of these letters are one flag, and a third begins the next one.
        let flag = is_flag_letter(first) && is_flag_letter(next) && end == first.len_utf8();
        // A skin tone, or a person after a joiner, is part of the emoji before it
        // and does not make it any wider.
        if !is_accent(next) {
            if !flag && text[last..longer].width() > text[last..end].width() {
                break;
            }
            last = end;
        }
        end = longer;
    }
    Some((Kind::Cluster, end))
}

/// Where the character of `row` begins that stands in `column`, or the next one if
/// the column is inside it. The end of the row if there is none.
pub fn byte_at(row: &str, column: usize) -> usize {
    let (mut at, mut first) = (0, 0);
    for Piece { kind, text } in pieces(row) {
        let end = first + text.width();
        if first >= column {
            break;
        } else if kind == Kind::Plain && column < end {
            return at + column - first;
        }
        (at, first) = (at + text.len(), end);
    }
    at
}

/// Whether `c` is drawn on or with the character before it.
fn is_accent(c: char) -> bool {
    c.width() == Some(0)
}

fn is_flag_letter(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

/// Whether `c` is a letter from a script whose letters are joined, stacked or
/// written from right to left: Hebrew, Arabic and those of South and South-East
/// Asia. A script in these ranges that is none of that loses nothing by it.
fn in_word(c: char) -> bool {
    has_words(c) && c.width() == Some(1)
}

/// Whether `c` belongs to a word that has begun, which holds accents, vowel
/// signs and joiners as well.
fn continues_word(c: char) -> bool {
    has_words(c) && c.width().is_none_or(|columns| columns <= 1) || matches!(c, '\u{200C}' | '\u{200D}')
}

fn has_words(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{1DFF}' | '\u{A800}'..='\u{ABFF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}'
        | '\u{10800}'..='\u{11FFF}' | '\u{1E800}'..='\u{1EFFF}')
}

/// Whether `row` needs nothing from [`Cells::place`].
pub fn is_plain(row: &str) -> bool {
    row.bytes().all(|byte| matches!(byte, b' '..=b'~'))
}

/// Append `text` to `job`, with each word of a joined script as a section of its
/// own. The shaper reads a section in one direction, so a number next to a
/// Hebrew word would be turned round with it.
pub fn append(job: &mut LayoutJob, text: &str, format: &TextFormat) {
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let word = in_word(first);
        let end = if rest.is_ascii() { None } else { rest.find(|c| if word { !continues_word(c) } else { in_word(c) }) };
        let (stretch, after) = rest.split_at(end.unwrap_or(rest.len()));
        rest = after;
        // What is drawn on a letter says nothing about it: a Korean vowel is one
        // of these characters, but its syllable is not a word.
        if job.text.chars().rfind(|&c| !is_accent(c)).is_none_or(|last| in_word(last) == word) {
            job.append(stretch, 0.0, format.clone());
            continue;
        }
        // `LayoutJob::append` joins what has the same format.
        let start = ByteIndex(job.text.len());
        job.text += stretch;
        job.sections.push(LayoutSection {
            leading_space: 0.0,
            byte_range: start..ByteIndex(job.text.len()),
            format: format.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{Palette, Sections, prepare_layout, row_height};
    use delgui_core::ansi::{Color, Line, Span, Style};
    use egui::{Context, FontDefinitions, FontFamily, Vec2, epaint};
    use std::sync::Arc;

    const SCALES: [f32; 3] = [1.0, 1.5, 2.0];
    const RED: Color = Color::Rgb(200, 0, 0);
    const BLUE: Color = Color::Rgb(0, 0, 200);

    /// What delta 0.25 counts for each, measured by where it puts what follows.
    const COLUMNS: [(&str, usize); 21] = [
        ("中文", 4), ("日本語テキスト", 14), ("한글", 4), ("\u{1112}\u{1161}\u{11ab}", 2), ("ｱｲｳ", 3), ("Ａ。", 4),
        ("e\u{301}", 1), ("ü", 1), ("ж", 1), ("→①★±", 4), ("❤", 1), ("❤\u{fe0f}", 2), ("😀", 2), ("👍🏽", 2),
        // No bundled font has these two, and Hack puts them together from parts.
        ("ạṣ", 2),
        ("👨\u{200d}👩\u{200d}👧", 2), ("🇩🇪", 2), ("1\u{fe0f}\u{20e3}", 2), ("สวัสดี", 4), ("שלום", 4), ("a\u{200b}\u{feff}b", 2),
    ];

    fn span(text: &str, bg: Option<Color>) -> Span {
        Span { text: text.into(), style: Style { bg, ..Style::default() }, link: None }
    }

    fn line(text: &str) -> Line {
        Line { spans: vec![span(text, None)], fill_to_eol: None }
    }

    /// The rows as the app draws them, and how wide a column is.
    fn drawn_in(defs: FontDefinitions, font: &FontId, rows: &[Line], pixels_per_point: f32) -> (Arc<Galley>, f32) {
        let ctx = Context::default();
        ctx.set_fonts(defs);
        let mut input = egui::RawInput::default();
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(pixels_per_point);
        ctx.begin_pass(input);
        let palette = Palette { ansi16: [Color32::GRAY; 16], foreground: Color32::WHITE, background: Color32::BLACK };
        let layout = prepare_layout(
            Arc::from(rows), 0..rows.len(), Sections::Whole, 40, font.clone(), &palette, row_height(17.0, pixels_per_point),
        );
        let galley = layout.shaped_chunk(&ctx, 0);
        let column = ctx.fonts_mut(|fonts| fonts.glyph_width(font, ' '));
        ctx.end_pass().textures_delta.clear();
        (galley, column)
    }

    fn drawn(rows: &[Line], pixels_per_point: f32) -> (Arc<Galley>, f32) {
        drawn_in(crate::fonts::test_definitions(), &FontId::monospace(12.5), rows, pixels_per_point)
    }

    /// Where the picture of a glyph is, if it has one.
    fn drawn_at(row: &Row, glyph: &Glyph) -> Option<Rect> {
        let first = glyph.first_vertex as usize;
        (!glyph.uv_rect.is_nothing())
            .then(|| Rect::from_points(&[0, 1, 2, 3].map(|corner| row.visuals.mesh.vertices[first + corner].pos)))
    }

    /// The coloured areas of a row, in the order they are drawn.
    fn areas(row: &Row, indices: std::ops::Range<usize>) -> Vec<(Color32, Rect)> {
        let mesh = &row.visuals.mesh;
        mesh.indices[indices].chunks(6)
            .map(|quad| quad.iter().map(|&index| mesh.vertices[index as usize]).collect::<Vec<_>>())
            .filter(|quad| quad.iter().all(|vertex| vertex.uv == WHITE_UV))
            .map(|quad| (quad[0].color, Rect::from_points(&quad.iter().map(|vertex| vertex.pos).collect::<Vec<_>>())))
            .collect()
    }

    fn backgrounds(row: &Row) -> Vec<(Color32, Rect)> {
        areas(row, 0..row.visuals.glyph_index_start)
    }

    #[test]
    fn every_character_takes_the_columns_delta_counts_for_it() {
        for pixels_per_point in SCALES {
            for (text, columns) in COLUMNS {
                let rows = [line(&format!("ab{text}|c{text}|")), line(&format!("{}|{}|", "a".repeat(2 + columns), "a".repeat(1 + columns)))];
                let (galley, column) = drawn(&rows, pixels_per_point);
                let (row, plain) = (&galley.rows[0].row, &galley.rows[1].row);
                assert_eq!(row.glyphs.len(), rows[0].plain_text().chars().count(), "{text}");
                let bars = |row: &Row| -> Vec<f32> {
                    row.glyphs.iter().filter(|glyph| glyph.chr == '|').map(|glyph| drawn_at(row, glyph).unwrap().left()).collect()
                };
                for (bar, expected) in bars(row).into_iter().zip(bars(plain)) {
                    assert!((bar - expected).abs() * pixels_per_point < 1.01, "{text} at {pixels_per_point}: {bar}, not {expected}");
                }
                assert_eq!(row.size.x, plain.size.x, "{text}");

                // And none of it is drawn over what stands beside it.
                let cells = Rangef::new(2.0 * column - 1.0, (2 + columns) as f32 * column + 1.0);
                for glyph in &row.glyphs[2..2 + text.chars().count()] {
                    let Some(picture) = drawn_at(row, glyph) else { continue };
                    assert!(cells.contains(picture.left()) && cells.contains(picture.right()), "{text}: {picture:?} not in {cells:?}");
                }
            }
        }
    }

    #[test]
    fn a_row_of_joined_emoji_is_split_without_measuring_it_again_for_each() {
        let row = "👩\u{200d}".repeat(100_000) + "🚀🇩🇪🇫🇷👍🏽";
        let parts: Vec<&str> = pieces(&row).map(|piece| piece.text).collect();
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[1..], ["🇩🇪", "🇫🇷", "👍🏽"]);
    }

    #[test]
    fn a_row_of_plain_characters_is_left_as_epaint_draws_it() {
        let text = "fn main() { let x = [1, 2]; } // => != |";
        let (galley, _) = drawn(&[line(text)], 1.5);
        let ctx = Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        let mut input = egui::RawInput::default();
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(1.5);
        ctx.begin_pass(input);
        let own = ctx.fonts_mut(|fonts| fonts.layout_no_wrap(text.into(), FontId::monospace(12.5), Color32::WHITE));
        ctx.end_pass().textures_delta.clear();
        let places = |row: &Row| -> Vec<_> {
            row.glyphs.iter().map(|glyph| (glyph.pos.x, glyph.advance_width, drawn_at(row, glyph).map(|picture| picture.left()))).collect()
        };
        assert_eq!(places(&galley.rows[0]), places(&own.rows[0]));
    }

    /// Clicking and selecting go by the boxes of the glyphs, and must never take
    /// a letter without its accent or half an emoji.
    #[test]
    fn pointing_at_a_cell_finds_the_whole_character_in_it() {
        let parts = ["a", "中", "e\u{301}", "👍🏽", "👨\u{200d}👩\u{200d}👧", "❤", "│", "b"];
        for pixels_per_point in SCALES {
            let (galley, column) = drawn(&[line(&parts.concat())], pixels_per_point);
            let (mut chars, mut left) = (0, 0.0);
            for part in parts {
                let right = left + part.width() as f32 * column;
                let hit = |x: f32| galley.cursor_from_pos(Vec2::new(x, 5.0)).index.0;
                let after = chars + part.chars().count();
                assert_eq!(hit(left + 0.3 * (right - left)), chars, "the left half of {part}");
                assert_eq!(hit(left + 0.7 * (right - left)), after, "the right half of {part}");
                let start = galley.pos_from_cursor(epaint::text::cursor::CCursor::new(chars)).left();
                assert!((start - left).abs() * pixels_per_point <= 1.0, "{part} is selected from {start}, not {left}");
                (chars, left) = (after, right);
            }
        }
    }

    /// The bundled font with Hebrew letters that look like its Armenian ones,
    /// which is all the shaper needs to write a word from right to left.
    fn with_hebrew_letters() -> FontDefinitions {
        let mut defs = crate::fonts::test_definitions();
        let data = Arc::make_mut(defs.font_data.get_mut("Hack").unwrap());
        let mut bytes = data.font.to_vec();
        let font = read_fonts::FontRef::new(&data.font).unwrap();
        let tables = font.table_directory().table_records();
        let cmap = tables.iter().find(|table| table.tag() == *b"cmap").unwrap().offset() as usize;
        let number = |bytes: &[u8], at: usize| usize::from(u16::from_be_bytes([bytes[at], bytes[at + 1]]));
        // Format 4: lists of where each range of characters ends, where it
        // starts, and what turns a character into its glyph.
        let table = cmap + number(&bytes, cmap + 10);
        assert_eq!(number(&bytes, table), 4);
        let ranges = number(&bytes, table + 6) / 2;
        let ends = table + 14;
        let (starts, steps) = (ends + 2 * ranges + 2, ends + 4 * ranges + 2);
        let ending = |c: char| 2 * (0..ranges).find(|range| number(&bytes, ends + 2 * range) == c as usize).unwrap();
        // `฿` has a range to itself, the first one after the Armenian letters.
        let (small_letters, baht) = (ending('և'), ending('฿'));
        let step = number(&bytes, steps + small_letters) + 'ա' as usize - 'א' as usize;
        for (list, value) in [(ends, 'ת' as usize), (starts, 'א' as usize), (steps, step)] {
            bytes[list + baht..][..2].copy_from_slice(&(value as u16).to_be_bytes());
        }
        data.font = bytes.into();
        defs
    }

    #[test]
    fn a_column_is_found_behind_characters_of_any_width() {
        for (text, columns) in COLUMNS {
            let row = format!("ab{text}cd");
            assert_eq!(&row[byte_at(&row, 2)..], format!("{text}cd"), "{text}");
            assert_eq!([0, 1, 2].map(|more| &row[byte_at(&row, 2 + columns + more)..]), ["cd", "d", ""], "{text}");
        }
        assert_eq!(&"a中b"[byte_at("a中b", 2)..], "b", "a column in the middle of a character");
    }

    /// Only the word itself runs from right to left. What follows is still read
    /// from left to right, and still found where it is drawn.
    #[test]
    fn a_right_to_left_word_disturbs_nothing_around_it() {
        let text = "x = שלום; 15 |";
        for pixels_per_point in SCALES {
            let (galley, column) = drawn_in(with_hebrew_letters(), &FontId::monospace(12.5), &[line(text)], pixels_per_point);
            let glyphs = &galley.rows[0].glyphs;
            assert_eq!(glyphs.iter().map(|glyph| glyph.chr).collect::<String>(), "x = םולש; 15 |");
            for (index, glyph) in glyphs.iter().enumerate() {
                let expected = index as f32 * column;
                assert!((glyph.pos.x - expected).abs() * pixels_per_point <= 1.0, "{:?} at {}, not {expected}", glyph.chr, glyph.pos.x);
                if index >= 8 {
                    assert_eq!(galley.cursor_from_pos(Vec2::new(expected + 0.3 * column, 5.0)).index.0, index);
                }
            }
        }
    }

    /// A section is shaped on its own, so a syllable that is written as its
    /// letters, as macOS does in file names, has to stay in one.
    #[test]
    fn only_words_of_joined_scripts_are_shaped_apart() {
        let mut job = LayoutJob::default();
        for text in ["name: \u{1112}\u{1161}\u{11ab}, ", "שָׁל", "וֹם 15 ", "नमस्ते", "\n", "नम"] {
            append(&mut job, text, &TextFormat::default());
        }
        let sections: Vec<&str> = job.sections.iter().map(|section| &job.text[section.byte_range.start.0..section.byte_range.end.0]).collect();
        assert_eq!(sections, ["name: \u{1112}\u{1161}\u{11ab}, ", "שָׁלוֹם", " 15 ", "नमस्ते", "\n", "नम"]);
    }

    #[test]
    fn a_rule_runs_through_from_row_to_row_and_from_cell_to_cell() {
        for pixels_per_point in SCALES {
            let texts = ["1 │ ─━║┊█", "中│ ─━║┊█", "e\u{301}x│ ─━║┊█"];
            let (galley, column) = drawn(&texts.map(line), pixels_per_point);
            let height = row_height(17.0, pixels_per_point);
            let mut rules = Vec::new();
            for placed in &galley.rows {
                let picture = |c: char| {
                    let glyph = placed.glyphs.iter().find(|glyph| glyph.chr == c).unwrap();
                    drawn_at(&placed.row, glyph).unwrap()
                };
                rules.push(picture('│'));
                assert_eq!(picture('│').y_range(), Rangef::new(0.0, height), "at {pixels_per_point}");
                let whole = |x: f32| ((x * pixels_per_point).round() - x * pixels_per_point).abs() < 0.001;
                assert!(whole(picture('│').left()) && whole(picture('│').right()), "{:?} is blurred", picture('│'));
                // Side by side.
                assert_eq!(picture('─').right(), picture('━').left());
                assert!((picture('─').width() - column).abs() * pixels_per_point <= 1.0);
                // Those that stay pictures of the font.
                for c in "║┊█".chars() {
                    let gap = picture(c).top().max(height - picture(c).bottom());
                    let allowed = if c == '┊' { 0.1 * height } else { 0.01 };
                    assert!(gap <= allowed, "{c} leaves {gap} pt open at {pixels_per_point}");
                }
            }
            assert!(rules.windows(2).all(|pair| pair[0] == pair[1]), "{rules:?}");
        }
    }

    /// The table is checked against the pictures in the bundled font, which has
    /// all of these characters.
    #[test]
    fn the_lines_of_a_box_character_are_the_ones_its_font_draws() {
        let ctx = Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        ctx.begin_pass(egui::RawInput::default());
        let (galley, image) = ctx.fonts_mut(|fonts| {
            let all = ('─'..='╿').collect();
            (fonts.layout_no_wrap(all, FontId::monospace(100.0), Color32::WHITE), fonts.image())
        });
        ctx.end_pass().textures_delta.clear();
        let mut checked = 0;
        for (glyph, arms) in galley.rows[0].glyphs.iter().zip(ARMS).filter(|(_, arms)| *arms != 0) {
            let corner = glyph.pos + glyph.uv_rect.offset;
            let ink = |x: f32, y: f32| {
                let [u, v] = [(x - corner.x) as usize + usize::from(glyph.uv_rect.min[0]), (y - corner.y) as usize + usize::from(glyph.uv_rect.min[1])];
                x >= corner.x && y >= corner.y && u < glyph.uv_rect.max[0].into() && v < glyph.uv_rect.max[1].into() && image[(u, v)].a() > 127
            };
            let top = glyph.pos.y - glyph.font_face_ascent;
            let cell = Rect::from_x_y_ranges(glyph.pos.x..=glyph.max_x(), top..=top + glyph.font_face_height).shrink(2.0);
            let down = || (0..cell.height() as usize).map(|y| cell.top() + y as f32);
            let along = || (0..cell.width() as usize).map(|x| cell.left() + x as f32);
            let leaving = [
                down().filter(|&y| ink(cell.left(), y)).count(), along().filter(|&x| ink(x, cell.top())).count(),
                down().filter(|&y| ink(cell.right(), y)).count(), along().filter(|&x| ink(x, cell.bottom())).count(),
            ];
            // Eight pixels at this size are a light line.
            assert_eq!(leaving.map(|pixels| ((pixels as f32 / 8.0).round()) as u8), [0, 2, 4, 6].map(|bit| arms >> bit & 3), "{}", glyph.chr);
            checked += 1;
        }
        assert_eq!(checked, 80);
    }

    #[test]
    fn a_background_covers_its_cells_from_the_top_to_the_bottom_of_its_row() {
        for pixels_per_point in SCALES {
            let coloured = |spans, fill_to_eol| Line { spans, fill_to_eol };
            let rows = [
                coloured(vec![span("ab", None), span("cd", Some(RED)), span("ef", Some(RED)), span("gh", Some(BLUE))], Some(BLUE)),
                coloured(vec![span("ab", None), span("中文", Some(RED)), span("gh", Some(BLUE))], Some(BLUE)),
                coloured(vec![], Some(RED)),
            ];
            let (galley, column) = drawn(&rows, pixels_per_point);
            let at = |columns: f32| (columns * column * pixels_per_point).round() / pixels_per_point;
            let (red, blue) = (Color32::from_rgb(200, 0, 0), Color32::from_rgb(0, 0, 200));
            let height = row_height(17.0, pixels_per_point);
            let area = |from: f32, to: f32| Rect::from_min_max(pos2(at(from), 0.0), pos2(at(to), height));
            for placed in &galley.rows[..2] {
                assert_eq!(backgrounds(placed), [(red, area(2.0, 6.0)), (blue, area(6.0, 40.0))], "at {pixels_per_point}");
            }
            assert_eq!(backgrounds(&galley.rows[2]), [(red, area(0.0, 40.0))]);
            // egui rounds the rows' places to 1/32 of a point.
            let step = |pair: &[epaint::text::PlacedRow]| pair[1].pos.y - pair[0].pos.y;
            assert!(galley.rows.windows(2).all(|pair| (step(pair) - height).abs() <= 1.0 / 32.0));
            assert!(galley.mesh_bounds.right() >= at(40.0), "egui leaves out what is outside the bounds");
        }
    }

    #[test]
    fn lines_through_and_under_a_text_are_drawn_over_its_cells() {
        let style = Style { underline: true, strike: true, fg: Some(RED), bg: Some(BLUE), ..Style::default() };
        let rows = [Line { spans: vec![span("a", None), Span { text: "中b".into(), style, link: None }], fill_to_eol: None }];
        let (galley, column) = drawn(&rows, 2.0);
        let row = &galley.rows[0].row;
        assert_eq!(backgrounds(row).len(), 1);
        let lines = areas(row, row.visuals.glyph_index_start..row.visuals.mesh.indices.len());
        assert_eq!(lines.len(), 2);
        for (color, line) in &lines {
            assert_eq!(*color, Color32::from_rgb(200, 0, 0));
            assert!((line.left() - column).abs() <= 0.5 && (line.right() - 4.0 * column).abs() <= 0.5, "{line:?}");
            assert!(line.height() >= 0.5 && line.top() > 0.0 && line.bottom() <= row.size.y, "{line:?}");
        }
        assert!(lines[0].1.top() > lines[1].1.bottom(), "the first is under the text, the second through it");
    }

    /// Nothing can be put on columns where there are none.
    #[test]
    fn a_proportional_font_keeps_its_own_spacing() {
        let font = FontId::new(12.5, FontFamily::Proportional);
        let rows = [Line { spans: vec![span("iii", None), span("WW中", Some(RED)), span("│.", None)], fill_to_eol: None }];
        let (galley, _) = drawn_in(crate::fonts::test_definitions(), &font, &rows, 1.0);
        let row = &galley.rows[0].row;
        let advances: f32 = row.glyphs[..3].iter().map(|glyph| glyph.advance_width).sum();
        assert!((row.glyphs[3].pos.x - advances).abs() <= 1.0, "{} after {advances}", row.glyphs[3].pos.x);
        assert!(row.glyphs[0].advance_width * 2.0 < row.glyphs[3].advance_width);
        let [(_, area)] = backgrounds(row)[..] else { panic!("one background") };
        assert_eq!((area.left(), area.right()), (row.glyphs[3].pos.x, row.glyphs[6].pos.x));
        assert_eq!(drawn_at(row, &row.glyphs[6]).unwrap().y_range(), Rangef::new(0.0, row.size.y));
    }
}
