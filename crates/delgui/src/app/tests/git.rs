use super::*;

/// Git's three inputs go in by position, and an *empty* ancestor is an
/// ordinary conflict -- both sides added the file. Filled by "first empty
/// panel", as every other launch path does, "ours" would land in the
/// ancestor's panel and every difference would be measured from the wrong
/// side.
#[test]
fn git_s_files_keep_their_positions_even_when_the_ancestor_is_empty() {
    let dir = temp_path("mergetool-layout");
    std::fs::create_dir_all(&dir).unwrap();
    let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
    std::fs::write(&base, "").unwrap();
    std::fs::write(&local, "ours\n").unwrap();
    std::fs::write(&remote, "theirs\n").unwrap();
    let merged = dir.join("merged.txt");

    let (app, resolved) = test_mergetool_app(
        &[base.clone(), local.clone(), remote.clone()],
        merged.clone(),
    );

    assert_eq!(app.panels[0].path.as_ref(), Some(&base));
    assert_eq!(app.panels[1].path.as_ref(), Some(&local));
    assert_eq!(app.panels[2].path.as_ref(), Some(&remote));
    // The result starts with what Git merges by itself, and is then the baseline:
    // what is left of either side is a difference to take, rather than a diff
    // against git's own half-merged file and its conflict markers.
    let result = app.result_panel().expect("a result to merge into");
    assert_eq!(app.merge_status().unwrap().text, "1 conflict is left.");
    assert_eq!(app.reference, result);
    assert!(app.merging());
    assert!(
        app.panels[result].text.is_empty(),
        "both sides added the file, so there is nothing to start with"
    );
    // Nothing has been written, so git is told nothing was resolved.
    assert!(!resolved.load(Ordering::Relaxed));

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn missing_git_input_cannot_seed_or_save_a_result() {
    let dir = temp_path("mergetool-missing-input");
    std::fs::create_dir_all(&dir).unwrap();
    let files = [dir.join("base"), dir.join("local"), dir.join("remote")];
    let merged = dir.join("MERGED");
    std::fs::write(&merged, "conflict markers\n").unwrap();
    for missing in 0..files.len() {
        for (index, path) in files.iter().enumerate() {
            if index == missing { let _ = std::fs::remove_file(path); }
            else { std::fs::write(path, format!("input {index}\n")).unwrap(); }
        }
        let (mut app, resolved) = test_mergetool_app(&files, merged.clone());
        assert!(app.mergetool_load_failed);
        message(&mut app, &format!("Could not read {}", files[missing].display()));
        assert!(!app.compares(), "a partial Git triple must not auto-render");
        assert!(app.result_panel().is_none(), "missing input {missing} seeded a result");
        assert!(matches!(app.save_result(SaveAction::Save), SaveOutcome::Refused(_)));
        assert!(!resolved.load(Ordering::Relaxed));
        assert_eq!(std::fs::read_to_string(&merged).unwrap(), "conflict markers\n");
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn failed_positional_open_keeps_the_following_file_in_its_requested_panel() {
    let dir = temp_path("positional-open");
    std::fs::create_dir_all(&dir).unwrap();
    let missing = dir.join("missing.txt");
    let second = dir.join("second.txt");
    std::fs::write(&second, "second\n").unwrap();
    let mut app = test_app_with_launch(test_delta(), Settings::default(), Launch {
        files: vec![missing.clone(), second.clone()], watch: true, ..Launch::default()
    });
    assert!(app.panels[0].path.is_none());
    assert!(!app.panels[0].watch, "a missing file cannot be followed");
    assert_eq!(app.panels[1].path.as_ref(), Some(&second));
    assert!(app.panels[1].watch, "the readable sibling should still be followed");
    message(&mut app, &format!("Could not read {}", missing.display()));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn saving_an_undecided_conflict_requires_an_explicit_choice() {
    for (seed, question) in [("", "Save an empty file?"), ("ancestor\n", "Save an unfinished merge?")] {
        let dir = temp_path("mergetool-seed-save");
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("base");
        let local = dir.join("local");
        let remote = dir.join("remote");
        let merged = dir.join("MERGED");
        std::fs::write(&base, seed).unwrap();
        std::fs::write(&local, "ours\n").unwrap();
        std::fs::write(&remote, "theirs\n").unwrap();
        std::fs::write(&merged, "conflict markers\n").unwrap();
        let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
        let result = app.result_panel().unwrap();
        assert_eq!(app.result_identity_view(result).state, "1 conflict left · not saved");
        assert_eq!(app.save_result_to(result, dir.join("export.txt"), SaveAction::SaveAs), SaveOutcome::Saved);
        assert!(!asks_about_unfinished(&app));
        assert!(!resolved.load(Ordering::Relaxed));
        assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::NeedsConfirmation);
        assert!(!resolved.load(Ordering::Relaxed));
        assert_eq!(std::fs::read_to_string(&merged).unwrap(), "conflict markers\n");
        let (ctx, screen) = modal_test_context();
        let mut output = ctx.run_ui(screen_input(screen), |_ui| app.unfinished_save_modal(&ctx));
        let update = output.platform_output.accesskit_update.take().unwrap();
        output.textures_delta.clear();
        let safe = app.modal_focus.unwrap().2;
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(safe));
        let dialog = update.nodes.iter().find(|(_, node)| node.label() == Some(question)).unwrap();
        assert_inside_screen(screen, dialog.1.bounds().unwrap(), "the question before a save");
        let mut cancel = screen_input(screen);
        cancel.events.push(egui::Event::Key { key: Key::Escape, physical_key: None,
            pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
        ctx.run_ui(cancel, |_ui| app.unfinished_save_modal(&ctx)).textures_delta.clear();
        assert!(!asks_about_unfinished(&app));
        assert_eq!(std::fs::read_to_string(&merged).unwrap(), "conflict markers\n");
        assert!(!resolved.load(Ordering::Relaxed));

        assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::NeedsConfirmation);
        let mut output = ctx.run_ui(screen_input(screen), |_ui| app.unfinished_save_modal(&ctx));
        let update = output.platform_output.accesskit_update.take().unwrap();
        output.textures_delta.clear();
        let save_id = update.nodes.iter().find(|(_, node)| node.label() == Some("Save anyway")).unwrap().0;
        if let Some(Dialog::SaveUnfinished { then, .. }) = &mut app.dialog { *then = Then::Quit; }
        let mut confirm = screen_input(screen);
        confirm.events.push(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click, target_tree: egui::accesskit::TreeId::ROOT,
            target_node: save_id, data: None,
        }));
        let mut saved = ctx.run_ui(confirm, |_ui| app.unfinished_save_modal(&ctx));
        assert!(saved.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Close));
        saved.textures_delta.clear();
        assert!(app.closing);
        assert!(!asks_to_quit(&app));
        assert_eq!(std::fs::read_to_string(&merged).unwrap(), seed);
        assert!(resolved.load(Ordering::Relaxed));
        assert!(!asks_about_unfinished(&app));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_native_close_during_the_question_before_a_save_keeps_unsaved_panels_open() {
    let mut app = test_app();
    app.panels[0].text = "unsaved source text\n".into();
    app.dialog = Some(Dialog::SaveUnfinished {
        path: temp_path("save-question-close"), action: SaveAction::Save, then: Then::Stay, unfinished: Unfinished::Empty,
    });
    let (ctx, screen) = modal_test_context();
    let mut input = screen_input(screen);
    input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap()
        .events.push(egui::ViewportEvent::Close);
    let mut output = ctx.run_ui(input, |ui| eframe::App::ui(&mut app, ui, &mut eframe::Frame::_new_kittest()));
    assert!(output.viewport_output[&egui::ViewportId::ROOT].commands
        .contains(&egui::ViewportCommand::CancelClose));
    assert!(!app.closing);
    assert_eq!(app.panels[0].text, "unsaved source text\n");
    output.textures_delta.clear();
}

#[test]
fn a_saved_merge_requests_an_idle_repaint_and_reports_an_external_write() {
    let dir = tempfile::tempdir().unwrap();
    let (base, local, remote) = (dir.path().join("b"), dir.path().join("l"), dir.path().join("r"));
    std::fs::write(&base, "before\n").unwrap();
    std::fs::write(&local, "ours\n").unwrap();
    std::fs::write(&remote, "theirs\n").unwrap();
    let merged = dir.path().join("conflicted.txt");
    let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
    let result = app.result_panel().unwrap();
    app.panels[result].text = "resolved\n".into();
    app.panels[result].dirty = true;
    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);

    let ctx = egui::Context::default();
    let frame = |time| {
        let mut output = ctx.run_ui(egui::RawInput {
            time: Some(time), predicted_dt: 0.0, ..Default::default()
        },
            |ui| app.update_merge_status(ui.ctx()));
        output.textures_delta.clear();
        output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    };
    // Clear egui's immediate startup repaint before inspecting the delay.
    for tick in 0..3 {
        frame(f64::from(tick) * 0.1);
    }
    assert_eq!(frame(0.3), MERGE_STATUS_REFRESH);
    assert!(resolved.load(Ordering::Relaxed));
    std::fs::write(&merged, "externally replaced\n").unwrap();
    frame(0.3 + MERGE_STATUS_REFRESH.as_secs_f64());
    assert!(!resolved.load(Ordering::Relaxed));
    assert!(app.merge_status().unwrap().text.contains("changed on disk"));
}

/// Git's destination is already the primary Save target on the first frame,
/// and a successful save must reach the shared exit flag before another
/// frame gets a chance to publish it.
#[test]
fn mergetool_first_save_uses_git_s_target_and_resolves_immediately() {
    let dir = temp_path("mergetool-first-save");
    std::fs::create_dir_all(&dir).unwrap();
    let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
    std::fs::write(&base, "before\n").unwrap();
    std::fs::write(&local, "ours\n").unwrap();
    std::fs::write(&remote, "theirs\n").unwrap();
    let merged = dir.join("conflicted.txt");

    let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
    let result = app.result_panel().expect("a result to merge into");
    app.panels[result].text = "resolved\n".into();
    app.panels[result].dirty = true;

    assert_eq!(
        app.result_save_target(result).as_deref(),
        Some(merged.as_path()),
        "the primary Save control must not ask for another path",
    );
    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
    assert_eq!(std::fs::read_to_string(&merged).unwrap(), "resolved\n");
    assert!(
        resolved.load(Ordering::Relaxed),
        "save-and-quit can close before the next frame",
    );
    assert!(app.merge_status().unwrap().text.contains("Close this window to return to Git"));
    app.write_result(result, "another edit".into(), &egui::Context::default());
    assert!(app.merge_status().unwrap().text.starts_with("Unsaved changes"));
    app.publish_resolution();
    assert!(!resolved.load(Ordering::Relaxed));

    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
    std::fs::remove_file(&merged).unwrap();
    // The banner uses the frame's published check. A missing target is
    // observed on the next check, without a second stat in the same frame.
    assert!(app.merge_status().unwrap().text.starts_with("Saved "));
    app.publish_resolution();
    assert!(app.merge_status().unwrap().text.contains("changed on disk"));
    for seed in [Some(1), Some(2), None] {
        app.start_result(seed);
        assert_eq!(app.merge_status().unwrap().text, "The result is not saved.", "Git merged nothing of this one");
    }

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn first_plain_mergetool_save_refuses_a_changed_or_newly_created_target() {
    for existed_at_launch in [true, false] {
        let dir = temp_path("mergetool-target-changed");
        std::fs::create_dir_all(&dir).unwrap();
        let files = [dir.join("base"), dir.join("local"), dir.join("remote")];
        for (index, path) in files.iter().enumerate() {
            std::fs::write(path, format!("input {index}\n")).unwrap();
        }
        let merged = dir.join("MERGED");
        if existed_at_launch { std::fs::write(&merged, "original\n").unwrap(); }
        let (mut app, resolved) = test_mergetool_app(&files, merged.clone());
        let result = app.result_panel().unwrap();
        app.panels[result].text = "my resolution\n".into();
        app.panels[result].dirty = true;
        std::fs::write(&merged, "external edit\n").unwrap();
        assert!(matches!(app.save_result(SaveAction::Save), SaveOutcome::Refused(_)));
        message(&mut app, "changed outside");
        assert_eq!(std::fs::read_to_string(&merged).unwrap(), "external edit\n");
        assert!(!resolved.load(Ordering::Relaxed));
        // An explicit Save As selection can still replace Git's target.
        assert_eq!(app.write_result_to(result, merged.clone(), SaveAction::SaveAs), SaveOutcome::Saved);
        assert_eq!(std::fs::read_to_string(&merged).unwrap(), "my resolution\n");
        std::fs::remove_dir_all(dir).ok();
    }
}

#[test]
fn mergetool_export_does_not_retarget_plain_save_or_resolve_git() {
    let dir = temp_path("mergetool-export");
    std::fs::create_dir_all(&dir).unwrap();
    let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
    std::fs::write(&base, "base\n").unwrap();
    std::fs::write(&local, "ours\n").unwrap();
    std::fs::write(&remote, "theirs\n").unwrap();
    let merged = dir.join("MERGED");
    let exported = dir.join("copy.txt");

    let (mut app, resolved) =
        test_mergetool_app(&[base, local, remote], merged.clone());
    let result = app.result_panel().unwrap();
    assert_eq!(app.alternate_result_save_label(), "Export copy…");
    app.panels[result].text = "resolved text\n".into();
    app.panels[result].dirty = true;

    assert_eq!(app.save_result_to(result, exported.clone(), SaveAction::SaveAs), SaveOutcome::Saved);
    assert_eq!(
        std::fs::read_to_string(&exported).unwrap(),
        "resolved text\n"
    );
    assert!(!merged.exists());
    assert_eq!(
        app.result_save_target(result).as_deref(),
        Some(merged.as_path())
    );
    assert!(app.panels[result].dirty);
    assert!(app.panels[result].saved_snapshot.is_none());
    assert!(app.unsaved_panels().contains(&result));
    assert!(!resolved.load(Ordering::Relaxed));

    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
    assert_eq!(
        std::fs::read_to_string(&merged).unwrap(),
        "resolved text\n"
    );
    assert!(!app.panels[result].dirty);
    assert!(resolved.load(Ordering::Relaxed));

    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn an_unwritten_empty_mergetool_result_cancels_close() {
    let dir = temp_path("mergetool-unresolved-close");
    std::fs::create_dir_all(&dir).unwrap();
    let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
    std::fs::write(&base, "").unwrap();
    std::fs::write(&local, "ours\n").unwrap();
    std::fs::write(&remote, "theirs\n").unwrap();
    let merged = dir.join("MERGED");

    let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged);
    let result = app.result_panel().unwrap();
    assert!(!app.panels[result].dirty);
    assert!(app.merge_unresolved());
    assert!(!resolved.load(Ordering::Relaxed));

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let mut output = ctx.run_ui(input, |ctx| app.quit_guard(ctx));

    assert!(asks_to_quit(&app));
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::CancelClose)
    );
    let update = output
        .platform_output
        .accesskit_update
        .take()
        .expect("AccessKit tree update");
    let dialog = update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Unresolved Git merge"))
        .expect("named unresolved-merge alert dialog");
    assert_eq!(dialog.1.role(), egui::accesskit::Role::AlertDialog);
    assert!(dialog.1.is_modal());
    output.textures_delta.clear();
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn an_unresolved_mergetool_without_a_result_offers_no_impossible_save() {
    let dir = temp_path("mergetool-no-result-close");
    std::fs::create_dir_all(&dir).unwrap();
    let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
    std::fs::write(&base, "base\n").unwrap();
    std::fs::write(&local, "ours\n").unwrap();
    std::fs::write(&remote, "theirs\n").unwrap();
    let merged = dir.join("MERGED");

    let (mut app, _) = test_mergetool_app(&[base, local, remote], merged);
    let result = app.result_panel().unwrap();
    app.remove_panel(result);
    assert!(app.result_panel().is_none());

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let mut output = ctx.run_ui(input, |ctx| app.quit_guard(ctx));
    let update = output
        .platform_output
        .accesskit_update
        .take()
        .expect("AccessKit tree update");

    assert!(asks_to_quit(&app));
    assert!(
        !update.nodes.iter().any(|(_, node)| {
            node.label()
                .is_some_and(|label| label.starts_with("Save to Git target"))
        }),
        "there is no result for the advertised Save action"
    );
    assert!(
        update
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Quit unresolved"))
    );
    output.textures_delta.clear();

    let before = app.current_messages();
    let mut save_input = egui::RawInput::default();
    save_input
        .events
        .push(egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
    save_input.events.push(egui::Event::Key {
        key: Key::S,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    });
    let mut save_output = ctx.run_ui(save_input, |ctx| app.quit_guard(ctx));
    assert!(asks_to_quit(&app));
    assert!(!app.closing);
    assert_eq!(app.current_messages(), before, "the hidden Save action was not dispatched");
    assert!(
        !save_output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Close)
    );
    save_output.textures_delta.clear();

    std::fs::remove_dir_all(dir).ok();
}

/// The question git asks on exit is whether the file it handed over holds
/// the merge *now* -- not whether a save ever happened. Saving and then
/// typing more leaves it unresolved again.
#[test]
fn git_is_told_the_conflict_is_resolved_only_while_it_actually_is() {
    let dir = temp_path("mergetool-exit");
    std::fs::create_dir_all(&dir).unwrap();
    let (base, local) = (dir.join("b"), dir.join("l"));
    std::fs::write(&base, "one\n").unwrap();
    std::fs::write(&local, "two\n").unwrap();
    let merged = dir.join("conflicted.txt");

    let (mut app, resolved) = test_mergetool_app(&[base, local.clone(), local], merged.clone());
    let result = app.result_panel().expect("a result to merge into");

    app.publish_resolution();
    assert!(!resolved.load(Ordering::Relaxed), "nothing written yet");

    app.panels[result].text = "merged\n".into();
    app.panels[result].dirty = true;
    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
    assert!(resolved.load(Ordering::Relaxed), "written where git asked");

    app.panels[result].dirty = true;
    app.publish_resolution();
    assert!(!resolved.load(Ordering::Relaxed), "edited since");

    // Saved, but somewhere else: git's file is still the conflicted one.
    app.panels[result].dirty = false;
    app.panels[result].saved_to = Some(dir.join("elsewhere.txt"));
    app.publish_resolution();
    assert!(!resolved.load(Ordering::Relaxed), "not git's file");

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_external_git_target_replacement_withdraws_resolution_and_guards_close() {
    let dir = temp_path("mergetool-external-replacement");
    std::fs::create_dir_all(&dir).unwrap();
    let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
    std::fs::write(&base, "base\n").unwrap();
    std::fs::write(&local, "ours\n").unwrap();
    std::fs::write(&remote, "theirs\n").unwrap();
    let merged = dir.join("MERGED");
    let (mut app, resolved) =
        test_mergetool_app(&[base, local, remote], merged.clone());
    let result = app.result_panel().unwrap();
    app.panels[result].text = "resolved text\n".into();
    app.panels[result].dirty = true;
    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
    assert!(resolved.load(Ordering::Relaxed));

    std::fs::write(&merged, "external replacement\n").unwrap();
    app.publish_resolution();
    assert!(app.merge_unresolved());
    assert!(app.merge_unresolved_on_disk());
    assert!(
        !resolved.load(Ordering::Relaxed),
        "an externally replaced MERGED file must not keep the success exit state",
    );

    let ctx = egui::Context::default();
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let mut output = ctx.run_ui(input, |ctx| app.quit_guard(ctx));
    assert!(asks_to_quit(&app));
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::CancelClose)
    );
    output.textures_delta.clear();

    std::fs::remove_dir_all(dir).ok();
}

/// Save was the highlighted choice here and did nothing: the refusal went
/// to a banner behind the prompt.
#[test]
fn the_quit_prompt_offers_no_save_after_gits_target_changed_on_disk() {
    let dir = temp_path("mergetool-quit-after-outside-edit");
    std::fs::create_dir_all(&dir).unwrap();
    let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
    std::fs::write(&base, "base\n").unwrap();
    std::fs::write(&local, "ours\n").unwrap();
    std::fs::write(&remote, "theirs\n").unwrap();
    let merged = dir.join("rollout.conf");
    let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
    let result = app.result_panel().unwrap();
    app.panels[result].text = "resolved text\n".into();
    app.panels[result].dirty = true;
    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
    std::fs::write(&merged, "resolved text\n# edited elsewhere\n").unwrap();

    let (ctx, screen) = modal_test_context();
    let mut output = ctx.run_ui(close_request(screen), |_| app.quit_guard(&ctx));
    output.textures_delta.clear();
    assert!(matches!(app.dialog, Some(Dialog::Quit { target_changed: true, refused: None })));
    assert!(!resolved.load(Ordering::Relaxed));
    let update = output.platform_output.accesskit_update.expect("AccessKit tree update");
    let texts = node_texts(&update);
    assert!(
        !texts.iter().any(|text| text.starts_with("Save to Git target")),
        "a save that would be refused is still offered: {texts:?}",
    );
    assert!(
        texts.iter().any(|text| text.contains("changed on disk") && text.contains("Export copy…")),
        "the prompt does not say why or what to do instead: {texts:?}",
    );
    assert!(texts.iter().any(|text| text.contains("restore Git's backup")));
    for way_out in ["Quit unresolved", "Keep working", "Save disk copy…"] {
        assert!(labelled_bounds(&update, way_out).is_some(), "missing {way_out}");
    }

    // The shortcut the Save button advertised is refused as quietly.
    let mut input = screen_input(screen);
    input.events.push(egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
    input.events.push(egui::Event::Key {
        key: Key::S, physical_key: None, pressed: true, repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    });
    let mut output = ctx.run_ui(input, |_| app.quit_guard(&ctx));
    output.textures_delta.clear();
    assert!(asks_to_quit(&app) && !app.closing);
    let attempts: Vec<_> = said(&mut app).into_iter().filter(|text| text.contains("overwritten")).collect();
    assert_eq!(attempts, [""; 0], "nothing was attempted, so nothing is reported behind the prompt");
    assert_eq!(std::fs::read_to_string(&merged).unwrap(), "resolved text\n# edited elsewhere\n");
    std::fs::remove_dir_all(dir).ok();
}

/// The window says to close it and retry; closing it then asked whether to
/// quit unresolved, a question with one answer. Git still gets its failure.
#[test]
fn an_unusable_merge_window_closes_without_asking() {
    let dir = temp_path("mergetool-unusable-close");
    std::fs::create_dir_all(&dir).unwrap();
    let (local, remote) = (dir.join("local"), dir.join("remote"));
    std::fs::write(&local, "ours\n").unwrap();
    std::fs::write(&remote, "theirs\n").unwrap();
    let (mut app, resolved) =
        test_mergetool_app(&[dir.join("no-such-base"), local, remote], dir.join("MERGED"));
    assert!(app.mergetool_load_failed);
    resolved.store(true, Ordering::Relaxed);

    let (ctx, screen) = modal_test_context();
    let mut output = ctx.run_ui(close_request(screen), |_| app.quit_guard(&ctx));
    output.textures_delta.clear();
    assert!(!asks_to_quit(&app), "nothing can be saved here, so there is nothing to ask");
    assert!(!output.viewport_output[&egui::ViewportId::ROOT].commands
        .contains(&egui::ViewportCommand::CancelClose));
    assert!(!resolved.load(Ordering::Relaxed), "the exit status must still say unresolved");

    // Typed text is still asked about, as in any other window.
    app.panels[1].text.push_str("typed\n");
    app.panels[1].edited = true;
    let mut output = ctx.run_ui(close_request(screen), |_| app.quit_guard(&ctx));
    output.textures_delta.clear();
    assert!(asks_to_quit(&app));
    let texts = node_texts(&output.platform_output.accesskit_update.unwrap());
    assert!(texts.iter().any(|text| text == "Unsaved panel contents"), "{texts:?}");
    assert!(!texts.iter().any(|text| text.contains("Git merge is not saved")), "{texts:?}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_target_deleted_during_the_merge_is_not_recreated_unasked() {
    let dir = tempfile::tempdir().unwrap();
    let merged = dir.path().join("merged");
    std::fs::write(&merged, "conflict\n").unwrap();
    let session = settled_session(MergeTool { merged: merged.clone(), resolved: Arc::new(AtomicBool::new(false)) });
    assert!(session.overwrite_refusal().is_none());
    std::fs::remove_file(&merged).unwrap();
    assert!(session.overwrite_refusal().is_some());
}

#[test]
fn compare_does_nothing_when_gits_inputs_did_not_load() {
    let ctx = egui::Context::default();
    let mut app = test_app();
    app.mergetool_load_failed = true;
    app.compare_now(&ctx);
    assert!(app.renders.in_flight().is_none() && !app.compares());
}
