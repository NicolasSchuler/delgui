//! The text editors of the panels and of the result.
use egui::text::CCursor;
use egui_kittest::kittest::Queryable as _;

use super::window::{Window, click_first_line, file, keystroke, open, open_sized, plain, press, settle, text};
use super::*;

/// How the last frame drew `text`: the lines it is wrapped into, and where they are.
fn drawn(window: &Window, text: &str) -> egui::epaint::TextShape {
    window.output().shapes.iter().find_map(|clipped| match &clipped.shape {
        egui::Shape::Text(shape) if shape.galley.text() == text => Some(shape.clone()),
        _ => None,
    }).expect("the text is on screen")
}

/// One frame of the window being as wide as this, with these events.
fn frame_at(window: &mut Window, width: f32, events: Vec<egui::Event>) {
    window.set_size(Vec2::new(width, 860.0));
    window.input_mut().events = events;
    window.step();
}

fn click_at(pos: egui::Pos2) -> Vec<egui::Event> {
    let button = |pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
    };
    vec![egui::Event::PointerMoved(pos), button(true), button(false)]
}

const EDITORS: [&str; 3] = ["Panel A editor", "Panel B editor", "Result editor"];

/// The editors on screen, with the panels they belong to. In a low window the
/// cards of the sources are only their headers while a result is built.
fn editors(window: &Window) -> impl Iterator<Item = (usize, &'static str)> + use<> {
    let low = window.ctx.content_rect().height() < 700.0;
    let shown = match window.state().result_panel() {
        None => 0..2,
        Some(_) if low => 2..3,
        Some(_) => 0..3,
    };
    EDITORS.into_iter().enumerate().filter(move |(panel, _)| shown.contains(panel))
}

/// The part of the window that belongs to this editor: down to the end of its
/// card, or to the 12 points that the result leaves free at the end of the window.
fn view(window: &Window, editor: &str) -> egui::Rect {
    let field = window.get_by_label_contains(editor).rect();
    let end = match EDITORS.iter().position(|name| *name == editor) {
        Some(2) => egui::pos2(field.right(), window.ctx.content_rect().bottom() - 12.0),
        panel => window.state().panel_rects[panel.expect("an editor")].max,
    };
    egui::Rect::from_min_max(field.min, end)
}

/// The scroll bars of this editor.
fn bars(window: &Window, editor: &str) -> Vec<egui::Rect> {
    let view = view(window, editor);
    let bars = window.query_all_by(|node| node.role() == egui::accesskit::Role::ScrollBar);
    bars.map(|bar| bar.rect()).filter(|bar| view.contains(bar.center())).collect()
}

/// Take the focus away, so that the next click has something to do.
fn unfocus(window: &mut Window) {
    if let Some(id) = window.ctx.memory(|memory| memory.focused()) {
        window.ctx.memory_mut(|memory| memory.surrender_focus(id));
    }
}

/// More than a text that is wrapped again in every frame, in lines of which
/// each fills several rows.
fn long_text() -> String {
    (0..700).map(|n| format!("{n} {}\n", "words and more words ".repeat(8))).collect()
}

/// Wrapping a long text takes longer than a frame, and dragging the window's
/// edge brings another width with every frame.
#[test]
fn a_long_text_is_wrapped_once_more_when_the_window_keeps_its_new_width() {
    let dir = tempfile::tempdir().unwrap();
    let (long, short) = (long_text(), "words and more words ".repeat(40));
    let files = vec![file(dir.path(), "long.txt", &long), file(dir.path(), "short.txt", &short)];
    let launch = || Launch { files: files.clone(), ..Launch::default() };
    let mut window = open(plain(), launch());
    for widths in [[1_200.0, 1_150.0, 1_100.0, 1_050.0], [1_100.0, 1_200.0, 1_300.0, 1_400.0]] {
        let before = drawn(&window, &long).galley;
        let mut last = drawn(&window, &short).galley;
        for width in widths {
            frame_at(&mut window, width, Vec::new());
            assert!(Arc::ptr_eq(&drawn(&window, &long).galley, &before), "wrapped the long text again at {width}");
            let now = std::mem::replace(&mut last, drawn(&window, &short).galley);
            assert!(!Arc::ptr_eq(&now, &last), "the short text kept its old lines at {width}");
            let [bar] = bars(&window, "Panel A editor")[..] else { panic!("one scroll bar at {width}") };
            assert!(bar.height() > bar.width(), "the text scrolls sideways at {width}: {bar:?}");
        }

        let fresh = open_sized(Vec2::new(widths[3], 860.0), plain(), launch());
        window.step();
        let after = drawn(&window, &long).galley;
        assert_eq!(after.job.wrap, drawn(&fresh, &long).galley.job.wrap, "not wrapped to the view at rest");
        assert_ne!(after.job.wrap, before.job.wrap);
        for _ in 0..4 {
            window.step();
            assert!(Arc::ptr_eq(&drawn(&window, &long).galley, &after), "wrapped the long text twice");
        }
    }
}

/// Nothing else may happen to the window until then, so the editor has to ask
/// for the frame that wraps its text.
#[test]
fn a_long_text_wakes_the_window_to_be_wrapped() {
    let mut app = test_app();
    app.panels[0].replace(long_text());
    let ctx = diff_test_context(&app);
    ctx.all_styles_mut(|style| style.visuals.text_cursor.blink = false);
    let mut frame = |width: f32, time: f64| {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 300.0));
        let input = egui::RawInput { time: Some(time), ..screen_input(screen) };
        let mut output = ctx.run_ui(input, |ui| app.panel_row(ui));
        output.textures_delta.clear();
        let lines = output.shapes.iter().find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(shape) if shape.galley.text().len() > 50_000 => Some(shape.galley.clone()),
            _ => None,
        });
        (lines.unwrap(), output.viewport_output[&egui::ViewportId::ROOT].repaint_delay)
    };
    for n in 0..5 {
        frame(1_240.0, f64::from(n));
    }
    let (before, next) = frame(1_240.0, 9.0);
    assert_eq!(next, Duration::MAX, "a window at rest draws nothing");
    // Woken too early by something else, it has to ask again.
    for time in [10.0, 10.05, 10.1] {
        let (lines, next) = frame(1_000.0, time);
        assert!(Arc::ptr_eq(&lines, &before), "the width had not rested at {time}");
        assert!(next <= Duration::from_millis(120), "nothing brings the text to its new width after {time}");
    }
    let (after, next) = frame(1_000.0, 10.13);
    assert!(!Arc::ptr_eq(&after, &before));
    assert_eq!(next, Duration::MAX);
}

/// Which character the pointer means depends on the lines on screen, also while
/// they are not as wide as the view.
#[test]
fn pointing_and_typing_go_by_the_lines_on_screen_while_they_wait_for_the_width() {
    let dir = tempfile::tempdir().unwrap();
    let long = long_text();
    for widths in [[1_200.0, 1_190.0, 1_180.0, 1_170.0], [1_300.0, 1_310.0, 1_320.0, 1_330.0]] {
        let files = vec![file(dir.path(), "long.txt", &long)];
        let mut window = open(plain(), Launch { files, ..Launch::default() });
        let shape = drawn(&window, &long);
        let row = |n: usize| shape.galley.rows[..n].iter().map(|row| row.char_count_including_newline().0).sum::<usize>();
        let point = |index: usize| {
            shape.pos + shape.galley.pos_from_cursor(CCursor::new(index)).left_center().to_vec2() + Vec2::new(1.0, 0.0)
        };
        let (from, to) = (row(2) + 7, row(5) + 30);
        frame_at(&mut window, widths[0], click_at(point(from)));
        frame_at(&mut window, widths[1], vec![egui::Event::Text("X".into())]);
        let typed = format!("{}X{}", &long[..from], &long[from..]);
        assert!(text(&window, 0) == typed, "typed somewhere else");
        assert_eq!(drawn(&window, &typed).galley.job.wrap, shape.galley.job.wrap, "typing wrapped the text to the view");

        // One line is three rows, and the typed character is in the first line,
        // so the second one has not moved.
        let shift = |down| egui::Event::ModifiersChanged(if down { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE });
        frame_at(&mut window, widths[2], [vec![shift(true)], click_at(point(to))].concat());
        frame_at(&mut window, widths[3], vec![shift(false), egui::Event::Copy]);
        let copied = window.output().platform_output.commands.iter().find_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        });
        assert_eq!(copied.as_deref(), Some(&typed[from + 1..to + 1]), "selected something else");

        settle(&mut window);
        assert_ne!(drawn(&window, &typed).galley.job.wrap, shape.galley.job.wrap, "never wrapped to the view");
        window.event(egui::Event::Text("Y".into()));
        window.step();
        assert!(text(&window, 0) == format!("{}Y{}", &typed[..from + 1], &typed[to + 1..]), "the selection moved");
    }
}

/// Every pixel of the window that shows whether this editor has the focus.
fn focus_marks(window: &mut Window, editor: &str) -> impl Fn(egui::Pos2) -> bool + use<> {
    unfocus(window);
    window.step();
    let without = window.render().unwrap();
    window.get_by_label_contains(editor).focus();
    settle(window);
    let with = window.render().unwrap();
    move |at| without.get_pixel(at.x as u32, at.y as u32) != with.get_pixel(at.x as u32, at.y as u32)
}

/// The outline goes around what the view shows. The end of a long text, where
/// its own lower edge is, is out of view.
#[test]
fn a_focused_editor_is_outlined_on_every_side_however_long_its_text_is() {
    let dir = tempfile::tempdir().unwrap();
    for (lines, scrolled) in [(0, false), (200, false), (200, true)] {
        let files = vec![file(dir.path(), "a.txt", &"a line\n".repeat(lines)), file(dir.path(), "b.txt", "b\n")];
        let launch = Launch { files, combine: true, ..Launch::default() };
        let mut window = open_sized(Vec2::new(720.0, 860.0), plain(), launch);
        for editor in ["Panel A editor", "Result editor"] {
            let around = view(&window, editor).expand(8.0);
            let first_row = around.left_top() + Vec2::new(200.0, 24.0);
            if scrolled {
                window.hover_at(first_row);
                window.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, -300.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                });
                window.remove_cursor();
                settle(&mut window);
            }
            let marked = focus_marks(&mut window, editor);
            for (side, step) in [("left", (-1.0, 0.0)), ("right", (1.0, 0.0)), ("upper", (0.0, -1.0)), ("lower", (0.0, 1.0))] {
                let mut points = (0..720).map(|n| first_row + n as f32 * Vec2::from(step)).take_while(|at| around.contains(*at));
                assert!(points.any(&marked), "{editor}, {lines} lines, scrolled: {scrolled}: no {side} edge");
            }
        }
    }
}

/// A short text leaves most of its card empty, and a click there is meant for it.
#[test]
fn a_click_anywhere_under_a_short_text_goes_to_its_editor() {
    let dir = tempfile::tempdir().unwrap();
    let largest = Settings { ui_pt: 20.0, mono_pt: 24.0, ..plain() };
    for (size, settings) in [
        ((1_240.0, 860.0), plain()),
        ((1_920.0, 1_200.0), plain()),
        ((720.0, 480.0), plain()),
        ((720.0, 480.0), largest),
    ] {
        // The last one is without a result.
        let placements = ResultPlacement::ALL.map(Some).into_iter().chain([None]);
        for (start, placement) in ["", "one", "", "one"].into_iter().zip(placements) {
            let files = vec![file(dir.path(), "a.txt", start), file(dir.path(), "b.txt", start)];
            let result_placement = placement.unwrap_or(settings.result_placement);
            let settings = Settings { result_placement, ..settings.clone() };
            let launch = Launch { files, combine: placement.is_some(), ..Launch::default() };
            let mut window = open_sized(Vec2::from(size), settings, launch);
            for (panel, editor) in editors(&window) {
                let (view, mut expected) = (view(&window, editor), start.to_owned());
                for up in [2.0, 14.0, 26.0] {
                    unfocus(&mut window);
                    window.input_mut().events = click_at(egui::pos2(view.right() - 30.0, view.bottom() - up));
                    window.step();
                    window.event(egui::Event::Text("x".into()));
                    window.step();
                    expected.push('x');
                    assert_eq!(text(&window, panel), expected, "{size:?}, {placement:?}: panel {panel}, {up} points up");
                }
            }
        }
    }
}

/// Filling the card must not make an empty text a little larger than its view,
/// which egui places on whole pixels. Nor may a hint of several rows, of which
/// nothing would say that there are more.
#[test]
fn an_empty_editor_shows_its_whole_hint_and_no_scroll_bar() {
    let largest = Settings { ui_pt: 20.0, mono_pt: 24.0, ..plain() };
    for (width, height, settings, combine) in [
        (1_240.0, 860.0, plain(), true), (1_920.0, 1_200.0, plain(), true), (1_003.0, 777.0, plain(), true),
        (720.0, 480.0, plain(), true), (720.0, 480.0, largest.clone(), true),
        (720.0, 480.0, plain(), false), (720.0, 480.0, largest, false),
    ] {
        let launch = Launch { combine, ..Launch::default() };
        let mut window = open_sized(Vec2::new(width, height), settings, launch);
        for scale in [1.0, 1.25, 1.5] {
            window.ctx.set_pixels_per_point(scale);
            // That scales the window as well, in the next frame.
            window.step();
            window.set_size(Vec2::new(width, height));
            settle(&mut window);
            for (_, editor) in editors(&window) {
                let at = format!("{editor}, {width}x{height} at {scale}x");
                assert_eq!(bars(&window, editor), [], "{at}");
                let view = view(&window, editor);
                let hint = window.output().shapes.iter().find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(shape) if view.contains(shape.pos) => Some((shape.visual_bounding_rect(), clipped.clip_rect)),
                    _ => None,
                });
                let (hint, shown) = hint.expect("a hint");
                assert!(shown.contains_rect(hint), "{at}: of {hint:?} only {shown:?} is shown");
            }
        }
    }
}

/// Only the margin under the last row is out of view then.
#[test]
fn a_text_with_as_many_rows_as_its_card_shows_does_not_scroll() {
    for size in [Vec2::new(1_240.0, 860.0), Vec2::new(720.0, 480.0)] {
        let mut window = open_sized(size, plain(), Launch::default());
        window.get_by_label_contains("Panel A editor").focus();
        window.step();
        let (mut rows, mut top) = (0, None);
        loop {
            window.event(egui::Event::Text("x".into()));
            settle(&mut window);
            if !bars(&window, "Panel A editor").is_empty() {
                break;
            }
            rows += 1;
            let shape = drawn(&window, text(&window, 0));
            assert_eq!(*top.get_or_insert(shape.pos), shape.pos, "row {rows} moved the text");
            window.key_press(Key::Enter);
            window.step();
        }
        let shape = drawn(&window, text(&window, 0));
        let row = shape.galley.rows[1].pos.y;
        let fit = ((view(&window, "Panel A editor").bottom() - top.unwrap().y) / row).floor() as usize;
        assert_eq!(rows, fit, "the card has room for {fit} rows of {row}");
    }
}

/// Panel A with this text and the focus, in a window where a second passes
/// between two frames, so that egui makes each edit a step of its own.
/// egui takes the `\r` of a Windows line end for a character of its own that has no width.
/// A click at the end of a line puts the cursor behind it.
#[test]
fn editing_a_text_with_windows_line_ends_keeps_them() {
    const NONE: egui::Modifiers = egui::Modifiers::NONE;
    const TEXT: &str = "one\r\ntwo\r\nthree";
    type Edit = (&'static str, fn(&mut Window), &'static str);
    let edits: &[Edit] = &[
        ("a letter", |window| window.event(egui::Event::Text("x".into())), "onex\r\ntwo\r\nthree"),
        ("a new line", |window| press(window, NONE, Key::Enter), "one\r\n\r\ntwo\r\nthree"),
        ("pasted lines", |window| window.event(egui::Event::Paste("\nnew\nlines".into())), "one\r\nnew\r\nlines\r\ntwo\r\nthree"),
        ("a letter after a second click", |window| {
            click_first_line(window, "Panel A editor");
            window.event(egui::Event::Text("x".into()));
        }, "onex\r\ntwo\r\nthree"),
        ("a letter after End", |window| {
            press(window, NONE, Key::End);
            window.event(egui::Event::Text("x".into()));
        }, "onex\r\ntwo\r\nthree"),
        ("a letter one place on", |window| {
            press(window, NONE, Key::ArrowRight);
            window.event(egui::Event::Text("x".into()));
        }, "one\r\nxtwo\r\nthree"),
        ("a letter one place on and back", |window| {
            press(window, NONE, Key::ArrowRight);
            press(window, NONE, Key::ArrowLeft);
            window.event(egui::Event::Text("x".into()));
        }, "onex\r\ntwo\r\nthree"),
        ("the last letter, selected", |window| {
            press(window, egui::Modifiers::SHIFT, Key::ArrowLeft);
            press(window, NONE, Key::Backspace);
        }, "on\r\ntwo\r\nthree"),
        ("the line end, selected", |window| {
            press(window, egui::Modifiers::SHIFT, Key::ArrowRight);
            press(window, NONE, Key::Backspace);
        }, "onetwo\r\nthree"),
        ("Delete", |window| press(window, NONE, Key::Delete), "onetwo\r\nthree"),
        ("Backspace on the next line", |window| {
            press(window, NONE, Key::ArrowDown);
            press(window, NONE, Key::Home);
            press(window, NONE, Key::Backspace);
        }, "onetwo\r\nthree"),
        ("Backspace", |window| press(window, NONE, Key::Backspace), "on\r\ntwo\r\nthree"),
        ("the word before", |window| press(window, egui::Modifiers::ALT, Key::Backspace), "\r\ntwo\r\nthree"),
        ("the whole line, selected from its end", |window| {
            press(window, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::ArrowLeft);
            press(window, NONE, Key::Backspace);
        }, "\r\ntwo\r\nthree"),
        ("the whole line, selected from its start", |window| {
            press(window, NONE, Key::Home);
            press(window, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::ArrowRight);
            window.event(egui::Event::Text("x".into()));
        }, "x\r\ntwo\r\nthree"),
        ("a new line at the end", |window| {
            press(window, egui::Modifiers::COMMAND, Key::ArrowDown);
            press(window, NONE, Key::Enter);
        }, "one\r\ntwo\r\nthree\r\n"),
    ];
    let dir = tempfile::tempdir().unwrap();
    let path = file(dir.path(), "windows.txt", TEXT);
    for (what, edit, expected) in edits {
        let mut window = open(plain(), Launch { files: vec![path.clone()], ..Launch::default() });
        click_first_line(&mut window, "Panel A editor");
        edit(&mut window);
        settle(&mut window);
        assert_eq!(text(&window, 0), *expected, "{what}");
        press(&mut window, egui::Modifiers::COMMAND, Key::Z);
        assert_eq!(text(&window, 0), TEXT, "{what}, undone");
    }
    // While the program is busy, one frame can bring several keys.
    let mut window = open(plain(), Launch { files: vec![path], ..Launch::default() });
    click_first_line(&mut window, "Panel A editor");
    let end = keystroke(NONE, Key::End).into_iter();
    frame_at(&mut window, 1240.0, end.chain([egui::Event::Text("x".into())]).chain(keystroke(NONE, Key::Enter)).collect());
    assert_eq!(text(&window, 0), "onex\r\n\r\ntwo\r\nthree");
}

/// A take above the cursor changes the text under it, and the cursor can then be between the two
/// characters of a line end. What a dead key shows until it is done has to go again from there too.
#[test]
fn what_is_composed_after_a_take_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let [ten, nine] = ["10", "9"].map(|n| format!("a = {n}\r\nb\r\none\r\ntwo\r\n"));
    let files = vec![file(dir.path(), "a.txt", &ten), file(dir.path(), "b.txt", &nine)];
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    click_first_line(&mut window, "Result editor");
    for key in [Key::ArrowDown, Key::ArrowDown, Key::End] {
        press(&mut window, egui::Modifiers::NONE, key);
    }
    press(&mut window, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Enter);
    assert_eq!(text(&window, 2), nine);
    let shown = |text: &str| egui::ImeEvent::Preedit { text: text.into(), active_range_chars: None };
    for step in [shown("´"), shown(""), egui::ImeEvent::Commit("é".into())] {
        window.event(egui::Event::Ime(step));
        window.step();
    }
    settle(&mut window);
    assert_eq!(text(&window, 2), nine.replace("one", "oneé"));
}

#[test]
fn a_new_line_ends_like_the_lines_around_it() {
    let dir = tempfile::tempdir().unwrap();
    for (lines, line, expected) in [
        ("one\ntwo\r\nthree", 0, "one\n\ntwo\r\nthree"),
        ("one\ntwo\r\nthree", 1, "one\ntwo\r\n\r\nthree"),
        ("one\ntwo\r\nthree", 2, "one\ntwo\r\nthree\r\n"),
        ("one\r\ntwo\nthree", 2, "one\r\ntwo\nthree\n"),
        ("one", 0, "one\n"),
    ] {
        let path = file(dir.path(), "mixed.txt", lines);
        let mut window = open(plain(), Launch { files: vec![path], ..Launch::default() });
        click_first_line(&mut window, "Panel A editor");
        for _ in 0..line {
            press(&mut window, egui::Modifiers::NONE, Key::ArrowDown);
        }
        press(&mut window, egui::Modifiers::NONE, Key::End);
        press(&mut window, egui::Modifiers::NONE, Key::Enter);
        assert_eq!(text(&window, 0), expected, "after line {line} of {lines:?}");
    }
}

fn editing(text: String) -> (App, egui::Context) {
    let mut app = test_app();
    app.panels[0].replace(text);
    app.focus_panel = Some(0);
    let ctx = diff_test_context(&app);
    for _ in 0..2 {
        app_ui_test_output(&mut app, &ctx, Vec::new());
    }
    (app, ctx)
}

fn command(key: Key, shift: bool) -> egui::Event {
    let modifiers = egui::Modifiers { shift, ..egui::Modifiers::COMMAND };
    egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

/// The size of every text that egui keeps for undoing in panel A.
fn kept_for_undo(app: &App, ctx: &egui::Context) -> Vec<usize> {
    let state = egui::TextEdit::load_state(ctx, app.panels[0].editor_id()).unwrap();
    let (mut history, mut step) = (state.undoer(), (state.cursor.char_range().unwrap(), app.panels[0].text.clone()));
    let mut sizes = vec![step.1.len()];
    while let Some(before) = history.undo(&step) {
        step = before.clone();
        sizes.push(step.1.len());
    }
    sizes
}

/// Each step is a copy of the whole text.
#[test]
fn undo_goes_back_a_hundred_texts_or_as_many_as_fit_in_its_memory() {
    for (bytes, typed, back) in [(1_000, 110, 99), (1_000_000, 70, 62), (3_999_960, 20, 15)] {
        let (mut app, ctx) = editing(format!("{:<39}\n", "a line").repeat(bytes / 40));
        for _ in 0..typed {
            app_ui_test_output(&mut app, &ctx, vec![egui::Event::Text("x".into())]);
        }
        assert_eq!(app.panels[0].text.len(), bytes + typed);
        assert!(kept_for_undo(&app, &ctx).iter().sum::<usize>() <= UNDO_BYTES + bytes + typed, "{bytes} bytes");
        let mut steps = 0;
        while app.panels[0].text.len() > bytes {
            let before = app.panels[0].text.len();
            app_ui_test_output(&mut app, &ctx, vec![command(Key::Z, false)]);
            if app.panels[0].text.len() == before {
                break;
            }
            steps += 1;
        }
        assert_eq!(steps, back, "{bytes} bytes");
    }
}

/// A full panel has room for few steps, and the text before the paste is one of them.
#[test]
fn a_paste_over_everything_is_undone_and_redone_whatever_its_size() {
    let full = |word: &str| format!("{word:<39}\n").repeat(MAX_PANEL_BYTES / 40);
    for (typed, start) in [("abc", String::new()), ("", full("old"))] {
        let (mut app, ctx) = editing(start.clone());
        for letter in typed.chars() {
            app_ui_test_output(&mut app, &ctx, vec![egui::Event::Text(letter.into())]);
        }
        let (before, pasted) = (start + typed, full("new"));
        app_ui_test_output(&mut app, &ctx, vec![command(Key::A, false), egui::Event::Paste(pasted.clone())]);
        for _ in 0..3 {
            app_ui_test_output(&mut app, &ctx, Vec::new());
        }
        assert!(app.panels[0].text == pasted);
        for _ in 0..2 {
            app_ui_test_output(&mut app, &ctx, vec![command(Key::Z, false)]);
            assert!(app.panels[0].text == before, "one step does not bring back {} bytes", before.len());
            app_ui_test_output(&mut app, &ctx, vec![command(Key::Z, true)]);
            assert!(app.panels[0].text == pasted, "one step does not redo the paste over {} bytes", before.len());
        }
        app_ui_test_output(&mut app, &ctx, vec![command(Key::Z, false)]);
        if !typed.is_empty() {
            app_ui_test_output(&mut app, &ctx, vec![command(Key::Z, false)]);
            assert_eq!(app.panels[0].text, "ab", "the steps before the paste are gone");
        }
    }
}

/// The copies of a longer text are still there after most of it was cut.
#[test]
fn cutting_a_text_down_leaves_its_undo_history_within_its_memory() {
    let line = format!("{:<39}\n", "a line");
    let (mut app, ctx) = editing(line.repeat(99_000));
    for (cut, typed) in [(None, 20), (Some(25_000), 40)] {
        if let Some(lines) = cut {
            app_ui_test_output(&mut app, &ctx, vec![command(Key::A, false), egui::Event::Paste(line.repeat(lines))]);
        }
        for _ in 0..typed {
            app_ui_test_output(&mut app, &ctx, vec![egui::Event::Text("x".into())]);
        }
        let kept = kept_for_undo(&app, &ctx);
        assert!(kept.len() > 10, "{} steps after {cut:?}", kept.len());
        // And the text of now, which may not be a step yet.
        let bytes: usize = kept.iter().sum();
        assert!(bytes <= UNDO_BYTES + MAX_PANEL_BYTES, "{bytes} bytes in {} steps after {cut:?}", kept.len());
    }
}

/// Up to 64 MB of undo history, for a text that nothing can show any more.
#[test]
fn what_egui_keeps_for_an_editor_goes_with_its_document() {
    let (mut app, ctx) = editing("one\n".into());
    app.add_panel();
    let state_of = |app: &App, panel: usize| {
        let id = app.panels[panel].editor_id();
        let ctx = ctx.clone();
        move || egui::TextEdit::load_state(&ctx, id).is_some()
    };
    for panel in 0..3 {
        app.focus_panel = Some(panel);
        for _ in 0..3 {
            app_ui_test_output(&mut app, &ctx, vec![egui::Event::Text("x".into())]);
        }
    }
    let [a, b, c] = [0, 1, 2].map(|panel| state_of(&app, panel));
    assert!(a() && b() && c());
    app.clear_panel(0);
    app_ui_test_output(&mut app, &ctx, Vec::new());
    assert!(!a() && b() && c(), "cleared panel A");
    app.remove_panel(2);
    app_ui_test_output(&mut app, &ctx, Vec::new());
    assert!(b() && !c(), "removed panel C");
}

/// Reveal scrolling in a compact editor keeps `EDITOR_PAD` above the top row so
/// the bottom row is never sliced mid-glyph.
#[test]
fn reveal_scroll_keeps_whole_rows_unclipped() {
    use super::window::{click, names, paste_into, texts};
    let mut window = open(plain(), Launch::default());
    let [a, b] = crate::docs::tutorial_inputs();
    paste_into(&mut window, "Panel A editor", a);
    paste_into(&mut window, "Panel B editor", b);
    click(&mut window, "Combine…");
    click(&mut window, "A · ");
    click(&mut window, "Use B's version");
    let panel_b = window.state().panel_rects[1];
    for line in texts(&window).into_iter().filter(|t| panel_b.contains(t.row.center())) {
        let overlaps = line.seen.height() > 0.5;
        if overlaps {
            assert!(
                line.seen.expand(0.5).contains_rect(line.row),
                "panel B line {:?} ({:?}) is clipped by {:?}",
                line.says,
                line.row,
                line.seen,
            );
        }
    }
    // Unrecognized pasted text is labeled Plain text rather than prose.
    assert!(!names(&window, "Panel A language: Plain text").is_empty());
}
