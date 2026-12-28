//! The current difference: which one it is, where it is marked, and what the keyboard does with it.

use super::merging::click_on;
use super::window::{
    Window, click, file, focused, handle, names, open_sized, place_of, places, plain, press, rectangles, says, settle, text,
};
use super::*;
use egui::Modifiers;

const LARGE: Vec2 = Vec2::new(1240.0, 860.0);
/// The panel that the result is written in.
const RESULT: usize = 2;

/// 240 lines, and two versions of them in which every third line is another one.
fn versions(dir: &Path) -> Vec<PathBuf> {
    let version = |name: &str, changed: &str| {
        let line = |i: usize| if i.is_multiple_of(3) && !changed.is_empty() { format!("{changed} {i}\n") } else { format!("line {i}\n") };
        file(dir, name, &(1..=240).map(line).collect::<String>())
    };
    vec![version("base.txt", ""), version("ours.txt", "ours"), version("theirs.txt", "theirs")]
}

/// A window with a result that is built from two of the versions.
fn building(size: Vec2, settings: Settings) -> (tempfile::TempDir, Window) {
    let dir = tempfile::tempdir().unwrap();
    let files = versions(dir.path());
    let mut window = open_sized(size, settings, Launch { files: files[..2].to_vec(), combine: true, ..Launch::default() });
    assert_eq!(window.state().result_panel(), Some(RESULT));
    settle(&mut window);
    (dir, window)
}

/// The bar beside the current difference, by its colour and its place in the margin of the card.
fn bar(window: &Window) -> Option<egui::Rect> {
    let accent = if window.ctx.theme() == egui::Theme::Dark { Tokens::dark() } else { Tokens::light() }.accent;
    let diff = place_of(window, "Diff scroll region");
    let mut bars = rectangles(window).into_iter()
        .filter(|(clip, shape)| shape.fill == accent && clip.contains_rect(shape.rect))
        .map(|(_, shape)| shape.rect)
        // Not what the editors above and below the diff mark.
        .filter(|rect| diff.y_range().contains(rect.center().y))
        .filter(|rect| rect.width() <= 4.0 && (diff.left() - 12.0..diff.left()).contains(&rect.center().x));
    let bar = bars.next();
    assert_eq!(bars.next(), None, "more than one difference is marked");
    bar
}

/// The number of the current difference or block, how many there are, and its first line, as the counter says them.
fn counter(window: &Window) -> (usize, usize, usize) {
    let name = names(window, "Difference ")
        .into_iter()
        .chain(names(window, "Block "))
        .find(|name| name.contains(" of "))
        .expect("a counter");
    let numbers: Vec<_> = name.split(|c: char| !c.is_ascii_digit()).filter_map(|number| number.parse().ok()).collect();
    (numbers[0], numbers[1], numbers[2])
}

/// The numbers of the lines that are not the same in two texts of the same length.
fn changed(before: &str, after: &str) -> Vec<usize> {
    assert_eq!(before.lines().count(), after.lines().count());
    before.lines().zip(after.lines()).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i + 1).collect()
}

/// The numbers of the lines that were taken. The result started as a copy of the first version.
fn taken(window: &Window) -> Vec<usize> {
    changed(text(window, 0), text(window, RESULT))
}

fn next(window: &mut Window) {
    press(window, Modifiers::COMMAND | Modifiers::ALT, Key::ArrowDown);
}

fn take(window: &mut Window) {
    press(window, Modifiers::COMMAND | Modifiers::SHIFT, Key::Enter);
}

/// The counter names a difference that is in view and marked there, and it is the one that the
/// shortcut takes.
#[track_caller]
fn takes_what_it_shows(window: &mut Window, after: &str) {
    let (_, _, line) = counter(window);
    let diff = place_of(window, "Diff scroll region");
    let bar = bar(window).unwrap_or_else(|| panic!("after {after}: line {line} is current, and nothing is marked"));
    assert!(bar.height() >= 7.0 && bar.top() >= diff.top() - 0.1 && bar.bottom() <= diff.bottom() + 0.1, "after {after}: {bar:?} in {diff:?}");
    let beside: Vec<_> = places(window).into_iter()
        .filter(|(_, name, rect)| name.starts_with("Use ") && bar.y_range().contains(rect.center().y)).map(|(_, name, _)| name).collect();
    assert!(beside.len() <= 1 && beside.iter().all(|name| name.contains(&format!(" at line {line} "))), "after {after}: line {line} is beside {beside:?}");
    let before = text(window, RESULT).to_owned();
    take(window);
    assert_eq!(changed(&before, text(window, RESULT)), [line], "after {after}");
}

/// Two keys can come in one frame, if a frame takes long.
fn press_in_one_frame(window: &mut Window, chords: &[(Modifiers, Key)]) {
    for &(modifiers, key) in chords {
        for pressed in [true, false] {
            window.input_mut().events.push(egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
        }
    }
    settle(window);
}

fn scroll(window: &mut Window, by: f32) {
    let diff = place_of(window, "Diff scroll region");
    window.hover_at(diff.center());
    window.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, by),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    });
    settle(window);
}

fn drag(window: &mut Window, from: egui::Pos2, by: Vec2) {
    window.hover_at(from);
    window.drag_at(from);
    window.step();
    window.hover_at(from + by);
    window.step();
    window.step();
    window.drop_at(from + by);
    settle(window);
}

/// Scroll until the take button at line 93 is at the lower edge, with its lines below the view.
fn to_a_button_without_its_lines(window: &mut Window) -> egui::Rect {
    let diff = place_of(window, "Diff scroll region");
    let (top, _) = window.state().hunk_boxes[30];
    let gap = window.state().hunk_control_height.unwrap();
    // From the end, so that the nearest one is the lowest in view.
    for offset in [f32::MAX, top + gap + 2.0 - diff.height()] {
        window.state_mut().navigation.restore_offset = Some(offset);
        settle(window);
    }
    let button = place_of(window, "Use B's version at line 93 ");
    assert!(diff.contains_rect(button) && diff.bottom() - button.bottom() < 8.0, "{button:?} in {diff:?}");
    assert_eq!(counter(window).2, 90, "a button alone does not show a difference");
    button
}

/// What it is called, whether another difference has to be current after it, and what to do.
type Way = (&'static str, bool, fn(&mut Window));

/// Ways to look at another part of the diff.
const MOVES: [Way; 8] = [
    ("the wheel", true, |window| scroll(window, -900.0)),
    ("the wheel and back", true, |window| {
        scroll(window, -2000.0);
        scroll(window, 700.0);
    }),
    ("the scrollbar", true, |window| {
        let diff = place_of(window, "Diff scroll region");
        // egui goes to the place on the bar that is pressed.
        drag(window, egui::pos2(diff.right() - 4.0, diff.center().y), Vec2::new(0.0, 20.0));
    }),
    ("Page Down", true, |window| {
        press(window, Modifiers::COMMAND, Key::D);
        press(window, Modifiers::NONE, Key::PageDown);
    }),
    ("End", true, |window| {
        press(window, Modifiers::COMMAND, Key::D);
        press(window, Modifiers::NONE, Key::End);
    }),
    ("the last difference", true, |window| {
        press(window, Modifiers::COMMAND | Modifiers::ALT, Key::ArrowUp);
        assert_eq!(counter(window).2, 240);
    }),
    ("Find", true, |window| {
        press(window, Modifiers::COMMAND, Key::F);
        window.event(egui::Event::Text("ours 150".into()));
        settle(window);
        assert_eq!(counter(window).2, 150, "what is found is current");
    }),
    ("the next match", true, |window| {
        press(window, Modifiers::COMMAND, Key::F);
        window.event(egui::Event::Text("ours 9".into()));
        settle(window);
        for _ in 0..2 {
            press(window, Modifiers::COMMAND, Key::G);
        }
        assert_eq!(counter(window).2, 93, "ours 9, ours 90 and ours 93");
    }),
];

/// Ways in which the same part of the window comes to show something else.
const CHANGES: [Way; 6] = [
    ("another layout", false, |window| {
        scroll(window, -900.0);
        press(window, Modifiers::COMMAND | Modifiers::ALT, Key::S);
    }),
    ("a new comparison", false, |window| {
        scroll(window, -2000.0);
        // The first 60 differences are gone, and all others stand higher up than before.
        let shorter = text(window, 1).replacen("ours", "line", 60);
        window.state_mut().panels[1].text = shorter;
        window.state_mut().touch_panel(1);
        press(window, Modifiers::COMMAND, Key::Enter);
    }),
    ("a smaller window", true, |window| {
        for _ in 0..8 {
            next(window);
        }
        window.set_size(Vec2::new(720.0, 480.0));
        settle(window);
    }),
    ("a taller result", true, |window| {
        for _ in 0..8 {
            next(window);
        }
        let from = handle(window, "result-bottom").center();
        drag(window, from, Vec2::new(0.0, -400.0));
    }),
    ("a larger font", false, |window| {
        for _ in 0..8 {
            next(window);
        }
        window.state_mut().preferences.settings.mono_pt = 24.0;
        settle(window);
    }),
    ("an undone take", false, |window| {
        next(window);
        take(window);
        scroll(window, -900.0);
        press(window, Modifiers::COMMAND, Key::Z);
    }),
];

#[test]
fn the_shortcut_takes_what_is_in_view_however_it_was_reached_side_by_side() {
    takes_what_it_shows_after(&MOVES, true);
}

#[test]
fn the_shortcut_takes_what_is_in_view_however_it_was_reached_in_one_column() {
    takes_what_it_shows_after(&MOVES, false);
}

#[test]
fn the_shortcut_takes_what_is_in_view_whatever_has_changed_around_it_side_by_side() {
    takes_what_it_shows_after(&CHANGES, true);
}

#[test]
fn the_shortcut_takes_what_is_in_view_whatever_has_changed_around_it_in_one_column() {
    takes_what_it_shows_after(&CHANGES, false);
}

fn takes_what_it_shows_after(ways: &[Way], side_by_side: bool) {
    for (way, moves, go) in ways {
        let (_dir, mut window) = building(LARGE, Settings { side_by_side, ..plain() });
        let before = counter(&window);
        assert_eq!((before.0, before.2), (1, 3));
        go(&mut window);
        assert!(!moves || counter(&window) != before, "{way} left the first difference in view");
        takes_what_it_shows(&mut window, way);
        takes_what_it_shows(&mut window, &format!("{way}, and a take"));
    }
}

/// The bar stands in the margin, beside the rows of the current difference and nothing else.
#[test]
fn the_current_difference_has_a_bar_that_covers_nothing_of_the_diff() {
    let dir = tempfile::tempdir().unwrap();
    let files = versions(dir.path());
    for (theme, side_by_side) in [(ThemeChoice::Dark, true), (ThemeChoice::Light, false)] {
        for size in [LARGE, Vec2::new(720.0, 480.0)] {
            for context in [Context::Tight, Context::Normal] {
                let settings = Settings { theme, side_by_side, context, ..plain() };
                let mut window = open_sized(size, settings, Launch { files: files[..2].to_vec(), ..Launch::default() });
                for _ in 0..2 {
                    next(&mut window);
                }
                let (n, count, _) = counter(&window);
                if context == Context::Normal {
                    assert_eq!((count, bar(&window)), (1, None), "there is nothing to tell it from");
                    continue;
                }
                assert_eq!((n, count), (3, 80));
                let app = window.state();
                let diff = place_of(&window, "Diff scroll region");
                let bar = bar(&window).expect("the current difference is marked");
                assert!(bar.right() < diff.left(), "{size}: {bar:?} is over {diff:?}");
                let (top, height) = app.hunk_boxes[n - 1];
                let top = diff.top() + top - app.navigation.diff_offset;
                assert!((bar.top() - top).abs() < 0.1 && (bar.height() - height).abs() < 0.1, "{size}: {bar:?} beside {top} and {height}");
            }
        }
    }
}

#[test]
fn next_and_previous_go_on_from_the_difference_in_view() {
    let dir = tempfile::tempdir().unwrap();
    let files = versions(dir.path());
    let settings = Settings { context: Context::Tight, ..plain() };
    let mut window = open_sized(LARGE, settings, Launch { files: files[..2].to_vec(), ..Launch::default() });
    scroll(&mut window, -900.0);
    let (reached, ..) = counter(&window);
    assert!(reached > 10, "{reached}");
    next(&mut window);
    assert_eq!(counter(&window).0, reached + 1);
    click(&mut window, "Next difference");
    assert_eq!(counter(&window).0, reached + 2);
    // From above the view it is the lowest one that is left.
    scroll(&mut window, 5000.0);
    let (back, ..) = counter(&window);
    assert!(back > 1 && back < reached, "{back}");
    press(&mut window, Modifiers::COMMAND | Modifiers::ALT, Key::ArrowUp);
    assert_eq!(counter(&window).0, back - 1);
}

/// What the mouse took is behind, and the keyboard goes on with what follows it.
#[test]
fn work_continues_from_the_take_button_that_was_clicked() {
    let (_dir, mut window) = building(LARGE, plain());
    click(&mut window, "Use B's version at line 15 ");
    assert_eq!(taken(&window), [15]);
    assert_eq!(counter(&window).2, 18, "the next one is current");
    takes_what_it_shows(&mut window, "a click");
    next(&mut window);
    assert_eq!(counter(&window).2, 24);
    press(&mut window, Modifiers::COMMAND | Modifiers::ALT, Key::ArrowUp);
    press(&mut window, Modifiers::COMMAND | Modifiers::ALT, Key::ArrowUp);
    assert_eq!(counter(&window).2, 12, "the taken ones are not stopped at");
}

/// A take button can be at the lower edge with its lines below it. The difference that comes into
/// its place has not been seen then.
#[test]
fn a_current_difference_that_is_out_of_view_is_shown_first_and_taken_then() {
    for walk in [false, true] {
        let (_dir, mut window) = building(LARGE, plain());
        let button = to_a_button_without_its_lines(&mut window);
        window.hover_at(button.center());
        window.drag_at(button.center());
        window.drop_at(button.center());
        settle(&mut window);
        assert_eq!((taken(&window), counter(&window).2), (vec![93], 96));
        if walk {
            next(&mut window);
            assert_eq!(counter(&window).2, 96, "Next shows it, and does not go past it");
        } else {
            take(&mut window);
            assert_eq!(taken(&window), [93], "the first press only shows it");
        }
        takes_what_it_shows(&mut window, "the press that showed it");
    }
}

/// In the middle of the view nothing has to move for it. At the lower edge its lines come into view.
#[test]
fn a_click_on_a_place_makes_it_current_and_shows_its_lines() {
    let (_dir, mut window) = building(LARGE, plain());
    to_a_button_without_its_lines(&mut window);
    let before = window.state().navigation.diff_offset;
    for (line, moves) in [(87, false), (93, true)] {
        click_on(&mut window, &format!("line {line} "));
        assert_eq!((counter(&window).2, window.state().navigation.diff_offset != before), (line, moves));
    }
    takes_what_it_shows(&mut window, "a click on its place");
}

/// Nobody has seen the other panel's differences when both keys come in one frame.
#[test]
fn a_take_in_the_same_frame_as_a_switch_to_another_panel_takes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open_sized(LARGE, plain(), Launch { files: versions(dir.path()), combine: true, ..Launch::default() });
    let result = window.state().result_panel().unwrap();
    // Both are compared once, so that nothing has to be waited for.
    press(&mut window, Modifiers::COMMAND, Key::Num3);
    press(&mut window, Modifiers::COMMAND, Key::Num2);
    let before = text(&window, result).to_owned();
    press_in_one_frame(&mut window, &[(Modifiers::COMMAND, Key::Num3), (Modifiers::COMMAND | Modifiers::SHIFT, Key::Enter)]);
    assert_eq!(text(&window, result), before);
    assert!(says(&window, "Use C's version at line 3 "));
    take(&mut window);
    assert_eq!(changed(&before, text(&window, result)), [3]);
}

#[test]
fn the_next_difference_has_three_rows_above_it_unless_unchanged_lines_do_that() {
    let lines = |changed: &str| {
        let line = |i: usize| if i % 20 < 3 { format!("{changed} {i}\n") } else { format!("line {i}\n") };
        (1..=800).map(line).collect::<String>()
    };
    let dir = tempfile::tempdir().unwrap();
    let files = [file(dir.path(), "a.txt", &lines("old")), file(dir.path(), "b.txt", &lines("new"))];
    for (context, combine, rows) in [(Context::Tight, false, 3.0), (Context::Normal, false, 0.0), (Context::Normal, true, 3.0)] {
        for size in [LARGE, Vec2::new(720.0, 600.0)] {
            let mut window = open_sized(size, Settings { context, ..plain() }, Launch { files: files.to_vec(), combine, ..Launch::default() });
            // The difference before it is the first one in view.
            window.state_mut().navigation.restore_offset = Some(window.state().hunk_boxes[19].0);
            settle(&mut window);
            next(&mut window);
            assert_eq!(counter(&window).0, 21, "{context:?}");
            let app = window.state();
            let above = (app.hunk_boxes[20].0 - app.navigation.diff_offset) / app.diff_row(&window.ctx);
            let view = place_of(&window, "Diff scroll region").height() / app.diff_row(&window.ctx);
            // Fewer in a low view, where the button and a row of the difference come first.
            assert!(above <= rows + 0.01 && (above > rows - 0.01 || combine && view < 11.0), "{context:?}, {size}: {above} rows of {view}");
        }
    }
}

/// There is nothing to scroll to after the last difference. egui goes past the end all the same,
/// and comes back only when something else is drawn.
#[test]
fn a_jump_to_the_last_difference_never_shows_what_is_past_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let files = versions(dir.path());
    let settings = Settings { context: Context::Tight, ..plain() };
    let mut window = open_sized(LARGE, settings, Launch { files: files[..2].to_vec(), ..Launch::default() });
    let diff = place_of(&window, "Diff scroll region");
    // One frame has the key, and one more the letting go of ⌘ and ⌥. That one is the first with the jump.
    window.key_down_modifiers(Modifiers::COMMAND | Modifiers::ALT, Key::ArrowUp);
    window.step();
    for frame in 0..4 {
        assert_eq!(counter(&window), (80, 80, 240));
        let end = bar(&window).expect("the last difference is marked").bottom();
        // Below it is at most the place that a horizontal scrollbar would need.
        assert!((-7.0..=0.1).contains(&(end - diff.bottom())), "frame {frame}: the diff ends at {end}, and its view at {diff:?}");
        window.step();
    }
}

/// ⌘D, and then Tab goes to the button of the current difference, wherever that is.
#[test]
fn the_keyboard_reaches_the_take_buttons_by_going_to_the_diff() {
    let (_dir, mut window) = building(LARGE, plain());
    click(&mut window, "Result editor");
    press(&mut window, Modifiers::COMMAND, Key::D);
    assert_eq!(focused(&window).1, "Diff scroll region");
    press(&mut window, Modifiers::NONE, Key::Tab);
    assert!(focused(&window).1.starts_with("Use B's version at line 3 "), "{:?}", focused(&window));

    // From there on Tab follows the order on screen, and what has the keyboard is current.
    press(&mut window, Modifiers::NONE, Key::Tab);
    assert!(focused(&window).1.starts_with("Use B's version at line 6 "), "{:?}", focused(&window));
    takes_what_it_shows(&mut window, "Tab");

    // The current difference is the second one in view now. Its button is next all the same.
    press(&mut window, Modifiers::COMMAND, Key::D);
    press(&mut window, Modifiers::NONE, Key::Tab);
    assert!(focused(&window).1.starts_with("Use B's version at line 9 "), "{:?}", focused(&window));
    press(&mut window, Modifiers::SHIFT, Key::Tab);
    assert!(focused(&window).1.starts_with("Use B's version at line 3 "), "{:?}", focused(&window));
    assert_eq!(counter(&window).2, 3, "what has the keyboard is current in this direction too");
    next(&mut window);
    assert_eq!(counter(&window).2, 9, "and Next goes on from there");

    // Its button has scrolled away, and only its line is left in view.
    press(&mut window, Modifiers::COMMAND, Key::F);
    window.event(egui::Event::Text("ours 63".into()));
    settle(&mut window);
    press(&mut window, Modifiers::NONE, Key::Escape);
    let app = window.state();
    let below_the_button = app.hunk_boxes[counter(&window).0 - 1].0 + app.hunk_control_height.unwrap();
    window.state_mut().navigation.restore_offset = Some(below_the_button);
    settle(&mut window);
    assert_eq!(counter(&window).2, 63);
    let diff = place_of(&window, "Diff scroll region");
    let in_view = |window: &Window| names(window, "Use B's version at line 63 ").len() == 1
        && diff.contains_rect(place_of(window, "Use B's version at line 63 "));
    assert!(!in_view(&window));
    press(&mut window, Modifiers::COMMAND, Key::D);
    assert!(!in_view(&window), "the line can be seen, so nothing has to move");
    press(&mut window, Modifiers::NONE, Key::Tab);
    assert!(focused(&window).1.starts_with("Use B's version at line 63 "), "{:?}", focused(&window));
    assert!(in_view(&window));
}

/// In a low window a button can be at the lower edge with its lines below it. Tab reaches it, and
/// then the lines have to come into view, or Space would take something that nobody has seen.
#[test]
fn a_take_button_that_gets_the_keyboard_shows_its_difference() {
    let (_dir, mut window) = building(Vec2::new(720.0, 480.0), plain());
    press(&mut window, Modifiers::COMMAND, Key::D);
    for line in [3, 6] {
        press(&mut window, Modifiers::NONE, Key::Tab);
        assert!(focused(&window).1.starts_with(&format!("Use B's version at line {line} ")), "{:?}", focused(&window));
        assert_eq!(counter(&window).2, line, "what has the keyboard is current");
        // Its first line, below the button.
        let (diff, bar) = (place_of(&window, "Diff scroll region"), bar(&window).expect("the current difference is marked"));
        let button = place_of(&window, &format!("Use B's version at line {line} "));
        assert!(diff.contains_rect(button) && bar.bottom() >= button.bottom() + 15.0, "{button:?} and {bar:?} in {diff:?}");
    }
    takes_what_it_shows(&mut window, "Tab");
}

/// In a field ⌘D types and deletes nothing, and without a diff it does nothing at all.
#[test]
fn going_to_the_diff_from_a_text_field_leaves_the_text_alone() {
    let (_dir, mut window) = building(LARGE, plain());
    let before: Vec<_> = (0..3).map(|panel| text(&window, panel).to_owned()).collect();
    for editor in ["Panel A editor", "Panel B editor", "Result editor"] {
        click(&mut window, editor);
        assert!(focused(&window).1.starts_with(editor), "{:?}", focused(&window));
        press(&mut window, Modifiers::COMMAND, Key::D);
        assert_eq!(focused(&window).1, "Diff scroll region", "from {editor}");
    }
    assert_eq!((0..3).map(|panel| text(&window, panel).to_owned()).collect::<Vec<_>>(), before);

    let mut empty = open_sized(LARGE, plain(), Launch::default());
    let nothing = focused(&empty);
    press(&mut empty, Modifiers::COMMAND, Key::D);
    assert_eq!(focused(&empty), nothing);
    assert!(says(&empty, "There is no diff to go to"));
}

/// Space takes the difference, the button goes with it, and Tab goes to the next one instead of
/// starting over at the top of the window.
#[test]
fn space_and_tab_walk_through_the_take_buttons() {
    let (_dir, mut window) = building(LARGE, plain());
    press(&mut window, Modifiers::COMMAND, Key::D);
    for line in [3, 6, 9] {
        press(&mut window, Modifiers::NONE, Key::Tab);
        assert!(focused(&window).1.starts_with(&format!("Use B's version at line {line} ")), "{:?}", focused(&window));
        press(&mut window, Modifiers::NONE, Key::Space);
    }
    assert_eq!(taken(&window), [3, 6, 9]);
}

/// The next button is not there yet while delta compares the changed result. Tab waits for it, so
/// that the next Space does not press something else.
#[test]
fn tab_waits_for_the_comparison_after_a_take() {
    let (_dir, mut window) = building(LARGE, plain());
    press(&mut window, Modifiers::COMMAND, Key::D);
    press(&mut window, Modifiers::NONE, Key::Tab);
    window.key_down(Key::Space);
    window.step();
    // What delta answers is read at the start of a frame, so it cannot be there yet.
    assert_eq!((taken(&window), window.state().is_fresh()), (vec![3], false));
    window.key_down(Key::Tab);
    window.step();
    window.key_up(Key::Space);
    window.key_up(Key::Tab);
    settle(&mut window);
    assert!(focused(&window).1.starts_with("Use B's version at line 6 "), "{:?}", focused(&window));
}

/// The buttons of a diff that is out of date are disabled. If nothing will replace it, Tab leaves
/// it for what comes next in the window.
#[test]
fn tab_is_not_held_on_a_diff_that_stays_out_of_date() {
    let dir = tempfile::tempdir().unwrap();
    let version = |name: &str, changed: &str| {
        let line = |i: usize| format!("{} {i} {}\n", if i.is_multiple_of(500) { changed } else { "line" }, "x".repeat(200));
        file(dir.path(), name, &(1..=AUTO_RENDER_BYTES / 400).map(line).collect::<String>())
    };
    let files = vec![version("a.txt", "old"), version("b.txt", "new")];
    let mut window = open_sized(LARGE, plain(), Launch { files, combine: true, ..Launch::default() });
    press(&mut window, Modifiers::COMMAND, Key::Enter);
    // A pair this large that took long is not compared again without Compare.
    let renders = &mut window.state_mut().renders;
    let slow = Cached { took: QUICK_COMPARISON, ..renders.cache.remove(&1).expect("a comparison with B") };
    let key = slow.key.clone();
    renders.simulate_running(key.clone(), slow.took);
    renders.complete(&key, Ok(slow));
    settle(&mut window);
    assert!(window.state().is_fresh() && !window.state().auto_renders());
    window.state_mut().panels[RESULT].text.insert_str(0, "typed\n");
    window.state_mut().result_edited(RESULT);
    settle(&mut window);
    assert!(!window.state().is_fresh() && window.state().navigation.is_drawn());

    press(&mut window, Modifiers::COMMAND, Key::D);
    assert_eq!(focused(&window).1, "Diff scroll region");
    press(&mut window, Modifiers::NONE, Key::Tab);
    assert_ne!(focused(&window).1, "Diff scroll region", "Tab is stuck on the diff");
}
