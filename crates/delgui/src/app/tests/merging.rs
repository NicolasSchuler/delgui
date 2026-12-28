//! What a merge for Git starts with, what it asks before it is saved, and what
//! Git then puts into the commit.

use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

use super::journeys::{Conflict, TRUSTED, exit_status, git, git_mergetool, mergetool};
use super::random_use::{Random, press_any_control, runs};
use super::window::{
    Window, click, file, names, open, open_sized, places, plain, press, rectangles, request_close, says, settle, text,
    texts, type_into,
};
use super::*;

/// Sixty lines, some of them changed.
fn sixty_lines(changed: &[(&[usize], &str)]) -> String {
    let by = |n: usize| changed.iter().find(|(lines, _)| lines.contains(&n)).map(|(_, who)| who);
    (1..=60).map(|n| by(n).map_or(format!("line {n}\n"), |who| format!("line {n} changed by {who}\n"))).collect()
}

/// Each side changed five lines, and line 35 is in both lists.
const OURS: &[usize] = &[5, 15, 25, 35, 50];
const THEIRS: &[usize] = &[10, 20, 35, 45, 55];

pub(super) fn sixty_line_versions() -> [String; 3] {
    [sixty_lines(&[]), sixty_lines(&[(OURS, "ours")]), sixty_lines(&[(THEIRS, "theirs")])]
}

/// Git's three files and the one it wants the result in, without a Git around them.
pub(super) fn handed_over(dir: &Path, versions: [&str; 3]) -> [PathBuf; 4] {
    let [base, ours, theirs] = versions;
    [("base", base), ("ours", ours), ("theirs", theirs), ("merged", "<<<<<<<\n")].map(|(name, contents)| file(dir, name, contents))
}

fn result(window: &Window) -> &str {
    text(window, window.state().result_panel().unwrap())
}

/// Choose what the result starts over from. The tabs over the diff have the same
/// names as the entries of the menu, and come first.
fn start_over(window: &mut Window, from: &str) {
    click(window, "Result options");
    click(window, "Start over from");
    start_from(window, from);
    if window.state().modal_active() {
        click(window, "Start over");
    }
}

fn start_from(window: &mut Window, from: &str) {
    window.get_all_by(|node| node.label().as_deref() == Some(from)).last().unwrap().click();
    settle(window);
}

/// The whole name of the only control that starts with `prefix`, and its description.
fn described(window: &Window, prefix: &str) -> (String, String) {
    let node = window.get_by(|node| node.label().is_some_and(|name| name.starts_with(prefix)));
    let node = node.accesskit_node();
    (node.label().unwrap(), node.description().unwrap_or_default())
}

/// What is in the view of panel `i`'s editor: the rows of its text, the tinted
/// places, and the line numbers beside them.
#[derive(Default)]
struct Drawn {
    rows: Vec<(egui::Rect, String)>,
    tints: Vec<egui::Rect>,
    numbers: Vec<(egui::Rect, String)>,
}

fn drawn(window: &Window, i: usize) -> Drawn {
    let view = window.ctx.read_response(window.state().panels[i].editor_id()).unwrap().interact_rect.expand(1.0);
    let mut all = Drawn::default();
    for clipped in window.output().shapes.iter().filter(|clipped| view.contains_rect(clipped.clip_rect)) {
        let shapes = if let egui::Shape::Vec(shapes) = &clipped.shape { shapes.as_slice() } else { std::slice::from_ref(&clipped.shape) };
        for shape in shapes {
            match shape {
                egui::Shape::Text(drawn) => {
                    let rows = drawn.galley.rows.iter().map(|row| (row.rect().translate(drawn.pos.to_vec2()), row.text()));
                    if drawn.galley.text() == text(window, i) { all.rows.extend(rows) } else { all.numbers.extend(rows) }
                }
                egui::Shape::Rect(rect) if rect.fill == Tokens::dark().accent_quiet => all.tints.push(rect.rect.intersect(clipped.clip_rect)),
                _ => {}
            }
        }
    }
    all
}

/// The rows of panel `i`'s text that are tinted and in view, and the line numbers beside them.
fn marked(window: &Window, i: usize) -> (Vec<String>, Vec<String>) {
    let Drawn { rows, tints, numbers } = drawn(window, i);
    let tinted = |row: &egui::Rect| tints.iter().any(|tint| tint.top() <= row.top() + 0.5 && row.bottom() <= tint.bottom() + 0.5);
    let rows = rows.into_iter().filter(|(row, text)| !text.is_empty() && tinted(row));
    (rows.map(|(_, text)| text).collect(), numbers.into_iter().map(|(_, number)| number).collect())
}

/// Click on a label, like the place of a difference.
pub(super) fn click_on(window: &mut Window, text: &str) {
    let label = |node: &egui_kittest::kittest::AccessKitNode<'_>| {
        node.role() == Role::Label && node.value().is_some_and(|value| value.starts_with(text))
    };
    window.get_all_by(label).next().unwrap().click();
    settle(window);
}

/// Click into the part of an editor that is in view, and type.
fn type_in_view(window: &mut Window, i: usize, typed: &str) {
    let pos = window.ctx.read_response(window.state().panels[i].editor_id()).unwrap().interact_rect.center();
    window.hover_at(pos);
    for pressed in [true, false] {
        window.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    window.step();
    window.event(egui::Event::Text(typed.into()));
    settle(window);
}

fn keyboard_is_on_the_diff(window: &Window) -> bool {
    window.ctx.memory(|memory| memory.focused()) == Some(render::diff_region_id())
}

/// The file in the index, which is what the commit will contain.
fn staged(repo: &Path) -> String {
    assert!(git(repo, &["ls-files", "-u"]).stdout.is_empty(), "Git still calls the file unmerged");
    String::from_utf8(git(repo, &["show", ":notes.txt"]).stdout).unwrap()
}

#[test]
fn a_merge_commits_the_changes_of_both_sides_and_the_decision_about_their_conflict() {
    let [base, ours, theirs] = sixty_line_versions();
    let conflict = Conflict { base: Some(&base), ours: &ours, theirs: &theirs, settings: TRUSTED };
    let (repo, output) = git_mergetool(conflict, |paths| {
        let (mut window, resolved) = mergetool(paths);
        assert!(says(&window, "1 conflict left · not saved") && says(&window, "Git merged 8 changes by itself"));
        click(&mut window, "B · ");
        click(&mut window, "Use B's version at line 35");
        click(&mut window, "Save");
        exit_status(&resolved)
    });
    assert!(output.status.success(), "{output:?}");
    assert_eq!(staged(repo.path()), sixty_lines(&[(OURS, "ours"), (THEIRS, "theirs")]));
}

/// The window starts with text that Git's file does not have. Nothing of it may
/// make Git think that somebody resolved the conflict.
#[test]
fn closing_a_merge_without_a_save_leaves_git_its_file_and_its_question() {
    let [base, ours, theirs] = sixty_line_versions();
    // Without `trustExitCode`, Git looks at the file's date and then asks the user.
    for settings in [TRUSTED, &[]] {
        let conflict = Conflict { base: Some(&base), ours: &ours, theirs: &theirs, settings };
        let mut before = String::new();
        let (repo, output) = git_mergetool(conflict, |paths| {
            before = std::fs::read_to_string(&paths[3]).unwrap();
            let (mut window, resolved) = mergetool(paths);
            let result = window.state().result_panel().unwrap();
            assert_ne!(text(&window, result), base, "the window merged nothing");
            click(&mut window, "B · ");
            click(&mut window, "Use B's version at line 35");
            exit_status(&resolved)
        });
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(before.contains("<<<<<<<") && before.contains(">>>>>>>"));
        assert_eq!(std::fs::read_to_string(repo.path().join("notes.txt")).unwrap(), before);
        assert_eq!(git(repo.path(), &["ls-files", "-u"]).stdout.iter().filter(|&&byte| byte == b'\n').count(), 3);
        let said = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
        assert_eq!(said.contains("seems unchanged"), settings.is_empty(), "{said}");
    }
}

/// Nothing tells the user after the commit that a conflict was left as it was.
#[test]
fn a_save_with_an_undecided_conflict_asks_first_and_names_the_line() {
    let [base, ours, theirs] = sixty_line_versions();
    let conflict = Conflict { base: Some(&base), ours: &ours, theirs: &theirs, settings: TRUSTED };
    let (repo, output) = git_mergetool(conflict, |paths| {
        let merged = paths[3].clone();
        let before = std::fs::read(&merged).unwrap();
        let (mut window, resolved) = mergetool(paths);
        let asks = |window: &Window| {
            says(window, "Save an unfinished merge?") && says(window, "Line 35 is still the original text. B and C both changed it.")
        };
        for save in 0..2 {
            press(&mut window, Modifiers::COMMAND, Key::S);
            assert!(asks(&window), "save {save}: {:#?}", names(&window, ""));
            click(&mut window, "Go back");
            assert!(!window.state().modal_active() && says(&window, ": line 35"), "the conflict is selected");
            assert_eq!((std::fs::read(&merged).unwrap(), exit_status(&resolved)), (before.clone(), 1), "nothing was saved");
        }
        click(&mut window, "Save");
        click(&mut window, "Save anyway");
        assert!(says(&window, "Close this window to return to Git."));
        press(&mut window, Modifiers::COMMAND, Key::S);
        assert!(!window.state().modal_active(), "this text was already decided about");
        exit_status(&resolved)
    });
    assert!(output.status.success(), "{output:?}");
    let undecided = |n: &usize| *n != 35;
    let [ours, theirs] = [OURS, THEIRS].map(|lines| lines.iter().copied().filter(undecided).collect::<Vec<_>>());
    assert_eq!(staged(repo.path()), sixty_lines(&[(&ours, "ours"), (&theirs, "theirs")]));
}

/// A change that Git had merged and a button took out again.
#[test]
fn a_save_names_every_change_that_the_result_has_lost_and_goes_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let versions = sixty_line_versions();
    let (mut window, resolved) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    click(&mut window, "C · ");
    click(&mut window, "Use C's version at line 35");
    assert!(says(&window, "no conflict left · save to finish"));
    click(&mut window, "Restore the original text at line 5 ");
    assert!(says(&window, "1 change missing · not saved"));
    click(&mut window, "Restore the original text at line 50");
    assert!(says(&window, "2 changes missing · not saved"));

    press(&mut window, Modifiers::COMMAND, Key::S);
    for line in ["Line 5 is the original text again. B changed it.", "Line 50 is the original text again. B changed it."] {
        assert!(says(&window, line), "{line}: {:#?}", names(&window, ""));
    }
    click(&mut window, "Go back");
    assert_eq!(window.state().shown, 1, "the version that has the change");
    // C's four changes, its decision, and the two that are missing.
    assert!(says(&window, "Difference 1 of 7: line 5 "), "{:#?}", names(&window, "Difference"));
    click(&mut window, "Use B's version at line 5 ");
    click(&mut window, "Use B's version at line 50");
    press(&mut window, Modifiers::COMMAND, Key::S);
    assert!(!window.state().modal_active() && resolved.load(Ordering::Relaxed), "nothing is missing any more");
}

#[test]
fn a_question_with_many_places_names_the_first_ones_and_counts_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let versions = sixty_line_versions();
    let (mut window, _) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    start_over(&mut window, "A · base");
    assert_eq!(result(&window), versions[0], "started over from the original text");
    assert!(!says(&window, "Git merged"), "this result has nothing of it");
    press(&mut window, Modifiers::COMMAND, Key::S);
    assert!(says(&window, "Line 20 is the original text again. C changed it."));
    assert!(!says(&window, "Line 25 ") && says(&window, "5 more places like these."), "{:#?}", names(&window, ""));
    click(&mut window, "Go back");

    start_over(&mut window, "What Git merged by itself");
    assert!(says(&window, "Git merged 8 changes by itself") && says(&window, "1 conflict left"));
}

/// Every way to Git's own file comes past the question.
#[test]
fn no_way_to_save_for_git_goes_round_the_question() {
    let dir = tempfile::tempdir().unwrap();
    let versions = sixty_line_versions();
    let paths = handed_over(dir.path(), versions.each_ref().map(String::as_str));
    let merged = paths[3].clone();
    let (mut window, resolved) = mergetool(paths);
    let untouched = |window: &Window| {
        assert!(says(window, "Save an unfinished merge?"), "{:#?}", names(window, ""));
        assert_eq!(std::fs::read_to_string(&merged).unwrap(), "<<<<<<<\n");
        assert!(!resolved.load(Ordering::Relaxed));
    };
    click(&mut window, "Save");
    untouched(&window);
    click(&mut window, "Go back");
    desktop::answers::next_path(&merged);
    click(&mut window, "Result options");
    click(&mut window, "Export copy…");
    untouched(&window);
    click(&mut window, "Go back");
    // The same file again, if the disk ignores case.
    let respelled = dir.path().join("MERGED");
    if respelled.exists() {
        desktop::answers::next_path(&respelled);
        click(&mut window, "Result options");
        click(&mut window, "Export copy…");
        untouched(&window);
        click(&mut window, "Go back");
    }
    click(&mut window, "Use B's version at line 35");
    click(&mut window, "Undo");
    click(&mut window, "Result options");
    click(&mut window, "Start over from");
    click(&mut window, "Start empty");
    click(&mut window, "Save result, then continue");
    untouched(&window);
    click(&mut window, "Go back");
    assert_ne!(result(&window), "", "the question that waited for the save is gone too");
    request_close(&mut window);
    click(&mut window, &format!("Save and return to Git {}", keys::save_label()));
    untouched(&window);
    click(&mut window, "Go back");
    assert!(!window.state().modal_active());

    start_over(&mut window, "Start empty");
    assert_eq!(result(&window), "");
    press(&mut window, Modifiers::COMMAND, Key::S);
    assert!(says(&window, "Save an empty file?") && !resolved.load(Ordering::Relaxed));
    click(&mut window, "Go back");

    // Somewhere else is a copy, and says nothing to Git.
    let copy = dir.path().join("copy");
    desktop::answers::next_path(&copy);
    click(&mut window, "Result options");
    click(&mut window, "Export copy…");
    assert!(!window.state().modal_active() && copy.exists() && !resolved.load(Ordering::Relaxed));
}

/// Put the cursor into the result, at one end of the line that begins like this.
fn cursor_at(window: &mut Window, line: &str, behind: bool) {
    let Some(i) = window.state().result_panel() else { return };
    let (text, id) = (text(window, i), window.state().panels[i].editor_id());
    let Some(start) = text.find(line) else { return };
    let end = if behind { text[start..].find('\n').map_or(text.len(), |len| start + len) } else { start };
    let cursor = egui::text::CCursor::new(text[..end].chars().count());
    let mut state = egui::text_edit::TextEditState::load(&window.ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
    state.store(&window.ctx, id);
    window.ctx.memory_mut(|memory| memory.request_focus(id));
    window.step();
}

/// Whatever is pressed and typed, a text that lacks a change gets into Git's file
/// only through the answer "Save anyway". What it lacks is read off its lines here,
/// and not worked out by the rules of the window. See `random_use` for longer runs.
#[test]
fn random_use_never_saves_an_unfinished_merge_unasked() {
    let lacks = |text: &str| {
        let original = |n: &usize| text.lines().any(|line| line == format!("line {n}"));
        text.is_empty() || OURS.iter().chain(THEIRS).any(original)
    };
    let versions = sixty_line_versions();
    let (seeds, steps) = runs();
    let (mut asked, mut saved) = (0, 0);
    for seed in seeds {
        let dir = tempfile::tempdir().unwrap();
        let paths = handed_over(dir.path(), versions.each_ref().map(String::as_str));
        let merged = paths[3].clone();
        let (mut window, _) = mergetool(paths);
        let mut random = Random::new(seed);
        let (mut log, mut accepted) = (Vec::new(), Vec::new());
        for step in 0..steps {
            let before = std::fs::read_to_string(&merged).unwrap();
            let shortcut = |window: &mut Window, key| {
                window.key_press_modifiers(Modifiers::COMMAND, key);
                format!("⌘{key:?}")
            };
            log.push(match random.below(20) {
                0..=10 => press_any_control(&mut window, &mut random),
                11..=13 => shortcut(&mut window, Key::S),
                14 => shortcut(&mut window, Key::Z),
                15 | 16 => {
                    window.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Enter);
                    "take".into()
                }
                17 => {
                    let (typed, behind) = random.one_of(&[("x", false), ("a note\n", false), ("\na note", true)]);
                    let changed = random.one_of(&[OURS, THEIRS]);
                    let line = format!("line {}", random.one_of(changed));
                    cursor_at(&mut window, &line, behind);
                    window.event(egui::Event::Text(typed.into()));
                    format!("type {typed:?} {} {line}", if behind { "behind" } else { "before" })
                }
                18 => {
                    desktop::answers::next_path(&merged);
                    "answer the next file dialog with Git's file".into()
                }
                _ => {
                    window.input_mut().viewports.get_mut(&egui::ViewportId::ROOT).unwrap().events.push(egui::ViewportEvent::Close);
                    "ask to close".into()
                }
            });
            for _ in 0..=random.below(3) {
                window.step();
                std::thread::sleep(Duration::from_millis(2));
            }
            asked += usize::from(matches!(window.state().dialog, Some(Dialog::SaveUnfinished { .. })));
            let after = std::fs::read_to_string(&merged).unwrap();
            if log[step].contains("Save anyway") {
                accepted.push(after.clone());
            }
            if after != before {
                saved += 1;
                let steps = log[log.len().saturating_sub(14)..].join("\n  ");
                assert!(!lacks(&after) || accepted.contains(&after), "seed {seed}, step {step}: saved\n{after}\nafter\n  {steps}");
            }
        }
    }
    assert!(asked > 0 && saved > 0, "asked {asked} times and saved {saved} times");
}

/// What a merge has to get right whatever the files look like: the changes of
/// both sides are in the commit, byte for byte.
#[test]
fn a_merge_keeps_line_endings_a_missing_last_newline_and_files_both_sides_added() {
    let (base, ours, theirs) = ("a\nb\nc\nd\ne\nf\ng\nh", "a\nB\nc\nd\nours\nf\ng\nh", "a\nb\nc\nd\ntheirs\nf\ng\nH");
    let crlf = |text: &str| text.replace('\n', "\r\n");
    let resolved = [&[TRUSTED[0], ("mergetool.hideResolved", "true")], TRUSTED].map(<[_]>::to_vec);
    let whole = (base.to_owned(), ours.to_owned(), theirs.to_owned(), "a\nB\nc\nd\ntheirs\nf\ng\nH".to_owned());
    let cases = [
        ("no last newline", Some(whole.0.clone()), whole.1.clone(), whole.2.clone(), whole.3.clone(), &resolved[1]),
        ("what Git resolved is hidden", Some(whole.0.clone()), whole.1.clone(), whole.2.clone(), whole.3.clone(), &resolved[0]),
        ("CRLF", Some(crlf(base)), crlf(ours), crlf(theirs), crlf(&whole.3), &resolved[1]),
        ("both added it", None, "ours\nsame\n".into(), "theirs\nsame\n".into(), "theirs\nsame\n".into(), &resolved[1]),
    ];
    for (name, base, ours, theirs, expected, settings) in cases {
        let conflict = Conflict { base: base.as_deref(), ours: &ours, theirs: &theirs, settings };
        let (repo, output) = git_mergetool(conflict, |paths| {
            let (mut window, resolved) = mergetool(paths);
            assert!(says(&window, "1 conflict left · not saved"), "{name}: {:?}", result(&window));
            assert_eq!(says(&window, "Git merged"), base.is_some(), "{name}: there was nothing to merge without an ancestor");
            click(&mut window, "C · ");
            click(&mut window, "Use C's version");
            assert!(says(&window, "no conflict left · save to finish"), "{name}: {:?}", result(&window));
            click(&mut window, "Save");
            assert!(!window.state().modal_active(), "{name}");
            exit_status(&resolved)
        });
        assert!(output.status.success(), "{name}: {output:?}");
        assert_eq!(staged(repo.path()), expected, "{name}");
    }
}

/// Git has nothing to ask then, but it waits for a save all the same.
#[test]
fn a_merge_without_a_conflict_says_that_it_only_has_to_be_saved() {
    for (ours, theirs, merged) in [("1\nb\nc\n", "a\nb\n3\n", "1\nb\n3\n"), ("x\nb\nc\n", "x\nb\nc\n", "x\nb\nc\n")] {
        let dir = tempfile::tempdir().unwrap();
        let paths = handed_over(dir.path(), ["a\nb\nc\n", ours, theirs]);
        let target = paths[3].clone();
        let (mut window, resolved) = mergetool(paths);
        assert_eq!(result(&window), merged);
        assert!(says(&window, "no conflict left · save to finish"));
        assert!(!resolved.load(Ordering::Relaxed), "Git may not take this for a decision");
        request_close(&mut window);
        assert!(window.state().modal_active(), "closing now would leave the merge unfinished");
        click(&mut window, "Keep working");
        click(&mut window, "Save");
        assert!(!window.state().modal_active() && resolved.load(Ordering::Relaxed));
        assert_eq!(std::fs::read_to_string(target).unwrap(), merged);
    }
}

/// Nothing is guessed then: the result is the ancestor, and the window says so.
#[test]
fn a_merge_that_cannot_be_computed_starts_as_the_original_and_says_so() {
    // Either side fits in a panel, and both together do not.
    let dir = tempfile::tempdir().unwrap();
    let base = "a line of forty characters, with its end\n".repeat(65_000);
    let added = "and a line that only one of them has got\n".repeat(22_000);
    let paths = handed_over(dir.path(), [&base, &(added.clone() + &base), &(base.clone() + &added)]);
    let [ancestor, ours, theirs, merged] = paths;
    let (mut app, _) = test_mergetool_app(&[ancestor, ours, theirs], merged.clone());
    let i = app.result_panel().unwrap();
    assert!(app.panels[i].text == base);
    assert!(app.merge_status().unwrap().text.contains("With the changes of both sides, the file is larger than 4 MB."));
    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::NeedsConfirmation);

    let versions = sixty_line_versions();
    let (mut window, _) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    window.state_mut().mergetool.as_mut().unwrap().versions = Err("The reason.".into());
    window.state_mut().start_merge();
    settle(&mut window);
    assert_eq!(result(&window), versions[0]);
    assert!(says(&window, "Git could not merge the two sides, so the result starts as the original text."));
    assert!(!says(&window, "Git merged") && !says(&window, "conflict left"));
    press(&mut window, Modifiers::COMMAND, Key::S);
    assert!(says(&window, "Save without a check?") && says(&window, "The reason."));
    assert_eq!(std::fs::read_to_string(&merged).unwrap(), "<<<<<<<\n");
    click(&mut window, "Save anyway");
    assert_eq!(std::fs::read_to_string(&merged).unwrap(), versions[0]);
}

/// Half of what "C's version" had to offer was to throw B's changes away.
#[test]
fn a_take_that_only_removes_a_change_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let versions = sixty_line_versions();
    let (mut window, _) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    click(&mut window, "C · ");
    assert_eq!(names(&window, "Use C's version").len(), 1);
    let (name, details) = described(&window, "Use C's version at line 35");
    assert!(name.ends_with("theirs"), "{name}");
    assert!(details.contains("Replace these lines of Result with theirs's.") && details.ends_with("B changed these lines too."), "{details}");
    let restoring = names(&window, "Restore the original text at line");
    assert_eq!(restoring.len(), OURS.len() - 1, "{restoring:?}");
    let (_, details) = described(&window, "Restore the original text at line 15");
    assert!(details.starts_with("C did not change these lines. Taking them removes the change"), "{details}");
    assert!(says(&window, "1 change from C · 4 where C kept the original text"));
    // The shortcut never does that, so only the other button may name it.
    for (button, about, has_shortcut) in [
        ("Use C's version at line 35", "Replace these lines of Result", true),
        ("Restore the original text at line ", "C did not change these lines.", false),
    ] {
        let at = places(&window).into_iter().find(|(_, name, rect)| name.starts_with(button) && window.ctx.content_rect().contains_rect(*rect));
        window.hover_at(at.expect("a button in view").2.center());
        window.run_steps(6);
        assert!(says(&window, about), "{button} explains nothing");
        assert_eq!(says(&window, &format!("  {}", keys::take_label())), has_shortcut, "{button}");
    }

    // Somebody's decision about a conflict is not replaced without a word either.
    click(&mut window, "Use C's version at line 35");
    click(&mut window, "B · ");
    assert!(says(&window, "replaces the change from C"));
    let (_, details) = described(&window, "Use B's version at line 35");
    assert!(details.contains("The change from C is there now, and will be gone."), "{details}");
    let i = window.state().result_panel().unwrap();
    let mine = result(&window).replace("line 35 changed by theirs", "line 35 in my words");
    let ctx = window.ctx.clone();
    window.state_mut().write_result(i, mine, &ctx);
    settle(&mut window);
    assert!(says(&window, "replaces what the result has") && !says(&window, "replaces the change from C"));
}

/// Where lines are all the same, the diff on screen can show an added one in another
/// place than the comparison with the original text does.
#[test]
fn a_row_added_among_equal_ones_is_a_change_of_that_version() {
    let row = "  - { name: worker, retries: 3 }\n";
    let table = |rows: usize, end: &str| format!("pool:\n{}{end}\n", row.repeat(rows));
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a", &table(60, "end: true")), file(dir.path(), "b", &table(61, "end: true"))];
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    assert!(says(&window, "1 change from B") && names(&window, "Restore").is_empty(), "{:#?}", names(&window, ""));
    click(&mut window, "Use B's version");
    assert_eq!(result(&window), table(61, "end: true"));

    // Both sides added the same row, and one of them changed the line below it as well.
    let versions = [table(60, "end: true"), table(61, "end: true"), table(61, "end: false")];
    let (mut window, resolved) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    assert!(says(&window, "1 conflict left"), "{:?}", result(&window));
    click(&mut window, "C · ");
    assert!(names(&window, "Restore").is_empty(), "{:#?}", names(&window, ""));
    click(&mut window, "Use C's version");
    assert_eq!(result(&window), table(61, "end: false"));
    click(&mut window, "Save");
    assert!(!window.state().modal_active() && resolved.load(Ordering::Relaxed));
}

/// Two additions in one place leave no line of the result that could be marked as
/// undecided. Work on the lines around them is not a decision.
#[test]
fn a_typo_fixed_beside_an_undecided_addition_does_not_decide_it() {
    let dir = tempfile::tempdir().unwrap();
    let base = sixty_lines(&[]);
    let added = |by: &str| base.replace("line 5\n", &format!("line 5\nadded by {by}\n"));
    let versions = [base.clone(), added("ours"), added("theirs")];
    let (mut window, resolved) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    assert!(says(&window, "1 conflict left · not saved"));
    let i = window.state().result_panel().unwrap();
    let ctx = window.ctx.clone();
    window.state_mut().write_result(i, base.replace("line 5\n", "line five\n"), &ctx);
    settle(&mut window);
    assert!(says(&window, "1 conflict left · not saved"));
    press(&mut window, Modifiers::COMMAND, Key::S);
    let question = "B and C both added something after line 5. The result has neither.";
    assert!(says(&window, question) && !resolved.load(Ordering::Relaxed), "{:#?}", names(&window, ""));
    click(&mut window, "Go back");
    click(&mut window, "Use B's version");
    assert!(says(&window, "no conflict left · save to finish"), "{:?}", result(&window));
}

/// The note stands beside the lines in dispute, and they are still the original text.
#[test]
fn a_note_typed_above_an_undecided_conflict_does_not_decide_it() {
    let dir = tempfile::tempdir().unwrap();
    let [base, ours, theirs] = ["10", "20", "30"].map(|seconds| format!("[limits]\ntimeout = {seconds}\nretries = 3\n"));
    let (mut window, resolved) = mergetool(handed_over(dir.path(), [&base, &ours, &theirs]));
    assert!(says(&window, "1 conflict left · not saved"));
    type_into(&mut window, "Result editor", "");
    press(&mut window, Modifiers::COMMAND, Key::ArrowUp);
    press(&mut window, Modifiers::COMMAND, Key::ArrowRight);
    press(&mut window, Modifiers::NONE, Key::Enter);
    window.event(egui::Event::Text("# in seconds".into()));
    settle(&mut window);
    assert_eq!(result(&window), base.replace("[limits]\n", "[limits]\n# in seconds\n"));
    assert!(says(&window, "1 conflict left · not saved"));
    press(&mut window, Modifiers::COMMAND, Key::S);
    assert!(says(&window, "Line 3 is still the original text. B and C both changed it."), "{:#?}", names(&window, ""));
    assert!(!resolved.load(Ordering::Relaxed));
    click(&mut window, "Go back");
    click(&mut window, "Use B's version");
    assert!(says(&window, "no conflict left · save to finish"), "{:?}", result(&window));
}

/// With an empty panel on screen nothing is compared, so nobody knows what an edit decides.
#[test]
fn a_merge_is_not_counted_any_more_after_an_edit_that_nothing_compares() {
    let dir = tempfile::tempdir().unwrap();
    let [base, ours, theirs] = ["10", "20", "30"].map(|seconds| format!("[limits]\ntimeout = {seconds}\nretries = 3\n"));
    let (mut window, _) = mergetool(handed_over(dir.path(), [&base, &ours, &theirs]));
    assert!(says(&window, "1 conflict left · not saved"));
    click(&mut window, "+ Panel");
    press(&mut window, Modifiers::COMMAND, Key::Num5);
    settle(&mut window);
    assert!(!window.state().compares(), "an empty panel is beside the result");
    assert!(says(&window, "1 conflict left · not saved"), "nothing was typed yet");
    let i = window.state().result_panel().unwrap();
    let decided = result(&window).replace("timeout = 10", "timeout = 25");
    window.state_mut().panels[i].accept_edit(decided).unwrap();
    window.state_mut().result_edited(i);
    settle(&mut window);
    assert!(!says(&window, "conflict left") && says(&window, "not saved"), "{:#?}", names(&window, ""));
    click(&mut window, "B · ");
    settle(&mut window);
    assert!(says(&window, "no conflict left · save to finish"), "{:#?}", names(&window, ""));
}

/// The panels are only what is on screen. What a merge is made of came from Git.
#[test]
fn a_merge_is_measured_against_git_s_files_whatever_happens_to_their_panels() {
    let dir = tempfile::tempdir().unwrap();
    let versions = sixty_line_versions();
    let (mut window, _) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    click(&mut window, "C · ");
    // In line 5. B changed it, and C has it as Git's ancestor does.
    type_into(&mut window, "Panel A editor", "");
    for _ in 0..4 {
        press(&mut window, Modifiers::NONE, Key::ArrowDown);
    }
    window.event(egui::Event::Text(" typed".into()));
    settle(&mut window);
    assert!(!text(&window, 0).contains("line 5\n"));
    assert_eq!(names(&window, "Restore the original text").len(), 4);
    click(&mut window, "Panel A options");
    click(&mut window, "Remove panel");
    click(&mut window, "Remove panel");
    // B and C are A and B now, and the texts have to follow.
    assert_eq!(window.state().panels.len(), 3);
    assert_eq!(names(&window, "Restore the original text").len(), 4, "{:#?}", names(&window, ""));
    press(&mut window, Modifiers::COMMAND, Key::S);
    assert!(says(&window, "Line 35 is still the original text. A and B both changed it."));
}

pub(super) fn three_versions(dir: &Path) -> Vec<PathBuf> {
    let versions = [("a.txt", ""), ("b.txt", "b"), ("c.txt", "c")];
    // B changed four lines and C three. Line 9 is in both, and lines 20 and 21 touch.
    let changed = |who: &str, n: usize| match who {
        "b" => [3, 9, 20, 30].contains(&n),
        "c" => [9, 21, 40].contains(&n),
        _ => false,
    };
    versions.map(|(name, who)| {
        let lines = (1..=45).map(|n| if changed(who, n) { format!("line {n} by {who}\n") } else { format!("line {n}\n") });
        file(dir, name, &lines.collect::<String>())
    }).to_vec()
}

/// "Take all" is for what nobody has to think about.
#[test]
fn taking_all_changes_of_a_version_leaves_out_what_would_replace_something() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: three_versions(dir.path()), combine: true, ..Launch::default() });
    assert!(says(&window, "4 changes from B") && !says(&window, "B kept"));
    let start = result(&window).to_owned();
    click(&mut window, "Take all 4");
    assert_eq!(result(&window), text(&window, 1));

    // C has a change in B's line 9, one right beside B's line 20, and one of its own.
    click(&mut window, "C · ");
    assert!(says(&window, "3 changes from C · 2 where C kept A's text"), "{:#?}", names(&window, ""));
    assert!(says(&window, "also restores original text") && says(&window, "replaces what the result has"));
    assert_eq!(names(&window, "Restore A's text at line").len(), 2);
    assert!(names(&window, "Take ").is_empty(), "a single change has its own button");
    click(&mut window, "Use C's version at line 40");
    let both = result(&window).to_owned();
    assert!(both.contains("line 9 by b\n") && both.contains("line 20 by b\nline 21\n") && both.contains("line 40 by c\n"));

    click(&mut window, "Undo");
    assert_eq!(result(&window), text(&window, 1));
    click(&mut window, "Undo");
    assert_eq!(result(&window), start, "the four changes were one step");
}

#[test]
fn a_button_that_takes_some_of_the_changes_says_how_many() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: three_versions(dir.path()), combine: true, ..Launch::default() });
    click(&mut window, "C · ");
    click(&mut window, "Use C's version at line 9");
    click(&mut window, "B · ");
    assert!(says(&window, "4 changes from B"));
    click(&mut window, "Take 3 of 4");
    let both = result(&window);
    assert!(both.contains("line 9 by c\n") && both.contains("line 3 by b\n") && both.contains("line 30 by b\n"), "{both}");
    assert!(says(&window, "1 change from B"));
}

/// C has nothing to offer there: its own change is in the result already.
#[test]
fn work_beside_a_change_that_was_taken_is_not_offered_as_that_version() {
    let dir = tempfile::tempdir().unwrap();
    for (typed, behind) in [("\na note", true), ("a note\n", false)] {
        let mut window = open(plain(), Launch { files: three_versions(dir.path()), combine: true, ..Launch::default() });
        click(&mut window, "C · ");
        click(&mut window, "Take all 3");
        assert_eq!(result(&window), text(&window, 2));
        cursor_at(&mut window, "line 40 by c", behind);
        window.event(egui::Event::Text(typed.into()));
        settle(&mut window);
        assert!(result(&window).contains("a note\n"));
        assert_eq!(names(&window, "Use C's version"), [""; 0], "{typed:?}");
        assert_eq!(names(&window, "Restore A's text at line").len(), 1, "{typed:?}");
        assert!(says(&window, "Nothing to take from C · 1 where C kept A's text"), "{:#?}", names(&window, ""));
    }
}

/// Then nobody knows what a take puts back, so the buttons promise nothing.
#[test]
fn an_edited_starting_point_no_longer_names_the_buttons() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: three_versions(dir.path()), combine: true, ..Launch::default() });
    click(&mut window, "Take all 4");
    click(&mut window, "C · ");
    assert_eq!(names(&window, "Restore A's text").len(), 2);
    type_into(&mut window, "Panel A editor", "typed ");
    settle(&mut window);
    assert_eq!((names(&window, "Restore"), names(&window, "Take")), (vec![], vec![]));
    assert_eq!(names(&window, "Use C's version").len(), 5);
    assert!(says(&window, "5 differences from C"));
}

/// Comparing with it again, reading its file again or a typo taken back leaves it the
/// text that the result was started from.
#[test]
fn a_starting_point_with_the_same_text_keeps_naming_the_buttons() {
    let dir = tempfile::tempdir().unwrap();
    let files = three_versions(dir.path());
    let mut window = open(plain(), Launch { files: files.clone(), combine: true, ..Launch::default() });
    click(&mut window, "Take all 4");
    let named = |window: &mut Window, after: &str| {
        click(window, "C · ");
        let buttons = names(window, "Restore A's text").len();
        assert!(buttons == 2 && says(window, "3 changes from C · 2 where C kept A's text"), "{after}: {:#?}", names(window, ""));
    };
    named(&mut window, "at first");
    click(&mut window, "A · ");
    press(&mut window, Modifiers::COMMAND, Key::Enter);
    settle(&mut window);
    named(&mut window, "Compare");
    for choice in ["Reload from disk", "Language", "Detect automatically"] {
        if choice == "Reload from disk" {
            click(&mut window, "Panel A options");
            click(&mut window, choice);
        } else {
            click(&mut window, "Panel A language");
            if choice == "Language" {
                type_into(&mut window, "Language of panel A", "rs");
                press(&mut window, Modifiers::NONE, Key::Escape);
            } else {
                click(&mut window, choice);
            }
        }
        settle(&mut window);
        named(&mut window, choice);
    }
    // An editor that saves by replacing the file leaves it missing for a moment.
    let text = std::fs::read_to_string(&files[0]).unwrap();
    for contents in [None, Some(&text)] {
        match contents {
            None => std::fs::remove_file(&files[0]).unwrap(),
            Some(text) => std::fs::write(&files[0], text).unwrap(),
        }
        click(&mut window, "Panel A options");
        click(&mut window, "Reload from disk");
        settle(&mut window);
    }
    named(&mut window, "a file that came back");
    type_into(&mut window, "Panel A editor", "x");
    settle(&mut window);
    click(&mut window, "C · ");
    assert_eq!(names(&window, "Restore"), [""; 0]);
    type_into(&mut window, "Panel A editor", "");
    press(&mut window, Modifiers::COMMAND, Key::Z);
    settle(&mut window);
    named(&mut window, "an edit taken back");
}

#[test]
fn a_narrow_strip_leaves_out_the_second_half_of_the_count() {
    let dir = tempfile::tempdir().unwrap();
    let versions = sixty_line_versions();
    let [base, ours, theirs, merged] = handed_over(dir.path(), versions.each_ref().map(String::as_str));
    let launch = Launch {
        files: vec![base, ours, theirs],
        mergetool: Some(MergeTool { merged, resolved: Arc::default() }),
        ..Launch::default()
    };
    let mut window = open_sized(Vec2::new(720.0, 480.0), plain(), launch);
    let drawn = |window: &Window, says: &str| texts(window).iter().any(|text| text.says == says);
    let (short, whole) = ("1 change from B", "1 change from B · 4 where B kept the original text");
    assert!(drawn(&window, short) && !drawn(&window, whole));
    assert!(says(&window, whole), "a screen reader has the room");
    window.set_size(Vec2::new(1240.0, 860.0));
    settle(&mut window);
    assert!(drawn(&window, whole));
}

/// There is a lot to read before there is anything to type, and a letter in the
/// result also takes the history of takes with it.
#[test]
fn a_result_starts_with_the_keyboard_on_the_diff_where_a_stray_key_does_nothing() {
    type Way = (&'static str, fn(&Path) -> Window);
    let ways: [Way; 3] = [
        ("a merge", |dir| mergetool(handed_over(dir, sixty_line_versions().each_ref().map(String::as_str))).0),
        ("--combine", |dir| open(plain(), Launch { files: three_versions(dir), combine: true, ..Launch::default() })),
        ("Combine…", |dir| {
            let mut window = open(plain(), Launch { files: three_versions(dir), ..Launch::default() });
            type_into(&mut window, "Panel B editor", "typed ");
            click(&mut window, "Combine…");
            start_from(&mut window, "A · a.txt");
            window
        }),
    ];
    let dir = tempfile::tempdir().unwrap();
    for (how, open) in ways {
        let mut window = open(dir.path());
        assert!(keyboard_is_on_the_diff(&window), "{how}: {:?}", window.ctx.memory(|memory| memory.focused()));
        let texts = |window: &Window| window.state().panels.iter().map(|panel| panel.text.clone()).collect::<Vec<_>>();
        press(&mut window, Modifiers::COMMAND | Modifiers::SHIFT, Key::Enter);
        let before = texts(&window);
        window.event(egui::Event::Text("x".into()));
        for key in [Key::X, Key::Space, Key::Enter, Key::Backspace, Key::Delete] {
            press(&mut window, Modifiers::NONE, key);
        }
        assert!(texts(&window) == before, "{how}: a stray key changed a text");
        press(&mut window, Modifiers::COMMAND, Key::Z);
        assert!(texts(&window) != before, "{how}: the take can still be undone");
    }
}

/// The diff takes the keyboard when it is there, which can be a while after the
/// result was started. Somebody who is typing by then goes on typing.
#[test]
fn the_diff_does_not_take_the_keyboard_from_somebody_who_uses_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: three_versions(dir.path()), ..Launch::default() });
    window.state_mut().start_result(Some(0));
    window.state_mut().renders.cache.clear();
    window.step();
    type_into(&mut window, "Panel C editor", "typed ");
    settle(&mut window);
    window.event(egui::Event::Text("and more ".into()));
    settle(&mut window);
    assert!(text(&window, 2).contains("typed and more "), "{:?}", text(&window, 2));
    assert!(!keyboard_is_on_the_diff(&window));
}

/// The diff of a merge shows changed lines only, so the texts have to show where they are.
#[test]
fn the_result_and_the_version_beside_it_go_to_the_difference_and_mark_it() {
    let dir = tempfile::tempdir().unwrap();
    let versions = sixty_line_versions();
    let (mut window, _) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    let result = window.state().result_panel().unwrap();
    let place = |line: &str, number: &str| (vec![line.to_owned()], vec![number.to_owned()]);
    let nothing = (vec![], vec![]);
    assert_eq!(marked(&window, result), place("line 35", "line 35"), "the conflict is where the work begins");
    assert_eq!(marked(&window, 1), place("line 35 changed by ours", "line 35"));
    assert_eq!(marked(&window, 2), nothing);

    click(&mut window, "Next difference");
    assert_eq!(marked(&window, result), place("line 45 changed by theirs", "line 45"));
    assert_eq!(marked(&window, 1), place("line 45", "line 45"));
    press(&mut window, Modifiers::COMMAND | Modifiers::ALT, Key::ArrowUp);
    assert_eq!(marked(&window, result), place("line 35", "line 35"));

    click(&mut window, "C · ");
    assert_eq!(marked(&window, 2), place("line 35 changed by theirs", "line 35"), "the other side of the conflict");
    assert_eq!((marked(&window, result), marked(&window, 1)), (place("line 35", "line 35"), nothing.clone()));
    click_on(&mut window, "line 25");
    assert_eq!(marked(&window, 2), place("line 25", "line 25"), "a click on the line number");
    click(&mut window, "Use C's version at line 35");
    assert_eq!(marked(&window, result), place("line 35 changed by theirs", "line 35"), "what was taken");
    assert_eq!(marked(&window, 2), place("line 35 changed by theirs", "line 35"));

    type_in_view(&mut window, result, "typed ");
    assert_eq!(marked(&window, result), nothing, "another text has other lines");
    assert_eq!(marked(&window, 2), place("line 35 changed by theirs", "line 35"));
}

/// The two sides of a conflict are compared by going back and forth between them.
/// Where only one side has a difference, the other one is left as it was.
#[test]
fn the_sides_of_a_merge_open_at_the_same_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let versions = sixty_line_versions();
    let (mut window, _) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    let at = |window: &Window, n: usize, line: usize| {
        let place = format!("Difference {n} of 5: line {line} ");
        assert!(says(window, &place), "not {place}: {:#?}", names(window, "Difference"));
    };
    at(&window, 3, 35);
    press(&mut window, Modifiers::COMMAND, Key::Num3);
    assert_eq!(window.state().shown, 2);
    at(&window, 4, 35);
    click(&mut window, "Next difference");
    at(&window, 5, 50);
    click(&mut window, "Next difference");
    at(&window, 1, 5);
    click(&mut window, "B · ");
    at(&window, 3, 35);
    click(&mut window, "Next difference");
    at(&window, 4, 45);
    click(&mut window, "C · ");
    at(&window, 1, 5);

    // An ordinary comparison has nothing that both of them changed for certain.
    let files = three_versions(dir.path());
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    click(&mut window, "Next difference");
    click(&mut window, "C · ");
    assert!(says(&window, "Difference 1 of 3: line 9 "), "{:#?}", names(&window, "Difference"));
}

/// The number is there to be read, and so is the line.
#[test]
fn the_number_of_a_marked_line_stands_beside_its_text() {
    let dir = tempfile::tempdir().unwrap();
    let long = "word ".repeat(70);
    let files = vec![file(dir.path(), "a", "one\ntwo\nthree\n"), file(dir.path(), "b", &format!("one\n{long}\nthree\n"))];
    let mut window = open_sized(Vec2::new(1240.0, 1400.0), plain(), Launch { files, combine: true, ..Launch::default() });
    click_on(&mut window, "line 2");
    let Drawn { rows, tints, numbers } = drawn(&window, 1);
    let ([(number, _)], [tint]) = (&numbers[..], &tints[..]) else { panic!("{numbers:?} {tints:?}") };
    let line: Vec<_> = rows.iter().filter(|(_, text)| text.starts_with("word")).collect();
    assert!(line.len() > 2 && line[0].0.right() > number.left(), "the first row has to be full: {rows:?}");
    assert!(rows.iter().all(|(row, _)| !row.shrink(1.0).intersects(*number)), "{number:?} covers one of {rows:?}");
    assert!(tint.y_range().contains(number.center().y), "{number:?} is not at the line in {tint:?}");
}

/// The first line of a place can be too long to have anything beside it.
#[test]
fn the_number_is_that_of_the_line_it_stands_beside() {
    let dir = tempfile::tempdir().unwrap();
    let files = [("a", "two\nthree"), ("b", &format!("{}\nshort", "word ".repeat(30)))]
        .map(|(name, changed)| file(dir.path(), name, &format!("one\n{changed}\nfour\n"))).to_vec();
    let mut window = open_sized(Vec2::new(1240.0, 1400.0), plain(), Launch { files, combine: true, ..Launch::default() });
    click_on(&mut window, "line 2");
    for (i, beside, says) in [(1, "short", "line 3"), (2, "two", "line 2")] {
        let Drawn { rows, numbers, .. } = drawn(&window, i);
        let [(number, name)] = &numbers[..] else { panic!("{numbers:?}") };
        let (_, row) = rows.iter().find(|(row, _)| row.y_range().contains(number.center().y)).unwrap();
        assert_eq!([row.trim_end(), name.as_str()], [beside, says]);
    }
}

#[test]
fn an_editor_somebody_is_typing_in_stays_where_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let versions = sixty_line_versions();
    let (mut window, _) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    let result = window.state().result_panel().unwrap();
    let top = |window: &Window, i: usize| window.ctx.read_response(window.state().panels[i].editor_id()).unwrap().rect.top();
    type_in_view(&mut window, result, "typed ");
    let (in_result, in_version) = (top(&window, result), top(&window, 1));
    press(&mut window, Modifiers::COMMAND | Modifiers::ALT, Key::ArrowDown);
    press(&mut window, Modifiers::COMMAND | Modifiers::ALT, Key::ArrowDown);
    assert_eq!(top(&window, result), in_result, "the text moved away under the cursor");
    assert_ne!(top(&window, 1), in_version, "the version beside it went to the difference");
}

/// A line that is gone has no rows to tint, but it has a place.
#[test]
fn a_place_between_two_lines_is_marked_too() {
    let dir = tempfile::tempdir().unwrap();
    let lines = |without: usize| (1..=60).filter(|n| *n != without).map(|n| format!("line {n}\n")).collect::<String>();
    let files = vec![file(dir.path(), "a", &lines(40)), file(dir.path(), "b", &lines(0))];
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    let result = window.state().result_panel().unwrap();
    click_on(&mut window, "line 40");
    assert_eq!(marked(&window, 1), (vec!["line 40".into()], vec!["line 40".into()]));
    let (rows, numbers) = marked(&window, result);
    assert!(rows.is_empty() && numbers == ["line 40"], "{rows:?} {numbers:?}");
    click(&mut window, "Use B's version");
    assert_eq!(marked(&window, result), (vec!["line 40".into()], vec!["line 40".into()]));
}

/// ⌘⇧Enter, pressed until nothing happens, brings in what the version adds. It must not
/// go on and remove or replace what the other side did. That has a button.
#[test]
fn the_take_shortcut_goes_from_change_to_change_and_replaces_nothing() {
    let take = |window: &mut Window| press(window, Modifiers::COMMAND | Modifiers::SHIFT, Key::Enter);
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: three_versions(dir.path()), combine: true, ..Launch::default() });
    click(&mut window, "Take all 4");
    click(&mut window, "C · ");
    assert!(says(&window, "Difference 1 of 5: line 3 "), "{:#?}", names(&window, "Difference"));
    let before = result(&window).to_owned();
    take(&mut window);
    assert_eq!(result(&window), before, "line 3 is B's change");
    // Lines 9 and 21 would cost a change of B's.
    assert!(says(&window, "Difference 5 of 5: line 40 "), "{:#?}", names(&window, "Difference"));
    take(&mut window);
    let taken = before.replace("line 40\n", "line 40 by c\n");
    assert_eq!(result(&window), taken);
    for _ in 0..3 {
        take(&mut window);
        assert_eq!(result(&window), taken);
        assert!(says(&window, "What is left in panel C would replace something in the result. Use its button for that."));
    }
    click(&mut window, "Use C's version at line 9");
    click(&mut window, "Restore A's text at line 3 ");
    assert_eq!(result(&window), taken.replace("line 9 by b", "line 9 by c").replace("line 3 by b", "line 3"));

    click(&mut window, "Use C's version at line 20");
    take(&mut window);
    assert!(says(&window, "There is nothing left to take from panel C"), "{:#?}", names(&window, ""));
}

/// The first conflict is decided for B, and the second for C with the shortcut.
#[test]
fn the_take_shortcut_does_not_decide_a_conflict_again() {
    let dir = tempfile::tempdir().unwrap();
    let base = sixty_lines(&[]);
    let versions = [base.clone(), sixty_lines(&[(&[5, 35], "ours")]), sixty_lines(&[(&[5, 35], "theirs")])];
    let (mut window, _) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    click(&mut window, "Use B's version at line 5");
    click(&mut window, "C · ");
    for _ in 0..4 {
        press(&mut window, Modifiers::COMMAND | Modifiers::SHIFT, Key::Enter);
    }
    let decided = base.replace("line 5\n", "line 5 changed by ours\n").replace("line 35\n", "line 35 changed by theirs\n");
    assert_eq!(result(&window), decided);
    assert!(says(&window, "no conflict left · save to finish"));
}

/// The diff has the changed lines only. What it says "No matches" about can be
/// anywhere else in the result.
#[test]
fn find_goes_to_a_text_that_only_the_result_has() {
    let dir = tempfile::tempdir().unwrap();
    let mut versions = sixty_line_versions();
    for version in &mut versions {
        *version = version.replace("line 12\n", "needle, größer\n").replace("line 48\n", "a needle\n");
    }
    let (mut window, _) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    let result = window.state().result_panel().unwrap();
    press(&mut window, Modifiers::COMMAND, Key::F);
    window.event(egui::Event::Text("line 35".into()));
    settle(&mut window);
    assert!(names(&window, "Find in the result").is_empty(), "the diff has it");
    press(&mut window, Modifiers::COMMAND, Key::A);
    window.event(egui::Event::Text("needle".into()));
    settle(&mut window);
    assert!(says(&window, "No matches"));
    let before = text(&window, result).to_owned();
    let outlined = |window: &Window| {
        rectangles(window).iter().any(|(_, rect)| rect.stroke.color == Tokens::dark().accent && rect.rect.width() < 60.0)
    };
    assert!(!outlined(&window));
    for line in ["needle, größer", "a needle", "needle, größer"] {
        click(&mut window, "Find in the result");
        assert_eq!(marked(&window, result).0, [line]);
        assert!(outlined(&window));
    }
    // Return is what goes to the next match, and must not go into the text.
    press(&mut window, Modifiers::NONE, Key::Enter);
    assert_eq!(text(&window, result), before);

    press(&mut window, Modifiers::COMMAND, Key::F);
    window.event(egui::Event::Text("nowhere".into()));
    settle(&mut window);
    assert!(says(&window, "No matches") && names(&window, "Find in the result").is_empty());
    // The next frame, still with the old diff, goes by the result as it is now.
    let typed = text(&window, result).replace("a needle", "nowhere");
    window.state_mut().panels[result].accept_edit(typed).unwrap();
    window.state_mut().result_edited(result);
    window.step();
    assert_eq!(names(&window, "Find in the result").len(), 1);
}

/// Whether pressing this closed the window.
fn closes(window: &mut Window, button: &str) -> bool {
    let control = window.get_all_by(|node| node.label().is_some_and(|name| name.starts_with(button))).next();
    control.unwrap_or_else(|| panic!("no {button}")).click();
    let mut closed = false;
    for _ in 0..3 {
        window.step();
        let viewport = &window.output().viewport_output[&egui::ViewportId::ROOT];
        closed |= viewport.commands.contains(&egui::ViewportCommand::Close);
    }
    settle(window);
    closed
}

#[test]
fn one_button_saves_for_git_and_closes_the_window() {
    let versions = sixty_line_versions();
    let dir = tempfile::tempdir().unwrap();
    let paths = handed_over(dir.path(), versions.each_ref().map(String::as_str));
    let merged = paths[3].clone();
    let (mut window, resolved) = mergetool(paths);
    // Not past the question, and not closed when the answer is to go back.
    assert!(!closes(&mut window, "Save and return to Git") && says(&window, "Save an unfinished merge?"));
    assert!(!closes(&mut window, "Go back") && !resolved.load(Ordering::Relaxed));
    click(&mut window, "Use B's version at line 35");
    std::fs::write(&merged, "from another program\n").unwrap();
    assert!(!closes(&mut window, "Save and return to Git"), "nothing was saved");
    assert!(says(&window, "changed outside delgui") && !resolved.load(Ordering::Relaxed));
    std::fs::write(&merged, "<<<<<<<\n").unwrap();
    assert!(closes(&mut window, "Save and return to Git") && resolved.load(Ordering::Relaxed));
    assert_eq!(std::fs::read_to_string(&merged).unwrap(), result(&window));

    let dir = tempfile::tempdir().unwrap();
    let (mut window, resolved) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    assert!(!closes(&mut window, "Save and return to Git"));
    assert!(closes(&mut window, "Save anyway") && resolved.load(Ordering::Relaxed), "that was the last question");
}

/// The window's own guard still looks after the other panels.
#[test]
fn returning_to_git_asks_about_unsaved_text_in_other_panels() {
    let dir = tempfile::tempdir().unwrap();
    let versions = sixty_line_versions();
    let (mut window, resolved) = mergetool(handed_over(dir.path(), versions.each_ref().map(String::as_str)));
    click(&mut window, "Use B's version at line 35");
    type_into(&mut window, "Panel A editor", "typed ");
    settle(&mut window);
    click(&mut window, "Save and return to Git");
    request_close(&mut window);
    assert!(window.state().modal_active() && says(&window, "A · base"), "{:#?}", names(&window, ""));
    assert!(resolved.load(Ordering::Relaxed), "the merge itself is saved");
}

/// The button may take the room that the state of the merge does not need, and no more.
#[test]
fn the_state_of_a_merge_is_whole_beside_its_buttons_at_any_width() {
    let dir = tempfile::tempdir().unwrap();
    let versions = sixty_line_versions();
    for (ui_pt, narrowest) in [(13.0, 720.0), (20.0, 1000.0)] {
        let [base, ours, theirs, merged] = handed_over(dir.path(), versions.each_ref().map(String::as_str));
        let tool = MergeTool { merged, resolved: Arc::default() };
        let launch = Launch { files: vec![base, ours, theirs], mergetool: Some(tool), ..Launch::default() };
        let mut window = open_sized(Vec2::new(narrowest, 700.0), Settings { ui_pt, ..plain() }, launch);
        let mut beside = Vec::new();
        for step in 0..12_u8 {
            window.set_size(Vec2::new(narrowest + 80.0 * f32::from(step), 700.0));
            settle(&mut window);
            let state = texts(&window).into_iter().find(|text| text.says.ends_with(" left · not saved")).expect("the state");
            assert_eq!(state.seen, state.row, "{ui_pt} pt, step {step}: the state is cut off");
            beside.push(!names(&window, "Save and return to Git").is_empty());
        }
        assert!(beside.is_sorted() && beside[11], "{ui_pt} pt: {beside:?}");
    }
}

/// In larger letters a small window has the button in the menu, because the state of the
/// merge needs the room.
#[test]
fn a_narrow_window_has_save_and_return_in_the_menu() {
    let dir = tempfile::tempdir().unwrap();
    let versions = sixty_line_versions();
    let [base, ours, theirs, merged] = handed_over(dir.path(), versions.each_ref().map(String::as_str));
    let tool = MergeTool { merged, resolved: Arc::default() };
    let launch = Launch { files: vec![base, ours, theirs], mergetool: Some(tool), ..Launch::default() };
    let mut window = open_sized(Vec2::new(720.0, 480.0), Settings { ui_pt: 16.0, ..plain() }, launch);
    assert!(names(&window, "Save and return to Git").is_empty());
    click(&mut window, "Result options");
    click(&mut window, "Save and return to Git");
    assert!(says(&window, "Save an unfinished merge?"));
}
