//! Find in the diff: what it finds, what it says about it, and where it scrolls to.

use super::columns::drawn;
use super::window::{Window, click, file, open, open_sized, place_of, plain, press, rectangles, says, settle};
use super::*;
use diff_view::Matches;
use egui::Modifiers;
use std::os::unix::fs::PermissionsExt as _;
use unicode_width::UnicodeWidthChar as _;

/// The bar of Find with `query` typed into it.
fn find(window: &mut Window, query: &str) {
    press(window, Modifiers::COMMAND, Key::F);
    window.event(egui::Event::Text(query.into()));
    settle(window);
}

/// Every row of the diff as it is drawn, without delta's colours.
fn rows(diff: &Cached) -> Vec<String> {
    diff.lines[ansi::body_range(&diff.lines)].iter().map(Line::plain_text).collect()
}

fn found(window: &Window) -> Vec<(Range<usize>, bool)> {
    let matches = window.state().find_matches.as_ref().expect("Find has searched");
    matches.places.iter().map(|place| (place.rows.clone(), place.cut_off)).collect()
}

/// The outline around the current match, by its colour.
fn outline(window: &Window) -> Option<egui::Rect> {
    let accent = if window.ctx.theme() == egui::Theme::Dark { Tokens::dark() } else { Tokens::light() }.accent;
    let diff = place_of(window, "Diff scroll region").expand(0.1);
    let mut outlines = rectangles(window).into_iter().map(|(clip, shape)| (clip.intersect(diff), shape))
        .filter(|(clip, shape)| shape.stroke == Stroke::new(1.0, accent) && clip.intersects(shape.rect));
    let (_, outline) = outlines.next()?;
    assert!(outlines.next().is_none(), "one match at a time is current");
    assert_eq!(outline.fill, Color32::TRANSPARENT, "delta's colours stay as they are");
    Some(outline.rect)
}

/// Where the diff draws these rows now.
fn drawn_at(window: &Window, rows: Range<usize>) -> egui::Rangef {
    let app = window.state();
    let layout = &app.prepared.as_ref().expect("a diff is on screen").layout;
    let top = place_of(window, "Diff scroll region").top() + layout.row_top(rows.start).unwrap() - app.navigation.diff_offset;
    egui::Rangef::new(top, top + rows.len() as f32 * app.diff_row(&window.ctx))
}

/// Two files with these texts, in a folder that goes with the test.
fn versions(before: &str, after: &str) -> (tempfile::TempDir, Vec<PathBuf>) {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a.txt", before), file(dir.path(), "b.txt", after)];
    (dir, files)
}

fn launch(files: &[PathBuf]) -> Launch {
    Launch { files: files.to_vec(), ..Launch::default() }
}

/// delta's own formats for the line numbers in front of the two halves.
const OWN: [&str; 2] = ["│{nm:^4}│", "│{np:^4}│"];

/// How a long line is laid out.
#[derive(Clone, Copy, Debug)]
struct Layout {
    line_numbers: bool,
    formats: [&'static str; 2],
    width: f32,
}

/// An app that shows the diff of two lines, drawn by the real delta with these formats in its
/// configuration.
fn app_with_lines(before: &str, after: &str, layout: Layout) -> App {
    app_with_code(before, after, "txt", layout)
}

fn app_with_code(before: &str, after: &str, language: &str, layout: Layout) -> App {
    let dir = tempfile::tempdir().unwrap();
    let [left, right] = layout.formats;
    let config = format!("[delta]\n\tline-numbers-left-format = \"{left}\"\n\tline-numbers-right-format = \"{right}\"\n");
    std::fs::write(dir.path().join(".gitconfig"), config).unwrap();
    let real = Delta::discover().expect("the test suite needs delta");
    let script = file(dir.path(), "delta", &format!(
        "#!/bin/sh\nunset GIT_CONFIG_GLOBAL\nHOME='{0}' XDG_CONFIG_HOME='{0}' GIT_CONFIG_NOSYSTEM=1 exec '{1}' \"$@\"\n",
        dir.path().display(), real.path.display(),
    ));
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut app = test_app();
    app.preferences.settings.inherit_gitconfig = true;
    app.preferences.gitconfig.settings.extend([
        ("line-numbers-left-format".into(), left.into()), ("line-numbers-right-format".into(), right.into()),
    ]);
    app.preferences.settings.line_numbers = layout.line_numbers;
    app.panels[0].text = format!("same\n{before}\nend\n");
    app.panels[1].text = format!("same\n{after}\nend\n");
    app.panels[1].language = Some(language.into());
    let ctx = diff_test_context(&app);
    let pass = |app: &mut App| {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(layout.width, 480.0));
        ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0)).textures_delta.clear();
    };
    pass(&mut app); // measures how many columns there are
    render_test_pair(&mut app, &Delta { path: script, ..real });
    pass(&mut app);
    assert_eq!(app.shown_diff().unwrap().fit.cut, 0, "the lines are short enough to be drawn whole");
    app
}

/// `count` different letters, all `columns` wide.
fn letters(columns: usize, skip: usize, count: usize) -> Vec<char> {
    let letters = ('\u{100}'..'\u{530}').chain('\u{4e00}'..'\u{9000}');
    letters.filter(|c| c.is_alphabetic() && c.width() == Some(columns)).skip(skip).take(count).collect()
}

/// Two columns each, whatever they are made of.
const JOINED: &str = "❤\u{fe0f}⚠\u{fe0f}👍🏽👨\u{200d}👩\u{200d}👧";

/// An odd and an even number of columns.
const WIDTHS: [f32; 2] = [716.0, 724.0];

#[test]
fn every_piece_of_a_line_that_delta_has_broken_is_found_in_the_rows_that_show_it() {
    finds_every_piece(&WIDTHS.map(|width| Layout { line_numbers: true, formats: OWN, width }));
}

#[test]
fn every_piece_of_a_broken_line_is_found_without_line_numbers_too() {
    finds_every_piece(&WIDTHS.map(|width| Layout { line_numbers: false, formats: OWN, width }));
}

/// One is from delta's manual, and the other has a number even in the rows that go on with a line.
#[test]
fn a_broken_line_is_followed_whatever_the_line_numbers_look_like() {
    finds_every_piece(&[["", "│ "], ["{nm:>2} {np:<2}┊", "{nm:>2}|{np:<2}┊ "]].map(|formats| Layout { line_numbers: true, formats, width: 716.0 }));
}

/// Nothing draws a large pair again when the window gets narrower, until Compare is pressed.
#[test]
fn a_diff_is_searched_in_the_columns_it_was_drawn_with() {
    let [before, after] = [0, 300].map(|skip| letters(1, skip, 260));
    let text = |line: &[char]| line.iter().collect::<String>();
    let mut app = app_with_lines(&text(&before), &text(&after), Layout { line_numbers: true, formats: OWN, width: 716.0 });
    let search = |app: &App| -> Vec<_> {
        let (prepared, diff, options) = (app.prepared.as_ref().unwrap(), app.shown_diff().unwrap(), app.effective_options());
        before.windows(2).chain(after.windows(2)).map(|two| Matches::of(&text(two), prepared, diff, &options).places).collect()
    };
    let places = search(&app);
    let broken = places.iter().filter(|places| places[0].rows.len() == 2).count();
    assert!(broken > 4, "{broken} pairs of letters are in two rows");
    app.columns -= 7;
    assert_eq!(search(&app), places);
}

/// In TOML delta gives the digit in the first line a colour of its own, and measures it and
/// what makes it an emoji by themselves. That moves the right half, where it has broken the line.
#[test]
fn a_broken_line_is_found_beside_a_character_in_two_colours() {
    let text = |letters: &[char]| letters.iter().collect::<String>();
    let (same, more) = (text(&letters(1, 0, 30)), letters(1, 300, 30));
    let layout = Layout { line_numbers: true, formats: OWN, width: 716.0 };
    let app = app_with_code(&format!("1\u{fe0f}\u{20e3} {same}"), &format!("1 {same} {}", text(&more)), "toml", layout);
    let (prepared, diff, options) = (app.prepared.as_ref().unwrap(), app.shown_diff().unwrap(), app.effective_options());
    assert!(diff.lines.iter().flat_map(|line| &line.spans).any(|span| span.text.starts_with('\u{fe0f}')), "it has one colour");
    let drawn = rows(diff);
    let row_of = |letter: char| drawn.iter().position(|row| row.contains(letter)).unwrap();
    let mut broken = 0;
    for two in more.windows(2) {
        let places = Matches::of(&text(two), prepared, diff, &options).places;
        let shown = row_of(two[0])..row_of(two[1]) + 1;
        broken += usize::from(shown.len() == 2);
        assert_eq!(places, [diff_view::Match { rows: shown, cut_off: false }], "{two:?} in {drawn:#?}");
    }
    assert!(broken > 0, "the line is broken between two of these letters: {drawn:#?}");
}

/// No letter is twice in these lines, so the rows show where every one of them is drawn, and with
/// it where a match has to begin and to end.
fn finds_every_piece(layouts: &[Layout; 2]) {
    let with = |letters: Vec<char>, every: usize, between: &str| {
        letters.chunks(every).map(|word| word.iter().collect::<String>()).collect::<Vec<_>>().join(between)
    };
    let texts = [
        ("narrow letters", with(letters(1, 0, 260), 260, ""), with(letters(1, 300, 260), 260, "")),
        ("words and signs", with(letters(1, 0, 200), 5, " = "), with(letters(1, 300, 200), 3, "(")),
        ("wide letters", with(letters(2, 0, 130), 130, ""), with(letters(2, 300, 130), 7, "x")),
        ("tabs", with(letters(1, 0, 120), 11, "\t"), with(letters(1, 300, 120), 9, "\t ")),
        // What is one character for a reader takes as many columns as delta says, not as its parts.
        ("joined characters", JOINED.to_owned() + &with(letters(1, 0, 120), 120, ""), JOINED.to_owned() + &with(letters(1, 300, 120), 120, "")),
        // delta sets the end of a line to the right if it is short and fits in the second row.
        ("a short end", with(letters(1, 0, 40), 40, ""), with(letters(1, 300, 34), 4, ") ")),
    ];
    let (mut taking, mut set_right) = ([0; 3], 0);
    for ((what, before, after), layout) in texts.iter().flat_map(|text| layouts.map(|layout| (text, layout))) {
        let app = app_with_lines(before, after, layout);
        let (prepared, diff, options) = (app.prepared.as_ref().unwrap(), app.shown_diff().unwrap(), app.effective_options());
        let drawn = rows(diff);
        set_right += drawn.iter().filter(|row| row.contains(" …")).count();
        let row_of = |letter: char| drawn.iter().position(|row| row.contains(letter)).unwrap();
        let unique = |letter: char| letter.is_alphabetic() && letter != 'x';
        // Without a line right in front of the text, a space there looks like one of its own.
        let after_a_line = layout.line_numbers && layout.formats == OWN;
        let pieces = |line: &str| -> Vec<Vec<char>> {
            let line: Vec<char> = line.chars().collect();
            [(2, 1), (9, 2), (90, 11)].iter().flat_map(|&(length, step)| line.windows(length).step_by(step)).map(<[_]>::to_vec).collect()
        };
        for piece in [before, after].into_iter().flat_map(|line| pieces(line)) {
            let query: String = piece.iter().collect();
            if query.trim().is_empty() || !after_a_line && query.trim() != query {
                continue;
            }
            let places = Matches::of(&query, prepared, diff, &options).places;
            let context = || format!("{what}, {layout:?}: {query:?} in {drawn:#?}");
            assert_eq!(places.len(), before.matches(&query).count() + after.matches(&query).count(), "{}", context());
            assert!(places.iter().all(|place| !place.cut_off), "{}", context());
            let (first, last) = (piece[0], piece[piece.len() - 1]);
            if unique(first) && unique(last) {
                let shown = row_of(first)..row_of(last) + 1;
                assert_eq!(places[0].rows, shown, "{}", context());
                taking[shown.len().min(3) - 1] += 1;
            }
        }
    }
    assert!(taking[0] > 1000 && taking[1] > 200 && taking[2] > 40, "{taking:?} pieces took 1, 2 and more rows");
    assert!(set_right > 1, "{set_right} ends of lines were set to the right");
}

/// The last letters of a row and the first ones of the next, in the half where delta broke this
/// line at the window's default size.
fn split_text(window: &Window) -> (String, Range<usize>) {
    let drawn = rows(window.state().shown_diff().unwrap());
    let half = |row: &str, right: bool| row.split('│').nth(if right { 4 } else { 2 }).unwrap_or_default().to_owned();
    let row = drawn.iter().position(|row| half(row, true).ends_with('↵')).expect("a line is broken in the right half");
    let above = half(&drawn[row], true);
    let end: String = above.trim_end_matches('↵').chars().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect();
    let start: String = half(&drawn[row + 1], true).chars().take(6).collect();
    (end + &start, row..row + 2)
}

/// A line of words that are all different, 260 letters long.
fn long_line(word: &str) -> String {
    (0..26).map(|i| format!("{word}{i:03}")).collect::<Vec<_>>().join(" ")
}

#[test]
fn a_text_that_delta_has_broken_is_found_like_any_other() {
    let (before, after) = (format!("first\n{}\nlast\n", long_line("before")), format!("first\n{}\nlast\n", long_line("behind")));
    let (_dir, files) = versions(&before, &after);
    let mut window = open(plain(), launch(&files));
    let (query, broken) = split_text(&window);
    assert!(after.contains(&query) && !rows(window.state().shown_diff().unwrap()).iter().any(|row| row.contains(&query)), "{query:?}");

    find(&mut window, &query);
    assert!(says(&window, "1 of 1 · shown context"), "{query:?} is in rows {broken:?}");
    assert!(!says(&window, "Search whole file"));
    assert_eq!(found(&window), [(broken.clone(), false)]);
    // The outline goes around both rows.
    let outline = outline(&window).expect("the match is marked");
    let rows = drawn_at(&window, broken);
    assert!((outline.top() - rows.min).abs() < 0.1 && (outline.bottom() - rows.max).abs() < 0.1, "{outline:?} around {rows:?}");
}

/// Matches in one row and matches over two are one list, in the order of the text.
#[test]
fn broken_and_whole_matches_are_walked_together() {
    let line = long_line("word");
    let (_dir, files) = versions("first\nlast\n", &format!("first\n{line}\nlast\n"));
    let mut window = open(plain(), launch(&files));
    let (query, broken) = split_text(&window);
    let (_dir, files) = versions("first\nlast\n", &format!("first\n{query}\n{line}\n{query}\nlast\n"));
    window = open(plain(), launch(&files));
    find(&mut window, &query);
    // The first copy stands in a row of its own above the long line.
    let broken = broken.start + 1..broken.end + 1;
    let all: Vec<_> = found(&window).into_iter().map(|(rows, _)| rows).collect();
    assert_eq!((all.len(), &all[1]), (3, &broken));
    assert!(all.is_sorted_by_key(|rows| rows.start));
    for place in ["2 of 3", "3 of 3", "1 of 3"] {
        press(&mut window, Modifiers::COMMAND, Key::G);
        assert!(says(&window, place), "{place}");
    }
}

/// With Wrap off the rest of a long line is not on screen, but it is in the patch.
#[test]
fn a_text_in_the_rest_of_a_cut_off_line_is_found_at_its_difference() {
    let lines = |changed: &str| {
        let line = |i: usize| if i == 5 || i == 80 { format!("{changed}{i} {} the end {i}\n", "x".repeat(300)) } else { format!("line {i}\n") };
        (1..=100).map(line).collect::<String>()
    };
    let (_dir, files) = versions(&lines("old"), &lines("new"));
    for context in [Context::Tight, Context::Normal] {
        let mut window = open(Settings { wrap: false, context, ..plain() }, launch(&files));
        find(&mut window, "the end");
        assert!(says(&window, "1 of 2, in a cut-off line"), "{context:?}");
        assert!(!says(&window, "Search whole file"), "{context:?}: it is not in the unchanged lines");
        assert_eq!(outline(&window), None, "{context:?}: no row has the text");
        press(&mut window, Modifiers::COMMAND, Key::G);
        assert!(says(&window, "2 of 2, in a cut-off line"), "{context:?}");
        assert!(says(&window, "Difference 2 of 2"), "{context:?}: the difference with the line is current");
        // A text that is on screen as well is not said to be cut off.
        find(&mut window, "old80");
        assert!(says(&window, "1 of 1 · "), "{context:?}");
    }
}

#[test]
fn the_whole_file_is_offered_only_for_a_text_that_no_difference_has() {
    let lines = |changed: &str| (1..=60).map(|i| if i == 30 { format!("{changed}\n") } else { format!("line {i}\n") }).collect::<String>();
    let (_dir, files) = versions(&lines("old"), &lines("new"));
    let mut window = open(plain(), launch(&files));
    for (query, says_so, offers) in [
        ("line 28", "1 of 2 · shown context", false), ("line 5", "No matches in shown context", true),
        ("nowhere", "No matches in shown context", true),
    ] {
        find(&mut window, query);
        assert!(says(&window, says_so), "{query}");
        assert_eq!(says(&window, "Search whole file"), offers, "{query}");
    }
    find(&mut window, "line 5");
    click(&mut window, "Search whole file");
    assert!(says(&window, "1 of 22 · whole file"), "line 5 and lines 50 to 59, on both sides");
}

/// delta draws a tab as spaces. Both ways of writing it find it, also where the line is broken.
#[test]
fn a_tab_is_found_as_the_spaces_on_screen_and_as_the_tab_in_the_file() {
    let line = (0..40).map(|i| format!("cell{i:03}")).collect::<Vec<_>>().join("\t");
    let (_dir, files) = versions("first\nlast\n", &format!("first\n{line}\nlast\n"));
    let mut window = open(plain(), launch(&files));
    let drawn = rows(window.state().shown_diff().unwrap());
    let (mut whole, mut broken) = (0, 0);
    for i in 0..39 {
        let pasted = format!("cell{i:03}\tcell{:03}", i + 1);
        let typed = pasted.replace('\t', "        ");
        let matches = |query: &str| {
            let app = window.state();
            Matches::of(query, app.prepared.as_ref().unwrap(), app.shown_diff().unwrap(), &app.effective_options()).places
        };
        assert_eq!(matches(&pasted), matches(&typed), "{pasted:?}");
        let found = matches(&typed);
        assert!(found.len() == 1 && !found[0].cut_off, "{typed:?}: {found:?} in {drawn:#?}");
        *(if found[0].rows.len() == 1 { &mut whole } else { &mut broken }) += 1;
    }
    assert!(whole > 10 && broken > 3, "{whole} in one row, {broken} in two");
    find(&mut window, "cell000\tcell001");
    assert!(says(&window, "1 of 1 · shown context"));
}

/// In one column a line goes on past the edge of the view, and an outline around its row alone
/// would not show what was found.
#[test]
fn a_match_past_the_edge_of_the_view_is_scrolled_to() {
    let lines = |changed: &str| format!("{changed} near {} far {}\n", "x".repeat(400), "y".repeat(400));
    let (_dir, files) = versions(&lines("old"), &lines("new"));
    let mut window = open(Settings { side_by_side: false, ..plain() }, launch(&files));
    let places = |window: &Window, word: &str| -> Vec<egui::Rangef> {
        // Only the diff has both lines in one text.
        let (at, galley) = drawn(window, word).into_iter().find(|(_, galley)| galley.text().matches(word).count() == 2).unwrap();
        let place = |byte: usize| at.x + galley.pos_from_cursor(egui::text::CCursor::new(galley.text()[..byte].chars().count())).left();
        galley.text().match_indices(word).map(|(byte, word)| egui::Rangef::new(place(byte), place(byte + word.len()))).collect()
    };
    let view = place_of(&window, "Diff scroll region").x_range().shrink(24.0);
    let in_view = |window: &Window, word: &str| places(window, word).iter().all(|place| view.contains(place.min) && view.contains(place.max));
    let start = places(&window, "near");
    assert!(!in_view(&window, "far"), "the lines are long enough");
    find(&mut window, "far");
    assert!(says(&window, "1 of 2") && in_view(&window, "far"), "{:?} in {view:?}", places(&window, "far"));
    // The next one is below it, and nothing has to move to the side.
    let before = places(&window, "far");
    press(&mut window, Modifiers::COMMAND, Key::G);
    assert!(says(&window, "2 of 2"));
    assert_eq!(places(&window, "far"), before);
    // What fits beside the number of its line is shown there.
    find(&mut window, "near");
    assert_eq!(places(&window, "near"), start);
}

/// The top row of a diff that is scrolled is dimmed, and what comes before a match helps to see
/// where it is.
#[test]
fn the_current_match_is_outlined_below_three_rows_of_what_comes_before_it() {
    let lines = |changed: &str| {
        let line = |i: usize| if i.is_multiple_of(40) { format!("{changed} {i}\n") } else { format!("line {i}\n") };
        (1..=400).map(line).collect::<String>()
    };
    let (_dir, files) = versions(&lines("old"), &lines("new"));
    for (theme, side_by_side) in [(ThemeChoice::Dark, true), (ThemeChoice::Light, false)] {
        for size in [Vec2::new(1240.0, 860.0), Vec2::new(720.0, 480.0)] {
            let settings = Settings { theme, side_by_side, context: Context::Whole, ..plain() };
            let mut window = open_sized(size, settings, launch(&files));
            find(&mut window, "new 200");
            let marked = outline(&window).expect("the match is marked");
            let (diff, row) = (place_of(&window, "Diff scroll region"), window.state().diff_row(&window.ctx));
            assert!((marked.top() - diff.top() - 3.0 * row).abs() < 1.0, "{size}: {marked:?} in {diff:?}");
            assert!((marked.height() - row).abs() < 0.1 && marked.width() > 0.98 * diff.width(), "{size}: {marked:?} in {diff:?}");
            press(&mut window, Modifiers::NONE, Key::Escape);
            assert_eq!(outline(&window), None, "a closed Find marks nothing");
        }
    }
}
