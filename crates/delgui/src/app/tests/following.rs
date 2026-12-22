use super::*;

#[test]
fn identical_atomic_save_keeps_copy_and_take_available() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("candidate");
    std::fs::write(&path, "new\n").unwrap();
    let mut app = test_app();
    app.preferences.settings.inherit_gitconfig = false;
    app.panels[0].replace("old\n".into());
    app.panels[1].bind(path.clone()).unwrap();
    app.panels[1].watch = true;
    app.start_result(Some(0));
    render_test_pair(&mut app, &Delta::discover().unwrap());
    let key = app.current_key();
    let patch = app.clipboard_diff().unwrap();
    let stamp = app.panels[1].loaded;

    let replacement = dir.path().join("save");
    std::fs::write(&replacement, "new\n").unwrap();
    std::fs::rename(replacement, &path).unwrap();
    let ctx = egui::Context::default();
    app.following.changed(path.clone(), Instant::now() - WATCH_DEBOUNCE);
    app.tick(&ctx);
    assert!(app.panels[1].loaded != stamp && app.panels[1].loaded == saved_file_stamp(&path));
    assert_eq!(app.current_key(), key);
    assert!(app.renders.in_flight().is_none());
    assert_eq!(app.clipboard_diff(), Some(patch));
    app.take_hunk(0, &ctx);
    assert_eq!(app.panels[app.reference].text, "new\n");
}

#[test]
fn watch_still_invalidates_on_recovery_and_same_length_edits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("candidate");
    let mut app = test_app();
    std::fs::write(&path, "abc").unwrap();
    app.panels[1].bind(path.clone()).unwrap();
    app.panels[1].watch = true;
    let ctx = egui::Context::default();
    let reload = |app: &mut App, bytes: &[u8]| {
        std::fs::write(&path, bytes).unwrap();
        app.following.changed(path.clone(), Instant::now() - WATCH_DEBOUNCE);
        app.tick(&ctx);
    };
    let original = app.current_key();
    reload(&mut app, &[0xff]);
    assert!(app.panels[1].disk_stale.is_some());
    reload(&mut app, b"abc");
    assert!(app.panels[1].disk_stale.is_none());
    let recovered = app.current_key();
    assert_ne!(original, recovered);
    reload(&mut app, b"xyz");
    assert_ne!(recovered, app.current_key());
    assert_eq!(app.panels[1].text, "xyz");
    let changed = app.current_key();
    app.compare_now(&ctx);
    assert_ne!(changed, app.current_key(), "explicit Compare still requests a fresh render");
}

#[test]
fn failed_discard_preserves_the_edit_and_surfaces_the_read_error() {
    let dir = temp_path("reload-error");
    let path = dir.join("panel.txt");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&path, "on disk\n").unwrap();

    let mut app = test_app();
    app.panels[0].bind(path.clone()).unwrap();
    app.panels[0].text = "my edit\n".into();
    app.panels[0].edited = true;
    let revision = app.revision;
    std::fs::write(&path, [0xff, 0xfe]).unwrap();

    app.reload_panel(0);

    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(app.panels[0].text, "my edit\n");
    assert!(app.panels[0].edited);
    assert_eq!(
        app.revision, revision,
        "a failed reload must not invalidate the render"
    );
    let said = message(&mut app, "Could not read").text;
    assert!(said.ends_with("Your edits are still here."), "{said}");
}

#[test]
fn a_failed_watched_reload_preserves_the_buffer_but_marks_the_diff_stale() {
    let dir = temp_path("watch-reload-stale");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("watched.txt");
    std::fs::write(&path, "before\n").unwrap();

    let mut app = test_app();
    app.panels[0].text = "reference\n".into();
    app.panels[1].bind(path.clone()).unwrap();
    app.panels[1].watch = true;
    app.renders.cache.insert(
        app.shown,
        Cached {
            patch: Box::default(),
            key: app.current_key(),
            lines: Vec::new().into(),
            columns: app.columns,
            options: Options::default(),
            hunks: Vec::new(),
            problem: None,
            warnings: Vec::new(),
            changes: 0,
            effects: None,
            fit: Default::default(),
            took: Duration::ZERO,
        },
    );
    assert!(app.is_fresh());
    assert!(app.reports_no_differences());

    std::fs::write(&path, [0xff, 0xfe]).unwrap();
    app.following.changed(app.panels[1].path.clone().unwrap(), Instant::now() - WATCH_DEBOUNCE);
    let ctx = egui::Context::default();
    // Retire startup repaints so only the reload can request this frame.
    for _ in 0..3 {
        ctx.run_ui(Default::default(), |_ui| {}).textures_delta.clear();
    }
    ctx.run_ui(Default::default(), |_ui| {
        assert!(!ctx.has_requested_repaint());
        app.tick(&ctx);
        assert!(ctx.has_requested_repaint(), "the message about it needs a new frame");
    }).textures_delta.clear();

    assert_eq!(app.panels[1].text, "before\n");
    assert!(app.panels[1].disk_stale.is_some());
    assert!(app.shown_diff().is_some(), "keep the last readable fallback");
    assert!(!app.is_fresh());
    assert!(!app.reports_no_differences());
    let unreadable = message(&mut app, "Could not read");

    // The other panel changes, and its comparison still starts.
    app.touch_panel(0);
    app.tick(&egui::Context::default());
    let key = app.current_key();
    assert_eq!(app.renders.in_flight(), Some(&key));
    app.renders.complete(&key, Ok(rendered_for(key.clone())));
    app.poll();
    assert!(app.renders.current(&key).is_some() && !app.is_fresh(), "rendering cannot repair a stale file");
    assert_eq!(app.current_messages(), [unreadable], "an unrelated change cleared the reload failure");

    std::fs::write(&path, "after\n").unwrap();
    app.reload_panel(1);
    assert!(app.panels[1].disk_stale.is_none());
    assert_eq!(app.panels[1].text, "after\n");
    assert_eq!(app.current_messages(), []);

    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_watcher_backend_error_marks_only_affected_followed_snapshots_stale() {
    let first_dir = temp_path("watch-backend-error-first");
    let second_dir = temp_path("watch-backend-error-second");
    std::fs::create_dir_all(&first_dir).unwrap();
    std::fs::create_dir_all(&second_dir).unwrap();
    let first = first_dir.join("first.txt");
    let second = second_dir.join("second.txt");
    std::fs::write(&first, "first\n").unwrap();
    std::fs::write(&second, "second\n").unwrap();

    let mut app = test_app();
    app.panels[0].bind(first).unwrap();
    app.panels[0].watch = true;
    app.panels[1].bind(second).unwrap();
    app.panels[1].watch = true;

    app.handle_watch_backend_error("backend failed", std::slice::from_ref(&first_dir));

    assert!(app.panels[0].disk_stale.is_some());
    assert!(app.panels[1].disk_stale.is_none(), "an unrelated watch stayed usable");
    let texts = said(&mut app);
    assert!(texts.len() == 1 && texts[0].contains("first.txt") && texts[0].contains("backend failed"), "{texts:?}");

    app.handle_watch_backend_error("global backend failure", &[]);
    assert!(app.panels[1].disk_stale.is_some(), "a pathless backend error is global");
    message(&mut app, "second.txt");

    std::fs::remove_dir_all(first_dir).ok();
    std::fs::remove_dir_all(second_dir).ok();
}

#[test]
fn a_failed_watch_is_not_retried_after_its_message_is_closed() {
    let mut app = test_app();
    let path = temp_path("missing-watch-parent").join("panel.txt");
    app.panels[0].path = Some(path);
    app.panels[0].watch = true;
    let ctx = egui::Context::default();

    app.sync_watches(&ctx);

    assert!(!app.panels[0].watch, "the failed request remained armed");
    let failure = message(&mut app, "no longer followed");
    app.messages.close(&failure);
    app.sync_watches(&ctx);
    assert_eq!(app.current_messages(), [], "the failed watch was retried on the next repaint");
}

/// Deleting the file got RELOAD FAILED, a stale mark and Copy diff off.
/// Removing its whole folder got a raw notify message -- "No path was
/// found. about [...]" -- and a diff that went on saying "identical".
#[test]
fn a_followed_file_whose_folder_is_removed_ends_like_a_deleted_one() {
    let dir = temp_path("watch-folder-removed");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("actual.txt");
    std::fs::write(&path, "total=3\n").unwrap();
    let mut app = test_app();
    app.panels[0].text = "total=3\n".into();
    app.panels[1].bind(path).unwrap();
    app.panels[1].watch = true;
    app.renders.cache.insert(app.shown, Cached {
        patch: Box::default(),
        key: app.current_key(),
        lines: Vec::new().into(),
        columns: app.columns,
        options: Options::default(),
        hunks: Vec::new(),
        problem: None,
        warnings: Vec::new(),
        changes: 0,
        effects: None,
        fit: Default::default(),
        took: Duration::ZERO,
    });
    assert!(app.is_fresh() && app.reports_no_differences());

    std::fs::remove_dir_all(&dir).unwrap();
    app.sync_watches(&egui::Context::default());

    assert!(app.panels[1].disk_stale.is_some(), "the header must say RELOAD FAILED");
    assert_eq!(app.panels[1].text, "total=3\n", "the last readable version stays");
    assert!(!app.is_fresh() && !app.reports_no_differences());
    assert_eq!(app.clipboard_diff(), None);
    let gone = message(&mut app, "actual.txt and its folder are gone");
    assert!(!gone.text.contains("No path was found") && !gone.text.contains("about ["), "{gone:?}");
}

/// No event reaches a followed file when a folder above its own is removed
/// (see `WATCH_LIVENESS`), so the panel has to notice by looking.
#[test]
fn a_followed_file_whose_folder_vanished_without_an_event_is_noticed() {
    let root = temp_path("watch-ancestor-removed");
    let dir = root.join("build").join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("report.txt");
    std::fs::write(&path, "total=3\n").unwrap();
    let mut app = test_app();
    app.panels[0].text = "total=3\n".into();
    app.panels[1].bind(path).unwrap();
    app.panels[1].watch = true;
    let ctx = egui::Context::default();

    // Present, and due for a check: nothing to do.
    app.following.checked = Instant::now() - WATCH_LIVENESS;
    app.tick(&ctx);
    assert!(app.following.pending.is_empty() && app.panels[1].disk_stale.is_none());

    // Gone, but checked a moment ago: not asked again yet.
    std::fs::remove_dir_all(root.join("build")).unwrap();
    app.tick(&ctx);
    assert!(app.following.pending.is_empty());

    app.following.checked = Instant::now() - WATCH_LIVENESS;
    app.tick(&ctx);
    assert!(!app.following.pending.is_empty(), "the missing folder went unnoticed");
    app.following.changed(app.panels[1].path.clone().unwrap(), Instant::now() - WATCH_DEBOUNCE);
    app.tick(&ctx);
    assert!(app.panels[1].disk_stale.is_some(), "the header must say RELOAD FAILED");
    assert_eq!(app.panels[1].text, "total=3\n");
    message(&mut app, "Could not read");

    // Reported once: a panel whose reload failed is not asked about again.
    app.following.checked = Instant::now() - WATCH_LIVENESS;
    app.tick(&ctx);
    assert!(app.following.pending.is_empty());
    std::fs::remove_dir_all(root).ok();
}

/// The watcher tells nothing of a save that came before it.
#[test]
fn a_file_is_read_again_when_following_begins() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "opened\n").unwrap();
    let mut app = test_app();
    app.panels[1].bind(path.clone()).unwrap();
    let ctx = egui::Context::default();
    app.sync_watches(&ctx);
    assert!(app.following.pending.is_empty(), "nobody follows it yet");

    // Two panels with one file, and only the first of them follows it.
    std::fs::write(&path, "saved before that\n").unwrap();
    for panel in [1, 0] {
        if panel == 0 {
            app.panels[0].bind(path.clone()).unwrap();
            std::fs::write(&path, "saved again\n").unwrap();
        }
        app.panels[panel].watch = true;
        app.sync_watches(&ctx);
        assert!(app.following.pending.contains_key(&path), "panel {panel}: the save goes unnoticed");
        // Where nothing can be followed, as in some sandboxes, the switch is off again.
        app.panels[panel].watch = true;
        app.following.changed(path.clone(), Instant::now() - WATCH_DEBOUNCE);
        app.tick(&ctx);
        assert_eq!(app.panels[panel].text, std::fs::read_to_string(&path).unwrap());
        app.sync_watches(&ctx);
        assert!(app.following.pending.is_empty(), "panel {panel}: read again without a reason");
        app.panels[panel].watch = true;
    }
}

/// A file dropped from a file manager has its whole path, and one from the command
/// line the path that was typed there.
#[test]
fn a_file_in_two_panels_is_read_again_in_both_however_its_path_is_written() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let plain = dir.path().join("notes.txt");
    let detour = dir.path().join("sub").join("..").join("notes.txt");
    std::fs::write(&plain, "before\n").unwrap();
    let mut app = test_app();
    for (panel, path) in [&plain, &detour].into_iter().enumerate() {
        app.panels[panel].bind(path.clone()).unwrap();
        app.panels[panel].watch = true;
    }
    std::fs::write(&plain, "after\n").unwrap();
    // The watcher names a file once.
    app.following.changed(plain, Instant::now() - WATCH_DEBOUNCE);
    app.tick(&egui::Context::default());
    assert_eq!([&*app.panels[0].text, &*app.panels[1].text], ["after\n"; 2]);
}

/// A log is written to all the time. It would never rest long enough.
#[test]
fn a_file_that_never_rests_is_read_again_all_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.log");
    std::fs::write(&path, "one\n").unwrap();
    let mut app = test_app();
    app.panels[1].bind(path.clone()).unwrap();
    app.panels[1].watch = true;
    std::fs::write(&path, "one\ntwo\n").unwrap();
    let ctx = egui::Context::default();
    let now = Instant::now();
    app.following.changed(path.clone(), now - WATCH_LIMIT / 2);
    app.following.changed(path.clone(), now);
    app.tick(&ctx);
    assert_eq!(app.panels[1].text, "one\n", "it can rest any moment");
    app.following.changed(path.clone(), now - WATCH_LIMIT);
    app.following.changed(path, Instant::now());
    app.tick(&ctx);
    assert_eq!(app.panels[1].text, "one\ntwo\n");
}

// Keep "watch_rerender" in the name so nextest serializes FSEvents users.
#[test]
fn watch_rerender_replaced_ancestor_schedules_reload_on_the_same_liveness_tick() {
    let dir = tempfile::tempdir().unwrap();
    let build = dir.path().join("build");
    let out = build.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let path = out.join("report.txt");
    std::fs::write(&path, "before\n").unwrap();

    let mut app = test_app();
    app.panels[1].bind(path.clone()).unwrap();
    app.panels[1].watch = true;
    let ctx = egui::Context::default();
    app.sync_watches(&ctx);
    assert!(app.panels[1].watch, "{:?}", app.current_messages());
    // The one that comes with following it.
    app.following.pending.clear();

    std::fs::rename(&build, dir.path().join("old")).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(&path, "after\n").unwrap();

    app.following.checked = Instant::now() - WATCH_LIVENESS;
    app.tick(&ctx);
    assert!(
        app.following.pending.contains_key(&path),
        "replaced ancestor must queue a reload deadline on the same liveness tick"
    );
    app.following.changed(path, Instant::now() - WATCH_DEBOUNCE);
    app.tick(&ctx);
    assert_eq!(app.panels[1].text, "after\n");
}

/// Typing into a file panel and undoing it left EDITED on the header and
/// the panel in the unsaved-content prompt, with nothing unsaved in it.
#[test]
fn a_buffer_typed_back_to_its_file_is_not_edited() {
    let dir = temp_path("typed-back");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config_after.rs");
    std::fs::write(&path, "let greeting = \"hello\";\n").unwrap();
    let mut app = test_app();
    app.panels[1].bind(path.clone()).unwrap();
    app.panels[1].watch = true;

    app.panels[1].text.push('x');
    app.panels[1].edited_by_hand();
    assert!(app.panels[1].edited);
    assert_eq!(app.unsaved_panels(), vec![1]);
    app.panels[1].text.pop();
    app.panels[1].edited_by_hand();
    assert!(!app.panels[1].edited, "the buffer is the file again");
    assert!(app.unsaved_panels().is_empty());

    // The same length is not the same text.
    app.panels[1].text = "let greeting = \"HELLO\";\n".into();
    app.panels[1].edited_by_hand();
    assert!(app.panels[1].edited);

    // And what counts is the file as it is now: put back to what was
    // loaded after the file was rewritten, the text exists only here.
    std::fs::write(&path, "let greeting = \"adieu\";\n").unwrap();
    app.panels[1].text = "let greeting = \"hello\";\n".into();
    app.panels[1].edited_by_hand();
    assert!(app.panels[1].edited);

    let new_contents = "let greeting = \"goodbye for now\";\n";
    let old_stamp = app.panels[1].loaded.unwrap();
    std::fs::write(&path, new_contents).unwrap();
    app.panels[1].changed_on_disk = true;
    app.panels[1].text = new_contents.into();
    app.panels[1].edited_by_hand();
    assert_ne!(old_stamp.len, app.panels[1].loaded.unwrap().len);
    assert!(app.panels[1].loaded == saved_file_stamp(&path));
    assert!(!app.panels[1].edited && !app.panels[1].changed_on_disk);
    assert!(app.unsaved_panels().is_empty());
    std::fs::remove_dir_all(dir).ok();
}

/// A paused panel kept its edit through a rewrite of the file, which is
/// right, and said nothing about the rewrite, which is not.
#[test]
fn a_paused_panel_says_when_its_file_changed_underneath() {
    let dir = temp_path("paused-changed");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("actual.txt");
    std::fs::write(&path, "failed=1\n").unwrap();
    let mut app = test_app();
    app.panels[1].bind(path.clone()).unwrap();
    app.panels[1].watch = true;
    app.panels[1].text.push_str("typed\n");
    app.panels[1].edited_by_hand();
    let ctx = egui::Context::default();
    let chips = |app: &mut App| {
        let (ctx, screen) = modal_test_context();
        let mut output = ctx.run_ui(screen_input(screen), |ui| app.panel_row(ui));
        output.textures_delta.clear();
        node_texts(&output.platform_output.accesskit_update.unwrap())
    };

    // A wake-up for some other reason is not a change.
    app.following.changed(app.panels[1].path.clone().unwrap(), Instant::now() - WATCH_DEBOUNCE);
    app.tick(&ctx);
    assert!(!app.panels[1].changed_on_disk);
    assert!(!chips(&mut app).iter().any(|text| text == "CHANGED ON DISK"));

    std::fs::write(&path, "failed=2\nstatus=red\n").unwrap();
    app.following.changed(app.panels[1].path.clone().unwrap(), Instant::now() - WATCH_DEBOUNCE);
    app.tick(&ctx);
    assert_eq!(app.panels[1].text, "failed=1\ntyped\n", "the edit is kept");
    assert!(app.panels[1].changed_on_disk);
    let shown = chips(&mut app);
    for chip in ["FOLLOW PAUSED", "CHANGED ON DISK"] {
        assert!(shown.iter().any(|text| text == chip), "missing {chip}: {shown:?}");
    }

    app.reload_panel(1);
    assert!(!app.panels[1].changed_on_disk && !app.panels[1].edited);
    assert_eq!(app.panels[1].text, "failed=2\nstatus=red\n");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_paused_panel_says_removed_on_disk_when_its_file_is_deleted() {
    let dir = temp_path("paused-removed");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("gone.txt");
    std::fs::write(&path, "original\n").unwrap();
    let mut app = test_app();
    app.panels[1].bind(path.clone()).unwrap();
    app.panels[1].watch = true;
    app.panels[1].text.push_str("local edit\n");
    app.panels[1].edited_by_hand();
    let ctx = egui::Context::default();

    std::fs::remove_file(&path).unwrap();
    app.following.changed(path, Instant::now() - WATCH_DEBOUNCE);
    app.tick(&ctx);
    assert!(app.panels[1].removed_on_disk);
    assert!(!app.panels[1].changed_on_disk);
    assert_eq!(
        app.panels[1].tags(false).collect::<Vec<_>>(),
        vec![Tag::Edited, Tag::FollowPaused, Tag::RemovedOnDisk]
    );
    std::fs::remove_dir_all(dir).ok();
}

/// Isolate the synchronous part of editing and following a local file.
/// The empty egui pass excludes text shaping, painting and worker latency.
#[test]
#[ignore = "local timing probe, run explicitly with --ignored --nocapture"]
fn panel_update_frame_cost() {
    fn frames(ctx: &egui::Context, mut operation: impl FnMut()) -> Duration {
        let mut samples = Vec::new();
        for n in 0..10 {
            let start = Instant::now();
            let mut output = ctx.run_ui(Default::default(), |_| operation());
            output.textures_delta.clear();
            if n > 0 {
                samples.push(start.elapsed());
            }
        }
        samples.sort_unstable();
        samples[samples.len() / 2]
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input");
    let ctx = egui::Context::default();
    let empty = frames(&ctx, || {});
    let delta = Delta::discover().unwrap();
    let lookup = frames(&ctx, || assert!(!delta.languages().unwrap().is_empty()));
    eprintln!("median empty pass {empty:?}, synchronous language lookup {lookup:?}");
    for size in [50_000, MAX_PANEL_BYTES] {
        let line = format!("{}\n", "a".repeat(99));
        std::fs::write(&path, line.repeat(size / line.len())).unwrap();
        let mut panel = Panel::empty();
        panel.bind(path.clone()).unwrap();
        let same_size = frames(&ctx, || {
            panel.text.replace_range(size - 2..size - 1, "z");
            panel.edited_by_hand();
            assert!(panel.edited);
        });
        let reload = frames(&ctx, || {
            panel.text.replace_range(size - 2..size - 1, "z");
            assert!(panel.reload() != Reload::Failed);
            assert_eq!(panel.text.as_bytes()[size - 2], b'a');
        });
        eprintln!("{size} bytes, median pass with same-size edit {same_size:?}, reload {reload:?}");
    }
}
