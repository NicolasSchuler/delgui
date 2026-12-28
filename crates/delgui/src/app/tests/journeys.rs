//! What people do with delgui from beginning to end, by its controls alone.

use std::process::{Command, Output};

use egui::Modifiers;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

use super::window::{
    Window, click, copied, differs_from_golden, drop_on, file, names, open, open_with, plain, press, request_close,
    says, settle, text, type_into,
};
use super::*;

const BASE: &str = "one\ntwo\nthree\nfour\nfive\nsix\n";
const OURS: &str = "one\ntwo, ours\nthree\nfour\nfive\nsix\n";
const THEIRS: &str = "one\ntwo, theirs\nthree\nfour\nfive\nsix, theirs\n";

pub(super) fn git(repo: &Path, args: &[&str]) -> Output {
    Command::new("git").current_dir(repo).args(args)
        .env("HOME", repo).env("XDG_CONFIG_HOME", repo).env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_CONFIG_COUNT").env_remove("GIT_CONFIG_PARAMETERS").env_remove("GIT_CONFIG_SYSTEM")
        .env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .output().unwrap()
}

/// One file, `notes.txt`, that two branches changed in ways Git cannot merge.
#[derive(Clone, Copy)]
pub(super) struct Conflict<'a> {
    /// The file both branches began with, or `None` if each of them added it.
    pub(super) base: Option<&'a str>,
    pub(super) ours: &'a str,
    pub(super) theirs: &'a str,
    /// What the repository's configuration says besides the tool to run.
    pub(super) settings: &'a [(&'a str, &'a str)],
}

/// Git asks the tool's exit status whether the conflict is resolved, and not the file's date.
pub(super) const TRUSTED: &[(&str, &str)] = &[("mergetool.delgui.trustExitCode", "true")];

/// A real conflict under a real `git mergetool`. The tool hands the four paths
/// Git passed it to `resolve`, and exits with the status `resolve` answers.
fn under_git_mergetool(resolve: impl FnOnce([PathBuf; 4]) -> i32) -> (tempfile::TempDir, Output) {
    git_mergetool(Conflict { base: Some(BASE), ours: OURS, theirs: THEIRS, settings: TRUSTED }, resolve)
}

pub(super) fn git_mergetool(
    conflict: Conflict<'_>, resolve: impl FnOnce([PathBuf; 4]) -> i32,
) -> (tempfile::TempDir, Output) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().to_path_buf();
    let run = |args: &[&str]| {
        let output = git(&repo, args);
        assert!(output.status.success(), "git {args:?}: {output:?}");
    };
    let commit = |contents: Option<&str>| {
        if let Some(contents) = contents {
            let notes = file(&repo, "notes.txt", contents);
            std::fs::set_permissions(notes, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            run(&["add", "notes.txt"]);
        }
        run(&["commit", "-q", "--allow-empty", "-m", "x"]);
    };
    run(&["init", "-q", "-b", "main"]);
    commit(conflict.base);
    run(&["checkout", "-qb", "theirs"]);
    commit(Some(conflict.theirs));
    run(&["checkout", "-q", "main"]);
    commit(Some(conflict.ours));
    assert_eq!(git(&repo, &["merge", "-q", "theirs"]).status.code(), Some(1), "the merge must conflict");

    let (paths, status) = (repo.join(".git/paths"), repo.join(".git/status"));
    let tool = format!(
        r#"for f in "$BASE" "$LOCAL" "$REMOTE" "$MERGED"; do echo "$PWD/$f"; done >'{0}.part'; mv '{0}.part' '{0}'; until [ -s '{1}' ]; do sleep 0.02; done; exit "$(cat '{1}')""#,
        paths.display(), status.display(),
    );
    run(&["config", "mergetool.delgui.cmd", &tool]);
    for (name, value) in conflict.settings {
        run(&["config", name, value]);
    }
    let output = std::thread::scope(|scope| {
        let tool = scope.spawn(|| git(&repo, &["mergetool", "--tool=delgui", "--no-prompt"]));
        while !paths.exists() {
            assert!(!tool.is_finished(), "Git never started the tool");
            std::thread::sleep(Duration::from_millis(5));
        }
        let given: Vec<PathBuf> = std::fs::read_to_string(&paths).unwrap().lines().map(PathBuf::from).collect();
        // Git waits for a status, so a failed assertion has to give it one too.
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| resolve(given.try_into().unwrap())));
        file(&repo, ".git/status.part", &answer.as_ref().map_or(70, |status| *status).to_string());
        std::fs::rename(repo.join(".git/status.part"), &status).unwrap();
        let output = tool.join().unwrap();
        answer.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        output
    });
    (dir, output)
}

/// The window `git mergetool` opens, and what it will tell Git.
pub(super) fn mergetool([base, local, remote, merged]: [PathBuf; 4]) -> (Window, Arc<AtomicBool>) {
    let resolved = Arc::new(AtomicBool::new(false));
    let window = open(plain(), Launch {
        files: vec![base, local, remote],
        mergetool: Some(MergeTool { merged, resolved: Arc::clone(&resolved) }),
        ..Launch::default()
    });
    (window, resolved)
}

pub(super) fn exit_status(resolved: &AtomicBool) -> i32 {
    mergetool_exit_status(Some(resolved.load(Ordering::Relaxed))).unwrap_or(0)
}

#[test]
fn git_stages_exactly_what_the_take_buttons_and_save_produced() {
    let (repo, output) = under_git_mergetool(|paths| {
        let (mut window, resolved) = mergetool(paths);
        click(&mut window, "Use B's version at line 2");
        click(&mut window, "Save");
        exit_status(&resolved)
    });
    assert!(output.status.success(), "{output:?}");
    let staged = git(repo.path(), &["show", ":notes.txt"]).stdout;
    assert_eq!(String::from_utf8(staged).unwrap(), "one\ntwo, ours\nthree\nfour\nfive\nsix, theirs\n");
    assert!(git(repo.path(), &["ls-files", "-u"]).stdout.is_empty());
    assert!(git(repo.path(), &["ls-files", "-s"]).stdout.starts_with(b"100755 "), "a script stays executable");
}

#[test]
fn git_keeps_the_conflict_when_the_window_closes_without_a_save() {
    let (repo, output) = under_git_mergetool(|paths| {
        let (mut window, resolved) = mergetool(paths);
        click(&mut window, "Use B's version at line 2");
        exit_status(&resolved)
    });
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(std::fs::read_to_string(repo.path().join("notes.txt")).unwrap().contains("<<<<<<<"));
    let unmerged = git(repo.path(), &["ls-files", "-u"]).stdout;
    assert_eq!(unmerged.iter().filter(|&&byte| byte == b'\n').count(), 3);
}

#[test]
fn combining_two_files_by_their_buttons_takes_undoes_and_copies() {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a.txt", BASE), file(dir.path(), "b.txt", THEIRS)];
    let mut window = open(plain(), Launch { files, ..Launch::default() });
    click(&mut window, "Combine…");
    click(&mut window, "A · a.txt");
    let result = window.state().result_panel().expect("Combine starts a result");
    assert_eq!((text(&window, result), names(&window, "Use B's version").len()), (BASE, 2));

    click(&mut window, "Use B's version at line 6");
    assert_eq!(text(&window, result), "one\ntwo\nthree\nfour\nfive\nsix, theirs\n");
    click(&mut window, "Undo");
    assert_eq!(text(&window, result), BASE);
    click(&mut window, "Use B's version at line 2");
    assert_eq!(copied(&mut window, "Copy"), "one\ntwo, theirs\nthree\nfour\nfive\nsix\n");
    assert!(copied(&mut window, "Copy diff").contains("+six, theirs"));
}

#[test]
fn the_first_save_asks_where_and_the_next_one_knows() {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a.txt", BASE), file(dir.path(), "b.txt", THEIRS)];
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    click(&mut window, "Use B's version at line 6");
    click(&mut window, "Save…");
    assert!(says(&window, "not saved"), "cancelling the dialog saves nothing");

    let saved = dir.path().join("final.txt");
    desktop::answers::next_path(&saved);
    click(&mut window, "Save…");
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), "one\ntwo\nthree\nfour\nfive\nsix, theirs\n");
    click(&mut window, "Use B's version at line 2");
    press(&mut window, Modifiers::COMMAND, Key::S);
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), THEIRS);

    let (name, folder) = desktop::answers::proposed().pop().unwrap();
    assert_eq!(desktop::answers::proposed().len(), 2, "the known file was asked for again");
    assert!(name.ends_with(".merged.txt"), "{name}");
    assert_eq!(folder, Some(dir.path().canonicalize().unwrap()));
}

#[test]
fn a_dropped_file_lands_on_its_panel_and_asks_before_replacing_an_edit() {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a.txt", BASE), file(dir.path(), "b.txt", OURS)];
    let dropped = [file(dir.path(), "c.txt", THEIRS)];
    let mut window = open(plain(), Launch { files, ..Launch::default() });
    drop_on(&mut window, "Panel B editor", &dropped);
    assert_eq!((text(&window, 0), text(&window, 1)), (BASE, THEIRS));

    type_into(&mut window, "Panel A editor", "typed ");
    settle(&mut window);
    let edited = text(&window, 0).to_owned();
    assert!(edited.contains("typed "));
    drop_on(&mut window, "Panel A editor", &dropped);
    assert_eq!(text(&window, 0), edited, "replaced without asking");
    click(&mut window, "Cancel");
    assert_eq!(text(&window, 0), edited);
}

#[test]
fn drops_never_reach_the_result_or_past_an_open_question() {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a.txt", BASE), file(dir.path(), "b.txt", OURS)];
    let more: Vec<_> = (0..3).map(|n| file(dir.path(), &format!("more{n}.txt"), THEIRS)).collect();
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    let result = window.state().result_panel().unwrap();
    drop_on(&mut window, "Panel A editor", &more);
    assert_eq!((text(&window, 0), text(&window, 1), text(&window, result)), (THEIRS, THEIRS, BASE));

    click(&mut window, "Help");
    let contents = |window: &Window| window.state().panels.iter().map(|panel| panel.text.clone()).collect::<Vec<_>>();
    let before = contents(&window);
    drop_on(&mut window, "Panel A editor", &[file(dir.path(), "late.txt", "late\n")]);
    assert_eq!(contents(&window), before);
}

#[test]
fn every_answer_to_a_destructive_question_does_what_its_button_says() {
    for (item, verb, expected) in [
        ("Reload from disk", "Discard and reload", Some(OURS)),
        ("Clear panel", "Clear panel", Some("")),
        ("Remove panel", "Remove panel", None),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let files = vec![
            file(dir.path(), "a.txt", BASE), file(dir.path(), "b.txt", OURS), file(dir.path(), "c.txt", THEIRS),
        ];
        let mut window = open(plain(), Launch { files, ..Launch::default() });
        type_into(&mut window, "Panel B editor", "typed ");
        settle(&mut window);
        let edited = text(&window, 1).to_owned();
        for answer in ["Cancel", verb] {
            click(&mut window, "Panel B options");
            click(&mut window, item);
            assert_eq!(text(&window, 1), edited, "{item} did not wait for an answer");
            click(&mut window, answer);
            if answer == "Cancel" {
                assert_eq!(text(&window, 1), edited, "{item}: Cancel changed the panel");
            }
        }
        let after = (window.state().panels.len(), text(&window, 1));
        assert_eq!(after, expected.map_or((2, THEIRS), |text| (3, text)), "{verb}");
    }
}

struct NoStorage;

impl eframe::Storage for NoStorage {
    fn get_string(&self, _: &str) -> Option<String> { None }
    fn set_string(&mut self, _: &str, _: String) { panic!("the profile file is the only store") }
    fn remove_string(&mut self, _: &str) {}
    fn flush(&mut self) {}
}

#[test]
fn settings_chosen_by_clicking_are_there_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("app.ron");
    let start = || {
        let loaded = Settings::load(Some(&profile));
        assert!(loaded.notices.is_empty(), "{:?}", loaded.notices);
        open(loaded.settings, Launch {
            settings_file: Some(profile.clone()), settings_before_repairs: Some(loaded.original), ..Launch::default()
        })
    };
    let on = |window: &Window, name: &str| {
        let node = window.get_by_label(name).accesskit_node();
        node.toggled() == Some(egui::accesskit::Toggled::True) || node.is_selected() == Some(true)
    };
    let chosen = [
        "App theme: Light", "Show context: Whole file", "Whitespace: Ignore all", "Ignore blank lines",
        "Ignore Windows line endings", "Highlight: Words", "Hunk headers",
    ];
    let mut window = start();
    click(&mut window, "Settings");
    for name in chosen {
        assert!(!on(&window, name), "{name} is already on");
        click(&mut window, name);
        assert!(on(&window, name), "clicking {name} did nothing");
    }
    click(&mut window, "Close settings");
    click(&mut window, "Side by side");
    eframe::App::save(window.state_mut(), &mut NoStorage);
    drop(window);

    let mut window = start();
    assert!(!window.state().effective_options().side_by_side);
    click(&mut window, "Settings");
    for name in chosen {
        assert!(on(&window, name), "{name} was forgotten");
    }
}

#[test]
fn compare_keeps_what_was_typed_over_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a.txt", BASE), file(dir.path(), "b.txt", OURS)];
    let mut window = open(plain(), Launch { files, ..Launch::default() });
    type_into(&mut window, "Panel A editor", "typed ");
    settle(&mut window);
    let edited = text(&window, 0).to_owned();
    assert!(edited.contains("typed "));
    click(&mut window, "Compare");
    assert_eq!(text(&window, 0), edited, "Compare read the file over the edit");
}

/// Between an edit and its new comparison the old take buttons are still drawn.
#[test]
fn an_outdated_take_button_is_disabled_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a.txt", BASE), file(dir.path(), "b.txt", THEIRS)];
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    let result = window.state().result_panel().unwrap();
    type_into(&mut window, "Panel B editor", "new first line\n");
    let takes: Vec<_> = window
        .query_all_by(|node| node.label().is_some_and(|name| name.starts_with("Use B's version")))
        .map(|node| node.accesskit_node().is_disabled())
        .collect();
    assert_eq!(takes, [true, true], "the old take buttons");
    let ctx = window.ctx.clone();
    window.state_mut().take_hunk(1, &ctx);
    assert_eq!(text(&window, result), BASE, "took from an outdated comparison");
    settle(&mut window);
    assert!(names(&window, "Use B's version").len() >= 2, "the new comparison offers its own");
}

#[test]
fn the_walking_shortcuts_go_the_way_they_say() {
    let dir = tempfile::tempdir().unwrap();
    let old: String = (0..60).map(|n| format!("row {n}\n")).collect();
    let new = old.replace("row 5\n", "ROW 5\n").replace("row 30\n", "ROW 30\n").replace("row 55\n", "ROW 55\n");
    let files = vec![file(dir.path(), "a.txt", &old), file(dir.path(), "b.txt", &new)];
    let mut window = open(plain(), Launch { files, ..Launch::default() });
    let walk = Modifiers::COMMAND | Modifiers::ALT;
    for (key, expected) in [
        (Key::ArrowDown, "Difference 2 of 3"), (Key::ArrowDown, "Difference 3 of 3"), (Key::ArrowUp, "Difference 2 of 3"),
    ] {
        press(&mut window, walk, key);
        assert_eq!(names(&window, expected).len(), 1, "{:?}", names(&window, "Difference "));
    }

    press(&mut window, Modifiers::COMMAND, Key::F);
    window.event(egui::Event::Text("ROW".into()));
    settle(&mut window);
    assert_eq!(names(&window, "1 of ").len(), 1, "{:?}", names(&window, ""));
    press(&mut window, Modifiers::COMMAND, Key::G);
    assert_eq!(names(&window, "2 of ").len(), 1, "{:?}", names(&window, ""));
    press(&mut window, Modifiers::COMMAND | Modifiers::SHIFT, Key::G);
    assert_eq!(names(&window, "1 of ").len(), 1, "{:?}", names(&window, ""));
}

/// Every attribute delta can print, through the real parser and onto the screen.
#[test]
fn what_delta_prints_is_what_is_drawn() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let delta = file(dir.path(), "delta", concat!(
        "#!/bin/sh\ncat >/dev/null\n",
        "printf '\\033[31mred\\033[0m \\033[92mbright green\\033[0m \\033[38;5;208morange 208\\033[0m ",
        "\\033[38;5;17mnavy 17\\033[0m \\033[48;5;240mgrey 240\\033[0m\\n'\n",
        "printf '\\033[7mreverse\\033[0m \\033[2mdim\\033[0m \\033[3mitalic\\033[0m ",
        "\\033[4munderline\\033[0m \\033[9mstrike\\033[0m\\n'\n",
        "printf '\\033[48;2;80;20;20mfilled to the edge\\033[0K\\033[0m\\n'\n",
    ));
    std::fs::set_permissions(&delta, std::fs::Permissions::from_mode(0o755)).unwrap();
    let delta = Delta { path: delta, version: (0, 19, 0), version_string: "delta test".into() };
    let files = vec![file(dir.path(), "a.txt", BASE), file(dir.path(), "b.txt", THEIRS)];
    let mut window = open_with(delta, Vec2::new(1240.0, 860.0), plain(), Launch { files, ..Launch::default() });
    window.remove_cursor();
    settle(&mut window);
    let picture = window.render().unwrap();
    let diff = window.get_by_label("Diff scroll region").rect();
    let rows = image::imageops::crop_imm(&picture, diff.left() as u32, diff.top() as u32, diff.width() as u32, 60);
    assert_eq!(differs_from_golden("colours", &rows.to_image()), None);
}

#[test]
fn a_result_can_be_put_away_brought_back_and_started_over() {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a.txt", BASE), file(dir.path(), "b.txt", THEIRS)];
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    let result = window.state().result_panel().unwrap();
    click(&mut window, "Stop building");
    assert!(names(&window, "Use B's version").is_empty());
    click(&mut window, "Back to the result");
    assert_eq!(names(&window, "Use B's version").len(), 2);

    // ⌘Z in the editor undoes typing. It must not reach back over a take.
    window.get_by_label_contains("Result editor").focus();
    press(&mut window, Modifiers::COMMAND, Key::ArrowUp);
    window.event(egui::Event::Text("typed ".into()));
    settle(&mut window);
    click(&mut window, "Use B's version at line 6");
    let taken = text(&window, result).to_owned();
    assert!(taken.contains("typed ") && taken.contains("six, theirs"));

    click(&mut window, "Result options");
    click(&mut window, "Start over from");
    window.get_all_by(|node| node.label().as_deref() == Some("B · b.txt")).last().unwrap().click();
    settle(&mut window);
    assert_eq!(text(&window, result), taken, "started over without asking");
    click(&mut window, "Start over");
    assert_eq!(text(&window, result), THEIRS);
}

/// The diff on screen then describes a file that is no longer there.
#[test]
fn a_failed_reload_marks_the_diff_outdated_whichever_button_asked() {
    for by_menu in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let files = vec![file(dir.path(), "a.txt", BASE), file(dir.path(), "b.txt", BASE)];
        let mut window = open(plain(), Launch { files: files.clone(), ..Launch::default() });
        assert!(window.state().reports_no_differences());
        std::fs::remove_file(&files[0]).unwrap();
        if by_menu {
            click(&mut window, "Panel A options");
            click(&mut window, "Reload from disk");
        } else {
            click(&mut window, "Compare");
        }
        assert!(!window.state().reports_no_differences(), "still called identical (by menu: {by_menu})");
    }
}

/// "Save result, then continue" may only continue once the result is safe.
#[test]
fn a_failed_save_stops_the_question_that_waits_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let paths = [("base", BASE), ("ours", OURS), ("theirs", THEIRS), ("merged", BASE)]
        .map(|(name, contents)| file(dir.path(), name, contents));
    let merged = paths[3].clone();
    let (mut window, resolved) = mergetool(paths);
    let result = window.state().result_panel().unwrap();
    click(&mut window, "Use B's version at line 2");
    let mine = text(&window, result).to_owned();
    std::fs::write(&merged, "changed by another program\n").unwrap();
    click(&mut window, "Result options");
    click(&mut window, "Start over from");
    click(&mut window, "Start empty");
    click(&mut window, "Save result, then continue");
    assert_eq!(text(&window, result), mine, "the unsaved result is gone");
    assert!(!resolved.load(Ordering::Relaxed));
    assert_eq!(std::fs::read_to_string(&merged).unwrap(), "changed by another program\n");
}

/// Help remembers its own button as the place the keyboard was, and by then it
/// is gone.
#[test]
fn keep_working_after_closing_the_window_over_help() {
    let mut window = open(plain(), Launch::default());
    type_into(&mut window, "Panel A editor", "only here");
    click(&mut window, "Help");
    request_close(&mut window);
    click(&mut window, "Keep working");
    assert_eq!(text(&window, 0), "only here");
    let focused = window.ctx.memory(|memory| memory.focused());
    assert_eq!(focused, Some(window.state().panels[0].editor_id()), "the keyboard is back in an editor");
}

/// A confirmed Clear, Reload or Start over gives the panel a new editor, and
/// Remove takes it away. A screen reader's adapter panics when it is told that
/// the focus is on something that does not exist, and that ended the program.
#[test]
fn a_confirmed_question_leaves_the_keyboard_on_something_that_exists() {
    for (menu, item, verb) in [
        ("Panel B options", "Clear panel", "Clear panel"),
        ("Panel A options", "Remove panel", "Remove panel"),
        ("Panel B options", "Remove panel", "Remove panel"),
        ("Result options", "Start empty", "Start over"),
        ("Result options", "Remove the result panel", "Remove panel"),
    ] {
        let mut window = open(plain(), Launch { preload: Some(BASE.into()), ..Launch::default() });
        type_into(&mut window, "Panel B editor", OURS);
        press(&mut window, Modifiers::COMMAND, Key::Enter);
        if menu == "Result options" {
            click(&mut window, "Combine…");
            click(&mut window, "A · ");
            click(&mut window, "Use B's version at line 2");
        } else {
            desktop::answers::copy(THEIRS);
            press(&mut window, Modifiers::COMMAND | Modifiers::SHIFT, Key::V);
            assert_eq!(window.state().panels.len(), 3);
        }
        click(&mut window, menu);
        if item == "Start empty" {
            click(&mut window, "Start over from");
        }
        click(&mut window, item);
        assert!(window.state().modal_active(), "{item} did not ask");
        click(&mut window, verb);
        assert!(!window.state().modal_active(), "{verb}");
        let focused = window.ctx.memory(|memory| memory.focused());
        let editors: Vec<_> = window.state().panels.iter().map(Panel::editor_id).collect();
        assert!(focused.is_none_or(|id| editors.contains(&id)), "{verb}: the keyboard is on {focused:?}");
    }
}
