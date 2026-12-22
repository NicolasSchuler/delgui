//! ⌘Z and ⌘⇧Z: the takes and the typing in the result, which have a history each.

use super::window::{Window, click, file, focused, open, plain, press, settle, text};
use super::*;
use egui::Modifiers;
use std::collections::HashSet;

const RESULT: usize = 2;
const TAKE: (Modifiers, Key) = (Modifiers { shift: true, ..Modifiers::COMMAND }, Key::Enter);
const UNDO: (Modifiers, Key) = (Modifiers::COMMAND, Key::Z);
const REDO: (Modifiers, Key) = (Modifiers { shift: true, ..Modifiers::COMMAND }, Key::Z);

/// The cursor behind the last line of the result, where no take has to do with what is typed.
fn at_the_end_of_the_result(window: &mut Window) {
    click(window, "Result editor");
    press(window, Modifiers::COMMAND, Key::ArrowDown);
    assert!(focused(window).1.starts_with("Result editor"), "{:?}", focused(window));
}

/// A window with a result that is built from two texts with 60 differences. The cursor is in the result.
fn building() -> (tempfile::TempDir, Window) {
    let dir = tempfile::tempdir().unwrap();
    let version = |name: &str, changed: &str| {
        let line = |i: usize| if i.is_multiple_of(2) { format!("{changed} {i}\n") } else { format!("line {i}\n") };
        file(dir.path(), name, &(1..=120).map(line).collect::<String>())
    };
    let files = vec![version("a.txt", "old"), version("b.txt", "new")];
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    at_the_end_of_the_result(&mut window);
    (dir, window)
}

/// Type and wait. After a second without a change egui takes what was typed for one step.
fn write(window: &mut Window, typed: &str) {
    window.event(egui::Event::Text(typed.into()));
    settle(window);
    window.run_steps(6);
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Step {
    Take,
    Type,
    Undo,
    Redo,
}

/// Steps in which every order of three of them occurs.
fn every_order() -> Vec<Step> {
    const STEPS: [Step; 4] = [Step::Redo, Step::Undo, Step::Type, Step::Take];
    let (mut steps, mut seen) = (vec![Step::Take; 2], HashSet::new());
    // The first step that makes a new order, in this order of preference, finds them all.
    while let Some(next) = STEPS.into_iter().find(|&step| seen.insert([steps[steps.len() - 2], steps[steps.len() - 1], step])) {
        steps.push(next);
    }
    assert_eq!(seen.len(), 64);
    steps
}

/// A take ends what can be undone of the typing, and typing ends what can be undone of the takes.
/// So one key serves both, and what it brings back is always the text before the last step.
#[test]
fn takes_and_typing_are_undone_and_redone_in_every_order() {
    let (_dir, mut window) = building();
    let (mut before, mut after): (Vec<String>, Vec<String>) = Default::default();
    let mut last = None;
    let mut done = Vec::new();
    for (n, step) in every_order().into_iter().enumerate() {
        let now = text(&window, RESULT).to_owned();
        done.push(step);
        let recent = &done[done.len().saturating_sub(6)..];
        match step {
            Step::Take | Step::Type => {
                let typed = format!("<{n}>");
                if step == Step::Take {
                    press(&mut window, TAKE.0, TAKE.1);
                    let lines = now.lines().zip(text(&window, RESULT).lines()).filter(|(a, b)| a != b).count();
                    assert_eq!(lines, 1, "{recent:?} took something else than one line");
                } else {
                    write(&mut window, &typed);
                    assert_eq!(text(&window, RESULT).replacen(&typed, "", 1), now, "{recent:?}");
                }
                assert_ne!(text(&window, RESULT), now, "{recent:?} did nothing");
                if last.replace(step) != Some(step) {
                    before.clear();
                }
                before.push(now);
                after.clear();
            }
            Step::Undo | Step::Redo => {
                let (chord, from, to) = if step == Step::Undo { (UNDO, &mut before, &mut after) } else { (REDO, &mut after, &mut before) };
                press(&mut window, chord.0, chord.1);
                window.run_steps(6);
                let expected = from.pop().inspect(|_| to.push(now.clone())).unwrap_or(now);
                assert!(text(&window, RESULT) == expected, "{recent:?} left {:?}", text(&window, RESULT));
            }
        }
        assert!(focused(&window).1.starts_with("Result editor"), "{recent:?} took the cursor out of the result");
    }
}

/// The cursor stays where text can be typed, also when an undone take has made the text shorter.
#[test]
fn text_can_be_typed_on_after_an_undone_take() {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a.txt", "one\n"), file(dir.path(), "b.txt", "one\ntwo\nthree\nfour\n")];
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    press(&mut window, TAKE.0, TAKE.1);
    assert_eq!(text(&window, RESULT), "one\ntwo\nthree\nfour\n");
    at_the_end_of_the_result(&mut window);
    press(&mut window, UNDO.0, UNDO.1);
    assert_eq!(text(&window, RESULT), "one\n");
    write(&mut window, "five");
    assert_eq!(text(&window, RESULT), "one\nfive");
    press(&mut window, UNDO.0, UNDO.1);
    assert_eq!(text(&window, RESULT), "one\n");
}

#[test]
fn every_other_field_keeps_its_own_undo_while_there_are_takes() {
    let (_dir, mut window) = building();
    press(&mut window, TAKE.0, TAKE.1);
    let result = text(&window, RESULT).to_owned();
    let source = text(&window, 0).to_owned();

    click(&mut window, "Panel A editor");
    write(&mut window, "typed");
    assert_ne!(text(&window, 0), source);
    press(&mut window, UNDO.0, UNDO.1);
    assert_eq!((text(&window, 0), text(&window, RESULT)), (&source[..], &result[..]));
    press(&mut window, REDO.0, REDO.1);
    assert!(text(&window, 0).contains("typed"));

    press(&mut window, Modifiers::COMMAND, Key::F);
    write(&mut window, "new 8");
    press(&mut window, UNDO.0, UNDO.1);
    assert_eq!(text(&window, RESULT), result);
    assert_eq!(window.state().find_query, "");

    // On the diff there is no text, and the key goes to the takes.
    press(&mut window, Modifiers::COMMAND, Key::D);
    press(&mut window, UNDO.0, UNDO.1);
    assert_ne!(text(&window, RESULT), result);
}

/// A slow frame can bring a letter and ⌘Z together. The letter has ended the history of the takes
/// by then, so the take stays, and so does what was typed.
#[test]
fn a_letter_and_undo_in_one_frame_lose_nothing() {
    let (_dir, mut window) = building();
    press(&mut window, TAKE.0, TAKE.1);
    let taken = text(&window, RESULT).to_owned();
    window.input_mut().events.push(egui::Event::Text("<typed>".into()));
    for pressed in [true, false] {
        window.input_mut().events.push(egui::Event::Key {
            key: UNDO.1, physical_key: None, pressed, repeat: false, modifiers: UNDO.0,
        });
    }
    settle(&mut window);
    assert_eq!(text(&window, RESULT).replacen("<typed>", "", 1), taken);
    assert!(text(&window, RESULT).contains("<typed>"));
    window.run_steps(6);
    press(&mut window, UNDO.0, UNDO.1);
    assert_eq!(text(&window, RESULT), taken, "the next press takes back what was typed");
}
