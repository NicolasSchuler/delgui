use super::window::{click, file, open, place_of, plain, rectangles};
use super::*;

#[test]
fn panel_line_detail_is_updated_with_content_metadata() {
    let mut panel = Panel::empty();
    panel.text = "one\ntwo\nthree\n".into();
    panel.resniff();
    assert_eq!(panel.line_count, 3);
    assert_eq!(panel.detail().as_deref(), Some("3 lines"));
}

/// The header draws them and the reference explains them, both from this list.
#[test]
fn every_tag_of_a_panel_has_a_state_that_shows_it() {
    type Change = fn(&mut Panel);
    let states: [(&str, Change, &[Tag]); 9] = [
        ("untouched", |_| {}, &[]),
        ("edited", |panel| panel.edited = true, &[Tag::Edited]),
        ("followed", |panel| panel.watch = true, &[Tag::Following]),
        ("followed and edited", |panel| (panel.watch, panel.edited) = (true, true), &[Tag::Edited, Tag::FollowPaused]),
        (
            "and its file written to since",
            |panel| (panel.watch, panel.edited, panel.changed_on_disk) = (true, true, true),
            &[Tag::Edited, Tag::FollowPaused, Tag::ChangedOnDisk],
        ),
        (
            "and its file removed since",
            |panel| (panel.watch, panel.edited, panel.removed_on_disk) = (true, true, true),
            &[Tag::Edited, Tag::FollowPaused, Tag::RemovedOnDisk],
        ),
        ("unreadable", |panel| panel.disk_stale = Some("It is gone.".into()), &[Tag::ReloadFailed]),
        (
            "followed and unreadable",
            |panel| (panel.watch, panel.disk_stale) = (true, Some("It is gone.".into())),
            &[Tag::ReloadFailed],
        ),
        ("a picture", |panel| panel.not_text = Some("logo.png".into()), &[Tag::NotText]),
    ];
    let mut shown = vec![Tag::Baseline];
    for (state, change, expected) in states {
        let mut panel = Panel::empty();
        change(&mut panel);
        assert_eq!(panel.tags(false).collect::<Vec<_>>(), expected, "{state}");
        assert_eq!(panel.tags(true).collect::<Vec<_>>(), [&[Tag::Baseline], expected].concat(), "{state}, the baseline");
        shown.extend(expected);
    }
    assert!(Tag::ALL.iter().all(|tag| shown.contains(tag)), "{shown:?}");
}

#[test]
fn launch_initializes_line_counts_and_syntax_for_both_paste_and_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("script");
    std::fs::write(&file, "#!/bin/sh\necho yes\n").unwrap();
    let app = test_app_with_launch(test_delta(), Settings::default(), Launch {
        preload: Some("#!/usr/bin/python\n".into()),
        files: vec![file],
        ..Launch::default()
    });
    assert_eq!((app.panels[0].line_count, app.panels[0].detected), (1, Some("py")));
    assert_eq!((app.panels[1].line_count, app.panels[1].detected), (2, Some("sh")));
}

#[test]
fn first_save_prefers_the_directory_shared_by_the_inputs() {
    let mut app = test_app();
    assert!(app.shared_input_directory().is_none());
    app.panels[0].path = Some("Cargo.toml".into());
    app.panels[1].path = Some("./proposal.conf".into());
    app.start_result(Some(0));
    assert_eq!(app.shared_input_directory(), std::env::current_dir().ok());
    assert_eq!(app.suggested_file_name(), "proposal.merged.conf");
    app.panels[1].path = Some("../proposal.conf".into());
    assert!(app.shared_input_directory().is_none());
}

#[test]
fn git_diff_labels_describe_the_source_without_exposing_temporary_paths() {
    let mut app = test_app();
    let dir = temp_path("git-blob-abcdefgh");
    std::fs::create_dir_all(&dir).unwrap();
    let before = dir.join("client.toml");
    std::fs::write(&before, "old").unwrap();
    app.panels[0].bind_git_diff_input(before.clone(), 0, &before).unwrap();
    app.panels[1].bind_git_diff_input(before.clone(), 1, &before).unwrap();
    assert_eq!(app.panel_label(0), "Before · client.toml");
    assert_eq!(app.panel_label(1), "After · client.toml");
    assert!(app.window_title().contains("Before · client.toml vs After · client.toml"));
    assert_eq!(app.panels[0].path, Some(before.clone()));
    assert_eq!(app.panels[0].header_tooltip(&app.panel_label(0)), before.display().to_string());

    let binary = dir.join("logo.png");
    std::fs::write(&binary, [0x89, 0xff]).unwrap();
    app.panels[0].bind_git_diff_input(binary.clone(), 0, &before).unwrap();
    assert!(app.panels[0].path.is_none());
    assert_eq!(app.panels[0].header_tooltip(&app.panel_label(0)), binary.display().to_string());

    for (i, label) in [(0, "Absent before"), (1, "Absent after")] {
        app.panels[i].bind_git_diff_input("/dev/null".into(), i, &before).unwrap();
        assert_eq!(app.panel_label(i), format!("{label} · client.toml"));
        assert!(app.panels[i].path.is_none());
        assert_eq!(app.panels[i].header_tooltip(&app.panel_label(i)), "/dev/null");
        assert!(!app.panels[i].is_empty(), "a missing Git version occupies its input slot");
        assert!(app.panels[i].snapshot().as_bytes().is_empty());
        app.panels[i].bind(before.clone()).unwrap();
        assert_eq!(app.panels[i].git_diff_label, None);
        assert!(app.panels[i].git_diff_source.is_none());
    }
    app.panels[1].path = Some("client.toml".into());
    assert_eq!(app.panel_label(1), "client.toml");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn window_title_identifies_the_pair_and_unsaved_result() {
    let mut app = test_app();
    assert_eq!(app.window_title(), "delgui");
    app.panels[0].text = "left".into();
    app.panels[1].text = "right".into();
    let comparison = app.window_title();
    assert!(comparison.contains("vs") && comparison.ends_with("delgui"));
    app.start_result(None);
    let result = app.result_panel().unwrap();
    app.panels[result].dirty = true;
    assert!(app.window_title().starts_with("Unsaved Result"));
    app.panels[result].dirty = false;
    assert!(app.window_title().starts_with("Unsaved Result"), "an empty result has not been saved");
    let saved = temp_path("window-title-result");
    std::fs::write(&saved, "").unwrap();
    app.panels[result].saved_to = Some(saved.clone());
    app.panels[result].saved_snapshot = Some(Arc::from(""));
    app.panels[result].saved_stamp = saved_file_stamp(&saved);
    assert!(app.window_title().starts_with("Result"));
    std::fs::write(&saved, "external edit").unwrap();
    assert!(app.window_title().starts_with("Unsaved Result"));
    std::fs::remove_file(saved).ok();
}

#[test]
fn an_oversized_file_drop_is_rejected_as_one_batch() {
    #[derive(Debug)]
    struct TestDroppedFile(PathBuf);
    impl egui::DroppedFile for TestDroppedFile {
        fn path(&self) -> &Path { &self.0 }
        fn bytes(&self) -> Result<Vec<u8>, String> { Ok(Vec::new()) }
    }
    let mut app = test_app();
    app.panels[0].replace("baseline\n".into());
    app.panel_rects = vec![
        egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0)),
        egui::Rect::from_min_size(egui::pos2(100.0, 0.0), egui::vec2(100.0, 100.0)),
    ];
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        events: vec![egui::Event::PointerMoved(egui::pos2(150.0, 50.0))],
        dropped_files: (0..6).map(|n| Arc::new(TestDroppedFile(PathBuf::from(format!("file-{n}")))) as egui::DroppedFileHandle).collect(),
        ..Default::default()
    };
    ctx.run_ui(input, |_ui| app.accept_drops(&ctx)).textures_delta.clear();
    assert!(app.dialog.is_none(), "a partial batch was queued");
    message(&mut app, "Nothing was loaded");
}

#[test]
fn opening_a_candidate_selects_its_diff_only_after_a_successful_read() {
    let path = temp_path("choose-candidate");
    std::fs::write(&path, "proposal\n").unwrap();
    let mut app = test_app();
    app.add_panel();
    app.request_destructive(DestructiveAction::LoadFiles(vec![(2, path.clone())]));
    assert_eq!((app.reference, app.shown, app.focused), (0, 2, 2));
    assert_eq!((app.reveal_panel, app.reveal_pair), (Some(2), Some(2)));
    app.open_into(0, path.clone());
    assert_eq!((app.reference, app.shown, app.focused), (0, 2, 0));
    std::fs::remove_file(&path).unwrap();
    app.open_into(1, path.clone());
    message(&mut app, &format!("Could not read {}", path.display()));
    assert_eq!((app.reference, app.shown, app.focused), (0, 2, 0));
}

#[test]
fn opening_a_selected_result_preserves_contents_and_save_identity() {
    let dir = temp_path("open-selected-result");
    std::fs::create_dir_all(&dir).unwrap();
    let opened = dir.join("new-input.txt");
    std::fs::write(&opened, "replacement input\n").unwrap();

    for mergetool in [false, true] {
        for dirty in [false, true] {
            let saved = dir.join(format!("result-{mergetool}-{dirty}.txt"));
            let resolved = Arc::new(AtomicBool::new(false));
            let mut app = test_app();
            app.panels[0].text = "seed\n".into();
            app.panels[1].text = "candidate\n".into();
            app.start_result(Some(0));
            let result = app.result_panel().unwrap();
            if mergetool {
                app.mergetool = Some(settled_session(MergeTool {
                    merged: saved.clone(),
                    resolved: resolved.clone(),
                }));
            }
            assert_eq!(app.write_result_to(result, saved.clone(), SaveAction::SaveAs), SaveOutcome::Saved);
            if dirty {
                app.panels[result].text.push_str("manual edit\n");
                app.result_edited(result);
            }
            app.stop_building();
            app.set_reference(0);
            app.shown = result;
            app.publish_resolution();
            let before = (
                app.panels[result].text.clone(),
                app.panels[result].saved_snapshot.clone(),
                app.panels[result].saved_stamp,
                app.panels[result].version(),
                app.result_identity_view(result).state,
            );

            // This is the native Open shortcut route. The result guard
            // must return before a file dialog is created.
            let ctx = egui::Context::default();
            let mut input = egui::RawInput::default();
            input.events.push(egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
            input.events.push(egui::Event::Key {
                key: Key::O,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            });
            let mut output = ctx.run_ui(input, |_ui| {
                let actions = app.capture_keys(&ctx);
                app.handle_keys(&ctx, actions);
            });
            output.textures_delta.clear();
            message(&mut app, "input panel");
            assert!(app.dialog.is_none());

            // A caller bypassing the dialog still cannot bind a result to
            // an input path or leave unrelated text claiming to be saved.
            app.open_into(result, opened.clone());
            app.publish_resolution();
            assert_eq!(app.panels[result].text, before.0);
            assert_eq!(app.panels[result].saved_snapshot, before.1);
            assert!(app.panels[result].saved_stamp == before.2);
            assert_eq!(app.panels[result].version(), before.3);
            assert_eq!(app.result_identity_view(result).state, before.4);
            assert_eq!(app.panels[result].saved_to.as_ref(), Some(&saved));
            assert_eq!(app.result_save_target(result).as_ref(), Some(&saved));
            assert!(app.panels[result].path.is_none());
            assert!(app.panels[result].result);
            assert_eq!(app.panels[result].dirty, dirty);
            assert_eq!(app.panel_has_unsaved_content(result), dirty);
            assert_eq!(resolved.load(Ordering::Relaxed), mergetool && !dirty);
            assert_eq!(std::fs::read_to_string(&saved).unwrap(), "seed\n");
        }
    }

    let mut app = test_app();
    app.open_into(1, opened.clone());
    assert_eq!(app.panels[1].text, "replacement input\n");
    assert_eq!(app.panels[1].path.as_ref(), Some(&opened));
    assert_eq!(app.focus_panel, Some(1));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn explicit_file_pairs_compare_even_when_one_or_both_files_are_empty() {
    let dir = temp_path("empty-file-comparison");
    std::fs::create_dir_all(&dir).unwrap();
    let left = dir.join("left.txt");
    let right = dir.join("right.txt");
    let delta = Delta::discover().expect("the test suite needs delta");
    for (a, b) in [("", "added\n"), ("deleted\n", ""), ("", "")] {
        std::fs::write(&left, a).unwrap();
        std::fs::write(&right, b).unwrap();
        let mut app = test_app_with_launch(
            delta.clone(),
            Settings { inherit_gitconfig: false, ..Settings::default() },
            Launch { files: vec![left.clone(), right.clone()], ..Launch::default() },
        );
        assert!(app.compares(), "explicit file pair {a:?} / {b:?} waits for Compare");
        assert_eq!(app.panels[0].path.as_ref(), Some(&left));
        assert_eq!(app.panels[1].path.as_ref(), Some(&right));
        let cached = render_job(
            &delta,
            &app.panels[0].snapshot(),
            &app.panels[1].snapshot(),
            &app.effective_options(),
            app.current_key(),
            false,
            &Cancel::default(),
        ).unwrap();
        assert_eq!(cached.is_blank(), a == b);
        if a != b {
            let change = &cached.hunks[0].0;
            assert_eq!(change.old.len(), usize::from(!a.is_empty()));
            assert_eq!(change.new.len(), usize::from(!b.is_empty()));
        }

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut output = ctx.run_ui(Default::default(), |ui| app.toolbar(ui, &ctx));
        output.textures_delta.clear();
        let update = output.platform_output.accesskit_update.unwrap();
        let compare = update.nodes.iter().find(|(_, node)| {
            node.label().is_some_and(|label| label.starts_with("Compare"))
        }).expect("Compare action");
        assert!(!compare.1.is_disabled(), "empty files must remain retryable");
    }

    let startup = |files, preload| test_app_with_launch(
        delta.clone(), Settings::default(),
        Launch { files, preload, ..Launch::default() },
    );
    assert!(!startup(Vec::new(), None).compares());
    assert!(!startup(vec![left], None).compares());
    assert!(!startup(Vec::new(), Some("clipboard only".into())).compares());
    assert!(startup(vec![right], Some("clipboard content".into())).compares());
    std::fs::remove_dir_all(dir).ok();
}

/// The panel is an editor, so what it shows has to be what gets compared, and
/// merge mode splices its text. Handing delta what the file holds renders
/// something the user cannot see -- which looked exactly like the app
/// ignoring every keystroke.
#[test]
fn editing_a_file_panel_compares_the_buffer_and_not_the_file() {
    let mut p = file_panel("fn main() {}\n");
    assert_eq!(p.snapshot().as_bytes(), b"fn main() {}\n");
    p.text.insert_str(0, "// edited\n");
    p.edited = true;
    assert_eq!(p.snapshot().as_bytes(), b"// edited\nfn main() {}\n");
}

/// Once the bytes travel as a pipe, delta has no filename to infer from, so
/// the extension has to survive as `--default-language`.
#[test]
fn an_edited_file_panel_still_knows_its_language() {
    let mut p = file_panel("fn main() {}\n");
    p.edited = true;
    assert_eq!(p.language_hint(&[]).as_deref(), Some("rs"));
}

/// delta's rule for the name of a file, which it cannot see here.
#[test]
fn a_whole_file_name_that_delta_lists_beats_the_extension() {
    let known = ["cargo.lock", "cmakelists.txt", "h.in", "make", "makefile", "rs"].map(String::from);
    let hint = |name: &str, known: &[String]| {
        let mut panel = file_panel("some words\n");
        panel.path = Some(Path::new("/tmp").join(name));
        panel.language_hint(known)
    };
    for (name, language) in [
        ("Makefile", Some("Makefile")), ("Cargo.lock", Some("Cargo.lock")), ("CMakeLists.txt", Some("CMakeLists.txt")),
        ("h.in", Some("h.in")), ("main.rs", Some("rs")), ("notes.txt", Some("txt")), ("README", None),
        // Listed, but delta leaves so short a name plain if it has no extension.
        ("make", None),
    ] {
        assert_eq!(hint(name, &known).as_deref(), language, "{name}");
    }
    // Until delta has answered there is only the extension.
    assert_eq!(hint("Cargo.lock", &[]).as_deref(), Some("lock"));
    assert_eq!(hint("Makefile", &[]), None);
}

/// The oracle is delta itself, which sees the names in a patch between files.
#[test]
fn files_known_by_their_whole_name_are_drawn_as_delta_draws_the_files() {
    let delta = Delta::discover().expect("these tests require `delta` on PATH");
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in [
        ("Makefile", "all: main.o\n\t$(CC) -o app main.o # link\n"),
        ("Dockerfile", "FROM alpine:3 AS base\nRUN apk add git # tools\n"),
        ("CMakeLists.txt", "project(demo VERSION 1.0)\nadd_executable(demo main.c) # app\n"),
        ("Cargo.lock", "[[package]]\nname = \"demo\"\nversion = \"1.0.0\" # note\n"),
        (".gitignore", "# build output\ntarget/\n!target/keep\n"),
        ("go.mod", "module example.com/demo\n\ngo 1.22 // toolchain\n"),
        ("make", "all: main.o\n\t$(CC) -o app main.o # link\n"),
    ] {
        let files = ["before", "after"].map(|side| dir.path().join(side).join(name));
        for (path, text) in files.iter().zip([text.to_string(), format!("{text}{text}")]) {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let settings = Settings { inherit_gitconfig: false, ..Settings::default() };
        let launch = Launch { files: files.to_vec(), ..Launch::default() };
        let mut app = test_app_with_launch(delta.clone(), settings, launch);
        // Named, because the environment may name another one in BAT_THEME.
        app.preferences.settings.syntax_theme = Some("Monokai Extended".into());
        let ctx = diff_test_context(&app);
        ctx.enable_accesskit();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !(matches!(app.known_languages, Languages::Ready(_)) && app.is_fresh()) {
            app_ui_test_pass(&mut app, &ctx, Vec::new());
            assert!(Instant::now() < deadline, "{name}: {:?}", app.current_messages());
            std::thread::sleep(Duration::from_millis(5));
        }

        let options = |language: Option<String>| Options { default_language: language, marked_hunks: false, ..app.effective_options() };
        let drawn = |patch: &[u8], options: &Options| ansi::body(&ansi::parse(&delta.render_patch(patch, options).unwrap())).to_vec();
        let between_files = std::process::Command::new("git")
            .args(app.effective_options().git_diff_args()).args(&files)
            .env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output().unwrap().stdout;
        let expected = drawn(&between_files, &options(None));
        let shown = app.shown_diff().unwrap();
        assert_eq!(*shown.lines, *expected, "{name} is drawn otherwise than by delta");

        let whole_name = app.panels[1].language_hint(app.known_languages.known());
        let extension = drawn(&shown.patch, &options(app.panels[1].language_hint(&[])));
        if name == "make" {
            assert_eq!((whole_name, extension), (None, expected));
        } else {
            assert_eq!(whole_name.as_deref(), Some(name));
            assert_ne!(extension, expected, "{name} needs no whole name, so this proves nothing");
            let window = app_ui_test_pass(&mut app, &ctx, Vec::new());
            assert!(labelled_bounds(&window, &format!("Panel B language: {name}")).is_some(), "{:?}", node_texts(&window));
        }
    }
}

/// Git's copies keep the extension of the file but not its name.
#[test]
fn the_versions_of_a_merge_have_the_language_of_the_file_being_merged() {
    let dir = tempfile::tempdir().unwrap();
    let files = ["BASE", "LOCAL", "REMOTE"].map(|side| dir.path().join(format!("Cargo_{side}_123.lock")));
    for path in &files {
        std::fs::write(path, "some words\n").unwrap();
    }
    let (mut app, _) = test_mergetool_app(&files, dir.path().join("Cargo.lock"));
    assert_eq!(app.resolve_language().as_deref(), Some("lock"));
    app.known_languages = Languages::Ready(vec!["cargo.lock".into()]);
    assert_eq!(app.resolve_language().as_deref(), Some("Cargo.lock"));

    // Another file in that panel is not a version of it any more.
    let other = dir.path().join("notes.txt");
    std::fs::write(&other, "some words\n").unwrap();
    app.panels[app.shown].bind(other).unwrap();
    assert_eq!(app.resolve_language().as_deref(), Some("txt"));
}

/// Most windows compare pasted text, and that has no name to look up.
#[test]
fn delta_is_asked_which_names_it_knows_once_a_panel_has_a_file() {
    let mut app = test_app();
    let ctx = diff_test_context(&app);
    ctx.enable_accesskit();
    app.panels[1].replace("fn main() {}\n".into());
    app_ui_test_pass(&mut app, &ctx, Vec::new());
    assert!(matches!(app.known_languages, Languages::Idle));
    app.panels[1] = file_panel("fn main() {}\n");
    app_ui_test_pass(&mut app, &ctx, Vec::new());
    assert!(!matches!(app.known_languages, Languages::Idle));
}

/// delta's answer often comes after the first render, and must not leave the pair
/// behind with the old colours. A large pair is otherwise rendered only on request.
#[test]
fn an_up_to_date_pair_is_rendered_once_more_when_its_file_name_turns_out_to_be_known() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Pair { NotCompared, UpToDate, EditedSince }
    const SMALL: usize = 1_000;
    const LARGE: usize = 2 * AUTO_RENDER_BYTES;
    let ctx = egui::Context::default();
    for (name, bytes, pair, again) in [
        ("Makefile", SMALL, Pair::UpToDate, true),
        ("Makefile", LARGE, Pair::UpToDate, true),
        ("Makefile", SMALL, Pair::NotCompared, false),
        ("Makefile", LARGE, Pair::NotCompared, false),
        ("Makefile", LARGE, Pair::EditedSince, false),
        ("notes.txt", SMALL, Pair::UpToDate, false),
        ("notes.txt", LARGE, Pair::UpToDate, false),
    ] {
        let case = format!("{name}, {bytes} bytes, {pair:?}");
        let mut app = test_app();
        app.panels[1] = file_panel(&"all: main.o\n".repeat(bytes / 12));
        app.panels[1].path = Some(Path::new("/tmp").join(name));
        if pair != Pair::NotCompared {
            app.panels[0].text = "all:\n".into();
            let key = app.current_key();
            app.renders.cache.insert(app.shown, rendered_for(key));
        }
        if pair == Pair::EditedSince {
            app.touch_panel(1);
        }
        let (answer, pending) = channel();
        app.known_languages = Languages::Loading(pending);
        app.look_up_languages(&ctx);
        app.tick(&ctx);
        assert!(app.renders.in_flight().is_none(), "{case}: delta has not answered yet");
        answer.send(Ok(vec!["makefile".into()])).unwrap();
        app.look_up_languages(&ctx);
        app.tick(&ctx);
        let wanted = app.current_key();
        assert_eq!(app.renders.in_flight(), again.then_some(&wanted), "{case}");
        app.look_up_languages(&ctx);
        assert!(!app.renders.requested, "{case}: a request is left over");
    }
}

#[test]
fn an_explicit_language_beats_both_the_extension_and_the_sniffer() {
    let mut p = file_panel("fn main() {}\n");
    p.language = Some("py".into());
    assert_eq!(p.language_hint(&[]).as_deref(), Some("py"));
    p.language = Some("   ".into());
    assert_eq!(
        p.language_hint(&[]).as_deref(),
        Some("rs"),
        "blank is not a choice"
    );
}

/// Prose is a normal thing to paste and delta renders it fine unhighlighted.
#[test]
fn a_pasted_prose_panel_claims_no_language() {
    let mut p = Panel::empty();
    p.text = "The quick brown fox jumps over the lazy dog.\nIt did so twice.\n".into();
    p.resniff();
    assert_eq!(p.language_hint(&[]), None);
}

/// Clearing a panel has to drop the watch with the path, or the watcher
/// keeps waking the UI for a file nothing is looking at.
#[test]
fn clearing_a_panel_stops_it_following_anything() {
    let mut p = file_panel("x\n");
    p.watch = true;
    p.clear();
    assert!(p.path.is_none() && !p.watch);
}

#[test]
fn oversized_files_are_refused_before_binding() {
    let path = temp_path("oversized");
    let file = File::create(&path).unwrap();
    file.set_len(MAX_PANEL_BYTES as u64 + 1).unwrap();
    let mut panel = Panel::empty();
    panel.text = "keep me\n".into();

    let error = panel.bind(path.clone()).unwrap_err();

    assert!(error.contains("stops at"));
    assert_eq!(panel.text, "keep me\n");
    assert!(panel.path.is_none());
    let _ = std::fs::remove_file(path);
}

/// A folder is named as one, with the reason it cannot be a panel. It used
/// to be "could not read … as text: it is not a regular file", which is
/// true and says nothing about what delgui does take.
#[test]
fn a_folder_is_refused_without_opening_it_and_says_what_is_compared() {
    let dir = temp_path("directory-input");
    std::fs::create_dir_all(&dir).unwrap();

    let error = String::from(read_panel_text(&dir).unwrap_err());

    assert_eq!(
        error,
        format!("{} is a folder. delgui compares one pair of files at a time.", dir.display()),
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// Previous/Next difference and the "n of m" counter are driven by
/// `Cached::hunks`, which used to be filled only while merging -- so in a
/// plain comparison, which is what the app mostly is, the controls never
/// appeared and nothing said how many differences there were.
#[test]
fn a_plain_render_knows_where_its_differences_are() {
    let delta = Delta::discover().expect("these tests require `delta` on PATH");
    let mut lines: Vec<String> = (0..20).map(|i| format!("line {i}\n")).collect();
    let before: String = lines.concat();
    // Far enough apart that three lines of context cannot join them.
    lines[2] = "line two, changed\n".into();
    lines[17] = "line seventeen, changed\n".into();
    let after: String = lines.concat();

    for hunk_headers in [false, true] {
        let mut app = test_app();
        app.preferences.settings.hunk_headers = hunk_headers;
        // Whoever runs this can have a gitconfig that joins the two.
        app.preferences.settings.inherit_gitconfig = false;
        app.panels[0].text = before.clone();
        app.panels[1].text = after.clone();
        assert!(!app.merging());

        let cached = render_job(
            &delta,
            &Input::new(before.clone()),
            &Input::new(after.clone()),
            &app.effective_options(),
            app.current_key(),
            false,
            &Cancel::default(),
        )
        .expect("render");

        assert_eq!(
            cached.hunks.len(),
            2,
            "two changes three lines apart are two differences (headers={hunk_headers})",
        );
        for (_, span) in &cached.hunks {
            assert!(
                span.start < span.end && span.end <= cached.lines.len(),
                "a difference points outside the rows that get drawn",
            );
        }
        assert!(
            !cached.lines.iter().any(|line| line
                .spans
                .iter()
                .any(|span| span.text.contains(merge::HUNK_LABEL))),
            "the mark delta was asked for is still on screen (headers={hunk_headers})",
        );
    }
}

/// Which side a panel is on is the whole meaning of red and green, so
/// swapping has to be exact: the same two panels, the other way round.
#[test]
fn swapping_sides_exchanges_the_two_panels_and_nothing_else() {
    let mut app = test_app();
    app.add_panel();
    app.reference = 0;
    app.shown = 2;
    app.swap_sides();
    assert_eq!((app.reference, app.shown), (2, 0));

    // The difference from `MakeReference`, which promotes the shown panel
    // and lets `normalize` pick whatever is left: the *first* other panel,
    // which past two panels is not the one that was the baseline.
    app.reference = 1;
    app.shown = 2;
    app.swap_sides();
    assert_eq!((app.reference, app.shown), (2, 1));
    app.reference = 1;
    app.shown = 2;
    let shown = app.shown;
    app.set_reference(shown);
    assert_eq!((app.reference, app.shown), (2, 0));

    // And back again, which is what makes it a toggle rather than a walk.
    app.reference = 0;
    app.shown = 1;
    app.swap_sides();
    app.swap_sides();
    assert_eq!((app.reference, app.shown), (0, 1));
}

/// The baseline is the result being built and its candidates are what it is
/// built from; there is no other way round for that to be. The button is
/// drawn only in the same branch, so this is the keyboard's guard.
#[test]
fn swapping_sides_is_refused_while_a_result_is_being_built() {
    let mut app = test_app();
    app.panels[0].result = true;
    app.reference = 0;
    app.shown = 1;
    app.result.building = true;
    assert!(app.merging());
    app.swap_sides();
    assert_eq!((app.reference, app.shown), (0, 1));
}

#[test]
fn copied_command_words_are_always_shell_quoted() {
    assert_eq!(shell_quote("plain"), "'plain'");
    assert_eq!(shell_quote("a path/file"), "'a path/file'");
    assert_eq!(
        shell_quote("it's;$HOME$(touch nope)"),
        "'it'\\''s;$HOME$(touch nope)'"
    );
}

/// Positional labels, so removing a panel does not rename the others'
/// identity out from under a tab the user was on.
#[test]
fn panels_are_labelled_by_position() {
    assert_eq!((title(0), title(1), title(5)), ('A', 'B', 'F'));
}

/// In Whole file view git reports one hunk, so the strip read "1 of 1" over
/// a pair with hundreds of changes.
#[test]
fn whole_file_view_says_how_many_changes_its_one_block_holds() {
    let delta = Delta::discover().expect("these tests require `delta` on PATH");
    let lines: Vec<String> = (0..40).map(|i| format!("line {i}\n")).collect();
    let mut changed = lines.clone();
    for i in [2, 17, 33] {
        changed[i] = format!("changed {i}\n");
    }
    let mut app = test_app();
    app.preferences.settings.inherit_gitconfig = false;
    app.panels[0].text = lines.concat();
    app.panels[1].text = changed.concat();
    let (ctx, _) = modal_test_context();
    let strip = |app: &mut App, context: Context| {
        app.preferences.settings.context = context;
        render_test_pair(app, &delta);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1_240.0, 860.0));
        let mut texts = Vec::new();
        for _ in 0..2 {
            let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
            output.textures_delta.clear();
            texts = node_texts(&output.platform_output.accesskit_update.unwrap());
        }
        texts
    };

    let whole = strip(&mut app, Context::Whole);
    let cached = app.shown_diff().unwrap();
    assert_eq!((cached.hunks.len(), cached.changes), (1, 3));
    assert!(whole.iter().any(|text| text == "3 differences in 1 block"), "{whole:?}");

    let tight = strip(&mut app, Context::Tight);
    let cached = app.shown_diff().unwrap();
    assert_eq!((cached.hunks.len(), cached.changes), (3, 3));
    assert!(!tight.iter().any(|text| text.contains("differences in")), "{tight:?}");
}

/// In a panel opened from a file, the override field kept the first
/// character typed and dropped the rest: "klingon" arrived as "k". The
/// sentence above the field is drawn only until an override exists, and
/// the field's id used to be counted from the widgets before it.
#[test]
fn the_language_field_of_a_file_panel_takes_more_than_one_character() {
    let mut app = test_app();
    app.panels[1] = file_panel("fn main() {}\n");
    let (lookup, pending) = channel();
    app.known_languages = Languages::Loading(pending);
    let (ctx, screen) = modal_test_context();
    let pass = |app: &mut App, events: Vec<egui::Event>| {
        let mut input = screen_input(screen);
        input.events = events;
        let mut output = ctx.run_ui(input, |ui| app.panel_row(ui));
        output.textures_delta.clear();
        output.platform_output.accesskit_update.unwrap()
    };
    let click = |at: egui::Pos2| {
        [true, false].map(|pressed| egui::Event::PointerButton {
            pos: at, button: egui::PointerButton::Primary, pressed,
            modifiers: egui::Modifiers::NONE,
        })
    };
    let click_on = |app: &mut App, label: &str| {
        let mut update = pass(app, Vec::new());
        for _ in 0..3 {
            update = pass(app, Vec::new());
        }
        let at = labelled_bounds(&update, label)
            .unwrap_or_else(|| panic!("{label:?} is on screen: {:?}", node_texts(&update)))
            .center();
        let [press, release] = click(at);
        pass(app, vec![egui::Event::PointerMoved(at), press]);
        pass(app, vec![release]);
    };

    click_on(&mut app, "Panel B language: rs");
    click_on(&mut app, "Language of panel B");
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(app.panels[1].language_id()));

    // The click that focused the field must not have closed the menu
    // around it, which is what a menu does with a click by default.
    let open = pass(&mut app, Vec::new());
    assert!(
        labelled_bounds(&open, "Language of panel B").is_some(),
        "clicking into the field closed its menu",
    );
    pass(&mut app, vec![egui::Event::Text("k".into())]);
    assert_eq!(app.panels[1].language.as_deref(), Some("k"));
    pass(&mut app, vec![egui::Event::Text("l".into())]);
    assert_eq!(app.panels[1].language.as_deref(), Some("kl"), "the second character was lost");
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(app.panels[1].language_id()));

    // Let the extension check finish just as the user presses the button.
    // A warning must not put another control under the pointer.
    let update = pass(&mut app, Vec::new());
    let at = labelled_bounds(&update, "Detect automatically").unwrap().center();
    let [press, release] = click(at);
    lookup.send(Err(delgui_core::delta::DeltaError::NotFound)).unwrap();
    let pressed = pass(&mut app, vec![egui::Event::PointerMoved(at), press]);
    assert!(matches!(app.known_languages, Languages::Failed));
    assert!(labelled_bounds(&pressed, "Detect automatically").unwrap().contains(at));
    pass(&mut app, vec![release]);
    let closed = pass(&mut app, Vec::new());
    assert_eq!(app.panels[1].language, None);
    assert!(labelled_bounds(&closed, "Language of panel B").is_none());
}

/// `xtt` for `txt` took the colours away exactly as `txt` would have, and
/// nothing said it was not a language.
#[test]
fn a_language_delta_does_not_know_is_marked_and_still_accepted() {
    let mut app = test_app();
    app.delta = Delta::discover().expect("these tests require `delta` on PATH");
    app.panels[1].text = "fn main() {}\n".into();
    assert_eq!(app.unknown_language_note(1), None, "no override, nothing to mark");
    assert!(matches!(app.known_languages, Languages::Idle), "delta is asked only when there is a name to check");

    app.panels[1].language = Some("xtt".into());
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.known_languages.request(&app.delta, &ctx);
        if !matches!(app.known_languages, Languages::Loading(_)) {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    let note = app.unknown_language_note(1).expect("a note about xtt");
    assert!(note.contains("“xtt”") && note.contains("does not know"), "{note}");
    assert_eq!(app.panels[1].language_hint(&[]).as_deref(), Some("xtt"), "it is not blocked");

    for known in ["txt", "rs", "RS", "ipynb"] {
        app.panels[1].language = Some(known.into());
        assert_eq!(app.unknown_language_note(1), None, "{known} is a language");
    }
    app.panels[1].language = Some(" Rust ".into());
    assert!(app.unknown_language_note(1).unwrap().contains("Type a file extension"));

    // A delta that cannot list its languages is not grounds to mark any.
    app.known_languages = Languages::Failed;
    app.panels[1].language = Some("xtt".into());
    assert_eq!(app.unknown_language_note(1), None);
}

#[test]
fn a_drop_with_one_free_slot_counts_it_in_the_singular() {
    assert!(drop_too_large_notice(2, 1, true).contains("only 1 available panel slot. "));
    assert!(drop_too_large_notice(4, 2, true).contains("only 2 available panel slots. "));
}

/// A changed image opened as two panels reading "Empty" under the first-run
/// text, which in a run of difftool windows reads as a glitch or as an
/// empty file.
#[test]
fn a_binary_difftool_pair_keeps_its_labels_and_says_it_is_not_text() {
    let dir = temp_path("git-blob-binary");
    let worktree = dir.join("worktree");
    std::fs::create_dir_all(&worktree).unwrap();
    let (before, after) = (dir.join("logo.png"), worktree.join("logo.png"));
    std::fs::write(&before, [0x89, b'P', b'N', b'G', 0xff, 0x00]).unwrap();
    std::fs::write(&after, [0x89, b'P', b'N', b'G', 0xfe, 0x01]).unwrap();
    let mut app = test_app();
    app.panels[0].bind_git_diff_input(before.clone(), 0, &after).unwrap();
    app.panels[1].bind_git_diff_input(after.clone(), 1, &before).unwrap();

    assert_eq!(app.panel_label(0), "Before · logo.png");
    assert_eq!(app.panel_label(1), "After · logo.png");
    assert!(app.window_title().contains("Before · logo.png vs After · logo.png"));
    assert!(app.panels.iter().all(|p| p.text.is_empty() && p.path.is_none()));
    assert_eq!(app.pair_not_text(), Some("logo.png"));

    // An empty buffer standing in for an image must never be diffed: the
    // answer would be "identical", or "deleted" against a text side.
    let ctx = egui::Context::default();
    app.compare_now(&ctx);
    assert!(app.renders.in_flight().is_none(), "a render was started over a file that is not text");
    assert!(!app.is_fresh() && !app.reports_no_differences());

    let (ctx, screen) = modal_test_context();
    let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
    output.textures_delta.clear();
    let texts = node_texts(&output.platform_output.accesskit_update.unwrap());
    assert!(
        texts.iter().any(|text| text.contains("logo.png is not text")),
        "nothing says why there is no diff: {texts:?}",
    );
    assert!(!texts.iter().any(|text| {
        text.contains("Nothing to compare yet") || text.contains("identical")
    }));

    // One readable side changes nothing: there is still no text to diff it with.
    std::fs::write(&before, "was text\n").unwrap();
    app.panels[0].bind_git_diff_input(before, 0, &after).unwrap();
    assert_eq!(app.panels[0].text, "was text\n");
    assert_eq!(app.pair_not_text(), Some("logo.png"));
    std::fs::remove_dir_all(dir).ok();
}

/// A file that is not text outside a Git pair is still an error about that
/// file, and one that is missing is an error about the path -- it used to
/// be told "could not read … as text … delgui compares text".
#[test]
fn a_read_failure_names_its_cause_and_mentions_text_only_for_encoding() {
    let dir = temp_path("read-failures");
    std::fs::create_dir_all(&dir).unwrap();
    let missing = dir.join("missing.txt");
    let error = String::from(read_panel_text(&missing).unwrap_err());
    assert!(error.starts_with(&format!("Could not read {}: ", missing.display())), "{error}");
    assert!(!error.contains("as text") && !error.contains("compares text"), "{error}");

    let binary = dir.join("image.bin");
    std::fs::write(&binary, [0xff, 0xfe, 0x00]).unwrap();
    let failure = read_panel_text(&binary).unwrap_err();
    assert!(matches!(failure, ReadFailure::NotText(_)));
    let error = String::from(failure);
    assert!(error.contains("as text") && error.ends_with("delgui compares text."), "{error}");
    std::fs::remove_dir_all(dir).ok();
}

/// What `git difftool --dir-diff` hands over.
#[test]
fn two_folders_are_reported_as_a_pair_with_the_way_out() {
    let dir = temp_path("dir-diff");
    let (left, right) = (dir.join("left"), dir.join("right"));
    std::fs::create_dir_all(&left).unwrap();
    std::fs::create_dir_all(&right).unwrap();
    let mut app = test_app_with_launch(test_delta(), Settings::default(), Launch {
        files: vec![left.clone(), right], ..Launch::default()
    });
    let error = message(&mut app, "folders").text;
    assert!(error.contains("one pair of files at a time"), "{error}");
    assert!(error.contains("git difftool without --dir-diff"), "{error}");
    assert!(!app.compares());

    // One folder beside a file is named alone, and git is not blamed.
    let file = dir.join("v1.txt");
    std::fs::write(&file, "version 1\n").unwrap();
    let mut app = test_app_with_launch(test_delta(), Settings::default(), Launch {
        files: vec![file, left.clone()], ..Launch::default()
    });
    assert_eq!(
        said(&mut app),
        [format!("{} is a folder. delgui compares one pair of files at a time.", left.display())],
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn files_beyond_the_sixth_panel_are_named() {
    let dir = temp_path("seven-files");
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = (1..=8).map(|n| dir.join(format!("quote{n}.txt"))).collect();
    for file in &files {
        std::fs::write(file, "quote\n").unwrap();
    }
    let mut app = test_app_with_launch(test_delta(), Settings::default(), Launch {
        files: files.clone(), ..Launch::default()
    });
    assert_eq!(app.panels.len(), MAX_PANELS);
    let error = message(&mut app, "Only 6 panels can be opened. Not loaded: ").text;
    for skipped in &files[MAX_PANELS..] {
        assert!(error.contains(&skipped.display().to_string()), "{error}");
    }
    assert!(!error.contains(&files[5].display().to_string()), "{error}");

    let many: Vec<PathBuf> = (0..9).map(|n| PathBuf::from(format!("f{n}"))).collect();
    assert!(not_loaded_notice(&many).ends_with("Not loaded: f0, f1, f2, f3 and 5 more."));
    std::fs::remove_dir_all(dir).ok();
}

/// Combine… offered every starting point with all six panels in use, and
/// only said there was no room after one had been chosen.
#[test]
fn combine_is_disabled_with_the_add_panel_reason_when_no_slot_is_free() {
    let mut app = test_app();
    assert_eq!(app.combine_unavailable_reason(), None);
    while app.panels.len() < MAX_PANELS {
        app.add_panel();
    }
    for (i, p) in app.panels.iter_mut().enumerate() {
        p.text = format!("quote {i}\n");
    }
    assert_eq!(app.combine_unavailable_reason(), Some(PANELS_FULL.as_str()));

    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, 12.5);
    ctx.enable_accesskit();
    let mut output = ctx.run_ui(Default::default(), |ui| app.pair_strip(ui, &ctx));
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.expect("AccessKit tree update");
    let combine = update.nodes.iter()
        .find(|(_, node)| node.label() == Some("Combine…"))
        .expect("the Combine button");
    assert!(combine.1.is_disabled());

    // A result that already exists needs no new slot.
    app.remove_panel(5);
    app.start_result(Some(0));
    assert_eq!(app.panels.len(), MAX_PANELS);
    assert_eq!(app.combine_unavailable_reason(), None);
}

#[test]
fn a_skipped_paste_is_said_in_the_window() {
    let mut app = test_app_with_launch(test_delta(), Settings::default(), Launch {
        paste_skipped: true, ..Launch::default()
    });
    assert_eq!(said(&mut app), ["The clipboard held no text, so --paste was skipped."]);
    assert_eq!(test_app().current_messages(), []);
}

#[test]
fn a_file_of_exactly_the_limit_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("full.txt");
    std::fs::write(&path, "x".repeat(MAX_PANEL_BYTES)).unwrap();
    assert!(files::read_panel_text(&path).is_ok_and(|text| text.len() == MAX_PANEL_BYTES));
}

#[test]
fn the_language_menu_is_narrow_and_speaks_plainly() {
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    let dir = tempfile::tempdir().unwrap();
    let files = ["a.py", "b.py"].map(|name| file(dir.path(), name, name)).to_vec();
    for ui_pt in [13.0, 20.0] {
        let mut window = open(Settings { ui_pt, ..plain() }, Launch { files: files.clone(), ..Launch::default() });
        click(&mut window, "Panel B language");
        let field = place_of(&window, "Language of panel B");
        // The menu is the smallest thing drawn around its field.
        let menu = rectangles(&window).into_iter().map(|(_, shape)| shape.rect)
            .filter(|rect| rect.contains_rect(field.expand(2.0))).min_by(|a, b| a.area().total_cmp(&b.area())).unwrap();
        assert!(menu.width() <= 20.0 * ui_pt, "{ui_pt} pt: the menu is {menu:?}");
        for node in window.get_all_by(|_| true) {
            let node = node.accesskit_node();
            for text in [node.label(), node.value(), node.description()].into_iter().flatten() {
                let word = ["hint", "override", "syntax", "snapshot", "buffer", "sniff"].into_iter().find(|word| text.contains(word));
                assert_eq!(word, None, "{text:?}");
            }
        }
    }
}
