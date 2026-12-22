//! What closing the window asks about, and what the actions ask about that take
//! a text away while the window goes on.

use egui::Modifiers;

use super::journeys::mergetool;
use super::window::{
    Window, click, copied, drop_at, drop_on, file, open, paste_into, plain, press, request_close, says, settle, text,
    type_into,
};
use super::*;

const SHIFT_COMMAND: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
const PASTED: &str = "one\ntwo\n";
const OTHER: &str = "one\nzwei\n";

/// Ask the window to close. Returns the panels whose work the question names, or
/// nothing if the window closes.
fn asked_about(window: &mut Window) -> Vec<char> {
    use egui::ViewportCommand::CancelClose;
    window.input_mut().viewports.get_mut(&egui::ViewportId::ROOT).unwrap().events.push(egui::ViewportEvent::Close);
    window.step();
    let held = window.output().viewport_output[&egui::ViewportId::ROOT].commands.contains(&CancelClose);
    settle(window);
    assert_eq!(held, asks_to_quit(window.state()), "the question and the window disagree");
    let named = window.state().unsaved_panels().into_iter().map(title).collect::<Vec<_>>();
    assert_eq!(held, !named.is_empty(), "held for something else");
    if held {
        assert!(says(window, "Closing the window loses what you typed or changed:"));
        let names = named.iter().map(|letter| format!("{letter} · ")).collect::<Vec<_>>();
        assert!(names.iter().all(|name| says(window, name)), "{names:?}");
    }
    named
}

/// The window with nothing in it, and what a test does in it before it closes.
type Case = (&'static str, fn(&mut Window, &Path), &'static [char]);

fn check(cases: &[Case], launch: impl Fn(&Path) -> Launch) {
    for (what, make, expected) in cases {
        let dir = tempfile::tempdir().unwrap();
        let mut window = open(plain(), launch(dir.path()));
        make(&mut window, dir.path());
        settle(&mut window);
        assert_eq!(asked_about(&mut window), *expected, "{what}");
    }
}

fn select_all(window: &mut Window) {
    press(window, Modifiers::COMMAND, Key::A);
}

fn copy_all(window: &mut Window) {
    select_all(window);
    press(window, Modifiers::COMMAND, Key::C);
}

fn cut_all(window: &mut Window) {
    select_all(window);
    press(window, Modifiers::COMMAND, Key::X);
}

fn paste(window: &mut Window, pasted: &str) {
    window.event(egui::Event::Paste(pasted.into()));
    settle(window);
}

fn undo(window: &mut Window) {
    press(window, Modifiers::COMMAND, Key::Z);
}

fn open_here(window: &mut Window, dir: &Path, name: &str, contents: &str) {
    desktop::answers::next_path(file(dir, name, contents));
    press(window, Modifiers::COMMAND, Key::O);
}

/// egui turns what is typed in quick succession into one step to undo.
fn type_later(window: &mut Window, editor: &str, typed: &str) {
    for _ in 0..8 {
        window.step();
    }
    type_into(window, editor, typed);
    settle(window);
}

#[test]
fn a_text_that_was_only_pasted_or_opened_closes_without_a_question() {
    check(&[
        ("nothing at all", |_, _| {}, &[]),
        ("⌘V into both panels, and the diff", |window, _| {
            paste_into(window, "Panel A editor", PASTED);
            paste_into(window, "Panel B editor", OTHER);
            assert!(window.state().is_fresh());
        }, &[]),
        ("⌘⇧V twice", |window, _| {
            for text in [PASTED, OTHER] {
                desktop::answers::copy(text);
                press(window, SHIFT_COMMAND, Key::V);
            }
            assert_eq!([text(window, 0), text(window, 1)], [PASTED, OTHER]);
        }, &[]),
        ("the Paste button beside a filled panel", |window, _| {
            paste_into(window, "Panel B editor", PASTED);
            desktop::answers::copy(OTHER);
            click(window, "Paste ");
            assert_eq!(text(window, 0), OTHER);
        }, &[]),
        ("files by ⌘O and by a drop", |window, dir| {
            open_here(window, dir, "a.txt", PASTED);
            drop_at(window, None, &[file(dir, "b.txt", OTHER)]);
            settle(window);
            assert_eq!([text(window, 0), text(window, 1)], [PASTED, OTHER]);
        }, &[]),
        ("a file that is gone from the disk", |window, dir| {
            open_here(window, dir, "a.txt", PASTED);
            std::fs::remove_file(dir.join("a.txt")).unwrap();
        }, &[]),
        ("a paste over everything that was typed", |window, _| {
            type_into(window, "Panel A editor", "typed");
            select_all(window);
            paste(window, PASTED);
            assert_eq!(text(window, 0), PASTED);
        }, &[]),
        ("a second paste over the first, undone", |window, _| {
            paste_into(window, "Panel A editor", PASTED);
            select_all(window);
            paste(window, OTHER);
            undo(window);
            assert_eq!(text(window, 0), PASTED);
        }, &[]),
        ("an edit of a paste, undone", |window, _| {
            paste_into(window, "Panel A editor", PASTED);
            type_later(window, "Panel A editor", "x");
            assert_ne!(text(window, 0), PASTED);
            undo(window);
            assert_eq!(text(window, 0), PASTED);
        }, &[]),
        ("an edit of a file, undone", |window, dir| {
            open_here(window, dir, "a.txt", PASTED);
            type_later(window, "Panel A editor", "x");
            undo(window);
            assert_eq!(text(window, 0), PASTED);
        }, &[]),
        ("a paste, cut and pasted into the other panel", |window, _| {
            paste_into(window, "Panel A editor", PASTED);
            cut_all(window);
            click(window, "Panel B editor");
            press(window, Modifiers::COMMAND, Key::V);
            assert_eq!([text(window, 0), text(window, 1)], ["", PASTED]);
        }, &[]),
        ("something typed and deleted again", |window, _| {
            type_into(window, "Panel A editor", "typed");
            select_all(window);
            press(window, Modifiers::NONE, Key::Backspace);
            assert_eq!(text(window, 0), "");
        }, &[]),
    ], |_| Launch::default());

    check(&[("--paste and a file on the command line", |window, _| {
        assert_eq!([text(window, 0), text(window, 1)], [PASTED, OTHER]);
    }, &[])], |dir| Launch { files: vec![file(dir, "b.txt", OTHER)], preload: Some(PASTED.into()), ..Launch::default() });
}

#[test]
fn a_text_that_was_typed_or_edited_here_is_asked_about_by_name() {
    check(&[
        ("typed", |window, _| type_into(window, "Panel A editor", "typed"), &['A']),
        ("pasted, then edited", |window, _| {
            paste_into(window, "Panel A editor", PASTED);
            type_later(window, "Panel A editor", "x");
        }, &['A']),
        ("pasted, then the last character deleted", |window, _| {
            paste_into(window, "Panel A editor", PASTED);
            press(window, Modifiers::NONE, Key::Backspace);
            assert_eq!(text(window, 0), "one\ntwo");
        }, &['A']),
        ("put together from two pastes", |window, _| {
            paste_into(window, "Panel A editor", PASTED);
            paste(window, OTHER);
            assert_eq!(text(window, 0), format!("{PASTED}{OTHER}"));
        }, &['A']),
        ("pasted into something typed", |window, _| {
            type_into(window, "Panel A editor", "typed ");
            paste(window, PASTED);
        }, &['A']),
        ("a paste over something typed, undone", |window, _| {
            type_into(window, "Panel A editor", "typed");
            for _ in 0..8 {
                window.step();
            }
            select_all(window);
            paste(window, PASTED);
            undo(window);
            assert_eq!(text(window, 0), "typed");
        }, &['A']),
        ("typed beside a paste", |window, _| {
            paste_into(window, "Panel A editor", PASTED);
            type_into(window, "Panel B editor", "typed");
        }, &['B']),
        ("typed in both", |window, _| {
            type_into(window, "Panel A editor", "typed");
            type_into(window, "Panel B editor", "typed too");
        }, &['A', 'B']),
        ("a file, edited", |window, dir| {
            open_here(window, dir, "a.txt", PASTED);
            type_later(window, "Panel A editor", "x");
        }, &['A']),
        // The clipboard holds something else after the next copy.
        ("typed, cut and pasted into the other panel", |window, _| {
            type_into(window, "Panel A editor", "typed");
            cut_all(window);
            click(window, "Panel B editor");
            press(window, Modifiers::COMMAND, Key::V);
            assert_eq!([text(window, 0), text(window, 1)], ["", "typed"]);
        }, &['B']),
        ("typed, cut and pasted with ⌘⇧V", |window, _| {
            type_into(window, "Panel A editor", "typed");
            cut_all(window);
            press(window, SHIFT_COMMAND, Key::V);
            assert_eq!(text(window, 0), "typed");
        }, &['A']),
        ("typed, copied and pasted by the button, then cleared", |window, _| {
            type_into(window, "Panel A editor", "typed");
            copy_all(window);
            click(window, "Paste ");
            assert_eq!(text(window, 1), "typed");
            click(window, "Panel A options");
            click(window, "Clear panel");
            click(window, "Clear panel");
        }, &['B']),
        ("typed, and replaced by its own copy", |window, _| {
            type_into(window, "Panel A editor", "typed");
            copy_all(window);
            press(window, Modifiers::COMMAND, Key::V);
            assert_eq!(text(window, 0), "typed");
        }, &['A']),
        ("a file with Windows line ends, edited and moved", |window, dir| {
            open_here(window, dir, "a.txt", "one\r\ntwo\r\n");
            click(window, "Panel A editor");
            press(window, Modifiers::COMMAND, Key::ArrowDown);
            window.event(egui::Event::Text("x".into()));
            settle(window);
            assert_eq!(text(window, 0), "one\r\ntwo\r\nx");
            copy_all(window);
            click(window, "Panel B editor");
            press(window, Modifiers::COMMAND, Key::V);
            assert_eq!(text(window, 1), "one\ntwo\nx");
        }, &['A', 'B']),
        // The panel still says that it is an edited file.
        ("a file, pasted over", |window, dir| {
            open_here(window, dir, "a.txt", PASTED);
            click(window, "Panel A editor");
            select_all(window);
            paste(window, OTHER);
            assert_eq!(text(window, 0), OTHER);
        }, &['A']),
    ], |_| Launch::default());
}

const BASE: &str = "one\ntwo\nthree\nfour\nfive\nsix\n";
const THEIRS: &str = "one\ntwo, theirs\nthree\nfour\nfive\nsix, theirs\n";
const TAKE: &str = "Use B's version at line 2";

fn combining(dir: &Path) -> Launch {
    Launch { files: vec![file(dir, "a.txt", BASE), file(dir, "b.txt", THEIRS)], combine: true, ..Launch::default() }
}

fn save_as(window: &mut Window, path: &Path) {
    desktop::answers::next_path(path);
    press(window, SHIFT_COMMAND, Key::S);
    assert_eq!(std::fs::read_to_string(path).unwrap(), text(window, 2));
}

#[test]
fn a_result_is_asked_about_until_it_was_saved_or_copied() {
    check(&[
        ("as it was started", |_, _| {}, &[]),
        ("taken", |window, _| click(window, TAKE), &['C']),
        ("taken, then paused", |window, _| {
            click(window, TAKE);
            click(window, "Stop building");
        }, &['C']),
        ("typed", |window, _| type_into(window, "Result editor", "typed"), &['C']),
        ("emptied", |window, _| {
            click(window, "Result editor");
            select_all(window);
            press(window, Modifiers::NONE, Key::Backspace);
            assert_eq!(text(window, 2), "");
        }, &['C']),
        ("taken and undone", |window, _| {
            click(window, TAKE);
            click(window, "Undo");
            assert_eq!(text(window, 2), BASE);
        }, &[]),
        ("taken and copied", |window, _| {
            click(window, TAKE);
            assert!(copied(window, "Copy").contains("two, theirs"));
        }, &[]),
        ("copied, and its language chosen after that", |window, _| {
            click(window, TAKE);
            copied(window, "Copy");
            window.state_mut().panels[2].language = Some("txt".into());
            window.state_mut().touch_panel(2);
        }, &[]),
        ("copied, then another one taken", |window, _| {
            click(window, TAKE);
            copied(window, "Copy");
            click(window, "Use B's version at line 6");
        }, &['C']),
        // Copied is about the text at that moment, not about one that returns.
        ("copied, changed and changed back", |window, _| {
            click(window, TAKE);
            copied(window, "Copy");
            click(window, "Use B's version at line 6");
            click(window, "Undo");
        }, &['C']),
        ("only a part of it copied", |window, _| {
            click(window, TAKE);
            click(window, "Result editor");
            press(window, SHIFT_COMMAND, Key::ArrowUp);
            window.event(egui::Event::Copy);
            window.step();
            let commands = &window.output().platform_output.commands;
            assert!(matches!(&commands[..], [egui::OutputCommand::CopyText(part)] if !part.is_empty()), "{commands:?}");
        }, &['C']),
        ("copied, and the copy put into a panel of its own", |window, _| {
            click(window, TAKE);
            let taken = copied(window, "Copy");
            press(window, SHIFT_COMMAND, Key::V);
            assert_eq!(text(window, 3), taken);
        }, &['D']),
        ("the input edited, not the result", |window, _| type_into(window, "Panel B editor", "typed"), &['B']),
    ], combining);
}

#[test]
fn a_result_is_asked_about_when_its_file_has_another_version() {
    check(&[
        ("taken and saved", |window, dir| {
            click(window, TAKE);
            save_as(window, &dir.join("result.txt"));
        }, &[]),
        ("saved, then typed", |window, dir| {
            click(window, TAKE);
            save_as(window, &dir.join("result.txt"));
            type_into(window, "Result editor", "typed");
        }, &['C']),
        ("saved, then typed and copied", |window, dir| {
            click(window, TAKE);
            save_as(window, &dir.join("result.txt"));
            type_into(window, "Result editor", "typed");
            settle(window);
            copied(window, "Copy");
        }, &[]),
        ("saved to a file that is gone", |window, dir| {
            click(window, TAKE);
            save_as(window, &dir.join("result.txt"));
            std::fs::remove_file(dir.join("result.txt")).unwrap();
        }, &['C']),
        ("saved to a file that something else has written since", |window, dir| {
            click(window, TAKE);
            save_as(window, &dir.join("result.txt"));
            std::fs::write(dir.join("result.txt"), "something else\n").unwrap();
        }, &['C']),
        ("saved as it was started", |window, dir| save_as(window, &dir.join("result.txt")), &[]),
        // The file has the version with the difference in it.
        ("taken, saved and undone", |window, dir| {
            click(window, TAKE);
            save_as(window, &dir.join("result.txt"));
            click(window, "Undo");
            assert_eq!(text(window, 2), BASE);
            assert!(says(window, "unsaved changes"));
        }, &['C']),
    ], combining);
}

/// The panel it came from can be cleared or closed, and then the result is the last
/// place that holds the text.
#[test]
fn a_result_started_from_typed_text_is_asked_about_before_anything_is_taken() {
    for (typed, expected) in [(true, vec!['C']), (false, vec![])] {
        let mut window = open(plain(), Launch::default());
        if typed {
            type_into(&mut window, "Panel A editor", "typed\n");
        } else {
            paste_into(&mut window, "Panel A editor", "typed\n");
        }
        paste_into(&mut window, "Panel B editor", OTHER);
        click(&mut window, "Combine…");
        click(&mut window, "A · ");
        click(&mut window, "Panel A options");
        click(&mut window, "Clear panel");
        click(&mut window, "Clear panel");
        assert_eq!([text(&window, 0), text(&window, 2)], ["", "typed\n"]);
        assert_eq!(asked_about(&mut window), expected, "typed: {typed}");
    }
}

/// Git takes back its file if the merge is not saved, and other texts are work for it.
#[test]
fn a_merge_for_git_asks_about_every_unsaved_text() {
    let dir = tempfile::tempdir().unwrap();
    let paths = ["base.txt", "local.txt", "remote.txt", "merged.txt"].map(|name| file(dir.path(), name, BASE));
    std::fs::write(&paths[2], THEIRS).unwrap();
    let (mut window, _) = mergetool(paths);
    let result = window.state().result_panel().unwrap();
    let asks = |window: &mut Window| {
        request_close(window);
        let asks = asks_to_quit(window.state());
        if asks {
            click(window, "Keep working");
        }
        asks
    };
    assert!(asks(&mut window), "nothing was saved for Git yet");
    copied(&mut window, "Copy");
    assert!(asks(&mut window) && window.state().unsaved_panels() == [result], "a copy is nothing to Git");
    press(&mut window, Modifiers::COMMAND, Key::N);
    paste_into(&mut window, "Panel E editor", PASTED);
    assert_eq!(window.state().unsaved_panels(), [result, 4]);
    press(&mut window, Modifiers::COMMAND, Key::S);
    assert_eq!(window.state().unsaved_panels(), [4]);
    request_close(&mut window);
    assert!(asks_to_quit(window.state()), "a pasted text is asked about here");
    assert!(says(&window, "Closing the window loses text or edits that exist only in delgui:"));
}

/// One click takes the text away there, and the window goes on without it.
#[test]
fn clear_remove_and_replace_ask_about_any_text_without_a_file() {
    type Way = (&'static str, fn(&mut Window, &Path));
    let ways: [Way; 5] = [
        ("Clear panel", |window, _| {
            click(window, "Panel C options");
            click(window, "Clear panel");
        }),
        ("Remove panel", |window, _| {
            click(window, "Panel C options");
            click(window, "Remove panel");
        }),
        ("⌘⇧W", |window, _| press(window, SHIFT_COMMAND, Key::W)),
        ("a drop", |window, dir| drop_on(window, "Panel C editor", &[file(dir, "new.txt", "new\n")])),
        ("⌘O", |window, dir| open_here(window, dir, "new.txt", "new\n")),
    ];
    for (way, go) in ways {
        for pasted in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let files = ["a.txt", "b.txt"].map(|name| file(dir.path(), name, BASE)).to_vec();
            let mut window = open(plain(), Launch { files, ..Launch::default() });
            press(&mut window, Modifiers::COMMAND, Key::N);
            if pasted {
                paste_into(&mut window, "Panel C editor", PASTED);
            } else {
                open_here(&mut window, dir.path(), "c.txt", PASTED);
            }
            press(&mut window, Modifiers::COMMAND, Key::Num3);
            go(&mut window, dir.path());
            let gone = window.state().panels.get(2).is_none_or(|panel| panel.text != PASTED);
            let asks = matches!(window.state().dialog, Some(Dialog::Discard { .. }));
            assert_eq!((asks, gone), (pasted, !pasted), "{way}, pasted: {pasted}");
        }
    }
}

#[test]
fn copying_elsewhere_or_failed_copy_still_asks_on_close() {
    use egui_kittest::kittest::Queryable as _;

    // Copying another text (e.g. Copy diff) overwrites the clipboard so the
    // unsaved result is no longer safely on the clipboard (S1).
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), combining(dir.path()));
    click(&mut window, TAKE);
    copied(&mut window, "Copy");
    assert!(window.state().unsaved_panels().is_empty());
    click(&mut window, "Copy diff");
    assert_eq!(asked_about(&mut window), vec!['C']);

    // A failed clipboard copy must report an error and keep the result unsaved (S2).
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), combining(dir.path()));
    click(&mut window, TAKE);
    desktop::answers::fail_copy(Some("clipboard busy"));
    window
        .get_all_by(|node| node.label().as_deref() == Some("Copy"))
        .next()
        .expect("result Copy button")
        .click();
    settle(&mut window);
    assert!(says(&window, "Could not copy the result to the clipboard: clipboard busy"));
    desktop::answers::fail_copy(None);
    assert_eq!(asked_about(&mut window), vec!['C']);
}

#[test]
fn clear_asks_when_backing_file_was_deleted_or_saved_for_git() {
    // Deleting the backing file on disk means clearing would lose the last copy (S8).
    let dir = tempfile::tempdir().unwrap();
    let a = file(dir.path(), "a.txt", BASE);
    let b = file(dir.path(), "b.txt", OTHER);
    let mut window = open(plain(), Launch { files: vec![a, b.clone()], ..Launch::default() });
    std::fs::remove_file(&b).unwrap();
    click(&mut window, "Panel B options");
    click(&mut window, "Clear panel");
    assert!(matches!(window.state().dialog, Some(Dialog::Discard { .. })));

    // Confirming Clear on Panel B restores focus to Panel B's new editor (V1).
    click(&mut window, "Clear panel");
    assert!(super::window::focused(&window).1.starts_with("Panel B editor"));

    // In mergetool mode, Remove the result panel is hidden (Gemini #1) and
    // saving then undo/redo back to the saved text clears dirty (S3).
    let dir = tempfile::tempdir().unwrap();
    let paths = ["base.txt", "local.txt", "remote.txt", "merged.txt"].map(|n| file(dir.path(), n, BASE));
    std::fs::write(&paths[2], THEIRS).unwrap();
    let (mut window, _) = mergetool(paths);
    click(&mut window, "Result options");
    assert!(!says(&window, "Remove the result panel"));
    press(&mut window, Modifiers::NONE, Key::Escape);

    press(&mut window, Modifiers::COMMAND, Key::S);
    let result = window.state().result_panel().unwrap();
    assert!(!window.state().panels[result].dirty);
    click(&mut window, "Restore the original text");
    assert!(window.state().panels[result].dirty);
    press(&mut window, Modifiers::COMMAND, Key::Z);
    assert!(
        !window.state().panels[result].dirty,
        "undoing back to the saved merge text must clear dirty"
    );
}
