//! What the window says about things that went wrong, for how long, and what the
//! button beside a message does about it.

use std::os::unix::fs::PermissionsExt as _;

use egui::Modifiers;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

use super::journeys::mergetool;
use super::window::{
    Window, click, file, names, open, open_with, plain, press, request_close, says, settle, text, type_into,
};
use super::*;

const BASE: &str = "one\ntwo\nthree\nfour\nfive\nsix\n";
const THEIRS: &str = "one\ntwo, theirs\nthree\nfour\nfive\nsix, theirs\n";
const LARGE: Vec2 = Vec2::new(1240.0, 860.0);

fn pair(dir: &Path) -> Vec<PathBuf> {
    vec![file(dir, "a.txt", BASE), file(dir, "b.txt", THEIRS)]
}

/// The real delta, behind a script that refuses while there is a file called
/// "broken" beside it, and counts how often it was asked.
fn breakable_delta(dir: &Path) -> Delta {
    let real = Delta::discover().unwrap();
    let script = file(dir, "delta", &format!(
        "#!/bin/sh\necho asked >>'{0}/asked'\n\
         if [ -e '{0}/broken' ]; then echo 'error: out of paint' >&2; exit 2; fi\nexec '{1}' \"$@\"\n",
        dir.display(), real.path.display(),
    ));
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    Delta { path: script, ..real }
}

fn times_asked(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("asked")).map_or(0, |asked| asked.lines().count())
}

/// Whether the open question itself has these words. The messages it covers are
/// still in the tree, and usually say the same.
fn question_says(window: &Window, details: &str, part: &str) -> bool {
    window.get_by_label(details).query_all_by(|node| node.label().is_some_and(|text| text.contains(part))).count() > 0
}

/// Whether this text is painted, and not cut short.
fn drawn_in_full(window: &Window, text: &str) -> bool {
    let words = |text: &str| text.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    window.output().shapes.iter().any(|drawn| match &drawn.shape {
        egui::Shape::Text(shape) => !shape.galley.elided && words(shape.galley.text()) == words(text),
        _ => false,
    })
}

/// Click a button, and whether the window asked to be closed for it.
fn closes(window: &mut Window, button: &str) -> bool {
    window.get_all_by(|node| node.label().is_some_and(|name| name.starts_with(button))).next()
        .unwrap_or_else(|| panic!("no {button}")).click();
    window.step();
    let commands = &window.output().viewport_output[&egui::ViewportId::ROOT].commands;
    let closes = commands.contains(&egui::ViewportCommand::Close);
    settle(window);
    closes
}

fn open_in(window: &mut Window, panel: &str, path: &Path) {
    desktop::answers::next_path(path);
    click(window, &format!("{panel} options"));
    click(window, "Open…");
}

#[test]
fn a_failed_open_outlives_the_next_comparison_and_ends_with_a_good_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: pair(dir.path()), ..Launch::default() });
    let late = dir.path().join("late.txt");
    let failure = format!("Could not read {}", late.display());
    open_in(&mut window, "Panel B", &late);
    assert!(says(&window, &failure));

    click(&mut window, "Side by side");
    assert!(says(&window, &failure), "a new comparison took the message away");

    file(dir.path(), "late.txt", BASE);
    open_in(&mut window, "Panel B", &late);
    assert_eq!(text(&window, 1), BASE);
    assert!(!says(&window, &failure), "it is still said of a file that is open now");
}

#[test]
fn a_failed_save_is_said_until_one_succeeds_and_nothing_else_goes_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: pair(dir.path()), combine: true, ..Launch::default() });
    let missing = dir.path().join("missing.txt");
    open_in(&mut window, "Panel B", &missing);

    let saved = dir.path().join("new folder/final.txt");
    let failure = format!("Could not write {}", saved.display());
    desktop::answers::next_path(&saved);
    click(&mut window, "Save…");
    assert!(says(&window, &failure));
    click(&mut window, "Use B's version at line 6");
    assert!(says(&window, &failure), "a new comparison took the message away");

    std::fs::create_dir(saved.parent().unwrap()).unwrap();
    desktop::answers::next_path(&saved);
    press(&mut window, Modifiers::COMMAND, Key::S);
    assert!(std::fs::read_to_string(&saved).unwrap().ends_with("six, theirs\n"));
    let still = said(window.state_mut());
    assert!(still.len() == 1 && still[0].contains(&missing.display().to_string()), "{still:?}");
}

/// The prompt covers the messages, so it has to give the reason itself.
#[test]
fn save_and_quit_stays_open_with_the_reason_until_the_save_works() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: pair(dir.path()), combine: true, ..Launch::default() });
    let result = window.state().result_panel().unwrap();
    click(&mut window, "Use B's version at line 6");
    let mine = text(&window, result).to_owned();
    let saved = dir.path().join("new folder/final.txt");
    let details = "Unsaved work details";
    request_close(&mut window);

    assert!(!closes(&mut window, "Save and quit"), "closed after Cancel in the file dialog");
    assert!(!question_says(&window, details, "Could not"), "Cancel is not a failure");

    desktop::answers::next_path(&saved);
    assert!(!closes(&mut window, "Save and quit"), "closed without a save");
    assert!(question_says(&window, details, &format!("Could not write {}", saved.display())));
    // Asked to close once more, it does not forget.
    request_close(&mut window);
    assert!(question_says(&window, details, "Could not write"));
    assert_eq!(text(&window, result), mine);

    std::fs::create_dir(saved.parent().unwrap()).unwrap();
    desktop::answers::next_path(&saved);
    assert!(closes(&mut window, "Save and quit"));
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), mine);
}

#[test]
fn save_then_continue_waits_with_the_reason_until_the_save_works() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: pair(dir.path()), combine: true, ..Launch::default() });
    let result = window.state().result_panel().unwrap();
    click(&mut window, "Use B's version at line 6");
    let mine = text(&window, result).to_owned();
    let saved = dir.path().join("new folder/final.txt");
    let details = "Destructive action details";
    click(&mut window, "Result options");
    click(&mut window, "Start over from");
    click(&mut window, "Start empty");

    click(&mut window, "Save result, then continue");
    assert!(!question_says(&window, details, "Could not"), "Cancel in the file dialog is not a failure");
    assert_eq!(text(&window, result), mine);

    desktop::answers::next_path(&saved);
    click(&mut window, "Save result, then continue");
    assert!(question_says(&window, details, &format!("Could not write {}", saved.display())));
    assert_eq!(text(&window, result), mine);

    std::fs::create_dir(saved.parent().unwrap()).unwrap();
    desktop::answers::next_path(&saved);
    click(&mut window, "Save result, then continue");
    assert_eq!((text(&window, result), window.state().modal_active()), ("", false));
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), mine);
}

/// Another program can write to Git's file while the prompt is up.
#[test]
fn a_save_for_git_that_is_refused_in_the_prompt_says_why_and_offers_what_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let paths = [("base", BASE), ("ours", "one\n2\nthree\nfour\nfive\nsix\n"), ("theirs", THEIRS), ("merged", BASE)]
        .map(|(name, contents)| file(dir.path(), name, contents));
    let merged = paths[3].clone();
    let (mut window, resolved) = mergetool(paths);
    click(&mut window, "Use B's version at line 2");
    let details = "Unsaved work details";
    request_close(&mut window);
    std::fs::write(&merged, "from another program\n").unwrap();
    assert!(!closes(&mut window, &format!("Save and return to Git {}", keys::save_label())));
    assert!(question_says(&window, details, "changed outside delgui"));
    assert!(!resolved.load(Ordering::Relaxed));

    let copy = dir.path().join("new folder/copy");
    desktop::answers::next_path(&copy);
    click(&mut window, "Save disk copy…");
    assert!(question_says(&window, details, "Could not preserve Git's file"), "the copy failed too");
    std::fs::create_dir(copy.parent().unwrap()).unwrap();
    desktop::answers::next_path(&copy);
    click(&mut window, "Save disk copy…");
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "from another program\n");
    assert!(!window.state().modal_active());
    message(window.state_mut(), &format!("Saved the version on disk to {}", copy.display()));
}

#[test]
fn the_quit_prompt_counts_the_other_panels_in_good_english() {
    let dir = tempfile::tempdir().unwrap();
    let paths = ["base", "ours", "theirs", "merged"].map(|name| file(dir.path(), name, BASE));
    let (mut window, _) = mergetool(paths);
    for (editor, expected) in [
        ("Panel A editor", "1 other panel also contains unsaved text or edits."),
        ("Panel B editor", "2 other panels also contain unsaved text or edits."),
    ] {
        type_into(&mut window, editor, "typed");
        request_close(&mut window);
        assert!(says(&window, expected), "{:#?}", names(&window, ""));
        click(&mut window, "Keep working");
    }
}

/// A file that cannot be read has nothing to say about how the last version of
/// it is drawn.
#[test]
fn a_file_that_is_gone_leaves_the_view_free_and_the_copies_blocked() {
    for combine in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let files = pair(dir.path());
        let mut window = open(plain(), Launch { files: files.clone(), combine, ..Launch::default() });
        std::fs::remove_file(&files[1]).unwrap();
        click(&mut window, "Panel B options");
        click(&mut window, "Reload from disk");
        let failure = format!("Could not read {}", files[1].display());
        let view = |window: &Window| window.state().shown_diff().unwrap().key.args.clone();
        let blocked = |window: &Window, name: &str| window.get_by_label(name).accesskit_node().is_disabled();

        assert!(view(&window).contains(&"--side-by-side".into()));
        click(&mut window, "Side by side");
        assert!(!view(&window).contains(&"--side-by-side".into()), "the diff ignored the button");
        if !combine {
            click(&mut window, "Settings");
            click(&mut window, "Show context: Whole file");
            assert_eq!(window.state().shown_diff().unwrap().key.context, Context::Whole);
            click(&mut window, "Close settings");
        }
        assert!(says(&window, &failure) && says(&window, "Out of date"), "a new comparison made up for the file");
        assert!(blocked(&window, "Copy diff"));
        assert!(!combine || names(&window, "Use B's version").iter().all(|take| blocked(&window, take)));

        file(dir.path(), "b.txt", THEIRS);
        click(&mut window, "Reload from disk");
        assert!(!says(&window, &failure) && !says(&window, "Out of date"));
        assert!(!blocked(&window, "Copy diff"));
        assert!(!combine || names(&window, "Use B's version").iter().any(|take| !blocked(&window, take)));
    }
}

/// Closing a message does not answer the next try.
#[test]
fn a_closed_message_is_back_when_another_try_fails_too() {
    let dir = tempfile::tempdir().unwrap();
    let files = pair(dir.path());
    let mut window = open(plain(), Launch { files: files.clone(), ..Launch::default() });
    let failure = format!("Could not read {}", files[1].display());
    std::fs::remove_file(&files[1]).unwrap();
    click(&mut window, "Compare");
    for again in [&["Compare"][..], &["Panel B options", "Reload from disk"]] {
        click(&mut window, "Dismiss message");
        assert!(!says(&window, &failure) && says(&window, "Reload failed — "), "nothing marks the old diff");
        for button in again {
            click(&mut window, button);
        }
        assert!(says(&window, &failure), "{again:?} looked as if it had worked");
    }
}

#[test]
fn a_comparison_that_cannot_be_drawn_says_why_where_the_diff_would_be() {
    let dir = tempfile::tempdir().unwrap();
    let delta = breakable_delta(dir.path());
    let broken = file(dir.path(), "broken", "");
    let mut window = open_with(delta, LARGE, plain(), Launch { files: pair(dir.path()), ..Launch::default() });
    assert!(says(&window, "Could not draw this comparison") && says(&window, "out of paint"));
    assert!(!says(&window, "Ready to compare"));
    assert_eq!(names(&window, "Dismiss message"), [""; 0], "it is said twice");

    click(&mut window, "Try again");
    assert!(says(&window, "out of paint"), "nobody was told that it failed again");

    std::fs::remove_file(broken).unwrap();
    click(&mut window, "Try again");
    assert!(!says(&window, "Could not draw this comparison"));
    assert_eq!(window.state().shown_diff().unwrap().hunks.len(), 1);
}

#[test]
fn a_failed_comparison_is_said_above_the_old_diff_while_it_is_the_one_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let delta = breakable_delta(dir.path());
    let mut window = open_with(delta, LARGE, plain(), Launch { files: pair(dir.path()), ..Launch::default() });
    let broken = file(dir.path(), "broken", "");
    click(&mut window, "Numbers");
    let failure = "Could not draw this comparison. delta exited with status 2.\nerror: out of paint";
    assert_eq!(names(&window, "Could not draw"), [failure]);
    assert!(says(&window, "Out of date"));

    // Closed, it stays away until it is asked for again and fails again.
    click(&mut window, "Dismiss message");
    assert!(!says(&window, "Could not draw") && says(&window, "Render failed — "));
    press(&mut window, Modifiers::COMMAND, Key::Enter);
    assert_eq!(names(&window, "Could not draw"), [failure]);

    // The other view works, and this message is not about it.
    std::fs::remove_file(broken).unwrap();
    click(&mut window, "Numbers");
    assert!(!says(&window, "Could not draw") && !says(&window, "Render failed"));

    let broken = file(dir.path(), "broken", "");
    click(&mut window, "Wrap");
    assert!(says(&window, failure));
    std::fs::remove_file(broken).unwrap();
    click(&mut window, "Try again");
    assert!(!says(&window, failure));
    assert!(!window.state().shown_diff().unwrap().key.args.contains(&"--wrap-max-lines=unlimited".into()));
}

/// Two pasted texts have no file that Compare could read again.
#[test]
fn compare_draws_an_unchanged_pasted_pair_again() {
    let dir = tempfile::tempdir().unwrap();
    let delta = breakable_delta(dir.path());
    let mut window = open_with(delta, LARGE, plain(), Launch { preload: Some(BASE.into()), ..Launch::default() });
    type_into(&mut window, "Panel B editor", THEIRS);
    press(&mut window, Modifiers::COMMAND, Key::Enter);
    let asked = times_asked(dir.path());
    for more in 1..=2 {
        click(&mut window, "Compare");
        assert_eq!(times_asked(dir.path()), asked + more);
        assert!(window.state().is_fresh());
    }
}

/// The smallest window, with the interface font as it comes and as large as it
/// gets.
#[test]
fn four_problems_leave_three_rows_of_the_diff_and_can_all_be_read() {
    for ui_pt in [13.0, 20.0] {
        let dir = tempfile::tempdir().unwrap();
        // The strip has to cut a message about this one.
        let gone = file(dir.path(), &format!("{}.txt", "long name ".repeat(20)), BASE);
        let files = vec![gone.clone(), file(dir.path(), "b.txt", THEIRS)];
        let launch = Launch { files, paste_skipped: true, ..Launch::default() };
        let size = Vec2::new(720.0, 480.0);
        let mut window = open_with(breakable_delta(dir.path()), size, Settings { ui_pt, ..plain() }, launch);
        open_in(&mut window, "Panel B", &dir.path().join("missing.txt"));
        file(dir.path(), "broken", "");
        press(&mut window, Modifiers::COMMAND, Key::Enter);
        std::fs::remove_file(&gone).unwrap();
        click(&mut window, "Panel A options");
        click(&mut window, "Reload from disk");

        let all = said(window.state_mut());
        assert_eq!(all.len(), 4, "{all:#?}");
        assert!(all[0].contains("long name") && !drawn_in_full(&window, &all[0]), "{all:#?}");
        assert_eq!(names(&window, "Dismiss").len(), 1, "one strip for all of them");
        let row = render::row_height(window.state().preferences.settings.mono_pt * 1.36, window.ctx.pixels_per_point());
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let diff = window.get_by_label("Diff scroll region").rect().intersect(screen);
        assert!(diff.height() >= 3.0 * row, "{ui_pt} pt: {} rows are left", diff.height() / row);

        click(&mut window, "+3 more messages");
        for (n, message) in all.iter().enumerate().rev() {
            let dismiss = format!("Dismiss: {message}");
            window.get_by_label(&dismiss).scroll_to_me();
            settle(&mut window);
            assert!(drawn_in_full(&window, message), "{ui_pt} pt: {message}");
            assert!(screen.contains_rect(window.get_by_label(&dismiss).rect()), "{ui_pt} pt: out of reach: {message}");
            click(&mut window, &dismiss);
            assert_eq!(said(window.state_mut()), all[..n], "{message}");
        }
    }
}

#[test]
fn the_most_severe_message_comes_first_and_the_latest_among_equals() {
    let mut app = test_app();
    for (tone, text) in [
        (Tone::Warning, "warning"), (Tone::Error, "error"), (Tone::Info, "note"), (Tone::Error, "later error"),
        (Tone::Warning, "later warning"),
    ] {
        app.messages.report(About::Note, tone, text, None);
    }
    assert_eq!(said(&mut app), ["later error", "error", "later warning", "warning", "note"]);
}

/// The next message may bring other buttons with it.
#[test]
fn the_keyboard_stays_on_the_dismiss_button_until_the_last_message_is_gone() {
    let mut window = open(plain(), Launch::default());
    for (tone, text, remedy) in [
        (Tone::Info, "note", None), (Tone::Warning, "warning", Some(Remedy::CompareAgain)), (Tone::Error, "error", None),
    ] {
        window.state_mut().messages.report(About::Note, tone, text, remedy);
    }
    window.step();
    window.get_by_label("Dismiss message").focus();
    settle(&mut window);
    for left in [&["warning", "note"][..], &["note"], &[]] {
        press(&mut window, Modifiers::NONE, Key::Enter);
        assert_eq!(said(window.state_mut()), left);
    }
}

#[test]
fn the_list_of_messages_works_by_keyboard_and_every_stop_in_it_has_a_name() {
    let mut window = open(plain(), Launch::default());
    for text in ["one", "two", "three"] {
        window.state_mut().messages.report(About::Note, Tone::Error, text, Some(Remedy::CompareAgain));
    }
    settle(&mut window);
    window.get_by_label("+2 more messages").focus();
    press(&mut window, Modifiers::NONE, Key::Enter);
    for name in ["Compare again: two", "Dismiss: two", "Compare again: one", "Dismiss: one", "Dismiss message"] {
        press(&mut window, Modifiers::NONE, Key::Tab);
        assert!(window.get_by_label(name).is_focused(), "{name}");
    }
    press(&mut window, Modifiers::NONE, Key::Escape);
    assert_eq!(names(&window, "Dismiss: "), [""; 0]);
}

/// They are saved every half a minute, and would be reported as often.
#[test]
fn preferences_that_cannot_be_saved_are_reported_once_until_they_can() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("a file/app.ron");
    let in_the_way = file(dir.path(), "a file", "");
    let mut app = test_app_with_launch(test_delta(), Settings::default(), Launch {
        settings_file: Some(profile.clone()), ..Launch::default()
    });
    let save = |app: &mut App| eframe::App::save(app, &mut TestStorage::default());
    save(&mut app);
    let failure = message(&mut app, &format!("Could not save preferences to {}", profile.display()));
    app.messages.close(&failure);
    save(&mut app);
    assert_eq!(app.current_messages(), [], "it came back by itself");

    std::fs::remove_file(&in_the_way).unwrap();
    save(&mut app);
    assert!(profile.exists());
    std::fs::remove_dir_all(profile.parent().unwrap()).unwrap();
    file(dir.path(), "a file", "");
    app.preferences.settings.wrap = !app.preferences.settings.wrap;
    save(&mut app);
    assert_eq!(app.current_messages(), [failure], "a new failure is news");

    app.preferences.settings.wrap = !app.preferences.settings.wrap;
    save(&mut app);
    assert_eq!(app.current_messages(), [], "nothing is left to save");
}

/// The window of a finished merge has one thing left to do.
#[test]
fn close_window_beside_a_message_returns_to_git() {
    let dir = tempfile::tempdir().unwrap();
    let paths = [("base", BASE), ("ours", "one\n2\nthree\nfour\nfive\nsix\n"), ("theirs", THEIRS), ("merged", BASE)]
        .map(|(name, contents)| file(dir.path(), name, contents));
    let (mut window, resolved) = mergetool(paths.clone());
    click(&mut window, "Use B's version at line 2");
    press(&mut window, Modifiers::COMMAND, Key::S);
    assert!(says(&window, "Close this window to return to Git."));
    assert!(closes(&mut window, "Close window"));
    request_close(&mut window);
    assert!(resolved.load(Ordering::Relaxed) && !window.state().modal_active());

    // Nothing can be resolved here, so there is nothing to ask about either.
    std::fs::remove_file(&paths[1]).unwrap();
    let (mut window, resolved) = mergetool(paths);
    assert!(says(&window, "Close the window and start git mergetool again."));
    assert!(closes(&mut window, "Close window"));
    request_close(&mut window);
    assert!(!resolved.load(Ordering::Relaxed) && !window.state().modal_active());
}

#[test]
fn a_refused_save_offers_to_save_somewhere_else() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: pair(dir.path()), combine: true, ..Launch::default() });
    let (first, second) = (dir.path().join("first.txt"), dir.path().join("second.txt"));
    desktop::answers::next_path(&first);
    click(&mut window, "Save…");
    std::fs::write(&first, "from another program\n").unwrap();
    click(&mut window, "Use B's version at line 6");
    press(&mut window, Modifiers::COMMAND, Key::S);
    message(window.state_mut(), "changed outside delgui");

    desktop::answers::next_path(&second);
    click(&mut window, "Save as…");
    assert!(std::fs::read_to_string(&second).unwrap().ends_with("six, theirs\n"));
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "from another program\n");
    assert_eq!(said(window.state_mut()), [""; 0]);
}

#[test]
fn a_file_meant_for_the_result_can_go_to_another_panel() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: pair(dir.path()), combine: true, ..Launch::default() });
    let result = window.state().result_panel().unwrap();
    for button in ["Stop building", "Use panel A as baseline", "C · "] {
        click(&mut window, button);
    }
    press(&mut window, Modifiers::COMMAND, Key::O);
    message(window.state_mut(), "Open files in an input panel.");

    desktop::answers::next_path(file(dir.path(), "c.txt", "a third file\n"));
    click(&mut window, "Open in another panel…");
    assert_eq!((text(&window, result), text(&window, 3)), (BASE, "a third file\n"));
    assert_eq!(said(window.state_mut()), [""; 0]);
}

/// The buttons of an outdated comparison are disabled, but a shortcut or a click
/// can still arrive in the frame in which it became one.
#[test]
fn a_take_from_an_outdated_comparison_offers_to_compare_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: pair(dir.path()), combine: true, ..Launch::default() });
    let ctx = window.ctx.clone();
    window.state_mut().panels[1].disk_stale = Some("Could not read it.".into());
    window.state_mut().take_hunk(0, &ctx);
    window.step();
    let refusal = "The comparison changed. Compare again before taking a difference.";
    assert!(said(window.state_mut()).contains(&refusal.to_owned()));
    click(&mut window, "+1 more message");
    click(&mut window, &format!("Compare again: {refusal}"));
    assert!(window.state().is_fresh());
    assert_eq!(said(window.state_mut()), [""; 0]);
}

#[test]
fn missing_lists_of_themes_and_presets_can_be_asked_for_again() {
    let mut window = open(plain(), Launch::default());
    window.state_mut().preferences.themes_available = false;
    window.step();
    assert!(says(&window, "Could not list delta themes."));
    click(&mut window, "Try again");
    let deadline = Instant::now() + Duration::from_secs(20);
    while window.state().preferences.retrying() {
        assert!(Instant::now() < deadline, "the lists never came");
        window.step();
    }
    assert!(!window.state().preferences.themes.is_empty());
    assert_eq!(said(window.state_mut()), [""; 0]);
}

/// Under `git difftool` and `git mergetool` these lines land between Git's own
/// questions. The session is this same test in a process of its own.
#[test]
fn a_session_writes_one_line_for_a_failure_and_nothing_else() {
    const SESSION: &str = "DELGUI_TEST_SESSION";
    let name = concat!(module_path!(), "::a_session_writes_one_line_for_a_failure_and_nothing_else");
    if let Some(dir) = std::env::var_os(SESSION).map(PathBuf::from) {
        let launch = Launch { files: pair(&dir), combine: true, ..Launch::default() };
        let mut window = open_with(breakable_delta(&dir), LARGE, plain(), launch);
        let folder = if dir.join("broken").exists() { "not there" } else { "" };
        open_in(&mut window, "Panel A", &dir.join(folder).join("a.txt"));
        desktop::answers::next_path(dir.join(folder).join("final.txt"));
        press(&mut window, Modifiers::COMMAND, Key::S);
        return;
    }
    for fails in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        if fails {
            file(dir.path(), "broken", "");
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name.split_once("::").unwrap().1, "--nocapture"])
            .env(SESSION, dir.path())
            .output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let there = |name: &str| dir.path().join("not there").join(name).display().to_string();
        let expected = if fails {
            vec![
                "delgui: Could not draw this comparison. delta exited with status 2. error: out of paint".to_owned(),
                format!("delgui: Could not read {}: No such file or directory (os error 2).", there("a.txt")),
                format!("delgui: Could not write {}: No such file or directory (os error 2)", there("final.txt")),
            ]
        } else {
            assert!(dir.path().join("final.txt").exists(), "the session did not get to its end");
            Vec::new()
        };
        assert_eq!(String::from_utf8(output.stderr).unwrap().lines().collect::<Vec<_>>(), expected);
    }
}
