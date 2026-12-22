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
//! afterwards. A row of plain ASCII is on them already, unless it is very long,
//! and is left alone.
//!
//! Everything else that has to meet from cell to cell is drawn here for the same
//! reason: colours behind the text, and the lines of box-drawing characters,
//! which a font draws only as tall as itself and not as tall as a row.

use std::iter;
use std::ops::Range;

use egui::emath::{GuiRounding as _, RectTransform};
use egui::epaint::text::{ByteIndex, ByteRangeExt as _, FontsView, Glyph, LayoutSection, Row, RowVisuals};
use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Color32, FontId, Galley, Rangef, Rect, pos2};
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use crate::fonts::Probe;

/// How thick a light line is, in font sizes, which is what Hack draws.
const LIGHT_LINE: f32 = 0.08;

/// The longest row of plain ASCII that stays as epaint draws it. epaint adds up
/// the widths of the characters and rounds each sum. That is a hundredth of a
/// column at the end of such a row, but several columns after some ten thousand.
const ORDINARY_ROW: usize = 1_000;

/// How many plain characters of any other row are moved to their columns at once,
/// or more if a ligature is where they end.
const STRETCH: usize = 20;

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
    /// How many characters of the row come before it.
    pub from: usize,
    /// How many come before its end. `None` for the right edge of the diff.
    pub to: Option<usize>,
    pub color: Color32,
}

/// What [`append`] made of a row that [`Cells::place`] has to look at.
pub struct Cut {
    /// Its sections in the job.
    sections: Range<usize>,
    /// Its pieces, each with the number of its characters and of its columns.
    pieces: Vec<(Kind, usize, usize)>,
}

/// The cells of a diff set in one font.
pub struct Cells {
    probe: Probe,
    /// How many of them the diff is wide.
    columns: usize,
    light_line: f32,
    pixels_per_point: f32,
    /// A space, for a character that its font gives no glyph at all.
    blank: Option<Glyph>,
}

impl Cells {
    /// Measure `font`, which has to be the one the rows are set in.
    pub fn new(fonts: &mut FontsView<'_>, font: &FontId, columns: usize, pixels_per_point: f32) -> Self {
        let light_line = (font.size * LIGHT_LINE * pixels_per_point).round().max(1.0) / pixels_per_point;
        let space = fonts.layout_no_wrap(" ".to_owned(), font.clone(), Color32::TRANSPARENT);
        let blank = space.rows.iter().flat_map(|row| &row.glyphs).next().copied();
        Self { probe: Probe::measure(fonts, font), columns, light_line, pixels_per_point, blank }
    }

    /// Move the characters of `row` to their columns. `cut` is what [`append`]
    /// returned when it put the row into `job`. The result is the cells that each
    /// character is in now, and after the last one where the text ends.
    ///
    /// Selecting and pointing go by the box of a glyph, so that becomes its
    /// cells, and an accent shares the box of the letter under it. In a font
    /// whose own letters differ in width there are no columns to put anything
    /// on, and only box-drawing characters change.
    pub fn place(&self, row: &mut Row, job: &LayoutJob, cut: &Cut) -> Vec<Rangef> {
        let sections = job.sections.get(cut.sections.clone()).unwrap_or_default();
        let mut text = sections.iter().flat_map(|section| section.byte_range.slice(&job.text).chars());
        let Row { glyphs, visuals, size, .. } = row;
        self.leave_one_each(glyphs, job, sections);
        let height = self.snap(size.y);
        let mut cells = Vec::with_capacity(glyphs.len() + 1);
        let (mut first, mut column) = (0, 0);
        // Where the shaper was, which a glyph knows only to the pixel. It counted
        // in pixels, and the same sums have the same rounding errors. And how far
        // the last piece went from there.
        let (mut cursor, mut moved) = (0.0, 0.0);
        let mut pieces = cut.pieces.iter().copied().peekable();
        while let Some((kind, mut chars, mut columns)) = pieces.next() {
            // Some fonts draw `->` as one character of two columns with an empty glyph
            // behind it. Between two stretches that would go to the second alone.
            while kind == Kind::Plain && glyphs.get(first + chars).is_some_and(|next| next.advance_width == 0.0)
                && let Some((_, more, wider)) = pieces.next_if(|(next, ..)| *next == Kind::Plain)
            {
                (chars, columns) = (chars + more, columns + wider);
            }
            let after = glyphs.get(first + chars).map_or(visuals.glyph_vertex_range.end, |next| next.first_vertex as usize);
            let Some(drawn) = glyphs.get_mut(first..first + chars) else { break };
            let natural = cursor / self.pixels_per_point;
            cursor = drawn.iter().fold(cursor, |sum, glyph| sum + glyph.advance_width * self.pixels_per_point);
            let advance: f32 = drawn.iter().map(|glyph| glyph.advance_width).sum();
            let end = column + columns;
            let (left, right) = (self.x(column, natural), self.x(end, cursor / self.pixels_per_point));
            let cell = Rect::from_min_max(pos2(self.snap(left), 0.0), pos2(self.snap(right), height));

            if kind == Kind::Rule {
                let fallback = job
                    .sections
                    .get(cut.sections.clone())
                    .and_then(|sections| sections.iter().find(|s| s.format.line_height == Some(drawn[0].line_height)))
                    .map_or(Color32::TRANSPARENT, |s| s.format.color);
                self.join(&drawn[0], &mut visuals.mesh, Rangef::new(natural, natural + advance), cell, fallback);
                moved = self.snap(right - cursor / self.pixels_per_point);
            } else {
                // Nothing may reach into the next cell, and a character that is
                // narrower than its own looks best in the middle.
                let room = self.x(columns, advance);
                let scale = if advance > room + 0.01 { room / advance } else { 1.0 };
                let inset = if kind == Kind::Cluster { (room - advance * scale) / 2.0 } else { 0.0 };
                // egui draws a wide character on a whole pixel, and a narrow one
                // at the fraction the shaper left, which is part of its picture.
                let wide = kind == Kind::Cluster && columns > 1 && !drawn[0].uv_rect.is_nothing();
                let from = if wide { drawn[0].pos.x } else { natural };
                if advance > 0.0 || columns > 0 {
                    moved = self.snap(left + inset - from);
                }
                let pictures = visuals.mesh.vertices.get_mut(..after).unwrap_or_default();
                put(drawn, pictures, from, from + moved, scale);
            }

            match kind {
                Kind::Plain => {
                    let mut left = cell.left();
                    for n in 1..=chars {
                        let right = drawn.get(n).map_or(cell.right(), |next| self.snap(self.x(column + n, next.pos.x)));
                        (drawn[n - 1].pos.x, drawn[n - 1].advance_width) = (left, right - left);
                        cells.push(Rangef::new(left, right));
                        left = right;
                    }
                }
                Kind::Cluster | Kind::Rule => {
                    for (n, glyph) in drawn.iter_mut().enumerate() {
                        (glyph.pos.x, glyph.advance_width) = (cell.left(), if n == 0 { cell.width() } else { 0.0 });
                    }
                    cells.extend(iter::repeat_n(cell.x_range(), chars));
                }
                Kind::Word => self.share_out(drawn, text.clone(), left, cell.x_range(), &mut cells),
            }
            text.nth(chars - 1);
            (first, column) = (first + chars, end);
        }
        let end = self.x(column, cursor / self.pixels_per_point);
        cells.push(Rangef::point(self.snap(end)));
        size.x = end.round_ui();
        visuals.mesh_bounds = visuals.mesh.calc_bounds();
        cells
    }

    /// Give a row exactly one glyph for each of its characters, because epaint finds
    /// a character by its number.
    ///
    /// It sees to that itself where a font draws several characters as one, and
    /// puts empty glyphs behind it. But a font can also draw a character in several
    /// parts. And behind a word that runs from right to left, epaint puts an empty
    /// glyph for each of its letters but the first, needed or not.
    fn leave_one_each(&self, glyphs: &mut Vec<Glyph>, job: &LayoutJob, sections: &[LayoutSection]) {
        let mut rest = glyphs.as_slice();
        let sections: Vec<(&str, &[Glyph])> = sections.iter().map(|section| {
            let own = rest.iter().take_while(|glyph| Some(glyph.line_height) == section.format.line_height).count();
            let (own, after) = rest.split_at(own);
            rest = after;
            (section.byte_range.slice(&job.text), own)
        }).collect();
        let is_complete = |(text, own): &(&str, &[Glyph])| own.len() == text.chars().count();
        if sections.iter().all(is_complete) {
            return;
        }
        let mut all = Vec::with_capacity(glyphs.len());
        let mut next_vertex = 0u32;
        for (text, own) in sections {
            if is_complete(&(text, own)) {
                for glyph in own {
                    if !glyph.uv_rect.is_nothing() {
                        next_vertex = next_vertex.max(glyph.first_vertex + 4);
                    }
                }
                all.extend_from_slice(own);
            } else if first_strong_is_rtl(text) {
                // The letters in the order they are read in. Split runs also
                // after epaint's trailing empty continuations so two fallback
                // runs with equal font metrics are not reversed across each other.
                let mut letters = Vec::with_capacity(own.len());
                let is_empty = |glyph: &Glyph| glyph.advance_width == 0.0 && glyph.uv_rect.is_nothing();
                for run in own.chunk_by(|a, b| shaped_together(a, b) && !(is_empty(a) && !is_empty(b))) {
                    let empty = run.iter().rev().take_while(|glyph| is_empty(glyph)).count();
                    letters.extend(run[..(run.len() - empty).max(1)].iter().rev());
                }
                let start = all.len();
                self.deal_out(&letters, text, &mut all, &mut next_vertex);
                all[start..].chunk_by_mut(shaped_together).for_each(<[Glyph]>::reverse);
            } else {
                self.deal_out(own, text, &mut all, &mut next_vertex);
            }
        }
        *glyphs = all;
    }

    /// Append one glyph for each character of `text` to `all`. Each of `glyphs`
    /// names the first character of what it is a part of.
    fn deal_out(&self, glyphs: &[Glyph], text: &str, all: &mut Vec<Glyph>, next_vertex: &mut u32) {
        let parts: Vec<&[Glyph]> = glyphs.chunk_by(|a, b| a.chr == b.chr).collect();
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        // Match parts to character positions from the right so a ligature
        // followed by a repeated internal character (e.g. `لمم` or `क्रर`)
        // keeps its full cluster, and an unmatched glyph (`\u{FFFD}`) never
        // swallows the rest of the word.
        let mut starts = vec![None; parts.len()];
        if !parts.is_empty() && !chars.is_empty() {
            starts[0] = Some(0);
            let mut limit = chars.len();
            for p in (1..parts.len()).rev() {
                let wanted = parts[p][0].chr;
                let found = (p..limit).rev().find(|&i| chars[i].1 == wanted)
                    .or_else(|| (1..limit).rev().find(|&i| chars[i].1 == wanted));
                if let Some(pos) = found {
                    starts[p] = Some(pos);
                    limit = pos;
                }
            }
        }
        let mut char_pos = 0usize;
        for (p, &part) in parts.iter().enumerate() {
            if char_pos >= chars.len() {
                part.iter().for_each(|glyph| leave_out(glyph, all, next_vertex));
                continue;
            }
            let next_start = ((p + 1)..parts.len()).find_map(|q| starts[q]).unwrap_or(chars.len());
            let end_char = if next_start > char_pos {
                let unmatched_between = ((p + 1)..parts.len()).take_while(|&q| starts[q].is_none()).count();
                if unmatched_between > 0 && next_start - char_pos > unmatched_between {
                    next_start - unmatched_between
                } else if starts[p].is_none() {
                    (char_pos + 1).min(next_start)
                } else {
                    next_start
                }
            } else {
                part.iter().for_each(|glyph| leave_out(glyph, all, next_vertex));
                continue;
            };
            let byte_start = chars[char_pos].0;
            let byte_end = chars.get(end_char).map_or(text.len(), |&(b, _)| b);
            let letters = &text[byte_start..byte_end];
            char_pos = end_char;

            let mut own = part;
            let mut left = letters.chars().count();
            for (n, c) in letters.chars().enumerate() {
                // One too many before a letter is a part of the letter that is
                // drawn like an accent.
                while n > 0 && !is_accent(c) && own.len() > left && own[0].advance_width <= 0.0 {
                    leave_out(&own[0], all, next_vertex);
                    own = &own[1..];
                }
                match own.split_first() {
                    Some((glyph, others)) if own.len() >= left || glyph.chr == c => {
                        if !glyph.uv_rect.is_nothing() {
                            *next_vertex = (*next_vertex).max(glyph.first_vertex + 4);
                        }
                        all.push(*glyph);
                        own = others;
                    }
                    _ => all.extend(all.last().copied().or(self.blank).map(|mut glyph| {
                        // Behind all vertices of previous letters, or on its own letter's vertex.
                        if n == 0 {
                            glyph.first_vertex = *next_vertex;
                        }
                        glyph.uv_rect.max = glyph.uv_rect.min;
                        (glyph.chr, glyph.advance_width) = (c, 0.0);
                        glyph
                    })),
                }
                left -= 1;
            }
            own.iter().for_each(|glyph| leave_out(glyph, all, next_vertex));
        }
        if char_pos < chars.len() {
            for &(_, c) in &chars[char_pos..] {
                all.extend(all.last().copied().or(self.blank).map(|mut glyph| {
                    glyph.first_vertex = *next_vertex;
                    glyph.uv_rect.max = glyph.uv_rect.min;
                    (glyph.chr, glyph.advance_width) = (c, 0.0);
                    glyph
                }));
            }
        }
    }

    /// Share out the cells of a word among its letters, each as wide as its font
    /// has it, and append those that each character of `text` is in.
    fn share_out(&self, drawn: &mut [Glyph], text: impl Iterator<Item = char>, left: f32, cell: Rangef, cells: &mut Vec<Rangef>) {
        let (mut at, mut x) = (cell.min, left);
        for glyph in drawn.iter_mut() {
            if glyph.advance_width > 0.0 {
                at = self.snap(x).clamp(at, cell.max);
            }
            x += glyph.advance_width;
            glyph.pos.x = at;
        }
        // Each reaches to the next one, and the first takes all if none has a width.
        // An accent can even take back some of it.
        let mut right = cell.max;
        for glyph in drawn.iter_mut().rev() {
            if glyph.advance_width > 0.0 {
                (glyph.advance_width, right) = ((right - glyph.pos.x).max(0.0), glyph.pos.x);
            } else {
                glyph.advance_width = 0.0;
            }
        }
        if let [first, ..] = drawn {
            first.advance_width += (right - cell.min).max(0.0);
        }

        let word: String = text.take(drawn.len()).collect();
        let backwards = first_strong_is_rtl(&word);
        let mut text = word.chars();
        for run in drawn.chunk_by(shaped_together) {
            let mut run: Vec<&Glyph> = run.iter().collect();
            if backwards {
                run.reverse();
            }
            // An accent, or another part of a letter, names not itself but that letter.
            let run: Vec<(&Glyph, char)> = run.into_iter().zip(text.by_ref()).collect();
            for letter in run.chunk_by(|_, (glyph, c)| glyph.advance_width == 0.0 || glyph.chr != *c) {
                let start = letter[0].0.pos.x;
                let own = letter.iter().filter(|(glyph, _)| glyph.advance_width > 0.0)
                    .map(|(glyph, _)| Rangef::new(glyph.pos.x, glyph.max_x()))
                    .reduce(|all, part| Rangef::new(all.min.min(part.min), all.max.max(part.max)));
                cells.extend(iter::repeat_n(own.unwrap_or(Rangef::point(start)), letter.len()));
            }
        }
    }

    /// Draw `marks` on `row`. `cells` is what [`place`](Self::place) returned, and
    /// empty for a row that it was not asked to change.
    pub fn paint(&self, row: &mut Row, marks: &[Mark], cells: &[Rangef]) {
        let Row { glyphs, visuals, size, .. } = row;
        let right_edge = self.snap((self.columns as f32 * self.probe.space).max(size.x));
        let areas: Vec<(&Mark, Rangef)> = if cells.is_empty() {
            let x = |chars: usize| self.snap(self.x(chars, glyphs.get(chars).map_or(size.x, |glyph| glyph.pos.x)));
            marks.iter().map(|mark| (mark, Rangef::new(x(mark.from), mark.to.map_or(right_edge, x)))).collect()
        } else {
            let mut marks: Vec<(&Mark, Vec<Rangef>)> = marks.iter().map(|mark| (mark, covered(mark, cells, right_edge))).collect();
            // Two marks can meet inside an emoji, or between a letter and its accent. The
            // narrower one is drawn over the other, because it says what has changed.
            let width = |parts: &[Rangef]| parts.iter().map(|part| part.span()).sum::<f32>();
            marks.sort_by(|(_, a), (_, b)| width(b).total_cmp(&width(a)));
            marks.into_iter().flat_map(|(mark, parts)| parts.into_iter().map(move |part| (mark, part))).collect()
        };
        let height = self.snap(size.y);
        let area = |mark: &Mark, x: Rangef| {
            let y = match mark.kind {
                MarkKind::Background => Rangef::new(0.0, height),
                MarkKind::Underline => Rangef::new(height - self.light_line, height),
                MarkKind::Strikethrough => self.middle(Rangef::new(0.0, height), self.light_line),
            };
            Rect::from_x_y_ranges(x, y)
        };

        let characters = visuals.mesh.indices.len();
        for (mark, x) in areas.iter().filter(|(mark, _)| mark.kind == MarkKind::Background) {
            fill(visuals, area(mark, *x), mark.color);
        }
        // What is behind the characters is drawn before them.
        visuals.mesh.indices.rotate_left(characters);
        visuals.glyph_index_start = visuals.mesh.indices.len() - characters;
        for (mark, x) in areas.iter().filter(|(mark, _)| mark.kind != MarkKind::Background) {
            fill(visuals, area(mark, *x), mark.color);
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
    fn join(&self, glyph: &Glyph, mesh: &mut Mesh, shaped: Rangef, cell: Rect, fallback_color: Color32) {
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
        let quad = picture(glyph, mesh);
        if quad.is_empty() {
            color = fallback_color;
            if color != Color32::TRANSPARENT {
                mesh.add_colored_rect(first, color);
            }
        } else {
            for (vertex, corner) in quad.iter_mut().zip(corners) {
                color = vertex.color;
                (vertex.pos, vertex.uv) = (corner, WHITE_UV);
            }
        }
        if color == Color32::TRANSPARENT {
            color = fallback_color;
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

/// Where the characters of `mark` are, in as few parts as possible. In a word that
/// runs from right to left each character is on the left of the one before.
fn covered(mark: &Mark, cells: &[Rangef], right_edge: f32) -> Vec<Rangef> {
    let Some((end, cells)) = cells.split_last() else { return Vec::new() };
    let own = cells.get(mark.from..mark.to.unwrap_or(cells.len())).unwrap_or_default();
    let tail = mark.to.is_none().then(|| Rangef::new(end.min, right_edge));
    let mut parts: Vec<Rangef> = own.iter().copied().chain(tail).collect();
    parts.sort_by(|a, b| a.min.total_cmp(&b.min));
    parts.dedup_by(|next, last| {
        let touches = next.min <= last.max + 0.01;
        if touches {
            last.max = last.max.max(next.max);
        }
        touches
    });
    parts
}

/// Whether the shaper has seen both at once, which it does with what one face
/// draws of one section.
fn shaped_together(a: &Glyph, b: &Glyph) -> bool {
    let of = |glyph: &Glyph| (glyph.line_height, glyph.font_face_ascent, glyph.font_face_height);
    of(a) == of(b)
}

/// Let the last of `all` take the room of `glyph` too, which is not among them.
/// What is drawn for it stays.
fn leave_out(glyph: &Glyph, all: &mut [Glyph], next_vertex: &mut u32) {
    if !glyph.uv_rect.is_nothing() {
        *next_vertex = (*next_vertex).max(glyph.first_vertex + 4);
    }
    if let Some(last) = all.last_mut() {
        last.advance_width += glyph.advance_width;
        last.first_vertex = last.first_vertex.min(glyph.first_vertex);
    }
}

/// Draw `glyphs` at `to` instead of `from`, and smaller by `scale`. Their
/// pictures are the last of `pictures`.
fn put(glyphs: &mut [Glyph], pictures: &mut [Vertex], from: f32, to: f32, scale: f32) {
    if from == to && scale == 1.0 {
        return;
    }
    let x = |x: f32| to + (x - from) * scale;
    let mut end = pictures.len();
    for glyph in glyphs.iter_mut().rev() {
        let (first, base) = (glyph.first_vertex as usize, glyph.pos.y);
        for vertex in pictures.get_mut(first..end).unwrap_or_default() {
            vertex.pos = pos2(x(vertex.pos.x), base + (vertex.pos.y - base) * scale);
        }
        end = end.min(first);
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
    /// A box-drawing character or a block, which has to meet those around it.
    Rule,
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

/// The pieces of `row`, which consists of `spans`, and the columns delta counts
/// for each.
///
/// delta measures every span by itself. An emoji that two colours share takes
/// the columns of both parts, but is still drawn as one.
fn counted<'a>(row: &'a str, spans: impl IntoIterator<Item = &'a str>) -> impl Iterator<Item = (Piece<'a>, usize)> {
    let mut spans = spans.into_iter().map(str::len);
    // How much is left of the span that the last piece ended in.
    let mut left = 0;
    pieces(row).map(move |piece| {
        let (mut text, mut columns) = (piece.text, 0);
        while !text.is_empty() {
            while left == 0 {
                left = spans.next().unwrap_or(text.len());
            }
            let (part, rest) = text.split_at(left.min(text.len()));
            columns += if piece.kind == Kind::Plain { part.len() } else { part.width() };
            left -= part.len();
            text = rest;
        }
        (piece, columns)
    })
}

fn first_piece(text: &str) -> Option<(Kind, usize)> {
    let first = text.chars().next()?;
    if in_word(first) {
        let group = rtl_script_group(first);
        let goes_on = |c| is_accent(c) || (in_word(c) && runs_backwards(c) == runs_backwards(first) && rtl_script_group(c) == group);
        return Some((Kind::Word, text.find(|c| !goes_on(c)).unwrap_or(text.len())));
    }
    let plain = text.bytes().take(STRETCH).take_while(|byte| matches!(byte, b' '..=b'~')).count();
    // An accent belongs to the letter before it, which leaves the plain ones.
    let plain = plain - usize::from(plain > 0 && text[plain..].chars().next().is_some_and(is_accent));
    if plain > 0 {
        return Some((Kind::Plain, plain));
    }
    // Nothing is drawn on these. A line of a file can begin with a byte order mark,
    // and that would be on delta's rule before it.
    if matches!(first, '─'..='▟') {
        return Some((Kind::Rule, first.len_utf8()));
    }
    // Where the character at `from` ends, with all accents on it.
    let after = |from: usize| {
        let mut others = text[from..].char_indices().skip(1);
        others.find(|&(_, c)| !is_accent(c)).map_or(text.len(), |(at, _)| from + at)
    };
    let width = |part: Range<usize>| text[part].width();
    // The next character can only join the last one, and measuring from the first
    // would take minutes in a row of thousands.
    let (mut last, mut end) = (0, after(0));
    while end < text.len() {
        let mut longer = after(end);
        // Two regional-indicator letters form one flag (even with trailing zero-width
        // marks or ZWJ), and a third begins the next one.
        let next_is_flag = text[end..longer].chars().next().is_some_and(is_flag_letter);
        let flag = last == 0 && is_flag_letter(first) && next_is_flag;
        // A ZWJ followed by a two-letter flag pair (e.g. `👩\u{200d}🇩🇪`) collapses as one.
        if !flag && text[last..end].ends_with('\u{200d}') && next_is_flag && longer < text.len() {
            let pair = after(longer);
            if text[longer..pair].chars().next().is_some_and(is_flag_letter) {
                longer = pair;
            }
        }
        // A skin tone, or what stands behind a joiner, belongs to the emoji before it
        // if both together are narrower than one after the other.
        if !flag && width(last..longer) >= width(last..end) + width(end..longer) {
            break;
        }
        (last, end) = (end, longer);
    }
    Some((Kind::Cluster, end))
}

/// The character of `row` that stands in `column`, or the next one if the column is
/// inside it: the byte and the column that it begins with. The end of the row if there
/// is none. `spans` are those of the row, because delta measures each by itself.
pub fn character_at<'a>(row: &'a str, spans: impl IntoIterator<Item = &'a str>, column: usize) -> (usize, usize) {
    let spans: Vec<&'a str> = spans.into_iter().collect();
    let (mut at, mut first) = (0, 0);
    for (Piece { kind, text }, columns) in counted(row, spans.iter().copied()) {
        if first >= column {
            break;
        } else if kind == Kind::Plain && column < first + columns {
            return (at + column - first, column);
        } else if kind == Kind::Word && column < first + columns {
            // Step through base+accent clusters inside the word using delta's per-span widths.
            let mut offset = 0usize;
            while offset < text.len() {
                let col = columns_before(spans.iter().copied(), at + offset);
                if col >= column {
                    return (at + offset, col);
                }
                let mut iter = text[offset..].char_indices().skip(1);
                offset += iter.find(|&(_, c)| !is_accent(c)).map_or(text.len() - offset, |(i, _)| i);
            }
        }
        (at, first) = (at + text.len(), first + columns);
    }
    (at, first)
}

/// How many columns delta counts for the first `bytes` of a row that has these `spans`.
pub fn columns_before<'a>(spans: impl IntoIterator<Item = &'a str>, bytes: usize) -> usize {
    let mut left = bytes;
    spans.into_iter().map(|span| {
        let before = &span[..left.min(span.len())];
        left -= before.len();
        before.width()
    }).sum()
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
    let has_words = runs_backwards(c) || matches!(c, '\u{900}'..='\u{1DFF}' | '\u{2D30}'..='\u{2D7F}' | '\u{A800}'..='\u{ABFF}'
        | '\u{10C80}'..='\u{10CFF}' | '\u{11000}'..='\u{11FFF}' | '\u{16D40}'..='\u{16D7F}');
    has_words && !is_arabic_digit(c) && c.width() == Some(1)
}

/// Keep Hebrew and Arabic (and other RTL scripts) in separate words so two
/// fallback fonts with equal metrics cannot merge inside one section.
fn rtl_script_group(c: char) -> u8 {
    if matches!(c, '\u{590}'..='\u{5FF}' | '\u{FB1D}'..='\u{FB4F}') {
        1
    } else if runs_backwards(c) {
        2
    } else {
        0
    }
}

/// Whether `harfrust::guess_segment_properties` sets `text` right-to-left:
/// determined by the first non-accent character, falling back to accents if
/// the piece consists solely of combining marks.
fn first_strong_is_rtl(text: &str) -> bool {
    text.chars()
        .find(|&c| !is_accent(c))
        .map_or_else(|| text.chars().any(runs_backwards), runs_backwards)
}

/// Whether `c` is from a script that the shaper sets from right to left.
/// Excludes `Script::COMMON` characters (`،`, `؛`, `؟`, `ـ`, `﴾`, `﴿`, Siyaq
/// numbers) which `harfrust` shapes left-to-right.
fn runs_backwards(c: char) -> bool {
    if matches!(
        c,
        '\u{60C}' | '\u{61B}' | '\u{61F}' | '\u{640}' | '\u{FD3E}' | '\u{FD3F}' | '\u{1EC70}'..='\u{1ED4F}'
    ) {
        return false;
    }
    matches!(c, '\u{590}'..='\u{8FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}'
        | '\u{10800}'..='\u{10C7F}' | '\u{10D00}'..='\u{10FFF}' | '\u{1E800}'..='\u{1EFFF}')
}

/// Whether `c` is one of the digits that the shaper sets from right to left with
/// the letters around them, although their numbers run from left to right.
fn is_arabic_digit(c: char) -> bool {
    matches!(
        c,
        '\u{660}'..='\u{669}' | '\u{6F0}'..='\u{6F9}' | '\u{10D30}'..='\u{10D49}'
            | '\u{10E60}'..='\u{10E7E}' | '\u{1E950}'..='\u{1E959}'
    )
}

fn is_plain(text: &str) -> bool {
    text.bytes().all(|byte| matches!(byte, b' '..=b'~'))
}

/// Append a row to `job`, given as its spans, with lines of this height. What it
/// returns is for [`Cells::place`], and `None` for a row that needs nothing.
///
/// The shaper reads a section in one direction, which its first letter decides.
/// A number next to a Hebrew word would be turned round with it, so each word of
/// a joined script is a section of its own. So is a character outside of a word
/// that has one of their signs on it, and each digit.
pub fn append(job: &mut LayoutJob, spans: &[(&str, TextFormat)], line_height: f32) -> Option<Cut> {
    let len: usize = spans.iter().map(|(text, _)| text.len()).sum();
    if len <= ORDINARY_ROW && spans.iter().all(|(text, _)| is_plain(text)) {
        for (text, format) in spans {
            job.append(text, 0.0, format.clone());
        }
        return None;
    }
    let spans: Vec<(&str, &TextFormat)> = spans.iter().filter(|(text, _)| !text.is_empty()).map(|(t, f)| (*t, f)).collect();
    let LayoutJob { text, sections, .. } = job;
    let (mut at, first) = (text.len(), sections.len());
    let ends: Vec<usize> = spans.iter().scan(at, |end, (text, _)| {
        *end += text.len();
        Some(*end)
    }).collect();
    let row = at;
    text.extend(spans.iter().map(|(text, _)| *text));

    let mut pieces = Vec::new();
    // The span that the last section has its format from, and whether that
    // section is closed to other pieces.
    let mut last: Option<(usize, bool)> = None;
    for (Piece { kind, text: piece }, columns) in counted(&text[row..], spans.iter().map(|(text, _)| *text)) {
        pieces.push((kind, piece.chars().count(), columns));
        let (start, end) = (at, at + piece.len());
        let closed = kind == Kind::Word || kind == Kind::Cluster && piece.contains(runs_backwards);
        while at < end {
            let holder = |at: usize| ends.partition_point(|&end| end <= at);
            let (span, to) = if matches!(kind, Kind::Cluster | Kind::Rule) {
                // One picture has one colour. As with the marks, the shorter span wins.
                let shared = holder(at)..=holder(end - 1);
                (shared.min_by_key(|&span| spans[span].0.len()).unwrap_or_default(), end)
            } else {
                // An accent stays on its letter, whatever colour it has.
                let (span, seam) = (holder(at), ends[holder(at)].min(end));
                (span, text[seam..end].find(|c| !is_accent(c)).map_or(end, |accents| seam + accents))
            };
            let same = |of: usize| of == span || *spans[of].1 == *spans[span].1;
            let goes_on = last.is_some_and(|(of, shut)| same(of) && (at > start || !shut && !closed));
            match sections.last_mut() {
                Some(section) if goes_on => section.byte_range.end = ByteIndex(to),
                _ => {
                    // epaint forgets which section a glyph is from, but not the height of its
                    // line. So that differs from section to section, by less than any screen
                    // shows, and `TOP` keeps it out of the sums for where a letter stands.
                    let height = f32::from_bits(line_height.to_bits().saturating_sub(1 + (sections.len() - first) as u32 % 4_096));
                    let format = TextFormat { line_height: Some(height), valign: Align::TOP, ..spans[span].1.clone() };
                    sections.push(LayoutSection { leading_space: 0.0, byte_range: ByteIndex(at)..ByteIndex(to), format });
                }
            }
            (last, at) = (Some((span, closed)), to);
        }
    }
    Some(Cut { sections: first..sections.len(), pieces })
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
    const COLUMNS: [(&str, usize); 24] = [
        ("中文", 4), ("日本語テキスト", 14), ("한글", 4), ("\u{1112}\u{1161}\u{11ab}", 2), ("ｱｲｳ", 3), ("Ａ。", 4),
        ("e\u{301}", 1), ("ü", 1), ("ж", 1), ("→①★±", 4), ("❤", 1), ("❤\u{fe0f}", 2), ("😀", 2), ("👍🏽", 2),
        // No bundled font has these two, and Hack puts them together from parts.
        ("ạṣ", 2),
        ("👨\u{200d}👩\u{200d}👧", 2), ("🇩🇪", 2), ("1\u{fe0f}\u{20e3}", 2), ("สวัสดี", 4), ("שלום", 4), ("a\u{200b}\u{feff}b", 2),
        // The second part of these is one column wide without the last, or the first alone.
        ("🏃\u{200d}♀\u{fe0f}", 2), ("👩\u{200d}❤\u{fe0f}\u{200d}👩", 2), ("✌🏻", 2),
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
            let from = |column| &row[character_at(&row, [row.as_str()], column).0..];
            assert_eq!(from(2), format!("{text}cd"), "{text}");
            assert_eq!([0, 1, 2].map(|more| from(2 + columns + more)), ["cd", "d", ""], "{text}");
            assert_eq!(columns_before([row.as_str()], row.len() - 2), 2 + columns, "{text}");
        }
        assert_eq!(character_at("a中b", ["a中b"], 2), ("a中".len(), 3), "a column in the middle of a character");
        // One that delta has marked in part takes the columns of both parts.
        let spans = ["a👩", "\u{200d}💻 ", "b"];
        let row = spans.concat();
        assert_eq!([1, 5, 6].map(|column| &row[character_at(&row, spans, column).0..]), ["👩\u{200d}💻 b", " b", "b"]);
        assert_eq!(columns_before(spans, row.len() - 1), 6);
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
        let rows = [&["name: \u{1112}\u{1161}\u{11ab}, ", "שָׁל", "וֹם 15 ", "नमस्ते", ", x"][..], &["नम ", "٢٠ ۛ (", "\u{5B8}) 1"][..]];
        for texts in rows {
            append(&mut job, &texts.iter().map(|text| (*text, TextFormat::default())).collect::<Vec<_>>(), 17.0);
        }
        let sections: Vec<&str> = job.sections.iter().map(|section| section.byte_range.slice(&job.text)).collect();
        assert_eq!(sections, [
            "name: \u{1112}\u{1161}\u{11ab}, ", "שָׁלוֹם", " 15 ", "नमस्ते", ", x",
            "नम", " ", "٢", "٠", " ۛ", " ", "(\u{5B8}", ") 1",
        ]);
    }

    #[test]
    fn a_rule_runs_through_from_row_to_row_and_from_cell_to_cell() {
        for pixels_per_point in SCALES {
            let texts = ["1 │ ─━║┊█", "中│ ─━║┊█", "e\u{301}x│ ─━║┊█", "1 │\u{feff} ─━║┊█"];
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
                let mut areas = backgrounds(placed);
                areas.sort_by(|(_, a), (_, b)| a.left().total_cmp(&b.left()));
                assert_eq!(areas, [(red, area(2.0, 6.0)), (blue, area(6.0, 40.0))], "at {pixels_per_point}");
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

    const GREEN: Color = Color::Rgb(0, 60, 0);

    /// The spans of a row, each with its background.
    type Parts<'a> = [(&'a str, Option<Color>)];

    fn coloured(parts: &Parts) -> Line {
        Line { spans: parts.iter().map(|&(text, bg)| span(text, bg)).collect(), fill_to_eol: None }
    }

    /// What must hold for every row, whatever is in it: one glyph for each
    /// character, from left to right, and every `|` on the column where delta's
    /// count puts it, which takes each span by itself.
    fn assert_on_columns(rows: &[Line], galley: &Galley, column: f32, pixels_per_point: f32) {
        let texts: Vec<String> = rows.iter().map(Line::plain_text).collect();
        assert_eq!(galley.text(), texts.join("\n"));
        assert_eq!(galley.rows.len(), rows.len());
        for ((row, line), text) in galley.rows.iter().zip(rows).zip(&texts) {
            assert_eq!(row.glyphs.len(), text.chars().count(), "{text:?}");
            assert!(row.glyphs.windows(2).all(|pair| pair[0].pos.x <= pair[1].pos.x), "{text:?} is not in order");
            let (mut first, mut columns) = (0, 0);
            for span in &line.spans {
                for (index, (at, _)) in span.text.char_indices().enumerate().filter(|(_, (_, c))| *c == '|') {
                    let glyph = &row.glyphs[first + index];
                    let expected = (columns + span.text[..at].width()) as f32 * column;
                    assert_eq!(glyph.chr, '|', "{text:?}");
                    let picture = drawn_at(row, glyph).unwrap().center().x - column / 2.0;
                    for (what, x) in [("box", glyph.pos.x), ("picture", picture)] {
                        assert!((x - expected).abs() * pixels_per_point < 1.51, "the {what} is at {x}, not {expected}: {text:?}");
                    }
                }
                first += span.text.chars().count();
                columns += span.text.width();
            }
        }
    }

    /// The colour behind each column of a row, `·` for none.
    fn behind(row: &Row, column: f32, columns: usize) -> String {
        let areas = backgrounds(row);
        let color = |n: usize| {
            let x = (n as f32 + 0.5) * column;
            let top = areas.iter().rfind(|(_, area)| area.x_range().contains(x))?;
            Some(match top.0.to_array() {
                [200, 0, 0, _] => 'r',
                [0, 0, 200, _] => 'b',
                [0, 60, 0, _] => 'g',
                _ => '?',
            })
        };
        (0..columns).map(|n| color(n).unwrap_or('·')).collect()
    }

    /// A vowel point, a pause mark, the Arabic letter mark and a byte order mark:
    /// signs that have no width, with no letter before them to stand on.
    #[test]
    fn a_sign_without_a_letter_turns_nothing_round() {
        let cases: [&[&str]; 6] = [
            &["\u{631}\u{64A}\u{628} \u{6DB} \u{641}\u{64A}\u{647}"],
            &["\u{61C}-\u{665}\u{660}\u{660} \u{631}\u{64A}\u{627}\u{644}"],
            &["\u{5D0}", "\u{5B8}.", " \u{5E9}\u{5DC}\u{5D5}\u{5DD}"],
            &["\u{FEFF}\u{5E9}\u{5DC}\u{5D5}\u{5DD} hello \u{5E9}\u{5DC}\u{5D5}\u{5DD}"],
            &["\u{200F}\u{5D0}. one"],
            &["(\u{5B8}) 1, 2, 3"],
        ];
        for texts in cases {
            for before in ["", "  1 │ "] {
                let spans: Vec<Span> = iter::once(&before).chain(texts).chain([&"|"]).filter(|text| !text.is_empty())
                    .map(|text| span(text, None)).collect();
                let rows = [Line { spans, fill_to_eol: None }, line("next|")];
                let (galley, column) = drawn(&rows, 2.0);
                assert_on_columns(&rows, &galley, column, 2.0);
            }
        }
    }

    /// Whatever delta prints. The seed is fixed, so a failure comes back.
    #[test]
    fn no_row_loses_a_character_or_moves_what_follows_it() {
        const SIGNS: [&str; 32] = [
            "\u{631}\u{64A}\u{628} \u{6DB} \u{641}\u{64A}\u{647}", "\u{61C}-\u{665}\u{660}\u{660} \u{631}\u{64A}\u{627}\u{644}",
            "\u{5D0}\u{5B8}. \u{5E9}\u{5DC}\u{5D5}\u{5DD}", "\u{FEFF}\u{5E9}\u{5DC}\u{5D5}\u{5DD}", "\u{200F}\u{5D0}. one", "\u{61C}", "\u{FEFF}",
            "\u{200B}", "\u{200D}", "\u{200C}", "\u{FE0F}", "\u{301}", "\u{5B8}", "\u{64B}", "\u{E48}", "\u{93E}", "\u{644}\u{627}",
            "👩\u{200d}💻", "👍🏽", "🏃🏽\u{200d}♀\u{fe0f}", "✌🏻", "✔\u{fe0f}", "1\u{fe0f}\u{20e3}", "🇩🇪", "👨\u{200d}👩\u{200d}👧", "❤", "ạ", "\u{1112}\u{1161}\u{11ab}",
            "日本語", "Ａ。", "\t", "\u{7f}",
        ];
        const RANGES: [std::ops::RangeInclusive<char>; 11] = [
            '\u{590}'..='\u{1DFF}', '\u{590}'..='\u{8FF}', '\u{2D30}'..='\u{2D7F}', '\u{A800}'..='\u{ABFF}', '\u{FB1D}'..='\u{FDFF}',
            '\u{FE70}'..='\u{FEFC}', '\u{10800}'..='\u{11FFF}', '\u{16D40}'..='\u{16D7F}', '\u{1E800}'..='\u{1EFFF}',
            '\u{660}'..='\u{669}', '─'..='▟',
        ];
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = |end: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % end as u64) as usize
        };
        for defs in [crate::fonts::test_definitions(), with_hebrew_letters()] {
            let mut rows = Vec::new();
            for _ in 0..192 {
                let mut text = String::new();
                for _ in 0..2 + below(8) {
                    match below(5) {
                        0 | 1 => text += SIGNS[below(SIGNS.len())],
                        2 | 3 => {
                            let range = &RANGES[below(RANGES.len())];
                            let (first, last) = (*range.start() as usize, *range.end() as usize);
                            text.extend((0..1 + below(4)).filter_map(|_| char::from_u32((first + below(last + 1 - first)) as u32)));
                        }
                        _ => text += ["fn main() ", "x", " ", "15, ", "é"][below(5)],
                    }
                }
                // Cut where delta could, some of it with a colour of its own.
                let mut spans = Vec::new();
                let mut rest = text.as_str();
                while !rest.is_empty() {
                    let end = rest.char_indices().nth(1 + below(6)).map_or(rest.len(), |(at, _)| at);
                    let (own, after) = rest.split_at(end);
                    let mut own = span(own, [None, Some(RED), Some(GREEN)][below(3)]);
                    own.style.fg = [None, Some(BLUE)][below(2)];
                    spans.push(own);
                    rest = after;
                }
                // One column ends with the text. Side by side it is filled up,
                // and the other half follows.
                spans.push(span("|", None));
                if below(2) == 0 {
                    let used: usize = spans.iter().map(|span| span.text.width()).sum();
                    spans.push(span(&" ".repeat(60_usize.saturating_sub(used)), None));
                    spans.push(span("│ 12 ", None));
                    spans.extend(spans[..2].to_vec());
                    spans.push(span("|", None));
                }
                rows.push(Line { spans, fill_to_eol: None });
            }
            for pixels_per_point in [1.5, 2.0] {
                let (galley, column) = drawn_in(defs.clone(), &FontId::monospace(12.5), &rows, pixels_per_point);
                assert_on_columns(&rows, &galley, column, pixels_per_point);
            }
        }
    }

    /// delta measures each span by itself. One that ends inside an emoji makes the
    /// line longer or shorter than the whole emoji would. Syntax colours can do
    /// that, and any `word-diff-regex` that matches a part of one.
    #[test]
    fn a_character_that_a_highlight_cuts_takes_the_columns_of_its_parts() {
        let cases: [(&Parts, &str); 11] = [
            // 👩 to 👨, the same job.
            (&[("ab", Some(GREEN)), ("👨", Some(RED)), ("\u{200d}💻 ok", Some(GREEN)), ("|", None)], "ggrrrrggg·"),
            (&[("👍", Some(GREEN)), ("🏿", Some(RED)), (" ok", Some(GREEN)), ("|", None)], "rrrrggg·"),
            (&[("✖", Some(RED)), ("\u{fe0f} ok", Some(GREEN)), ("|", None)], "rggg·"),
            (&[("2", Some(RED)), ("\u{fe0f}\u{20e3} ok", Some(GREEN)), ("|", None)], "rggg·"),
            (&[("a", Some(GREEN)), ("❤", Some(GREEN)), ("\u{fe0f}", Some(RED)), ("b", Some(GREEN)), ("|", None)], "grg·"),
            // An accent, a tone mark and a vowel point have no width.
            (&[("cafe", Some(GREEN)), ("\u{301}", Some(RED)), ("s", Some(GREEN)), ("|", None)], "gggrg·"),
            (&[("caf", Some(GREEN)), ("e", Some(RED)), ("\u{301}s", Some(GREEN)), ("|", None)], "gggrg·"),
            (&[("\u{E01}\u{E48}\u{E32}", Some(GREEN)), ("\u{E01}", Some(GREEN)), ("\u{E49}", Some(RED)), ("\u{E32}", Some(GREEN)), ("|", None)], "ggrg·"),
            // The first letter of a word that runs from right to left.
            (&[("\u{5E9}", Some(GREEN)), ("\u{5B8}", Some(RED)), ("\u{5DC}\u{5D5}\u{5DD}", Some(GREEN)), ("|", None)], "gggr·"),
            // Joined, these two are one column wide.
            (&[("\u{644}", Some(GREEN)), ("\u{627}", Some(RED)), ("|", None)], "rg·"),
            (&[("🇩🇪", Some(GREEN)), ("🇩", Some(GREEN)), ("🇰", Some(RED)), ("|", None)], "ggrr·"),
        ];
        for pixels_per_point in SCALES {
            for (spans, expected) in cases {
                let rows = [coloured(spans), coloured(&[&[("12 │ ", None)], spans].concat())];
                let (galley, column) = drawn(&rows, pixels_per_point);
                assert_on_columns(&rows, &galley, column, pixels_per_point);
                for (row, before) in galley.rows.iter().zip(["", "·····"]) {
                    let expected = format!("{before}{expected}");
                    assert_eq!(behind(row, column, expected.chars().count()), expected, "{spans:?} at {pixels_per_point}");
                }
            }
        }
    }

    /// The first line of a file can begin with a byte order mark, and any line with an
    /// accent. Neither is a part of the rule that delta draws before the line.
    #[test]
    fn the_colour_of_a_line_begins_behind_the_rule() {
        for sign in ["\u{FEFF}", "\u{301}", "\u{FEFF}\u{301}"] {
            let text = format!("{sign}ab");
            let rows = [coloured(&[("1 │", None), (&text, Some(RED)), ("|", None)]), coloured(&[("1 │", None), ("ab", Some(RED)), ("|", None)])];
            let (galley, column) = drawn(&rows, 2.0);
            assert_on_columns(&rows, &galley, column, 2.0);
            let [row, without] = [0, 1].map(|n| &galley.rows[n].row);
            assert_eq!(behind(row, column, 6), "···rr·", "{sign:?}");
            let rule = |row: &Row| drawn_at(row, &row.glyphs[2]);
            assert_eq!(rule(row), rule(without), "{sign:?}");
        }
    }

    #[test]
    fn a_colour_in_a_right_to_left_word_is_behind_its_letter() {
        let red = Some(RED);
        for pixels_per_point in SCALES {
            let rows = [
                coloured(&[("x = \u{5E9}\u{5DC}\u{5D5}", None), ("\u{5DD}", red), ("; 15", None)]),
                coloured(&[("x = ", None), ("\u{5E9}", red), ("\u{5DC}\u{5D5}\u{5DD}; 15", None)]),
                coloured(&[("x ", None), ("= \u{5E9}\u{5DC}", red), ("\u{5D5}\u{5DD}; 15", None)]),
                coloured(&[("x = \u{5E9}\u{5DC}\u{5D5}", None), ("\u{5DD}; ", red), ("15", None)]),
                coloured(&[("x = ", None), ("\u{5E9}\u{5DC}\u{5D5}\u{5DD}", red), ("; 15", None)]),
            ];
            let (galley, column) = drawn_in(with_hebrew_letters(), &FontId::monospace(12.5), &rows, pixels_per_point);
            assert_eq!(galley.rows[0].glyphs[4..8].iter().map(|glyph| glyph.chr).collect::<String>(), "\u{5DD}\u{5D5}\u{5DC}\u{5E9}");
            let colours: Vec<String> = galley.rows.iter().map(|row| behind(row, column, 12)).collect();
            assert_eq!(colours, ["····r·······", "·······r····", "··rr··rr····", "····r···rr··", "····rrrr····"], "at {pixels_per_point}");
        }

        // A part with a colour of its own is shaped by itself, and stands behind the one before.
        let mut parts = coloured(&[("x = ", None), ("\u{5E9}", red), ("\u{5DC}", None), ("\u{5D5}\u{5DD}; 15", None)]);
        parts.spans[3].style.fg = Some(BLUE);
        let (galley, column) = drawn_in(with_hebrew_letters(), &FontId::monospace(12.5), &[parts], 2.0);
        assert_eq!(behind(&galley.rows[0], column, 12), "·····r······");

        // Without columns the letters are where the font has put them.
        let rows = [coloured(&[("iii ", None), ("\u{5E9}", red), ("\u{5DC}\u{5D5}\u{5DD}; 15", None)])];
        let (galley, _) = drawn_in(with_hebrew_letters(), &FontId::new(12.5, FontFamily::Proportional), &rows, 2.0);
        let row = &galley.rows[0].row;
        let [(_, area)] = backgrounds(row)[..] else { panic!("one background") };
        assert_eq!((row.glyphs[7].chr, row.glyphs[8].chr), ('\u{5E9}', ';'));
        assert!((area.left() - row.glyphs[7].pos.x).abs() <= 0.5 && (area.right() - row.glyphs[8].pos.x).abs() <= 0.5, "{area:?}");
    }

    /// Rows that are put on their columns are shaped in other sections than those
    /// that are left alone, but a letter is as high in one as in the other.
    #[test]
    fn a_letter_has_the_same_height_in_every_row() {
        for pixels_per_point in [1.0, 1.25, 1.5, 2.0, 3.0] {
            let rows = ["fjx", "中 fjx", "\u{5E9}\u{5DC}\u{5D5}\u{5DD} fjx 15", "\u{662}\u{660} fjx"].map(line);
            let (galley, _) = drawn_in(with_hebrew_letters(), &FontId::monospace(12.5), &rows, pixels_per_point);
            let heights = |row: &Row| -> Vec<f32> {
                let pictures = row.glyphs.iter().filter(|glyph| "fjx".contains(glyph.chr)).filter_map(|glyph| drawn_at(row, glyph));
                pictures.flat_map(|picture| [picture.top(), picture.bottom()]).map(|y| (y * 100.0).round()).collect()
            };
            for row in &galley.rows {
                assert_eq!((row.size.y, heights(row)), (galley.rows[0].size.y, heights(&galley.rows[0])), "at {pixels_per_point}");
            }
        }
    }

    #[test]
    fn numbers_in_arabic_digits_run_from_left_to_right() {
        for text in ["Year \u{662}\u{660}\u{662}\u{664}", "\u{662}\u{660}\u{662}\u{664}", "\u{633}\u{646}\u{629} \u{6F2}\u{6F0}\u{6F2}\u{6F4}"] {
            let (galley, column) = drawn(&[line(text)], 2.0);
            let glyphs = &galley.rows[0].glyphs;
            let shown: String = glyphs[glyphs.len() - 4..].iter().map(|glyph| glyph.chr).collect();
            assert_eq!(shown, text.chars().skip(glyphs.len() - 4).collect::<String>(), "{text}");
            for (index, glyph) in glyphs.iter().enumerate() {
                assert!((glyph.pos.x - index as f32 * column).abs() <= 0.5, "{:?} of {text}", glyph.chr);
            }
        }
    }

    /// epaint adds up the widths of all characters before one, and what is lost
    /// with each sum is many columns after some ten thousand of them.
    #[test]
    fn a_very_long_row_stays_on_its_columns() {
        let long = "0123456789".repeat(3_000);
        for (pixels_per_point, size) in [(1.0, 11.0), (1.5, 12.5), (2.0, 13.0)] {
            let rows = [coloured(&[(&long, None), ("|", Some(RED)), ("|", None)]), coloured(&[("中", None), (&long, None), ("|", Some(RED)), ("|", None)])];
            let (galley, column) = drawn_in(crate::fonts::test_definitions(), &FontId::monospace(size), &rows, pixels_per_point);
            assert_on_columns(&rows, &galley, column, pixels_per_point);
            for (row, columns) in galley.rows.iter().zip([30_000, 30_002]) {
                let [(_, area)] = backgrounds(row)[..] else { panic!("one background") };
                let bar = drawn_at(row, row.glyphs.iter().find(|glyph| glyph.chr == '|').unwrap()).unwrap();
                assert!(area.left() <= bar.left() && bar.right() <= area.right(), "{bar:?} is not on {area:?}");
                assert!((area.left() - columns as f32 * column).abs() * pixels_per_point <= 1.0);
            }
        }
    }

    /// A row whose glyphs `change` has made those of another font, and the columns
    /// that each of its characters is in.
    fn reshaped(text: &str, change: impl Fn(&mut Vec<Glyph>)) -> (Row, Vec<Range<i32>>) {
        let ctx = Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        ctx.begin_pass(egui::RawInput::default());
        let font = FontId::monospace(12.5);
        let changed = ctx.fonts_mut(|fonts| {
            let mut job = LayoutJob::default();
            let format = TextFormat { font_id: font.clone(), ..TextFormat::default() };
            let cut = append(&mut job, &[(text, format)], 17.0).expect("more than plain characters");
            let galley = epaint::text::layout(fonts.fonts, 1.0, Arc::new(job));
            let mut row = Row::clone(&galley.rows[0]);
            change(&mut row.glyphs);
            let cells = Cells::new(fonts, &font, 40, 1.0);
            let column = |x: f32| (x / cells.probe.space).round() as i32;
            let places = cells.place(&mut row, &galley.job, &cut);
            (row, places.iter().map(|cell| column(cell.min)..column(cell.max)).collect())
        });
        ctx.end_pass().textures_delta.clear();
        changed
    }

    /// Some fonts draw `->` as one character of two columns, with an empty glyph behind
    /// it. That can be where one stretch ends and the next one begins.
    #[test]
    fn a_ligature_between_two_stretches_moves_nothing_behind_it() {
        for before in [STRETCH - 2, STRETCH - 1, STRETCH, 2 * STRETCH - 1] {
            let text = format!("{}->{}│", "x".repeat(before), "y".repeat(STRETCH));
            let (apart, _) = reshaped(&text, |_| ());
            let (row, cells) = reshaped(&text, |glyphs| {
                let [arrow, empty] = &mut glyphs[before..before + 2] else { panic!("two characters") };
                arrow.advance_width += empty.advance_width;
                (empty.advance_width, empty.uv_rect.max) = (0.0, empty.uv_rect.min);
            });
            for (n, (glyph, same)) in row.glyphs.iter().zip(&apart.glyphs).enumerate() {
                assert_eq!(cells[n], n as i32..n as i32 + 1, "{before} before the arrow");
                if let (Some(picture), Some(expected)) = (drawn_at(&row, glyph), drawn_at(&apart, same)) {
                    let off = (picture.left() - expected.left()).abs().max((picture.right() - expected.right()).abs());
                    assert!(off <= 1.0, "{before} before the arrow: character {n} is {off} off");
                }
            }
        }
    }

    /// An OpenType font draws ำ in two parts. The shaper makes a glyph of each, and
    /// both name the letter before them, whose accent the first part is.
    #[test]
    fn a_letter_that_is_drawn_in_two_parts_keeps_its_place() {
        let (row, cells) = reshaped("ทำงาน", |glyphs| {
            let mut parts = [glyphs[0]; 3];
            parts[1].advance_width = 0.0;
            glyphs.splice(..2, parts);
        });
        // Dragging goes by the boxes, and takes งาน without what is before it.
        let places: Vec<f32> = row.glyphs.iter().map(|glyph| (glyph.pos.x / 7.5).round()).collect();
        assert_eq!(places, [0.0, 1.0, 2.0, 3.0, 4.0]);
        // A colour takes ทำ as a whole.
        assert_eq!(cells, [0..2, 0..2, 2..3, 3..4, 4..5, 5..5]);
    }

    /// لا is one glyph, which names ل. In a word that runs from right to left, epaint
    /// adds an empty glyph for all letters but the first, behind the whole word.
    #[test]
    fn letters_that_are_drawn_as_one_share_its_cells() {
        let text = "سلام";
        let (row, cells) = reshaped(text, |glyphs| {
            let empty = |glyph: &mut Glyph| (glyph.advance_width, glyph.uv_rect.max) = (0.0, glyph.uv_rect.min);
            glyphs.resize(6, glyphs[0]);
            glyphs[3..].iter_mut().for_each(empty);
            for (glyph, c) in glyphs.iter_mut().zip(['م', 'ل', 'س', 'ل', 'ا', 'م']) {
                glyph.chr = c;
            }
        });
        assert_eq!(row.glyphs.len(), text.chars().count());
        assert_eq!(cells, [2..3, 1..2, 1..2, 0..1, 3..3]);
    }

    /// Fonts differ, and some do what no one expects. A row is still one glyph for
    /// each character, and what stands behind a word is drawn on its column.
    #[test]
    fn whatever_a_font_makes_of_a_word_moves_nothing_behind_it() {
        // An accent that takes back some of the width of its letter.
        let narrower: fn(&mut Vec<Glyph>) = |glyphs| {
            glyphs[2].advance_width += glyphs[1].advance_width + 1.0;
            glyphs[1].advance_width = -1.0;
        };
        // A letter in two parts, the first of which names another one.
        let misnamed: fn(&mut Vec<Glyph>) = |glyphs| {
            glyphs[1].advance_width /= 2.0;
            glyphs.insert(1, glyphs[1]);
            glyphs[1].chr = glyphs[4].chr;
        };
        // One from another font, among those that run from right to left.
        let borrowed: fn(&mut Vec<Glyph>) = |glyphs| {
            glyphs[1].font_face_height += 1.0;
            glyphs.remove(2);
            glyphs[1].advance_width *= 2.0;
        };
        for text in ["\u{5E9}\u{5DC}\u{5D5}\u{5DD}|", "\u{928}\u{92E}\u{938}\u{924}|"] {
            for (n, change) in [narrower, misnamed, borrowed].into_iter().enumerate() {
                let (row, cells) = reshaped(text, change);
                assert_eq!((row.glyphs.len(), cells.len()), (5, 6), "{text}, change {n}");
                assert!(row.glyphs.windows(2).all(|pair| pair[0].pos.x <= pair[1].pos.x), "{text}, change {n}");
                assert!(row.glyphs.iter().all(|glyph| glyph.advance_width >= 0.0), "{text}, change {n}");
                let bar = drawn_at(&row, &row.glyphs[4]).unwrap().center().x;
                assert!((bar - 4.5 * 7.525).abs() <= 1.0, "{text}, change {n}: the bar is at {bar}");
            }
        }
    }

    /// A font without a space leaves out what is never seen, a joiner for one.
    #[test]
    fn a_character_that_has_no_glyph_gets_one() {
        for left in 0..3 {
            let (row, cells) = reshaped("中\u{200d}\u{5B8}, שלום x", |glyphs| glyphs.truncate(left));
            assert_eq!((row.glyphs.len(), cells.len()), (11, 12), "with {left} glyphs");
        }
        let (row, _) = reshaped("\u{200d}中", |glyphs| { glyphs.remove(0); });
        let widths: Vec<bool> = row.glyphs.iter().map(|glyph| !glyph.uv_rect.is_nothing()).collect();
        assert_eq!(widths, [false, true], "the joiner has taken the picture of the letter");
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

    #[test]
    fn combining_marks_rtl_punctuation_and_adlam_digits_keep_order_and_columns() {
        // Multi-glyph leave_out followed by a zero-glyph combining mark (C2).
        let (row, cells) = reshaped("ทำงาน\u{0301}", |glyphs| {
            let mut parts = [glyphs[0]; 3];
            parts[1].advance_width = 0.0;
            glyphs.splice(..2, parts);
            glyphs.pop();
        });
        assert_eq!(row.glyphs.len(), "ทำงาน\u{0301}".chars().count());
        assert_eq!(cells.len(), row.glyphs.len() + 1);
        assert!(row.glyphs.windows(2).all(|p| p[0].pos.x <= p[1].pos.x));

        // Arabic punctuation stays LTR (no spurious RTL reversal) (C3).
        let (galley, _) = drawn(&[line("a،؛،b")], 1.0);
        let chars: String = galley.rows[0].glyphs.iter().map(|g| g.chr).collect();
        assert_eq!(chars, "a،؛،b");

        // Flag + ZWJ does not panic or drop columns (H4).
        let flag_zwj = "🇩🇪\u{200d}a";
        let (galley, _) = drawn(&[line(flag_zwj)], 1.0);
        assert_eq!(galley.rows[0].glyphs.len(), flag_zwj.chars().count());

        // Mid-word column lookup returns an exact char boundary inside a Word piece (H5).
        let word = "hello";
        let (byte, col) = character_at(word, [word], 2);
        assert_eq!((byte, col), (2, 2));

        // Adlam digits are isolated like other RTL digits (M3).
        let adlam = "\u{1E950}\u{1E951}";
        let parts: Vec<&str> = pieces(adlam).map(|p| p.text).collect();
        assert_eq!(parts, ["\u{1E950}", "\u{1E951}"]);
    }
}
