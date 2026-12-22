//! Exercise operations in sequence, including the state retained by egui.
use super::*;

#[test]
fn replacing_a_baseline_invalidates_equal_and_late_comparisons() {
    let delta = Delta::discover().unwrap();
    let mut app = test_app();
    app.preferences.settings.inherit_gitconfig = false;
    for _ in 0..2 {
        app.paste_into_new_panel(Some("alpha\n".into()));
    }
    render_test_pair(&mut app, &delta);
    assert!(app.reports_no_differences());
    let old = app.current_key();
    app.clear_panel(0);
    assert!(!app.is_fresh());
    app.paste_into_new_panel(Some("beta\n".into()));
    app.renders.complete(&old, Ok(rendered_for(old.clone())));
    app.poll();
    assert!(!app.is_fresh());
    assert_eq!(app.clipboard_diff(), None);
    render_test_pair(&mut app, &delta);
    assert!(!app.reports_no_differences());
    assert!(app.clipboard_diff().unwrap().contains("-beta\n+alpha\n"));
}

#[test]
fn replacing_a_candidate_cannot_replay_its_cached_deletion() {
    let delta = Delta::discover().unwrap();
    let mut app = test_app();
    app.preferences.settings.inherit_gitconfig = false;
    app.paste_into_new_panel(Some("seed\n".into()));
    app.start_result(Some(0));
    app.clear_panel(1);
    render_test_pair(&mut app, &delta);
    assert_eq!(app.renders.cache[&1].hunks.len(), 1);
    app.paste_into_new_panel(Some("new\n".into()));
    let ctx = egui::Context::default();
    app.take_hunk(0, &ctx);
    assert_eq!(app.panels[app.reference].text, "seed\n");
    assert!(!app.is_fresh());
    render_test_pair(&mut app, &delta);
    app.take_hunk(0, &ctx);
    assert_eq!(app.panels[app.reference].text, "new\n");
}

#[test]
fn marker_prefixed_content_cannot_look_equal() {
    let mut app = test_app();
    app.preferences.settings.inherit_gitconfig = false;
    app.preferences.settings.side_by_side = false;
    app.preferences.settings.line_numbers = false;
    app.preferences.settings.hunk_headers = false;
    app.preferences.settings.context = Context::Tight;
    app.paste_into_new_panel(Some("␟foo\n".into()));
    app.paste_into_new_panel(Some("␟bar\n".into()));
    render_test_pair(&mut app, &Delta::discover().unwrap());
    assert!(!app.reports_no_differences());
    let cached = app.shown_diff().unwrap();
    let text: String = cached.lines.iter().map(Line::plain_text).collect();
    assert!(text.contains("␟foo") && text.contains("␟bar"));
    assert!(cached.hunks.is_empty() && cached.problem.is_some());
}

fn git_fixture(dir: &Path) -> (App, PathBuf) {
    let files = ["base", "local", "remote"].map(|name| {
        let path = dir.join(name);
        std::fs::write(&path, name).unwrap();
        path
    });
    let target = dir.join("MERGED");
    std::fs::write(&target, "conflict").unwrap();
    let (mut app, _) = test_mergetool_app(&files, target.clone());
    app.write_result(app.reference, "first".into(), &egui::Context::default());
    (app, target)
}

#[test]
fn starting_over_keeps_the_last_git_save_as_the_expected_contents() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = git_fixture(dir.path());
    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
    app.start_result(Some(1));
    app.write_result(app.reference, "second".into(), &egui::Context::default());
    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
    assert_eq!(std::fs::read(&target).unwrap(), b"second");
    app.start_result(Some(2));
    app.write_result(app.reference, "third".into(), &egui::Context::default());
    std::fs::write(&target, "external").unwrap();
    assert!(matches!(app.save_result(SaveAction::Save), SaveOutcome::Refused(_)));
    assert_eq!(std::fs::read(target).unwrap(), b"external");
}

#[test]
fn exporting_over_a_hard_link_does_not_authorize_overwriting_git() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = git_fixture(dir.path());
    let copy = dir.path().join("copy");
    std::fs::hard_link(&target, &copy).unwrap();
    assert_eq!(app.save_result_to(app.reference, copy.clone(), SaveAction::SaveAs), SaveOutcome::Saved);
    assert_eq!(std::fs::read(copy).unwrap(), b"first");
    assert_eq!(std::fs::read(&target).unwrap(), b"conflict");
    std::fs::write(&target, "external").unwrap();
    assert!(matches!(app.save_result(SaveAction::Save), SaveOutcome::Refused(_)));
    assert_eq!(std::fs::read(target).unwrap(), b"external");
    assert!(app.panels[app.reference].dirty);
}

fn chord(key: Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    use egui::Event;
    vec![
        Event::ModifiersChanged(modifiers),
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
        Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
        Event::ModifiersChanged(egui::Modifiers::NONE),
    ]
}

fn ready_window(app: &mut App) -> egui::Context {
    let ctx = diff_test_context(app);
    ctx.enable_accesskit();
    app.renders.simulate_running(app.current_key(), Duration::ZERO);
    for _ in 0..3 {
        app_ui_test_pass(app, &ctx, vec![]);
    }
    // Panel sizing changes the render width during warmup.
    let key = app.current_key();
    if let Some(cached) = app.renders.cache.get_mut(&app.shown) {
        cached.key = key;
    }
    ctx
}

#[test]
fn soft_wrapping_preserves_selection_copy_undo_and_ime_in_both_editors() {
    use egui::text::{CCursor, CCursorRange};
    use egui::{Event, ImeEvent, OutputCommand, TextEdit};

    let text = "0123456789".repeat(1700);
    let selection = 8067..8349;
    for result in [false, true] {
        let mut app = if result { merging_app(&text, "", vec![]) } else { test_app() };
        let panel = app.reference;
        if !result {
            app.panels[panel].replace(text.clone());
        }
        let id = app.panels[panel].editor_id();
        app.focus_panel = Some(panel);
        let ctx = ready_window(&mut app);
        let select = || {
            let mut state = TextEdit::load_state(&ctx, id).unwrap();
            state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(selection.start), CCursor::new(selection.end),
            )));
            state.store(&ctx, id);
        };
        select();
        let output = app_ui_test_output(&mut app, &ctx, vec![Event::Copy]);
        assert!(output.commands.iter().any(|cmd| {
            matches!(cmd, OutputCommand::CopyText(s) if s == &text[selection.clone()])
        }));
        // The text runs span several visual rows. Neither the copied text nor
        // the accessibility tree should acquire hard breaks at the wraps.
        let update = output.accesskit_update.unwrap();
        let nodes: HashMap<_, _> = update.nodes.into_iter().collect();
        let editor = &nodes[&id.accesskit_id()];
        let range = editor.text_selection().unwrap();
        assert_ne!(range.anchor.node, range.focus.node);
        let read_back: String = editor.children().iter().map(|run| nodes[run].value().unwrap()).collect();
        assert!(read_back == text);

        app_ui_test_pass(&mut app, &ctx, vec![Event::Text("x".into())]);
        let mut expected = text.clone();
        expected.replace_range(selection.clone(), "x");
        assert!(app.panels[panel].text == expected);
        app_ui_test_pass(&mut app, &ctx, chord(Key::Z, egui::Modifiers::COMMAND));
        assert!(app.panels[panel].text == text);

        select();
        let preedit = ImeEvent::Preedit { text: "ka".into(), active_range_chars: None };
        app_ui_test_pass(&mut app, &ctx, vec![Event::Ime(preedit)]);
        expected.replace_range(selection.start..selection.start + 1, "ka");
        assert!(app.panels[panel].text == expected);
        app_ui_test_pass(&mut app, &ctx, vec![Event::Ime(ImeEvent::Commit("か".into()))]);
        expected.replace_range(selection.start..selection.start + 2, "か");
        assert!(app.panels[panel].text == expected);
        let cursor = TextEdit::load_state(&ctx, id).unwrap().cursor.char_range().unwrap();
        assert!(cursor.is_empty());
        assert_eq!(cursor.primary.index, CCursor::new(selection.start + 1).index);
    }
}

#[test]
fn same_frame_navigation_and_take_follow_input_order() {
    use egui::Modifiers as M;
    for take_first in [false, true] {
        let mut app = merging_many(2);
        let ctx = ready_window(&mut app);
        let take = chord(Key::Enter, M::COMMAND.plus(M::SHIFT));
        let next = chord(Key::ArrowDown, M::COMMAND.plus(M::ALT));
        let order = if take_first { [take, next] } else { [next, take] };
        app_ui_test_pass(&mut app, &ctx, order.concat());
        let expected = if take_first { "new 0\nold 1\n" } else { "old 0\nnew 1\n" };
        assert_eq!(app.panels[app.reference].text, expected);
    }
}

#[test]
fn same_frame_take_and_save_follow_input_order() {
    use egui::Modifiers as M;
    let dir = tempfile::tempdir().unwrap();
    for save_first in [false, true] {
        let path = dir.path().join("result");
        let mut app = merging_many(1);
        app.panels[app.reference].saved_to = Some(path.clone());
        let ctx = ready_window(&mut app);
        let take = chord(Key::Enter, M::COMMAND.plus(M::SHIFT));
        let save = chord(Key::S, M::COMMAND);
        let order = if save_first { [save, take] } else { [take, save] };
        app_ui_test_pass(&mut app, &ctx, order.concat());
        let expected = if save_first { "old 0\n" } else { "new 0\n" };
        assert_eq!(std::fs::read_to_string(path).unwrap(), expected);
        assert_eq!(app.panels[app.reference].dirty, save_first);
    }
}

#[test]
fn focused_undo_cannot_restore_an_earlier_result_document() {
    let mut app = test_app();
    app.paste_into_new_panel(Some("seed-one\n".into()));
    app.paste_into_new_panel(Some("seed-two\n".into()));
    app.start_result(Some(0));
    let ctx = ready_window(&mut app);
    app.focus_panel = Some(app.reference);
    app_ui_test_pass(&mut app, &ctx, vec![]);
    app_ui_test_pass(&mut app, &ctx, vec![egui::Event::Text("edited".into())]);
    assert!(app.panels[app.reference].text.contains("edited"));
    app.start_result(Some(1));
    app.focus_panel = Some(app.reference);
    for _ in 0..2 {
        app_ui_test_pass(&mut app, &ctx, vec![]);
    }
    assert!(ctx.text_edit_focused());
    app_ui_test_pass(&mut app, &ctx, chord(Key::Z, egui::Modifiers::COMMAND));
    assert_eq!(app.panels[app.reference].text, "seed-two\n");
}

#[test]
fn the_recovery_copy_preserves_disk_bytes_independently_of_the_editable_result() {
    let dir = tempfile::tempdir().unwrap();
    let (app, target) = git_fixture(dir.path());
    let session = app.mergetool.as_ref().unwrap();
    let bytes = b"external edit\xff";
    std::fs::write(&target, bytes).unwrap();
    let alias = dir.path().join("alias");
    std::fs::hard_link(&target, &alias).unwrap();
    assert!(session.preserve_disk_copy(&alias).is_err());
    let copy = dir.path().join("recovered");
    session.preserve_disk_copy(&copy).unwrap();
    assert!(app.merge_unresolved_on_disk());
    assert_eq!(app.panels[app.reference].text, "first");
    std::fs::write(&target, "conflict").unwrap();
    assert_eq!(std::fs::read(copy).unwrap(), bytes);
}

#[cfg(unix)]
#[test]
fn merge_verification_rejects_devices_oversize_targets_and_dangling_links() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("target");
    let open = || settled_session(MergeTool {
        merged: path.clone(),
        resolved: Arc::new(AtomicBool::new(false)),
    });
    let missing = open();
    assert!(missing.overwrite_refusal().is_none());
    std::os::unix::fs::symlink(dir.path().join("absent"), &path).unwrap();
    assert!(missing.overwrite_refusal().is_some());
    assert!(open().overwrite_refusal().is_some());
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("/dev/null", &path).unwrap();
    assert!(open().overwrite_refusal().is_some());
    std::fs::remove_file(&path).unwrap();
    File::create(&path).unwrap().set_len(4 * MAX_PANEL_BYTES as u64 + 1).unwrap();
    assert!(open().overwrite_refusal().unwrap().contains("too large"));
}

#[test]
fn selected_features_keep_precedence_through_pause_and_restart() {
    let ordered = vec!["zebra".to_string(), "alpha".to_string()];
    let mut config = DeltaConfig { active: ordered.clone(), ..Default::default() };
    for (name, value) in [("alpha", "true"), ("zebra", "false")] {
        config.features.entry(name.into()).or_default().insert("side-by-side".into(), value.into());
    }
    for selected in [None, Some(Vec::new()), Some(ordered.clone())] {
        let expected = selected.clone().unwrap_or_else(|| ordered.clone());
        let load = |settings| App::new_with_environment(
            test_delta(), settings, Launch::default(), Vec::new(), config.clone(),
        );
        let mut app = load(Settings { features: selected, inherit_gitconfig: true, ..Default::default() });
        assert_eq!(app.effective_options().features, expected);
        app.preferences.settings.inherit_gitconfig = false;
        app.set_aside_features();
        assert!(app.effective_options().features.is_empty());
        let mut restarted = load(app.persisted());
        restarted.preferences.settings.inherit_gitconfig = true;
        restarted.resume_gitconfig();
        assert_eq!(restarted.effective_options().features, expected);
        assert_eq!(restarted.persisted().features.as_ref(), Some(&expected));
        assert_eq!(config.inherited_view_modes(expected.iter().map(String::as_str)).side_by_side, !expected.is_empty());
    }
}

#[test]
fn unavailable_catalogs_do_not_rewrite_preferences() {
    for features in [None, Some(vec!["beta".into(), "alpha".into()])] {
        let settings = Settings {
            features, syntax_theme: Some("selected".into()), inherit_gitconfig: true, ..Default::default()
        };
        let mut app = App::with_catalogs(
            test_delta(), settings.clone(), Launch::default(), Err(DeltaError::NotFound), Err(DeltaError::GitNotFound),
        );
        assert!(!app.preferences.config_available);
        app.preferences.settings.inherit_gitconfig = false;
        app.set_aside_features();
        app.preferences.settings.inherit_gitconfig = true;
        app.resume_gitconfig();
        assert_eq!(app.persisted().features, settings.features);
        assert_eq!(app.persisted().syntax_theme, settings.syntax_theme);
    }
}

#[test]
fn return_and_shift_return_move_in_find_without_losing_focus() {
    let mut app = test_app();
    cache_long_diff(&mut app, 120, Vec::new());
    let ctx = diff_test_context(&app);
    let line_height = render::row_height(app.preferences.settings.mono_pt * 1.36, 1.0);
    app.find_query = "row 8".into();
    app.open_find();
    for _ in 0..3 {
        find_test_pass(&mut app, &ctx, vec![]);
    }
    assert!(ctx.text_edit_focused());
    for (modifiers, index, row) in [
        (egui::Modifiers::NONE, 1, 80.0),
        (egui::Modifiers::SHIFT, 0, 8.0),
    ] {
        find_test_pass(&mut app, &ctx, chord(Key::Enter, modifiers));
        assert_eq!(app.navigation.find_cursor, index);
        assert_eq!(app.navigation.diff_offset, (row - 3.0) * line_height);
        assert!(ctx.text_edit_focused());
    }
}

#[test]
fn typing_a_partial_ignore_expression_waits_for_confirmation() {
    let mut app = test_app();
    app.show_settings = true;
    app.catalog_started = true;
    let ctx = ready_window(&mut app);
    ctx.memory_mut(|m| m.request_focus(egui::Id::new("ignore-lines")));
    let key = app.current_key();
    app_ui_test_pass(&mut app, &ctx, vec![egui::Event::Text("[".into())]);
    assert_eq!(app.preferences.ignore_draft, "[");
    assert_eq!(app.current_key(), key);
    assert!(app.persisted().ignore_matching.is_empty());
    app_ui_test_pass(&mut app, &ctx, vec![egui::Event::Text("ab]".into())]);
    app_ui_test_pass(&mut app, &ctx, chord(Key::Enter, egui::Modifiers::NONE));
    assert_ne!(app.current_key(), key);
    assert_eq!(app.persisted().ignore_matching, "[ab]");
}

#[test]
fn a_due_reload_does_not_read_other_watched_panels() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = test_app();
    app.add_panel();
    for (i, panel) in app.panels.iter_mut().enumerate() {
        let file = dir.path().join(i.to_string());
        std::fs::write(&file, "before").unwrap();
        panel.bind(file.clone()).unwrap();
        panel.watch = true;
        std::fs::write(file, "after").unwrap();
    }
    app.shown = 1;
    let key = app.current_key();
    let now = Instant::now();
    app.following.changed(dir.path().join("2"), now - WATCH_DEBOUNCE);
    app.following.changed(dir.path().join("0"), now);
    app.tick(&egui::Context::default());
    assert_eq!(app.current_key(), key);
    assert_eq!(app.panels[0].text, "before");
    assert_eq!(app.panels[1].text, "before");
    assert_eq!(app.panels[2].text, "after");
    assert!(app.following.pending.contains_key(&dir.path().join("0")));
}

// Keep "watch_rerender" in the name so nextest serializes FSEvents users.
#[test]
fn watch_rerender_replaces_the_gui_snapshot_and_copyable_patch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("candidate");
    std::fs::write(&path, "original\n").unwrap();
    let mut app = test_app();
    app.delta = Delta::discover().unwrap();
    app.preferences.settings.inherit_gitconfig = false;
    app.panels[0].replace("before\n".into());
    app.panels[1].bind(path.clone()).unwrap();
    app.panels[1].watch = true;
    let delta = app.delta.clone();
    render_test_pair(&mut app, &delta);
    let ctx = egui::Context::default();
    let key = app.current_key();
    assert!(app.clipboard_diff().unwrap().contains("+original"));
    app.sync_watches(&ctx);
    assert!(app.panels[1].watch, "{:?}", app.current_messages());
    // The one that comes with following it.
    app.following.pending.clear();

    // Probe the same registration until the backend is listening.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !app.following.pending.contains_key(&path) {
        assert!(Instant::now() < deadline, "watcher never became ready");
        std::fs::write(&path, "original\n").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        app.poll_watches();
    }
    app.following.pending.clear();
    let tmp = dir.path().join("edit");
    std::fs::write(&tmp, "replacement\n").unwrap();
    std::fs::rename(tmp, &path).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        app.poll_watches();
        app.tick(&ctx);
        if app.current_key() != key {
            assert_eq!(app.panels[1].text, "replacement\n");
            assert!(app.clipboard_diff().is_none());
            break;
        }
        assert!(Instant::now() < deadline, "replacement never reloaded");
        std::thread::sleep(Duration::from_millis(5));
    }
    while !app.is_fresh() {
        app.poll();
        assert!(Instant::now() < deadline, "worker never finished: {:?}", app.current_messages());
        std::thread::sleep(Duration::from_millis(5));
    }
    let patch = app.clipboard_diff().unwrap();
    assert!(patch.contains("+replacement") && !patch.contains("original"), "{patch}");
}

#[test]
fn retrying_catalogs_uses_current_preferences_and_keeps_unfinished_input() {
    let mut prefs = Preferences::load(
        Settings::default(), Err(DeltaError::NotFound), Err(DeltaError::GitNotFound), &mut Vec::new(),
    );
    let ctx = egui::Context::default();
    let delta = Delta::discover().unwrap();
    prefs.retry_catalogs(&delta, &ctx);
    prefs.settings.line_numbers = !prefs.settings.line_numbers;
    let numbers = prefs.settings.line_numbers;
    prefs.ignore_draft = "[".into();
    let deadline = Instant::now() + Duration::from_secs(5);
    while prefs.poll_retry().is_none() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(prefs.themes_available && prefs.config_available);
    assert!(!prefs.themes.is_empty());
    assert_eq!(prefs.ignore_draft, "[");
    assert_eq!(prefs.settings.line_numbers, numbers);
    assert!(prefs.settings.ignore_matching.is_empty());
}

#[test]
fn candidate_switches_restore_cursors_but_never_replay_unfinished_actions() {
    let mut app = test_app();
    app.add_panel();
    app.show_candidate(1);
    app.navigation.hunk_cursor = 150;
    app.navigation.find_cursor = 9;
    app.navigation.pending_offset = Some(42.0);
    app.navigation.restore_offset = Some(55.0);
    app.navigation.pending_find_move = -1;
    app.navigation.reveal_hunk = true;
    app.show_candidate(2);
    assert_eq!(app.navigation.hunk_cursor, 0);
    assert_eq!(app.navigation.find_cursor, 0);
    assert_eq!(app.navigation.pending_find_move, 0);
    assert!(!app.navigation.reveal_hunk);
    assert_eq!(app.navigation.pending_offset, None);
    assert_eq!(app.navigation.restore_offset, None);
    app.show_candidate(1);
    assert_eq!(app.navigation.hunk_cursor, 150);
    assert_eq!(app.navigation.find_cursor, 9);
    app.show_candidate(2);
    app.navigation.query_changed();
    app.show_candidate(1);
    assert_eq!(app.navigation.find_cursor, 0);
    app.clear_panel(1);
    assert_eq!(app.navigation.hunk_cursor, 0);
}

#[test]
fn editor_identity_survives_reordering_and_resets_on_open_and_reload() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("input");
    std::fs::write(&file, "file").unwrap();
    let mut app = test_app();
    app.add_panel();
    let pasted = app.panels[2].editor_id();
    app.open_into(2, file.clone());
    let opened = app.panels[2].editor_id();
    assert_ne!(pasted, opened);
    app.remove_panel(0);
    assert_eq!(app.panels[1].editor_id(), opened);
    app.reload_panel(1);
    assert_eq!(app.panels[1].editor_id(), opened);
    std::fs::write(&file, "changed").unwrap();
    app.reload_panel(1);
    assert_ne!(app.panels[1].editor_id(), opened);
}

#[test]
fn the_quit_prompt_can_preserve_a_previous_save_after_more_typing() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = git_fixture(dir.path());
    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
    app.write_result(app.reference, "unsaved".into(), &egui::Context::default());
    let (ctx, screen) = modal_test_context();
    let mut output = ctx.run_ui(close_request(screen), |_| app.quit_guard(&ctx));
    output.textures_delta.clear();
    let tree = output.platform_output.accesskit_update.unwrap();
    assert!(labelled_bounds(&tree, "Save disk copy…").is_some());
    assert!(asks_to_quit(&app));
    assert_eq!(std::fs::read(target).unwrap(), b"first");
    assert_eq!(app.panels[app.reference].text, "unsaved");
}

#[cfg(unix)]
#[test]
fn a_link_to_git_is_an_export_but_a_link_to_an_input_is_protected() {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, target) = git_fixture(dir.path());
    let copy = dir.path().join("link");
    std::os::unix::fs::symlink(&target, &copy).unwrap();
    assert_eq!(app.save_result_to(app.reference, copy.clone(), SaveAction::SaveAs), SaveOutcome::Saved);
    assert_eq!(std::fs::read(copy).unwrap(), b"first");
    assert_eq!(std::fs::read(&target).unwrap(), b"conflict");
    assert!(app.merge_unresolved());
    let protected = dir.path().join("input-link");
    std::os::unix::fs::symlink(dir.path().join("local"), &protected).unwrap();
    let refused = app.save_result_to(app.reference, protected.clone(), SaveAction::SaveAs);
    assert!(matches!(refused, SaveOutcome::Refused(_)));
    assert!(protected.is_symlink());
    assert_eq!(std::fs::read(protected).unwrap(), b"local");
    let failed = app.save_result_to(app.reference, dir.path().join("no-parent/copy"), SaveAction::SaveAs);
    assert!(matches!(failed, SaveOutcome::Refused(_)));
    assert!(app.panels[app.reference].dirty);
    assert_eq!(std::fs::read(target).unwrap(), b"conflict");
}

/// Git compares and restores the entry it named, so that is what a save replaces.
#[cfg(unix)]
#[test]
fn a_git_target_that_is_a_link_is_replaced_and_a_copy_never_reaches_it() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let (elsewhere, linked) = (dir.path().join("elsewhere"), dir.path().join("linked"));
    std::fs::write(&elsewhere, "conflict").unwrap();
    symlink(&elsewhere, &linked).unwrap();
    let inputs = ["base", "local", "remote"].map(|name| dir.path().join(name));
    inputs.iter().for_each(|path| std::fs::write(path, "input").unwrap());
    let (mut app, _) = test_mergetool_app(&inputs, linked.clone());
    app.write_result(app.reference, "first".into(), &egui::Context::default());
    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
    assert!(!linked.is_symlink());
    assert_eq!(std::fs::read(&linked).unwrap(), b"first");
    assert_eq!(std::fs::read(&elsewhere).unwrap(), b"conflict");

    // Also while Git's file is missing, and through a second link.
    std::fs::remove_file(&linked).unwrap();
    let (near, far) = (dir.path().join("near"), dir.path().join("far"));
    symlink("linked", &near).unwrap();
    symlink("near", &far).unwrap();
    assert_eq!(app.save_result_to(app.reference, far.clone(), SaveAction::SaveAs), SaveOutcome::Saved);
    assert_eq!(std::fs::read(&far).unwrap(), b"first");
    assert!(!far.is_symlink() && near.is_symlink() && !linked.exists());

    // A copy of what is on the disk follows any other link.
    std::fs::write(&linked, "external").unwrap();
    let (kept, link) = (dir.path().join("kept"), dir.path().join("kept-link"));
    symlink("kept", &link).unwrap();
    app.mergetool.as_ref().unwrap().preserve_disk_copy(&link).unwrap();
    assert!(link.is_symlink());
    assert_eq!(std::fs::read(&kept).unwrap(), b"external");
}

#[test]
fn whole_file_includes_a_sentinel_over_a_million_lines_from_the_change() {
    let mut app = test_app();
    app.preferences.settings.inherit_gitconfig = false;
    app.preferences.settings.context = Context::Whole;
    let prefix = format!("far-away sentinel\n{}", "\n".repeat(1_000_005));
    app.panels[0].replace(format!("{prefix}old\n"));
    app.panels[1].replace(format!("{prefix}new\n"));
    let patch = app.delta.diff(
        &app.panels[0].snapshot(), &app.panels[1].snapshot(), &app.effective_options(),
    ).unwrap();
    let patch = std::str::from_utf8(&patch).unwrap();
    assert!(patch.contains("\n far-away sentinel\n"));
    assert!(patch.ends_with("-old\n+new\n"));
}

#[test]
fn an_oversized_paste_preserves_the_focused_editor_and_document_version() {
    let mut app = test_app();
    app.paste_into_new_panel(Some("kept".into()));
    let ctx = ready_window(&mut app);
    let version = app.panels[0].version();
    assert!(ctx.text_edit_focused());
    app_ui_test_pass(&mut app, &ctx, chord(Key::A, egui::Modifiers::COMMAND));
    app_ui_test_pass(&mut app, &ctx, vec![egui::Event::Paste("x".repeat(MAX_PANEL_BYTES + 1))]);
    assert_eq!(app.panels[0].version(), version);
    assert_eq!(app.panels[0].text, "kept");
    message(&mut app, "panel limit");
    app.paste_into_new_panel(Some("é".repeat(MAX_PANEL_BYTES / 2 + 1)));
    assert!(app.panels[1].is_empty());
}

#[test]
fn a_big_manual_pair_drops_a_late_job_when_the_document_was_replaced() {
    let mut app = test_app();
    app.panels[0].replace("a".repeat(AUTO_RENDER_BYTES + 1));
    let old = app.current_key();
    app.panels[1].replace("a different document".into());
    app.touch_panel(1);
    app.renders.complete(&old, Ok(rendered_for(old.clone())));
    app.poll();
    assert!(app.shown_diff().is_none());
    assert!(app.renders.in_flight().is_none());
}

#[test]
fn switching_candidates_revokes_focus_from_a_visible_take_button() {
    let mut app = merging_many(300);
    let ctx = diff_test_context(&app);
    ctx.enable_accesskit();
    find_test_pass(&mut app, &ctx, vec![]);
    app.renders.cache.get_mut(&1).unwrap().key = app.current_key();
    app.navigation.restore_offset = Some(app.hunk_boxes[150].0);
    for _ in 0..3 {
        find_test_pass(&mut app, &ctx, vec![]);
    }
    ctx.memory_mut(|m| m.request_focus(render::diff_region_id()));
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
    let mut input = screen_input(screen);
    input.events = chord(Key::Tab, egui::Modifiers::NONE);
    let mut output = ctx.run_ui(input, |ui| app.diff_area(ui, &ctx, 8.0));
    output.textures_delta.clear();
    let tree = output.platform_output.accesskit_update.unwrap();
    let offset = app.navigation.diff_offset;
    let focused = ctx.memory(|m| m.focused()).expect("visible take button");
    assert_ne!(focused, render::diff_region_id());
    let focused_node = tree
        .nodes
        .iter()
        .find(|(id, _)| *id == focused.accesskit_id())
        .map(|(_, node)| node)
        .expect("focused control in AccessKit tree");
    assert!(
        focused_node.label().is_some_and(|label| label.starts_with("Use B's version")),
        "expected a Take button to be focused, got {:?}",
        focused_node.label()
    );

    // Give the other candidate exactly the same geometry and line numbers.
    // Even in that case, the previously focused button must not receive Enter.
    let mut other = merging_many(300).renders.cache.remove(&1).unwrap();
    let candidate = app.panels[1].text.clone();
    app.panels[0].replace(candidate);
    app.show_candidate(0);
    other.key = app.current_key();
    app.renders.cache.insert(0, other);
    app.navigation.restore_offset = Some(offset);
    let original = app.panels[app.reference].text.clone();
    find_test_pass(&mut app, &ctx, chord(Key::Enter, egui::Modifiers::NONE));
    assert_ne!(ctx.memory(|m| m.focused()), Some(focused));
    assert_eq!(app.panels[app.reference].text, original);
}

#[test]
fn focused_undo_stays_with_its_source_across_open_reload_and_removal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source");
    std::fs::write(&path, "from disk").unwrap();
    let mut app = test_app();
    app.paste_into_new_panel(Some("pasted".into()));
    let ctx = ready_window(&mut app);
    let focus = |app: &mut App, index: usize| {
        app.focus_panel = Some(index);
        for _ in 0..2 {
            app_ui_test_pass(app, &ctx, vec![]);
        }
        assert_eq!(ctx.memory(|m| m.focused()), Some(app.panels[index].editor_id()));
    };
    let type_text = |app: &mut App| {
        app_ui_test_pass(app, &ctx, vec![egui::Event::Text("typed".into())]);
        app_ui_test_pass(app, &ctx, vec![]);
    };
    let undo = |app: &mut App| {
        app_ui_test_pass(app, &ctx, chord(Key::Z, egui::Modifiers::COMMAND));
    };
    focus(&mut app, 0);
    type_text(&mut app);
    assert!(app.panels[0].text.contains("typed"));
    app.open_into(0, path);
    focus(&mut app, 0);
    undo(&mut app);
    assert_eq!(app.panels[0].text, "from disk");
    type_text(&mut app);
    assert!(app.panels[0].edited);
    app.reload_panel(0);
    focus(&mut app, 0);
    undo(&mut app);
    assert_eq!(app.panels[0].text, "from disk");

    app.add_panel();
    app.panels[2].replace("retained".into());
    focus(&mut app, 2);
    type_text(&mut app);
    assert!(app.panels[2].text.contains("typed"));
    app.remove_panel(1);
    focus(&mut app, 1);
    undo(&mut app);
    assert_eq!(app.panels[1].text, "retained");
}

#[test]
fn late_manual_render_after_panel_removal_cannot_poison_a_new_panel_slot() {
    let mut app = test_app();
    app.add_panel();
    app.panels[0].replace("a".repeat(AUTO_RENDER_BYTES + 1));
    app.panels[1].replace("middle".into());
    app.panels[2].replace("candidate".into());
    app.show_candidate(2);
    let old = app.current_key();

    app.remove_panel(1);
    assert_eq!(app.shown, 1);
    app.renders.complete(&old, Ok(rendered_for(old.clone())));
    app.poll();
    assert!(app.renders.cache.is_empty());
    assert!(app.shown_diff().is_none());

    app.add_panel();
    app.show_candidate(2);
    assert!(app.shown_diff().is_none());
}

#[test]
fn keyboard_navigation_and_closing_settings_commit_and_request_repaint() {
    use egui::Modifiers as M;

    let mut app = test_app();
    cache_long_diff(
        &mut app,
        2_000,
        vec![
            (hunk(1..2, 1..2), 1..3),
            (hunk(500..501, 500..501), 500..502),
        ],
    );
    app.show_settings = true;
    app.catalog_started = true;
    let ctx = ready_window(&mut app);
    app.preferences.ignore_draft = "[ab]".into();
    let before_key = app.current_key();
    let line_height = render::row_height(app.preferences.settings.mono_pt * 1.36, 1.0);

    app_ui_test_pass(&mut app, &ctx, chord(Key::ArrowDown, M::COMMAND.plus(M::ALT)));
    assert_eq!(app.navigation.hunk_cursor, 1);
    assert!(ctx.has_requested_repaint(), "keyboard jump must schedule the scroll frame");
    app_ui_test_pass(&mut app, &ctx, vec![]);
    assert_eq!(app.navigation.diff_offset, 500.0 * line_height);

    app_ui_test_pass(&mut app, &ctx, chord(Key::Comma, M::COMMAND));
    assert!(!app.show_settings);
    assert_eq!(app.persisted().ignore_matching, "[ab]");
    assert_ne!(app.current_key(), before_key);
    assert!(ctx.has_requested_repaint(), "closing Settings via shortcut must repaint");
}

#[test]
fn diff_copied_flash_stays_out_of_result_band_and_result_cannot_seed_itself() {
    let mut app = merging_app("before\n", "after\n", vec![]);
    let result = app.result_panel().unwrap();
    app.diff_flash = Some(Instant::now());
    assert_eq!(app.result_identity_view(result).flash, None);
    app.diff_flash = Some(Instant::now() - FLASH - Duration::from_secs(1));
    let ctx = diff_test_context(&app);
    find_test_pass(&mut app, &ctx, vec![]);
    assert!(app.diff_flash.is_none());

    app.stop_building();
    assert!(!app.result_seed_indices().any(|i| i == result));
}

#[test]
fn exporting_over_merged_symlink_target_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let files = ["base", "local", "remote"].map(|name| {
        let path = dir.path().join(name);
        std::fs::write(&path, name).unwrap();
        path
    });
    let real_target = dir.path().join("real_merged");
    let merged_link = dir.path().join("MERGED");
    std::fs::write(&real_target, "conflict").unwrap();
    std::os::unix::fs::symlink(&real_target, &merged_link).unwrap();

    let (mut app, _) = test_mergetool_app(&files, merged_link);
    app.write_result(app.reference, "exported".into(), &egui::Context::default());
    assert!(matches!(
        app.save_result_to(app.reference, real_target.clone(), SaveAction::SaveAs),
        SaveOutcome::Refused(_)
    ));
    assert_eq!(std::fs::read(&real_target).unwrap(), b"conflict");
}

#[test]
fn saving_over_non_text_difftool_input_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("blob.bin");
    let text = dir.path().join("notes.txt");
    std::fs::write(&binary, [0xff, 0xfe, 0x00, 0x01]).unwrap();
    std::fs::write(&text, "hello\n").unwrap();

    let mut app = test_app();
    app.panels[0].bind_git_diff_input(binary.clone(), 0, &text).unwrap();
    app.panels[1].bind_git_diff_input(text.clone(), 1, &binary).unwrap();
    app.start_result(Some(1));
    let result = app.result_panel().unwrap();
    assert!(matches!(
        app.save_result_to(result, binary.clone(), SaveAction::SaveAs),
        SaveOutcome::Refused(_)
    ));
    assert_eq!(std::fs::read(&binary).unwrap(), [0xff, 0xfe, 0x00, 0x01]);
}
