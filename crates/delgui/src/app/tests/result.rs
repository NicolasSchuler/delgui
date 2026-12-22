use egui::Modifiers;

use super::window::{click, file, open, plain, press, says, texts};
use super::*;

#[test]
fn merge_hunk_controls_belong_to_the_diff_scroll_view() {
    let mut app = merging_app("a\n", "b\n", vec![(hunk(0..1, 0..1), 0..2)]);
    app.renders.cache.get_mut(&1).unwrap().lines = ansi::parse(b"-a\n+b\n").into();

    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, 12.5);
    ctx.enable_accesskit();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(720.0, 480.0),
            )),
            ..Default::default()
        },
        |ui| app.diff_area(ui, &ctx, 8.0),
    );
    let update = output
        .platform_output
        .accesskit_update
        .take()
        .expect("AccessKit tree update");
    output.textures_delta.clear();

    let control = update
        .nodes
        .iter()
        .find(|(_, node)| {
            node.label()
                .is_some_and(|label| label.starts_with("Use B's version"))
        })
        .map(|(id, _)| *id)
        .expect("merge hunk control");
    assert!(update.nodes.iter().any(|(_, node)| {
        node.role() == egui::accesskit::Role::Status
            && node.label().is_some_and(|label| label.contains("Difference 1 of 1: line 1"))
    }));
    let (scroll_id, scroll) = update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Diff scroll region"))
        .expect("diff ScrollView");
    assert_eq!(scroll.role(), ui::scroll_region_role());
    let mut pending = scroll.children().to_vec();
    let mut found = false;
    while let Some(id) = pending.pop() {
        if id == control {
            found = true;
            break;
        }
        if let Some((_, node)) = update.nodes.iter().find(|(candidate, _)| *candidate == id) {
            pending.extend_from_slice(node.children());
        }
    }
    assert!(
        found,
        "merge control is outside the diff ScrollView {scroll_id:?} accessibility subtree",
    );
}

/// A take writes the candidate's lines into the result, and says so: without
/// `edited`, `compare_now` re-reads a saved result from disk and the take is
/// silently undone by the next ⌘Enter.
#[test]
fn taking_a_difference_rewrites_the_result_and_marks_it_unsaved() {
    let ctx = egui::Context::default();
    let mut app = merging_app("a\nb\nc\n", "a\nB\nc\n", vec![(hunk(1..2, 1..2), 0..1)]);
    app.panels[2].saved_to = Some(PathBuf::from("/tmp/result.rs"));
    app.panels[2].path = Some(PathBuf::from("/tmp/result.rs"));
    // The extension changes the effective syntax of this fixture.
    app.renders.cache.get_mut(&1).unwrap().key = app.current_key();
    app.take_hunk(0, &ctx);
    assert_eq!(app.panels[2].text, "a\nB\nc\n");
    assert!(app.panels[2].dirty, "a take leaves unsaved work");
    assert!(
        app.panels[2].edited,
        "…and detaches the buffer from the file"
    );
}

/// The ranges describe the panels as they were rendered. If they no longer
/// fit, splicing something plausible into a buffer the user is about to save
/// is the one outcome worth refusing.
#[test]
fn a_take_that_no_longer_fits_is_refused_rather_than_guessed() {
    let ctx = egui::Context::default();
    let mut app = merging_app("a\n", "b\n", vec![(hunk(4..6, 0..1), 0..1)]);
    app.take_hunk(0, &ctx);
    assert_eq!(app.panels[2].text, "a\n");
    message(&mut app, "Compare again before taking");
}

#[test]
fn undo_puts_the_result_back_as_it_was() {
    let ctx = egui::Context::default();
    let mut app = merging_app("a\nb\nc\n", "a\nB\nc\n", vec![(hunk(1..2, 1..2), 0..1)]);
    app.take_hunk(0, &ctx);
    app.undo_take(&ctx);
    assert_eq!(app.panels[2].text, "a\nb\nc\n");
    assert!(!app.result.can_undo(), "and the history is spent");
}

#[test]
fn undo_never_replaces_manual_result_edits() {
    let ctx = egui::Context::default();
    let mut app = merging_app("a\nb\n", "a\nB\n", vec![(hunk(1..2, 1..2), 0..1)]);
    app.take_hunk(0, &ctx);
    app.panels[2].text.push_str("manual\n");
    app.result_edited(2);

    app.undo_take(&ctx);

    assert_eq!(app.panels[2].text, "a\nB\nmanual\n");
    assert!(!app.result.can_undo());
}

#[test]
fn a_first_take_from_an_empty_result_can_be_undone_and_redone() {
    let ctx = egui::Context::default();
    let mut app = merging_app("", "candidate\n", vec![(hunk(0..0, 0..1), 0..1)]);

    app.take_hunk(0, &ctx);
    assert_eq!(app.panels[2].text, "candidate\n");
    app.undo_take(&ctx);
    assert_eq!(app.panels[2].text, "");
    app.redo_take(&ctx);
    assert_eq!(app.panels[2].text, "candidate\n");
}

#[test]
fn a_diverged_redo_keeps_newer_edits_and_clears_the_remaining_history() {
    let ctx = egui::Context::default();
    let mut app = merging_app("old\n", "candidate\n", vec![(hunk(0..1, 0..1), 0..1)]);
    app.take_hunk(0, &ctx);
    app.undo_take(&ctx);
    assert!(app.result.can_redo());
    app.panels[2].text = "newer\n".into();

    app.redo_take(&ctx);

    assert_eq!(app.panels[2].text, "newer\n");
    assert!(app.panels[2].dirty);
    assert!(!app.result.can_undo() && !app.result.can_redo());
    message(&mut app, "newer edits");
}

#[test]
fn take_history_retains_the_newest_entries_within_both_limits() {
    // At the panel limit, each entry stores two full copies. Exercise the
    // actual byte budget as well as the separate count limit on small takes.
    for (bytes, retained) in [(16, 100), (MAX_PANEL_BYTES, 8)] {
        let mut state = ResultState::default();
        let mut panel = Panel::empty();
        let mut candidate = Panel::empty();
        panel.text = "0".repeat(bytes);
        candidate.text = panel.text.clone();
        let change = hunk(0..1, 0..1);
        for n in 1..=retained + 2 {
            candidate.text.replace_range(..3, &format!("{n:03}"));
            panel.text = state.take(&panel, &candidate, &change).unwrap();
            assert_eq!(panel.text, candidate.text);
        }
        for n in (2..retained + 2).rev() {
            panel.text = state.undo(&panel).unwrap().unwrap();
            candidate.text.replace_range(..3, &format!("{n:03}"));
            assert_eq!(panel.text, candidate.text);
        }
        assert_eq!(state.undo(&panel), Ok(None));
        for n in 3..=retained + 2 {
            panel.text = state.redo(&panel).unwrap().unwrap();
            candidate.text.replace_range(..3, &format!("{n:03}"));
            assert_eq!(panel.text, candidate.text);
        }
        assert_eq!(state.redo(&panel), Ok(None));
    }
}

#[test]
fn an_oversized_take_leaves_the_result_clean_and_the_previous_take_undoable() {
    let ctx = egui::Context::default();
    let full = "x".repeat(MAX_PANEL_BYTES);
    let mut app = merging_app("before", &full, Vec::new());
    let text = app.result.take(&app.panels[2], &app.panels[1], &hunk(0..1, 0..1)).unwrap();
    app.panels[2].text = text;
    app.panels[1].replace("extra\n".into());
    let key = app.current_key();
    let mut cached = rendered_for(key.clone());
    cached.hunks.push((hunk(0..0, 0..1), 0..1));
    app.renders.cache.insert(1, cached);

    app.take_hunk(0, &ctx);

    assert_eq!(said(&mut app), [panel_limit_notice()]);
    assert_eq!(app.current_key(), key);
    assert_eq!(app.panels[2].text, full);
    assert!(!app.panels[2].dirty);
    assert!(!app.result.can_redo());
    assert_eq!(app.result.undo(&app.panels[2]).unwrap().as_deref(), Some("before"));
    assert!(!app.result.can_undo());
}

#[test]
fn a_diverged_undo_entry_preserves_newer_text() {
    let ctx = egui::Context::default();
    let mut app = merging_app("a\n", "b\n", vec![(hunk(0..1, 0..1), 0..1)]);
    app.take_hunk(0, &ctx);
    app.panels[2].text = "newer\n".into();

    app.undo_take(&ctx);

    assert_eq!(app.panels[2].text, "newer\n");
    assert!(!app.result.can_undo() && !app.result.can_redo());
    message(&mut app, "newer edits");
}

/// `--paste`, the global hotkey and dropped files all fill the first empty
/// panel. The hotkey fires from other applications, so an empty result would
/// be claimed out of sight -- which is exactly what must not happen to it.
#[test]
fn an_empty_result_is_not_an_empty_slot() {
    let mut p = Panel::empty();
    assert!(p.is_empty());
    p.result = true;
    assert!(!p.is_empty());
}

#[test]
fn stopping_build_mode_keeps_the_result_identity_and_unsaved_state() {
    let mut app = test_app();
    app.panels[0].text = "left\n".into();
    app.panels[1].text = "right\n".into();
    app.start_result(Some(0));
    let result = app.result_panel().unwrap();
    app.panels[result].dirty = true;

    app.stop_building();

    assert_eq!(app.result_panel(), Some(result));
    assert!(!app.merging());
    assert!(app.panel_has_unsaved_content(result));
}

#[test]
fn a_dirty_empty_result_is_still_unsaved() {
    let mut app = test_app();
    app.start_result(None);
    let result = app.result_panel().unwrap();
    app.panels[result].dirty = true;
    assert!(app.panels[result].text.is_empty());
    assert!(app.panel_has_unsaved_content(result));
}

#[test]
fn destructive_requests_leave_unsaved_text_in_place_until_confirmed() {
    let mut app = test_app();
    app.panels.push(Panel::empty());
    app.panels[2].text = "pasted work\n".into();

    app.request_destructive(DestructiveAction::Clear(2));

    assert_eq!(app.panels[2].text, "pasted work\n");
    let Some(Dialog::Discard { action: action @ DestructiveAction::Clear(2), .. }) = app.dialog.take() else { panic!("not asked") };
    app.apply_destructive(action);
    assert!(app.panels[2].text.is_empty());
}

/// Clearing a result is the "start from nothing" case, not a way out of
/// building one -- and `clear` is `*self = empty()`, which would drop the
/// role along with everything else.
#[test]
fn clearing_a_result_leaves_it_a_result() {
    let mut p = Panel::empty();
    p.result = true;
    p.text = "x\n".into();
    p.clear();
    assert!(p.result && p.text.is_empty());
}

/// `reference > i` left the baseline pointing at whatever slid into that
/// slot, so removing the baseline silently promoted an unrelated panel.
#[test]
fn removing_the_baseline_does_not_promote_a_stranger() {
    let mut app = test_app();
    app.panels.push(Panel::empty());
    for (i, p) in app.panels.iter_mut().enumerate() {
        p.text = format!("panel {i}\n");
    }
    app.reference = 1;
    app.shown = 2;
    app.remove_panel(1);
    assert_eq!(app.panels[app.reference].text, "panel 0\n");
    assert_ne!(app.shown, app.reference);
}

/// Saving over an input would leave that panel showing text the file no
/// longer holds, and take the difference it was there to show with it.
#[test]
fn saving_over_an_input_panel_is_refused() {
    let path = temp_path("merge-input");
    std::fs::write(&path, "input\n").expect("write");
    let mut app = merging_app("result\n", "input\n", Vec::new());
    app.panels[1].path = Some(path.clone());
    app.panels[2].saved_to = Some(path.clone());
    assert!(matches!(app.save_result(SaveAction::Save), SaveOutcome::Refused(_)));
    message(&mut app, "is open in panel B");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "input\n");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_plain_save_refuses_to_overwrite_an_external_change() {
    let dir = temp_path("result-external-change");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("result.txt");

    let mut app = test_app();
    assert_eq!(app.alternate_result_save_label(), "Save as…");
    app.start_result(None);
    let result = app.result_panel().unwrap();
    app.panels[result].saved_to = Some(path.clone());
    app.panels[result].text = "first save\n".into();
    app.panels[result].dirty = true;

    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
    assert_eq!(
        app.panels[result].saved_snapshot.as_deref(),
        Some("first save\n")
    );

    std::fs::write(&path, "external change\n").unwrap();
    app.panels[result].text = "later delgui edit\n".into();
    app.panels[result].dirty = true;

    assert!(matches!(app.save_result(SaveAction::Save), SaveOutcome::Refused(_)));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "external change\n"
    );
    assert!(app.panels[result].dirty);
    assert_eq!(
        app.panels[result].saved_snapshot.as_deref(),
        Some("first save\n")
    );
    let refusal = message(&mut app, "changed outside delgui");
    assert!(refusal.text.contains(&path.display().to_string()), "{refusal:?}");

    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn an_externally_replaced_result_is_not_reported_saved_and_guards_close() {
    let dir = temp_path("result-external-replacement-close");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("result.txt");

    let mut app = test_app();
    app.start_result(None);
    let result = app.result_panel().unwrap();
    app.panels[result].saved_to = Some(path.clone());
    app.panels[result].text = "delgui result\n".into();
    app.result_edited(result);
    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);

    std::fs::write(&path, "external replacement\n").unwrap();

    assert!(app.panel_has_unsaved_content(result));
    assert_eq!(
        app.result_identity_view(result).state,
        "saved file missing or changed"
    );
    assert!(matches!(app.save_result(SaveAction::Save), SaveOutcome::Refused(_)));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "external replacement\n"
    );
    assert_eq!(app.panels[result].text, "delgui result\n");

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

#[test]
fn a_deleted_result_destination_is_unsaved_and_guards_close() {
    let dir = temp_path("result-deleted-destination-close");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("result.txt");

    let mut app = test_app();
    app.start_result(None);
    let result = app.result_panel().unwrap();
    app.panels[result].saved_to = Some(path.clone());
    app.panels[result].text = "only in delgui now\n".into();
    app.result_edited(result);
    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);

    std::fs::remove_file(&path).unwrap();

    assert!(app.panel_has_unsaved_content(result));
    assert_eq!(
        app.result_identity_view(result).state,
        "saved file missing or changed"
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
    assert_eq!(app.panels[result].text, "only in delgui now\n");
    output.textures_delta.clear();

    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn saving_over_an_input_is_refused_through_a_path_alias() {
    let dir = temp_path("merge-input-alias");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("input.txt");
    std::fs::write(&path, "input\n").unwrap();
    let alias = dir.join(".").join("input.txt");
    let mut app = merging_app("result\n", "input\n", Vec::new());
    app.panels[1].path = Some(alias);
    app.panels[2].saved_to = Some(path.clone());

    assert!(matches!(app.save_result(SaveAction::Save), SaveOutcome::Refused(_)));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "input\n");
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn saving_over_a_hard_link_to_an_input_is_refused() {
    let dir = temp_path("merge-input-hardlink");
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("input.txt");
    let alias = dir.join("alias.txt");
    std::fs::write(&input, "input\n").unwrap();
    std::fs::hard_link(&input, &alias).unwrap();
    let mut app = merging_app("result\n", "input\n", Vec::new());
    app.panels[1].path = Some(input.clone());
    app.panels[2].saved_to = Some(alias);

    assert!(matches!(app.save_result(SaveAction::Save), SaveOutcome::Refused(_)));
    assert_eq!(std::fs::read_to_string(&input).unwrap(), "input\n");
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn saving_to_a_link_writes_the_file_it_leads_to_and_keeps_the_link() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a.txt", "one\ntwo\n"), file(dir.path(), "b.txt", "ONE\ntwo\n")];
    let (real, links) = (dir.path().join("notes.txt"), dir.path().join("links"));
    std::fs::create_dir(&links).unwrap();
    symlink(&real, links.join("absolute")).unwrap();
    symlink("../notes.txt", links.join("relative")).unwrap();
    symlink("relative", links.join("chained")).unwrap();
    for name in ["absolute", "relative", "chained"] {
        for exists in [true, false] {
            let case = format!("{name}, exists: {exists}");
            if exists {
                std::fs::write(&real, "old\n").unwrap();
                std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
            } else {
                std::fs::remove_file(&real).unwrap();
            }
            let link = links.join(name);
            let target = link.read_link().unwrap();
            let launch = Launch { files: files.clone(), combine: true, ..Launch::default() };
            let mut window = open(plain(), launch);
            desktop::answers::next_path(&link);
            press(&mut window, Modifiers::COMMAND | Modifiers::SHIFT, Key::S);
            assert_eq!(std::fs::read_to_string(&real).ok().as_deref(), Some("one\ntwo\n"), "{case}");
            assert!(says(&window, &link.display().to_string()), "{case}: the window does not name the file that was chosen");

            // The next save knows the path, and it still is a link.
            click(&mut window, "Use B's version at line 1");
            press(&mut window, Modifiers::COMMAND, Key::S);
            assert_eq!(std::fs::read_to_string(&real).unwrap(), "ONE\ntwo\n", "{case}");
            assert_eq!(link.read_link().ok(), Some(target), "{case}: the link was replaced");
            if exists {
                assert_eq!(real.metadata().unwrap().permissions().mode() & 0o777, 0o640, "{case}");
            }
            let left = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
            assert_eq!((left(dir.path()), left(&links)), (4, 3), "{case}: something was left behind");
        }
    }
}

#[cfg(unix)]
#[test]
fn a_link_that_leads_back_to_itself_cannot_be_saved_to() {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a.txt", "one\n"), file(dir.path(), "b.txt", "two\n")];
    let link = dir.path().join("circle");
    std::os::unix::fs::symlink("circle", &link).unwrap();
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    desktop::answers::next_path(&link);
    press(&mut window, Modifiers::COMMAND | Modifiers::SHIFT, Key::S);
    let reason = format!("Could not write {}: it is a link that leads back to itself.", link.display());
    assert!(says(&window, &reason), "{:?}", said(window.state_mut()));
    assert!(link.is_symlink());
}

/// The reason is about the file behind the link, which nobody has named so far.
#[cfg(unix)]
#[test]
fn a_link_into_a_missing_folder_is_reported_with_the_file_it_leads_to() {
    let dir = tempfile::tempdir().unwrap();
    let files = vec![file(dir.path(), "a.txt", "one\n"), file(dir.path(), "b.txt", "two\n")];
    let (link, behind) = (dir.path().join("link"), dir.path().join("missing/notes.txt"));
    std::os::unix::fs::symlink("missing/notes.txt", &link).unwrap();
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    desktop::answers::next_path(&link);
    press(&mut window, Modifiers::COMMAND | Modifiers::SHIFT, Key::S);
    let reason = format!("Could not write {}, a link to {}: ", link.display(), behind.display());
    assert!(says(&window, &reason), "{:?}", said(window.state_mut()));
    assert!(link.is_symlink() && !behind.exists());
}

#[cfg(unix)]
#[test]
fn a_link_to_an_input_is_refused_like_the_input_itself() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (file(dir.path(), "a.txt", "one\n"), file(dir.path(), "b.txt", "two\n"));
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&b, &link).unwrap();
    for opened in [&b, &link] {
        let files = vec![a.clone(), opened.clone()];
        let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
        // Also while the input is missing: the save would create it with other text.
        for contents in [Some("two\n"), None] {
            if contents.is_none() {
                std::fs::remove_file(&b).unwrap();
            }
            desktop::answers::next_path(&link);
            press(&mut window, Modifiers::COMMAND | Modifiers::SHIFT, Key::S);
            message(window.state_mut(), &format!("{} is open in panel B", link.display()));
            assert_eq!(std::fs::read_to_string(&b).ok().as_deref(), contents);
            assert!(link.is_symlink());
        }
        std::fs::write(&b, "two\n").unwrap();
    }
}

#[test]
fn an_empty_result_can_be_saved_atomically() {
    let path = temp_path("empty-result");
    std::fs::write(&path, "old contents\n").unwrap();
    let mut app = test_app();
    app.start_result(None);
    let result = app.result_panel().unwrap();
    app.panels[result].dirty = true;
    app.panels[result].saved_to = Some(path.clone());

    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
    assert_eq!(std::fs::read(&path).unwrap(), b"");
    assert!(!app.panels[result].dirty);
    let parent = path.parent().unwrap();
    let stem = path.file_name().unwrap().to_string_lossy();
    assert!(std::fs::read_dir(parent).unwrap().flatten().all(|entry| {
        !entry
            .file_name()
            .to_string_lossy()
            .starts_with(&format!(".{stem}.delgui-"))
    }));
    let _ = std::fs::remove_file(path);
}

/// Seeding from a panel makes the result the baseline, and lands on a tab
/// with something to take -- which is decided by comparing the text, since
/// nothing has been rendered against it yet.
#[test]
fn starting_a_result_lands_on_a_candidate_that_differs() {
    let mut app = test_app();
    app.panels[0].text = "one\n".into();
    app.panels[1].text = "two\n".into();
    app.start_result(Some(0));
    let result = app.result_panel().expect("a result panel");
    assert_eq!(app.reference, result);
    assert!(app.merging());
    assert_eq!(app.panels[result].text, "one\n");
    assert_eq!(app.shown, 1, "panel A is identical to the seed");
}

/// Merge mode is the baseline being a result panel, and nothing else: there
/// is no second flag to get out of step with it.
#[test]
fn merge_mode_follows_the_baseline() {
    let mut app = test_app();
    app.panels[0].text = "one\n".into();
    app.panels[1].text = "two\n".into();
    app.start_result(Some(0));
    assert!(app.merging());
    app.set_reference(0);
    assert!(!app.merging(), "another baseline puts the controls away");
    let result = app.result_panel().expect("still there");
    app.set_reference(result);
    assert!(app.merging(), "and clicking back brings them out");
}

/// Merge mode has to reach delta and git as flags, not as a mode the cache
/// cannot see: `to_args` alone never mentions the diff's context width.
#[test]
fn the_render_key_notices_merge_mode() {
    let mut app = test_app();
    app.panels[0].text = "one\n".into();
    app.panels[1].text = "two\n".into();
    let plain = app.current_key();
    app.start_result(Some(0));
    assert_ne!(plain.args, app.current_key().args);
    assert!(
        app.current_key().args.iter().any(|a| a == "--unified=0"),
        "the take unit has to be the fine one"
    );
}

/// End to end over the real binaries: render in merge mode, take the only
/// difference, and check the result now says what the candidate says.
///
/// Everything between the two -- our own `git diff`, delta over it, locating
/// the marked rows, verifying the ranges against the buffers, splicing -- is
/// exercised here in one go, which is the only place the whole chain is.
#[test]
fn a_take_over_a_real_render_lands_on_the_candidates_lines() {
    let delta = Delta::discover().expect("this test requires `delta` on PATH");
    let ctx = egui::Context::default();
    let mut app = test_app_with_launch(delta, Settings::default(), Launch::default());
    app.preferences.settings.inherit_gitconfig = false;
    app.panels[0].text = "fn one() {}\nfn two() {}\nfn three() {}\n".into();
    app.panels[1].text = "fn one() {}\nfn TWO() {}\nfn three() {}\n".into();
    app.start_result(Some(0));

    // Rendered on this thread, by exactly the function the worker calls.
    let opts = app.effective_options();
    let (left, right) = (
        app.panels[app.reference].snapshot(),
        app.panels[app.shown].snapshot(),
    );
    let cached = render_job(
        &app.delta,
        &left,
        &right,
        &opts,
        app.current_key(),
        true,
        &Cancel::default(),
    )
    .expect("merge-mode render");
    assert_eq!(
        cached.problem, None,
        "the hunks and the rendering must line up"
    );
    assert_eq!(cached.hunks.len(), 1, "one changed line is one difference");
    let shown = app.shown;
    app.renders.cache.insert(shown, cached);

    app.take_hunk(0, &ctx);
    assert_eq!(app.panels[app.reference].text, app.panels[shown].text);
}

/// A shared unchanged line keeps the two changes independently selectable.
/// The tutorial only works if taking the first leaves the retry limit alone.
#[test]
fn tutorial_takes_only_the_timeout() {
    let delta = Delta::discover().expect("this test requires `delta` on PATH");
    let mut app = test_app_with_settings(Settings { inherit_gitconfig: false, ..Settings::default() });
    for text in crate::docs::tutorial_inputs() {
        app.paste_into_new_panel(Some(text.into()));
    }
    app.start_result(Some(0));
    assert_eq!(app.shown, 1);
    render_test_pair(&mut app, &delta);
    assert_eq!(app.renders.cache[&app.shown].hunks.len(), 2);

    app.take_hunk(0, &egui::Context::default());
    assert_eq!(app.panels[app.reference].text, "timeout_seconds=45\nendpoint=internal\nretries=2\nlog_level=info\n");
    render_test_pair(&mut app, &delta);
    assert_eq!(app.renders.cache[&app.shown].hunks.len(), 1);
}

/// "Nothing taken yet" was the fixed tooltip, and false at the one moment
/// someone hovers a disabled Undo to ask where their takes went.
#[test]
fn disabled_undo_says_when_an_edit_cleared_the_take_history() {
    let ctx = egui::Context::default();
    let mut app = merging_app("a\nb\n", "a\nB\n", vec![(hunk(1..2, 1..2), 0..1)]);
    assert_eq!(app.result.undo_unavailable_reason(), "Nothing taken yet");
    app.panels[2].text.push_str("typed first\n");
    app.result_edited(2);
    assert_eq!(app.result.undo_unavailable_reason(), "Nothing taken yet", "no take was lost");

    let mut app = merging_app("a\nb\n", "a\nB\n", vec![(hunk(1..2, 1..2), 0..1)]);
    app.take_hunk(0, &ctx);
    app.panels[2].text.push_str("manual\n");
    app.result_edited(2);
    assert!(!app.result.can_undo());
    assert_eq!(app.result.undo_unavailable_reason(), "Editing the result cleared the take history");
    // More typing does not change the reason; starting over does.
    app.result_edited(2);
    assert_eq!(app.result.undo_unavailable_reason(), "Editing the result cleared the take history");
    app.start_result(None);
    assert_eq!(app.result.undo_unavailable_reason(), "Nothing taken yet");
}

/// What was taken belongs to a text that is gone, so Undo has nothing to offer.
#[test]
fn clearing_a_result_ends_its_take_history() {
    let ctx = egui::Context::default();
    let mut app = merging_app("a\nb\n", "a\nB\n", vec![(hunk(1..2, 1..2), 0..1)]);
    app.take_hunk(0, &ctx);
    app.clear_panel(2);
    assert!(!app.result.can_undo() && !app.result.can_redo());
    assert_eq!(app.result.undo_unavailable_reason(), "Nothing taken yet");
}

/// Another text can have the same words, and is not the one that the take changed.
#[test]
fn a_take_is_undone_and_redone_only_in_the_text_it_was_made_in() {
    let ctx = egui::Context::default();
    for undone in [false, true] {
        let mut app = merging_app("a\n", "b\n", vec![(hunk(0..1, 0..1), 0..1)]);
        app.take_hunk(0, &ctx);
        if undone {
            app.undo_take(&ctx);
        }
        let same = app.panels[2].text.clone();
        app.panels[2].replace(same);
        let answer = if undone { app.result.redo(&app.panels[2]) } else { app.result.undo(&app.panels[2]) };
        assert!(answer.is_err(), "{answer:?}, undone before: {undone}");
    }
}

/// "Save as…" suggested `<candidate>.merged.<ext>` again for a result that
/// already had a file, and "Export copy…" was named after whichever of
/// Git's temporary side files happened to be shown.
#[test]
fn a_save_dialog_starts_from_what_the_result_is_already_tied_to() {
    let dir = temp_path("save-dialog-start");
    let (drafts, out, repo) = (dir.join("drafts"), dir.join("out"), dir.join("repo"));
    for folder in [&drafts, &out, &repo] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let mut app = test_app();
    app.panels[0].path = Some(drafts.join("base.md"));
    app.panels[1].path = Some(drafts.join("sam.md"));
    app.start_result(Some(0));
    let result = app.result_panel().unwrap();
    assert_eq!(
        app.save_dialog_start(result),
        ("sam.merged.md".to_owned(), drafts.canonicalize().ok()),
        "a first save is named after the shown candidate, beside the inputs",
    );
    app.panels[result].saved_to = Some(out.join("final.md"));
    assert_eq!(
        app.save_dialog_start(result),
        ("final.md".to_owned(), out.canonicalize().ok()),
    );

    let sides = ["notes_BASE_15745.txt", "notes_LOCAL_15745.txt", "notes_REMOTE_15745.txt"]
        .map(|name| dir.join(name));
    for side in &sides {
        std::fs::write(side, format!("{}\n", side.display())).unwrap();
    }
    let (app, _) = test_mergetool_app(&sides, repo.join("notes.txt"));
    let result = app.result_panel().unwrap();
    assert_eq!(
        app.save_dialog_start(result),
        ("notes.copy.txt".to_owned(), repo.canonicalize().ok()),
    );
    std::fs::remove_dir_all(dir).ok();
}

/// With A, B and C open, removing the result left C as the baseline -- the
/// result's neighbour -- so the plain comparison came back the other way
/// round from the one the result had been started in.
#[test]
fn removing_the_result_restores_the_baseline_it_displaced() {
    let drafts = || {
        let mut app = test_app();
        app.panels.push(Panel::empty());
        for (i, p) in app.panels.iter_mut().enumerate() {
            p.text = format!("draft {i}\n");
        }
        app
    };
    let mut app = drafts();
    app.start_result(Some(0));
    let result = app.result_panel().unwrap();
    assert_eq!(app.reference, result);
    app.shown = 2;
    app.remove_panel(result);
    assert_eq!(app.panels[app.reference].text, "draft 0\n");
    assert_eq!(app.panels[app.shown].text, "draft 2\n");

    // A baseline chosen by hand while the result existed is the user's.
    let mut app = drafts();
    app.start_result(Some(0));
    let result = app.result_panel().unwrap();
    app.set_reference(1);
    app.remove_panel(result);
    assert_eq!(app.panels[app.reference].text, "draft 1\n");

    // The remembered baseline moves with its panel when an earlier one goes.
    let mut app = drafts();
    app.set_reference(1);
    app.start_result(Some(1));
    app.remove_panel(0);
    let result = app.result_panel().unwrap();
    app.remove_panel(result);
    assert_eq!(app.panels[app.reference].text, "draft 1\n");
}

#[test]
fn a_new_take_ends_the_redo_history() {
    let ctx = egui::Context::default();
    let mut app = merging_app("a\nb\nc\n", "A\nB\nc\n", vec![(hunk(0..1, 0..1), 0..1)]);
    app.take_hunk(0, &ctx);
    app.undo_take(&ctx);
    assert!(app.result.can_redo());
    app.result.take(&app.panels[2], &app.panels[1], &hunk(1..2, 1..2)).unwrap();
    assert!(!app.result.can_redo());
}

#[test]
fn a_result_started_from_a_panel_counts_as_unsaved() {
    let mut app = test_app();
    app.panels[0].text = "a\n".into();
    app.start_result(Some(0));
    let result = app.result_panel().unwrap();
    assert!(app.unsaved_panels().contains(&result));
}

#[test]
fn a_save_says_where_the_result_went_once() {
    let dir = tempfile::tempdir().unwrap();
    let files = ["a.txt", "b.txt"].map(|name| file(dir.path(), name, name)).to_vec();
    let mut window = open(plain(), Launch { files, combine: true, ..Launch::default() });
    let saved = dir.path().join("final.txt");
    desktop::answers::next_path(&saved);
    click(&mut window, "Save…");
    let folder = dir.path().file_name().unwrap().to_str().unwrap();
    let said: Vec<_> = texts(&window).into_iter().map(|text| text.says).filter(|text| text.contains(folder) || text == "saved").collect();
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said.iter().any(|text| text == "saved") && said.iter().any(|text| *text == saved.display().to_string()), "{said:?}");
}
