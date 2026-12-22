//! How texts get into the panels, and what the window makes of one, two or more.

use egui::Modifiers;
use egui_kittest::kittest::Queryable as _;

use super::window::{
    Window, click, drag_over, drop_at, drop_on, file, names, open, paste_into, plain, press, rectangles, says,
    settle, text, texts, type_into,
};
use super::*;

/// What the diff on screen says, or nothing if it is not one of these texts.
fn current_diff(window: &Window) -> Option<String> {
    let app = window.state();
    app.is_fresh().then(|| app.clipboard_diff()).flatten()
}

#[test]
fn two_filled_panels_are_compared_however_their_text_arrived() {
    #[derive(Clone, Copy, Debug)]
    enum Way { Paste, PasteShortcut, Type, OpenShortcut, OpenFromMenu, Drop }
    const SHIFT_COMMAND: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
    let dir = tempfile::tempdir().unwrap();
    let bring = |window: &mut Window, way: Way, panel: char, contents: &str| {
        let editor = format!("Panel {panel} editor");
        let path = file(dir.path(), &format!("{panel}.txt"), contents);
        match way {
            Way::Paste => paste_into(window, &editor, contents),
            Way::Type => type_into(window, &editor, contents),
            Way::Drop => drop_on(window, &editor, &[path]),
            Way::PasteShortcut => {
                desktop::answers::copy(contents);
                press(window, SHIFT_COMMAND, Key::V);
            }
            Way::OpenShortcut => {
                desktop::answers::next_path(path);
                press(window, Modifiers::COMMAND, Key::O);
            }
            Way::OpenFromMenu => {
                desktop::answers::next_path(path);
                click(window, &format!("Panel {panel} options"));
                click(window, "Open…");
            }
        }
        settle(window);
    };
    for (first, second) in [
        (Way::Paste, Way::Paste), (Way::PasteShortcut, Way::Type), (Way::Type, Way::OpenShortcut),
        (Way::OpenShortcut, Way::OpenFromMenu), (Way::OpenFromMenu, Way::Drop), (Way::Drop, Way::PasteShortcut),
    ] {
        let case = format!("{first:?}, then {second:?}");
        let mut window = open(plain(), Launch::default());
        bring(&mut window, first, 'A', "one\nsame\n");
        assert_eq!(text(&window, 0), "one\nsame\n", "{case}");
        assert!(says(&window, "Add the other version"), "{case}");
        assert!(window.state().renders.cache.is_empty(), "{case}: a text was compared with an empty panel");

        bring(&mut window, second, 'B', "two\nsame\n");
        let diff = current_diff(&window).unwrap_or_else(|| panic!("{case}: nothing was compared"));
        assert!(diff.contains("-one") && diff.contains("+two"), "{case}: {diff}");
    }
}

#[test]
fn the_buttons_beside_a_filled_panel_fill_the_other_one() {
    let dir = tempfile::tempdir().unwrap();
    let other = file(dir.path(), "other.txt", "two\n");
    for (filled, empty) in [('A', 1), ('B', 0)] {
        for button in ["Paste ", "Open…"] {
            let case = format!("{button} beside {filled}");
            let mut window = open(plain(), Launch::default());
            paste_into(&mut window, &format!("Panel {filled} editor"), "one\n");
            assert!(says(&window, &format!("Panel {} is still empty.", title(empty))), "{case}");
            desktop::answers::copy("two\n");
            desktop::answers::next_path(&other);
            click(&mut window, button);
            assert_eq!(text(&window, empty), "two\n", "{case}");
            assert_eq!(window.state().panels[empty].path.is_some(), button == "Open…", "{case}");
            assert!(current_diff(&window).is_some(), "{case}: nothing was compared");
            // "Paste" asks for no file, so the answer is still waiting.
            desktop::choose_file();
        }
    }
}

/// egui-winit pastes `\n` for every `\r\n` on the clipboard, and the button and the capture
/// shortcut read the clipboard themselves.
#[test]
fn a_text_pasted_twice_is_identical_whichever_way_it_came() {
    type Way = (&'static str, fn(&mut Window));
    let ways: [Way; 4] = [
        ("⌘V", |window| {
            let empty = window.state().panels.iter().position(Panel::is_empty).expect("an empty panel");
            click(window, &format!("Panel {} editor", title(empty)));
            press(window, Modifiers::COMMAND, Key::V);
        }),
        ("⌘⇧V", |window| press(window, Modifiers::COMMAND | Modifiers::SHIFT, Key::V)),
        ("the button", |window| click(window, "Paste ")),
        ("⌘⇧D in another program", |window| {
            let ctx = window.ctx.clone();
            window.state_mut().apply_global_captures(&ctx, vec![Ok(desktop::clipboard_text())]);
            settle(window);
        }),
    ];
    for first in [0, 1] {
        for (second, bring) in ways {
            let mut window = open(plain(), Launch::default());
            desktop::answers::copy("one\r\ntwo\r\n");
            ways[first].1(&mut window);
            bring(&mut window);
            assert_eq!([text(&window, 0), text(&window, 1)], ["one\ntwo\n"; 2], "{}, then {second}", ways[first].0);
        }
    }
}

/// Beside a file with Windows line ends the pasted text keeps its own, or every line would differ.
#[test]
fn a_text_pasted_beside_a_windows_file_keeps_its_line_ends() {
    let dir = tempfile::tempdir().unwrap();
    let windows = file(dir.path(), "windows.txt", "one\r\ntwo\r\n");
    for shortcut in [true, false] {
        for copied in ["one\r\ntwo\r\n", "one\ntwo\n"] {
            let mut window = open(plain(), Launch { files: vec![windows.clone()], ..Launch::default() });
            desktop::answers::copy(copied);
            if shortcut {
                press(&mut window, Modifiers::COMMAND | Modifiers::SHIFT, Key::V);
            } else {
                click(&mut window, "Paste ");
            }
            assert_eq!(text(&window, 1), copied, "shortcut: {shortcut}");
        }
    }
}

/// egui hears nothing of ⌘⇧V if there is no text, and only the key that goes up again says so.
#[test]
fn a_paste_without_a_text_says_why_nothing_happens() {
    let mut window = open(plain(), Launch::default());
    press(&mut window, Modifiers::COMMAND | Modifiers::SHIFT, Key::V);
    assert!(says(&window, "The clipboard holds no text."));
    desktop::answers::copy("one\n");
    press(&mut window, Modifiers::COMMAND | Modifiers::SHIFT, Key::V);
    assert_eq!(text(&window, 0), "one\n");
    assert!(!says(&window, "The clipboard holds no text."), "it does now");

    // A clipboard manager can take the key and leave only the end of it.
    let keystroke = window::keystroke(Modifiers::COMMAND | Modifiers::SHIFT, Key::V);
    keystroke.into_iter().filter(|event| !matches!(event, egui::Event::Paste(_))).for_each(|event| window.event(event));
    settle(&mut window);
    assert!(!says(&window, "The clipboard holds no text."), "there is one");
    assert!(window.state().panels[1].is_empty());
}

/// The shortcut fills the first empty panel. That is not always the one on screen.
#[test]
fn a_shortcut_stands_on_the_button_only_if_it_does_the_same() {
    let mut window = open(plain(), Launch::default());
    paste_into(&mut window, "Panel A editor", "one\n");
    let named = format!("Paste {}", keys::paste_panel_label());
    assert_eq!(names(&window, "Paste "), [named]);

    press(&mut window, Modifiers::COMMAND, Key::N);
    press(&mut window, Modifiers::COMMAND, Key::Num3);
    assert!(says(&window, "Panel C is still empty."));
    assert_eq!(names(&window, "Paste "), Vec::<String>::new());
    desktop::answers::copy("three\n");
    window.get_all_by(|node| node.label().as_deref() == Some("Paste")).next().expect("the button").click();
    settle(&mut window);
    assert_eq!([text(&window, 1), text(&window, 2)], ["", "three\n"]);
    assert!(current_diff(&window).unwrap().contains("+three"));
}

#[test]
fn a_panel_emptied_by_hand_has_no_diff_until_the_text_is_back() {
    let mut window = open(plain(), Launch::default());
    paste_into(&mut window, "Panel A editor", "one\n");
    paste_into(&mut window, "Panel B editor", "two\n");
    assert!(current_diff(&window).is_some());

    press(&mut window, Modifiers::COMMAND, Key::A);
    press(&mut window, Modifiers::NONE, Key::Backspace);
    assert_eq!(text(&window, 1), "");
    assert!(says(&window, "Add the other version"));
    assert_eq!(names(&window, "Copy diff"), Vec::<String>::new(), "the old diff can still be copied");
    assert!(!says(&window, "Out of date"));

    press(&mut window, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&window, 1), "two\n");
    assert!(current_diff(&window).unwrap().contains("+two"));
}

/// The button is still there for whoever wants to see one text alone.
#[test]
fn compare_shows_a_text_against_an_empty_panel() {
    let mut window = open(plain(), Launch::default());
    paste_into(&mut window, "Panel B editor", "one\ntwo\n");
    assert!(window.state().shown_diff().is_none());
    click(&mut window, "Compare");
    assert!(current_diff(&window).unwrap().contains("+one"));
    type_into(&mut window, "Panel A editor", "one\n");
    settle(&mut window);
    assert!(!current_diff(&window).unwrap().contains("+one"), "it no longer follows the text");

    // Another text in that panel is another pair, and nobody asked for that one.
    press(&mut window, Modifiers::COMMAND | Modifiers::SHIFT, Key::W);
    click(&mut window, "Clear panel");
    assert_eq!([text(&window, 0), text(&window, 1)], ["one\n", ""]);
    assert!(window.state().shown_diff().is_none() && says(&window, "Panel B is still empty."));
}

#[test]
fn opening_files_by_shortcut_fills_empty_panels_before_it_replaces_one() {
    let dir = tempfile::tempdir().unwrap();
    let choose = |name: &str| desktop::answers::next_path(file(dir.path(), name, name));
    let open_next = |window: &mut _, name: &str| {
        choose(name);
        press(window, Modifiers::COMMAND, Key::O);
    };
    let mut window = open(plain(), Launch::default());
    open_next(&mut window, "first");
    open_next(&mut window, "second");
    assert_eq!([text(&window, 0), text(&window, 1)], ["first", "second"]);

    // Both are taken. The one on screen makes room, and as a file it is not lost.
    open_next(&mut window, "third");
    assert_eq!([text(&window, 0), text(&window, 1)], ["first", "third"]);
    press(&mut window, Modifiers::COMMAND, Key::N);
    click(&mut window, "Panel A editor");
    open_next(&mut window, "fourth");
    assert_eq!([text(&window, 0), text(&window, 1), text(&window, 2)], ["first", "third", "fourth"]);

    // The empty panel you are in comes before the first one.
    let mut window = open(plain(), Launch::default());
    click(&mut window, "Panel B editor");
    open_next(&mut window, "first");
    assert_eq!([text(&window, 0), text(&window, 1)], ["", "first"]);
    open_next(&mut window, "second");
    assert_eq!([text(&window, 0), text(&window, 1)], ["second", "first"]);
}

#[test]
fn opening_a_file_by_shortcut_asks_before_it_replaces_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch::default());
    paste_into(&mut window, "Panel A editor", "pasted into A");
    paste_into(&mut window, "Panel B editor", "pasted into B");
    for (answer, expected) in [("Cancel", "pasted into B"), ("Replace panel", "opened")] {
        desktop::answers::next_path(file(dir.path(), "file.txt", "opened"));
        press(&mut window, Modifiers::COMMAND, Key::O);
        assert_eq!(text(&window, 1), "pasted into B", "replaced without asking");
        click(&mut window, answer);
        assert_eq!([text(&window, 0), text(&window, 1)], ["pasted into A", expected], "{answer}");
    }
}

#[test]
fn the_remove_shortcut_clears_the_candidate_of_the_last_two_panels() {
    let dir = tempfile::tempdir().unwrap();
    let remove = Modifiers::COMMAND | Modifiers::SHIFT;
    let mut window = open(plain(), Launch::default());
    paste_into(&mut window, "Panel A editor", "one\n");
    paste_into(&mut window, "Panel B editor", "two\n");
    for (answer, expected) in [("Cancel", "two\n"), ("Clear panel", "")] {
        press(&mut window, remove, Key::W);
        assert!(says(&window, "Clear panel B?"));
        assert_eq!(text(&window, 1), "two\n", "cleared without asking");
        click(&mut window, answer);
        assert_eq!([text(&window, 0), text(&window, 1)], ["one\n", expected], "{answer}");
    }
    press(&mut window, remove, Key::W);
    assert!(says(&window, "Panel B is already empty") && !window.state().modal_active());
    assert_eq!(window.state().panels.len(), 2);

    // A file can be opened again, so nothing is lost and nothing is asked.
    let files = ["a", "b", "c"].map(|name| file(dir.path(), name, name)).to_vec();
    let mut window = open(plain(), Launch { files, ..Launch::default() });
    press(&mut window, remove, Key::W);
    assert_eq!(window.state().panels.len(), 2, "with a third panel, the candidate itself goes");
    assert_eq!([text(&window, 0), text(&window, 1)], ["a", "c"]);
    press(&mut window, remove, Key::W);
    assert!(window.state().panels[1].is_empty() && !window.state().modal_active());
}

/// A button without a use is disabled and says why when pointed at. A shortcut
/// has no such place, and one that does nothing seems to be broken.
#[test]
fn a_shortcut_that_can_do_nothing_says_why() {
    const SHIFT: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
    let dir = tempfile::tempdir().unwrap();
    let pair = [file(dir.path(), "a", "one\n"), file(dir.path(), "b", "two\n")];
    let empty = || open(plain(), Launch::default());
    let filled = || open(plain(), Launch { files: pair.to_vec(), ..Launch::default() });
    let one_column = || open(Settings { side_by_side: false, ..plain() }, Launch { files: pair.to_vec(), ..Launch::default() });
    let full = || {
        let mut window = open(plain(), Launch { files: pair.iter().cycle().take(MAX_PANELS).cloned().collect(), ..Launch::default() });
        click(&mut window, "Panel A editor");
        window
    };
    let building = || {
        let window = open(plain(), Launch { files: pair.to_vec(), combine: true, ..Launch::default() });
        // Out of the result's editor, where ⌘Z belongs to the text.
        window.ctx.memory_mut(|memory| memory.request_focus(render::diff_region_id()));
        window
    };
    let matching = || {
        let mut window = building();
        click(&mut window, "Use B's version at line 1");
        window
    };
    type Case<'a> = (&'a dyn Fn() -> super::window::Window, Modifiers, Key, &'a str);
    let cases: &[Case] = &[
        (&empty, Modifiers::COMMAND, Key::Enter, "Both panels are empty"),
        (&filled, Modifiers::COMMAND, Key::Num1, "Panel A is the baseline. The others are compared with it."),
        (&filled, Modifiers::COMMAND, Key::Num4, "There is no panel D yet. Add one with + Panel."),
        (&filled, SHIFT, Key::Enter, "Differences are taken into a result. Choose Combine… to start one."),
        (&filled, Modifiers::COMMAND, Key::Z, "Nothing to undo"),
        (&filled, SHIFT, Key::Z, "Nothing to redo"),
        (&one_column, SHIFT, Key::L, ONE_COLUMN_NEVER_WRAPS),
        (&full, Modifiers::COMMAND, Key::N, PANELS_FULL.as_str()),
        (&building, SHIFT, Key::R, "The result is the baseline while you build it. Choose Stop building to swap."),
        (&building, Modifiers::COMMAND, Key::Num3, "The result is the baseline. The others are compared with it."),
        (&building, Modifiers::COMMAND, Key::Z, "Nothing taken yet"),
        (&matching, SHIFT, Key::Enter, "There is nothing left to take from panel B"),
    ];
    for (setting, modifiers, key, reason) in cases {
        let mut window = setting();
        let drawn = |window: &_| {
            texts(window).into_iter().filter(|text| text.says != *reason).map(|text| (text.says, text.row)).collect::<Vec<_>>()
        };
        let before = drawn(&window);
        press(&mut window, *modifiers, *key);
        let note = names(&window, reason);
        assert_eq!(note, [*reason], "after {key:?}");
        assert_eq!(drawn(&window), before, "{reason}: something else moved or changed");

        // It is about that key only.
        press(&mut window, Modifiers::COMMAND | Modifiers::ALT, Key::S);
        assert_eq!(names(&window, reason), Vec::<String>::new(), "{reason}: still there after the next shortcut");
    }

    let mut window = empty();
    press(&mut window, Modifiers::COMMAND, Key::Enter);
    let since = window.ctx.input(|input| input.time);
    while says(&window, "Both panels are empty") {
        window.step();
        assert!(window.ctx.input(|input| input.time) - since < 5.0, "it never goes away");
    }
}

fn all_texts(window: &Window) -> Vec<&str> {
    window.state().panels.iter().map(|panel| panel.text.as_str()).collect()
}

/// Where the control or the plain label that starts with `name` is.
fn centre_of(window: &Window, name: &str) -> egui::Pos2 {
    let starts = |text: Option<String>| text.is_some_and(|text| text.starts_with(name));
    window.get_all_by(|node| starts(node.label()) || starts(node.value())).next().unwrap().rect().center()
}

/// What a file manager's drag brings on most desktops.
#[test]
fn files_dropped_without_a_position_fill_empty_panels_first() {
    let dir = tempfile::tempdir().unwrap();
    let files: Vec<PathBuf> = ["1", "2", "3"].iter().map(|name| file(dir.path(), name, name)).collect();
    let open_files: Vec<PathBuf> = ["a", "b", "c", "d", "e", "f"].iter().map(|name| file(dir.path(), name, name)).collect();
    let cases: &[(&[&str], usize, &[&str])] = &[
        (&["", ""], 1, &["1", ""]),
        (&["", ""], 2, &["1", "2"]),
        (&["", ""], 3, &["1", "2", "3"]),
        (&["a", ""], 1, &["a", "1"]),
        (&["a", ""], 2, &["a", "1", "2"]),
        (&["", "b"], 1, &["1", "b"]),
        // There is room for all of them without replacing B.
        (&["", "b"], 2, &["1", "b", "2"]),
        (&["a", "b", ""], 3, &["a", "b", "1", "2", "3"]),
        (&["a", "", "c", ""], 2, &["a", "1", "c", "2"]),
        // None is empty: the candidate makes room, the baseline stays.
        (&["a", "b"], 1, &["a", "1"]),
        (&["a", "b"], 2, &["a", "1", "2"]),
        (&["a", "b", "c", "d", "e", "f"], 1, &["a", "1", "c", "d", "e", "f"]),
        (&["a", "b", "c", "d", "e", ""], 2, &["a", "2", "c", "d", "e", "1"]),
        // Not all of them fit, so none is opened.
        (&["a", "b", "c", "d", "e", "f"], 2, &["a", "b", "c", "d", "e", "f"]),
    ];
    for (before, count, after) in cases {
        let mut window = open(plain(), Launch::default());
        let app = window.state_mut();
        while app.panels.len() < before.len() {
            app.add_panel();
        }
        for (i, text) in before.iter().enumerate().filter(|(_, text)| !text.is_empty()) {
            app.open_into(i, open_files.iter().find(|path| path.ends_with(text)).unwrap().clone());
        }
        app.show_candidate(1);
        settle(&mut window);
        assert_eq!(all_texts(&window), *before);

        drop_at(&mut window, None, &files[..*count]);
        settle(&mut window);
        assert_eq!(all_texts(&window), *after, "{count} files on {before:?}");
        assert!(!window.state().modal_active(), "asked about files that can be opened again");
        assert_eq!(says(&window, "Nothing was loaded; drop fewer files."), before == after);
    }
}

#[test]
fn a_drop_without_a_position_asks_before_it_replaces_text_and_leaves_the_result_alone() {
    let dir = tempfile::tempdir().unwrap();
    let [first, second] = ["first\n", "second\n"].map(|text| file(dir.path(), text.trim_end(), text));
    let mut window = open(plain(), Launch::default());
    paste_into(&mut window, "Panel A editor", "one\n");
    paste_into(&mut window, "Panel B editor", "two\n");
    for (answer, expected) in [("Cancel", ["one\n", "two\n"]), ("Replace panel", ["one\n", "first\n"])] {
        drop_at(&mut window, None, std::slice::from_ref(&first));
        settle(&mut window);
        assert_eq!(all_texts(&window), ["one\n", "two\n"], "replaced without asking");
        click(&mut window, answer);
        assert_eq!(all_texts(&window), expected, "{answer}");
    }

    click(&mut window, "Combine…");
    click(&mut window, "A · ");
    assert_eq!(all_texts(&window), ["one\n", "first\n", "one\n"]);
    drop_at(&mut window, None, &[second, first]);
    settle(&mut window);
    assert_eq!(all_texts(&window), ["one\n", "second\n", "one\n", "first\n"]);
    assert_eq!(window.state().result_panel(), Some(2));
}

/// From B on, two versions would become two candidates of an empty baseline.
#[test]
fn two_files_fill_an_empty_pair_from_a_wherever_they_land() {
    let dir = tempfile::tempdir().unwrap();
    let files = ["old\n", "new\n"].map(|text| file(dir.path(), text.trim_end(), text));
    for target in ["Panel A editor", "Panel B editor", "Compare", "Put text in two panels"] {
        let mut window = open(plain(), Launch::default());
        let at = centre_of(&window, target);
        drop_at(&mut window, Some(at), &files);
        settle(&mut window);
        assert_eq!(all_texts(&window), ["old\n", "new\n"], "dropped on {target}");
        assert!(current_diff(&window).unwrap().contains("+new"), "dropped on {target}");
    }
}

/// `AppKit` hands over dragged files without a position, but can be asked for one.
#[test]
fn a_drag_goes_where_the_desktop_says_that_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let files = ["old\n", "new\n"].map(|text| file(dir.path(), text.trim_end(), text));
    let mut window = open(plain(), Launch::default());
    desktop::answers::drag_at(desktop::DragAt::At(centre_of(&window, "Panel B editor")));
    drop_at(&mut window, None, &files[..1]);
    settle(&mut window);
    assert_eq!(all_texts(&window), ["", "old\n"], "it was dropped on B");

    desktop::answers::drag_at(desktop::DragAt::At(centre_of(&window, "Add the other version")));
    drop_at(&mut window, None, &files[1..]);
    settle(&mut window);
    assert_eq!(all_texts(&window), ["", "old\n"], "it was dropped beside the panels");
    assert!(says(&window, "Drop files onto a panel to load them."));

    // The desktop counts in its own points, whatever the zoom of the window is.
    const ZOOM: f32 = 1.25;
    window.ctx.set_zoom_factor(ZOOM);
    settle(&mut window);
    let a = window.state().panel_rects[0];
    let at = egui::pos2(a.right() - 4.0, a.center().y);
    assert!(window.state().panel_rects[1].contains(egui::pos2(at.x * ZOOM, at.y)), "this point tells nothing");
    desktop::answers::drag_at(desktop::DragAt::At((at.to_vec2() * ZOOM).to_pos2()));
    drop_at(&mut window, None, &files[1..]);
    settle(&mut window);
    assert_eq!(all_texts(&window), ["new\n", "old\n"], "it was dropped on A");
}

/// The panels that are outlined as the target of a drag.
fn outlined(window: &Window) -> Vec<usize> {
    let accent = Tokens::of(egui::Theme::Dark).accent_hover;
    let drawn: Vec<egui::Rect> = rectangles(window).into_iter()
        .filter(|(_, shape)| shape.stroke == Stroke::new(2.0, accent)).map(|(_, shape)| shape.rect).collect();
    let panels = &window.state().panel_rects;
    drawn.iter().map(|rect| panels.iter().position(|panel| panel == rect).expect("a panel is outlined")).collect()
}

#[test]
fn a_drag_without_a_position_shows_where_its_files_will_go() {
    let dir = tempfile::tempdir().unwrap();
    let pair = ["a", "b"].map(|name| file(dir.path(), name, name)).to_vec();
    let six: Vec<PathBuf> = pair.iter().cycle().take(MAX_PANELS).cloned().collect();
    for (files, dragged, outlines, caption) in [
        (Vec::new(), 1, vec![0], "Drop to open in panel A"),
        (Vec::new(), 2, vec![0, 1], "Drop to open in panels A and B"),
        // There is no panel C or D to outline yet.
        (pair, 3, vec![1], "Drop to open in panels B, C and D"),
        (six, 2, vec![1], "There is room for 1 of these 2 files"),
    ] {
        let mut window = open(plain(), Launch { files, ..Launch::default() });
        let drawn = |window: &_| texts(window).into_iter().map(|text| (text.says, text.row)).collect::<Vec<_>>();
        drag_over(&mut window, None, 0);
        let before = drawn(&window);
        drag_over(&mut window, None, dragged);
        assert_eq!(outlined(&window), outlines, "{caption}");
        let mut during = drawn(&window);
        assert_eq!(during.extract_if(.., |(says, _)| says == caption).count(), 1, "{caption}: {during:?}");
        assert_eq!(during, before, "{caption}: something moved");

        drag_over(&mut window, None, 0);
        assert_eq!((outlined(&window), drawn(&window)), (Vec::new(), before), "{caption}: left behind");
    }
}

#[test]
fn a_drop_that_no_panel_can_take_says_how_to_choose_one() {
    let dir = tempfile::tempdir().unwrap();
    let files: Vec<PathBuf> = ["a", "b", "c", "d", "e"].iter().map(|name| file(dir.path(), name, name)).collect();
    let dropped = [file(dir.path(), "new", "new")];
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    for button in ["Stop building", "Use panel A as baseline", "F · "] {
        click(&mut window, button);
    }

    let way_out = super::super::NO_PANEL_CHOSEN.as_str();
    drag_over(&mut window, None, 1);
    assert!(says(&window, way_out) && outlined(&window).is_empty());
    drop_at(&mut window, None, &dropped);
    settle(&mut window);
    assert_eq!(all_texts(&window), ["a", "b", "c", "d", "e", "a"]);
    assert!(says(&window, way_out));

    click(&mut window, "D · ");
    drop_at(&mut window, None, &dropped);
    settle(&mut window);
    assert_eq!(all_texts(&window), ["a", "b", "c", "new", "e", "a"]);
    assert!(!says(&window, way_out), "it was done");
}

#[test]
fn a_drag_with_a_position_outlines_the_panels_from_there_on() {
    let dir = tempfile::tempdir().unwrap();
    let pair = ["a", "b"].map(|name| file(dir.path(), name, name)).to_vec();
    let mut window = open(plain(), Launch { files: pair, ..Launch::default() });
    let (a, diff) = (centre_of(&window, "Panel A editor"), centre_of(&window, "Copy diff"));
    for (at, dragged, outlines) in [(a, 1, vec![0]), (a, 2, vec![0, 1]), (diff, 1, Vec::new())] {
        for from_the_desktop in [false, true] {
            desktop::answers::drag_at(if from_the_desktop { desktop::DragAt::At(at) } else { desktop::DragAt::Unknown });
            drag_over(&mut window, (!from_the_desktop).then_some(at), dragged);
            assert_eq!(outlined(&window), outlines, "{dragged} files at {at:?}, {from_the_desktop}");
            assert!(!says(&window, "Drop to open"), "the pointer says it already");
        }
    }
}

/// winit knows no drag and drop on Wayland, where a file dropped on the window
/// flies back to the file manager.
#[test]
fn a_window_that_takes_no_drops_does_not_invite_to_one() {
    let invitations = |takes_drops: bool| {
        if !takes_drops {
            desktop::answers::refuse_drops();
        }
        let mut window = open(plain(), Launch::default());
        let mut found = [false; 4];
        let invites = |window: &Window| says(window, "drop") || says(window, "Drop");
        found[0] = texts(&window).iter().any(|text| text.says.starts_with("Paste here, or drop a file"));
        found[1] = texts(&window).iter().any(|text| text.says.contains("or drop a file onto one"));
        press(&mut window, Modifiers::COMMAND | Modifiers::SHIFT, Key::V);
        assert!(says(&window, "The clipboard holds no text."));
        found[2] = says(&window, "drop it onto a panel");
        click(&mut window, "Dismiss");
        press(&mut window, Modifiers::COMMAND, Key::Slash);
        found[3] = invites(&window);
        found
    };
    assert_eq!(invitations(true), [true; 4]);
    assert_eq!(invitations(false), [false; 4]);
}

#[test]
fn drop_outside_window_content_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let dropped = [file(dir.path(), "outside.txt", "outside\n")];
    let mut window = open(plain(), Launch::default());
    desktop::answers::drag_at(desktop::DragAt::Outside);
    drop_at(&mut window, None, &dropped);
    settle(&mut window);
    assert_eq!(all_texts(&window), ["", ""], "a drop outside the content area must not load files");
    assert!(says(&window, "Drop files onto a panel to load them."));
}

#[test]
fn combine_with_missing_first_file_does_not_auto_start_result() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("does-not-exist.txt");
    let present = file(dir.path(), "b.txt", "hello\n");
    let window = open(plain(), Launch { files: vec![missing, present], combine: true, ..Launch::default() });
    assert!(window.state().result_panel().is_none(), "--combine must not seed an empty result when file 1 failed");
    assert!(says(&window, "does-not-exist.txt"));
}

#[test]
fn hotkey_capture_while_help_is_open_replays_after_closing() {
    let mut window = open(plain(), Launch::default());
    press(&mut window, Modifiers::COMMAND, Key::Slash);
    assert!(says(&window, "Keyboard & gestures"));

    desktop::answers::copy("captured while help was open\n");
    window.state_mut().pending_captures.push(Ok(Some("captured while help was open\n".into())));
    settle(&mut window);
    assert_eq!(all_texts(&window), ["", ""], "capture must wait while a modal is open");

    press(&mut window, Modifiers::NONE, Key::Escape);
    settle(&mut window);
    assert!(!says(&window, "Keyboard & gestures"));
    assert_eq!(window.state().panels[0].text, "captured while help was open\n");
}
