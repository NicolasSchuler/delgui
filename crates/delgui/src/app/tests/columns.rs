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

/// Changes inside of what a reader sees as one character, or as one word.
const CUT: [(&str, &str); 16] = [
    ("a 👩\u{200d}💻 at work", "a 👨\u{200d}💻 at work"),
    ("she 🏃\u{200d}♀\u{fe0f} runs", "she 🏃\u{200d}♂\u{fe0f} runs"),
    ("thumbs 👍🏽 up", "thumbs 👍🏿 up"),
    ("peace ✌🏻 out", "peace ✌🏿 out"),
    ("state ✔\u{fe0f} done", "state ✖\u{fe0f} done"),
    ("step 1\u{fe0f}\u{20e3} of", "step 2\u{fe0f}\u{20e3} of"),
    ("love ❤ it", "love ❤\u{fe0f} it"),
    ("flag 🇩🇪 here", "flag 🇩🇰 here"),
    ("cafe\u{301} open", "cafe\u{300} open"),
    ("wood \u{E44}\u{E21}\u{E49} here", "wood \u{E44}\u{E21}\u{E48} here"),
    ("no \u{644}\u{627} yes", "no \u{644}\u{64A} yes"),
    ("year \u{662}\u{660}\u{662}\u{664} ends", "year \u{662}\u{660}\u{662}\u{665} ends"),
    ("said \u{5E9}\u{5B8}\u{5DC}\u{5D5}\u{5B9}\u{5DD} ok", "said \u{5E9}\u{5B7}\u{5DC}\u{5D5}\u{5B9}\u{5DF} ok"),
    // Signs that stand alone.
    ("read \u{631}\u{64A}\u{628} \u{6DB} \u{641}\u{64A}\u{647} on", "read \u{631}\u{64A}\u{628} \u{6DA} \u{641}\u{64A}\u{647} on"),
    ("price \u{61C}-\u{665}\u{660} \u{631}\u{64A}\u{627}\u{644} each", "price \u{61C}-\u{666}\u{660} \u{631}\u{64A}\u{627}\u{644} each"),
    ("\u{FEFF}\u{5E9}\u{5DC}\u{5D5}\u{5DD} hello", "\u{FEFF}\u{5E9}\u{5DC}\u{5D5}\u{5DF} hello"),
];

/// `│` stands at the same places on every row, whatever delta has marked before it, and
/// also where it has broken a line. In TOML the digit of an emoji has a colour of its own,
/// and then delta measures it and the rest by themselves.
#[test]
fn a_change_inside_a_character_leaves_the_other_half_in_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let text = |side: fn(&(&'static str, &'static str)) -> &'static str, number: usize| {
        let short = CUT.iter().map(|pair| format!("{}\n", side(pair)));
        let long = CUT.iter().map(|pair| format!("{0} {0}, and so on until {0} and {number}\n", side(pair)));
        short.chain(["the same\n".to_owned()]).chain(long).collect::<String>()
    };
    let (old, new) = (text(|pair| pair.0, 1), text(|pair| pair.1, 2));
    let texts = [file(dir.path(), "a.txt", &old), file(dir.path(), "b.txt", &new)];
    let codes = [file(dir.path(), "a.toml", &old), file(dir.path(), "b.toml", &new)];
    for (files, granularity, width) in [
        (&texts, Granularity::Word, 1240.0), (&texts, Granularity::Character, 1240.0), (&codes, Granularity::Character, 1240.0),
        (&texts, Granularity::Word, 740.0), (&texts, Granularity::Character, 748.0), (&texts, Granularity::Character, 756.0),
    ] {
        let settings = Settings { side_by_side: true, granularity, ..plain() };
        let window = open_sized(Vec2::new(width, 1600.0), settings, Launch { files: files.to_vec(), ..Launch::default() });
        let spans = window.state().shown_diff().unwrap().lines.iter().flat_map(|line| &line.spans);
        let cut = spans.filter(|span| span.text.starts_with(['\u{fe0f}', '\u{200d}'])).count();
        assert_eq!(cut > 0, files == &codes, "{cut} emoji have more than one colour");
        let (_, diff) = drawn(&window, "thumbs").into_iter().find(|(_, galley)| galley.text().contains('│')).expect("the diff");
        let texts: Vec<&str> = diff.text().split('\n').collect();
        let broken = texts.iter().any(|text| text.contains('↵'));
        assert_eq!(broken, width < 1000.0, "{}", diff.text());
        let rules = |row: &egui::epaint::text::Row| -> Vec<f32> {
            row.glyphs.iter().filter(|glyph| glyph.chr == '│').map(|glyph| glyph.pos.x).collect()
        };
        let first = rules(&diff.rows[0]);
        assert_eq!(first.len(), 4, "{}", diff.text());
        for (row, text) in diff.rows.iter().zip(texts) {
            assert_eq!(row.glyphs.len(), text.chars().count(), "{text:?}");
            assert_eq!(rules(row), first, "{text:?} in a window of {width}, marked by {granularity:?}");
        }
    }
}

/// What delta has marked has a colour of its own, and that is behind the character.
#[test]
fn a_change_inside_a_character_is_marked() {
    let dir = tempfile::tempdir().unwrap();
    let text = |side: fn(&(&'static str, &'static str)) -> &'static str| CUT.iter().map(|pair| format!("{}\n", side(pair))).collect::<String>();
    let files = [file(dir.path(), "a.txt", &text(|pair| pair.0)), file(dir.path(), "b.txt", &text(|pair| pair.1))];
    for side_by_side in [false, true] {
        let settings = Settings { side_by_side, ..plain() };
        let window = open(settings, Launch { files: files.to_vec(), ..Launch::default() });
        let column = column(&window);
        let diffs = drawn(&window, "thumbs");
        for (old, new) in CUT {
            let row = diffs.iter().filter(|(_, galley)| galley.text().contains("cafe") && galley.text().contains(new) && galley.text().contains(old))
                .flat_map(|(_, galley)| galley.rows.iter().zip(galley.text().split('\n')))
                .find_map(|(row, text)| Some((row, text[..text.find(new)?].chars().count())));
            let Some((row, before)) = row else { panic!("{new:?} is not in the diff") };
            let behind = |index: usize| {
                let x = row.glyphs[before + index].pos.x + column / 2.0;
                let mesh = &row.visuals.mesh;
                mesh.indices[..row.visuals.glyph_index_start].chunks(6).rev().map(|quad| [quad[0], quad[1], quad[2]].map(|index| mesh.vertices[index as usize]))
                    .find(|quad| quad.iter().any(|vertex| vertex.pos.x <= x) && quad.iter().any(|vertex| vertex.pos.x > x))
                    .map(|quad| quad[0].color)
            };
            let line = behind(0);
            assert!(line.is_some(), "{new:?} is not on the colour of a new line");
            assert!((0..new.chars().count()).any(|index| behind(index) != line), "nothing shows what has changed in {new:?}");
        }
    }
}
