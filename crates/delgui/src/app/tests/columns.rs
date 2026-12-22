//! Whether text stands where delta counted it, in the diff and in the editors
//! next to it. Everything is measured in a whole window with the real delta.

use super::window::{Window, file, open, open_sized, plain, settle};
use super::*;

/// The texts on screen that contain `part`, and where each is drawn.
pub(super) fn drawn(window: &Window, part: &str) -> Vec<(egui::Pos2, Arc<egui::Galley>)> {
    fn collect(shape: &egui::Shape, part: &str, found: &mut Vec<(egui::Pos2, Arc<egui::Galley>)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, part, found)),
            egui::Shape::Text(text) if text.galley.text().contains(part) => found.push((text.pos, text.galley.clone())),
            _ => {}
        }
    }
    let mut found = Vec::new();
    window.output().shapes.iter().for_each(|clipped| collect(&clipped.shape, part, &mut found));
    found
}

/// How wide a column of the diff is.
fn column(window: &Window) -> f32 {
    let font = egui::FontId::monospace(window.state().preferences.settings.mono_pt);
    window.ctx.fonts_mut(|fonts| fonts.glyph_width(&font, ' '))
}

/// How many columns there are between two words of a line.
fn columns_between(window: &Window, galley: &egui::Galley, left: &str, right: &str) -> f32 {
    let text = galley.text();
    let place = |byte: usize| galley.pos_from_cursor(egui::text::CCursor::new(text[..byte].chars().count())).left();
    let end = text.find(left).unwrap() + left.len();
    let room = place(end + text[end..].find(right).unwrap()) - place(end);
    // Letters are drawn on whole pixels, which is a small part of a column.
    let columns = room / column(window);
    assert!((columns - columns.round()).abs() < 0.2, "{columns} columns after {left:?}");
    columns.round()
}

#[test]
fn a_tab_is_as_wide_in_the_editor_as_in_the_diff() {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a.txt", "old\n"), file(dir.path(), "b.txt", "one\ttwo\tthree\n")];
    let settings = Settings { side_by_side: false, ..plain() };
    let mut window = open(settings, Launch { files, ..Launch::default() });
    let [(_, editor)] = &drawn(&window, "one\ttwo\tthree")[..] else { panic!("one editor holds the tabs") };
    // delta has written spaces for them.
    let [(_, diff)] = &drawn(&window, "one  ")[..] else { panic!("one diff shows the line") };
    for (left, right) in [("one", "two"), ("two", "three")] {
        let [typed, compared] = [editor, diff].map(|galley| columns_between(&window, galley, left, right));
        assert_eq!(typed, compared, "columns of the tab after {left:?}, in the editor and in the diff");
    }

    // The gitconfig can say otherwise.
    let app = window.state_mut();
    app.preferences.gitconfig.settings.insert("tabs".into(), "4".into());
    app.preferences.settings.inherit_gitconfig = true;
    settle(&mut window);
    let [(_, editor)] = &drawn(&window, "one\ttwo\tthree")[..] else { panic!("one editor holds the tabs") };
    assert_eq!(columns_between(&window, editor, "one", "two"), 4.0);
}

/// One line of each kind of character that is not one column wide, or that
/// comes from another font than the letters around it.
const WIDE: &str = "plain text\n中文 and more\n日本語テキスト\n한글 text\ne\u{301}tude\nĐại học\n→ ① ★ ±\nemoji 😀 here\n";

/// delta draws `│` between the halves on every row. In one straight line it
/// proves that nothing before it on any row has moved it, and without a gap that
/// it reaches from one row to the next.
#[test]
fn the_rule_between_the_halves_is_one_unbroken_line() {
    let dir = tempfile::tempdir().unwrap();
    let changed = WIDE.replace('\n', " 1\n");
    let files = vec![file(dir.path(), "a.txt", WIDE), file(dir.path(), "b.txt", &changed)];
    // Tall enough that no row is under the shade at the edge of the diff.
    let settings = Settings { side_by_side: true, ..plain() };
    let mut window = open_sized(Vec2::new(1240.0, 1400.0), settings, Launch { files, ..Launch::default() });
    window.remove_cursor();
    let rule = Tokens::dark().ansi16[4];
    for scale in [1.0, 1.5, 2.0] {
        window.set_pixels_per_point(scale);
        settle(&mut window);
        let (origin, diff) = drawn(&window, "日本語テキスト").pop().unwrap();
        assert_eq!(diff.rows.len(), WIDE.lines().count(), "{}", diff.text());
        let [left, top, right, bottom] = {
            let area = diff.rect.translate(origin.to_vec2()) * scale;
            [area.left(), area.top(), area.right(), area.bottom()].map(|edge| edge.round() as u32)
        };
        let picture = window.render().unwrap();
        let unbroken: Vec<u32> = (left..right)
            .filter(|&x| (top..bottom).all(|y| picture.get_pixel(x, y).0 == rule.to_array()))
            .collect();
        // One left of each number and one right of it, as wide as a light line.
        let thickness = scale.round() as usize;
        assert_eq!(unbroken.len(), 4 * thickness, "at {scale}: {unbroken:?}");
    }
}

/// Dragging over a line takes the characters it passes, whole, and the colour of
/// the selection lies on their cells.
#[test]
fn a_drag_over_wide_characters_copies_the_ones_it_passes() {
    let dir = tempfile::tempdir().unwrap();
    let line = "ab中文e\u{301}😀cd";
    let files = vec![file(dir.path(), "a.txt", "old\n"), file(dir.path(), "b.txt", &format!("{line}\n"))];
    let settings = Settings { side_by_side: false, line_numbers: false, hunk_headers: false, ..plain() };
    let mut window = open(settings, Launch { files, ..Launch::default() });
    // The editors hold only one of the two lines each.
    let on_screen = |window: &Window| {
        drawn(window, line).into_iter().find(|(_, galley)| galley.text().contains("old")).expect("the diff")
    };
    let (origin, diff) = on_screen(&window);
    let row = &diff.rows[1];
    let column = column(&window);
    // What delta puts in front of the line, if anything, is a column a character.
    let before = row.glyphs.iter().position(|glyph| glyph.chr == 'a').unwrap() as f32;
    let at = |columns: f32| origin + row.pos.to_vec2() + Vec2::new((before + columns) * column, row.size.y / 2.0);
    // From the right half of `b` to the left half of `c`: 中 and 文, é and 😀.
    window.hover_at(at(1.7));
    window.drag_at(at(1.7));
    window.step();
    window.hover_at(at(9.3));
    window.step();
    window.event(egui::Event::Copy);
    window.step();
    let copied = window.output().platform_output.commands.iter().find_map(|command| match command {
        egui::OutputCommand::CopyText(text) => Some(text.clone()),
        _ => None,
    });
    assert_eq!(copied.as_deref(), Some("中文e\u{301}😀"));

    let (_, diff) = on_screen(&window);
    let coloured: Vec<f32> = diff.rows[1].visuals.mesh.vertices.iter()
        .filter(|vertex| vertex.color == Tokens::dark().diff_selection)
        .map(|vertex| vertex.pos.x / column)
        .collect();
    assert_eq!(coloured.iter().map(|x| x.round() - before).collect::<Vec<_>>(), [2.0, 9.0, 2.0, 9.0], "{coloured:?}");
}
