use super::*;
use delgui_core::fit::MIN_WRAP_LINES;

/// Ignoring differences is a way of *reading* a diff, and building a result
/// is not reading: a take copies a difference's lines exactly, and
/// `merge::verify` requires everything between the differences to be
/// identical on both sides -- which is precisely what an ignore makes false.
/// Left on, building a result would silently hide its own controls.
#[test]
fn building_a_result_ignores_nothing_and_keeps_the_settings() {
    let mut app = test_app();
    app.preferences.settings.whitespace = Whitespace::All;
    app.preferences.settings.ignore_blank_lines = true;
    app.preferences.settings.ignore_cr_at_eol = true;
    app.preferences.settings.ignore_matching = "  ^build   ".into();
    app.preferences.settings.context = Context::Whole;

    let reading = app.effective_options();
    assert_eq!(reading.ignore.whitespace, Whitespace::All);
    assert_eq!(reading.context, Context::Whole.lines());
    // Trimmed, because a pattern typed with a stray space is not a pattern
    // for a line that begins with one.
    assert_eq!(reading.ignore.matching.as_deref(), Some("^build"));
    assert!(reading.ignore.describe().is_some());

    app.panels[0].result = true;
    app.reference = 0;
    app.result.building = true;
    assert!(app.merging());
    let building = app.effective_options();
    assert_eq!(building.ignore, IgnoreRules::default());
    assert_eq!(building.context, 0, "each change has to be takeable alone");
    assert_eq!(building.ignore.describe(), None);

    // Forced in `effective_options`, never on `opts`: `save` persists `opts`
    // verbatim, so building a result once would otherwise rewrite the
    // user's own settings for good.
    assert_eq!(app.preferences.settings.whitespace, Whitespace::All);
    assert!(app.preferences.settings.ignore_blank_lines);
    assert_eq!(app.preferences.settings.context, Context::Whole);
}

/// An empty pattern is not "match everything"; it is a field nobody filled
/// in. Git would take it literally.
#[test]
fn an_empty_ignore_pattern_is_not_passed_to_git() {
    let mut app = test_app();
    app.preferences.settings.ignore_matching = "   ".into();
    assert_eq!(app.effective_options().ignore, IgnoreRules::default());
    assert_eq!(app.effective_options().ignore.describe(), None);
}

/// A change behind the end of a cut line is nowhere on screen. The window has
/// to say that something is missing, and how to see it.
#[test]
fn a_line_that_is_cut_off_is_counted_and_one_column_shows_its_end() {
    let delta = Delta::discover().expect("the test suite needs delta");
    let mut app = test_app();
    app.preferences.settings.inherit_gitconfig = false;
    app.panels[0].text = "first\nlast\n".into();
    app.panels[1].text = format!("first\n{}tail\nlast\n", "word ".repeat(1_100));
    let ctx = diff_test_context(&app);
    ctx.enable_accesskit();
    app_ui_test_pass(&mut app, &ctx, Vec::new()); // settles the column count
    let drawn = |app: &App| app.shown_diff().unwrap().lines.iter().any(|line| line.plain_text().contains("tail"));

    render_test_pair(&mut app, &delta);
    assert!(!drawn(&app), "the line fits, so there is nothing to say");
    let tree = app_ui_test_pass(&mut app, &ctx, Vec::new());
    assert!(node_texts(&tree).iter().any(|text| text == "1 changed line is cut off"), "{:?}", node_texts(&tree));

    click(&mut app, &ctx, "Show in one column");
    assert!(!app.preferences.settings.side_by_side);
    render_test_pair(&mut app, &delta);
    assert!(drawn(&app), "one column still cuts the line");
    let tree = app_ui_test_pass(&mut app, &ctx, Vec::new());
    for gone in ["cut off", "Show in one column"] {
        assert!(!node_texts(&tree).iter().any(|text| text.contains(gone)), "{gone:?} is still there");
    }

    // Longer than one column takes: still counted, with nowhere left to go.
    app.panels[0].text = format!("first\n{}\nlast\n", "word ".repeat(1_900));
    app.panels[1].text = format!("first\n{}tail\nlast\n", "word ".repeat(1_900));
    render_test_pair(&mut app, &delta);
    assert!(!drawn(&app));
    let tree = app_ui_test_pass(&mut app, &ctx, Vec::new());
    let texts = node_texts(&tree);
    assert!(texts.iter().any(|text| text == "2 changed lines are cut off"), "{texts:?}");
    assert!(!texts.iter().any(|text| text == "Show in one column"));
}

/// The limits on long lines are chosen from the patch, so the pipeline in
/// Settings can only name them for the diff that is on screen.
#[test]
fn the_pipeline_in_settings_has_the_limits_of_the_diff_on_screen() {
    let delta = Delta::discover().expect("the test suite needs delta");
    let mut app = test_app();
    app.preferences.settings.inherit_gitconfig = false;
    app.panels[0].text = "first\n".into();
    app.panels[1].text = format!("first\n{}\n", "word ".repeat(620));
    let limits = |app: &App| {
        let pipeline = app.command_line();
        ["--wrap-max-lines=", "--max-line-length="].map(|flag| {
            pipeline.split(' ').find_map(|word| word.trim_matches('\'').strip_prefix(flag)?.parse::<u32>().ok())
        })
    };
    assert_eq!(limits(&app), [Some(MIN_WRAP_LINES), None], "nothing is drawn yet");

    render_test_pair(&mut app, &delta);
    let shown = app.shown_diff().unwrap().fit.limits;
    assert!(shown.wrap_lines > MIN_WRAP_LINES && shown.length.is_some(), "the line was meant to need more: {shown:?}");
    assert_eq!(limits(&app), [Some(shown.wrap_lines), shown.length]);

    app.touch_edit(1);
    assert_eq!(limits(&app), [Some(MIN_WRAP_LINES), None], "limits of a diff that is out of date");
}

/// An empty delta render means equality only for the exact revision that
/// produced it. Editing either side must immediately withdraw that claim.
#[test]
fn identical_then_edit_does_not_report_no_differences_from_stale_cache() {
    let mut app = test_app();
    app.panels[0].text = "same\n".into();
    app.panels[1].text = "same\n".into();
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
    assert!(app.reports_no_differences());

    app.panels[1].text.push_str("different\n");
    app.touch_edit(1);

    assert!(!app.reports_no_differences());
}

#[test]
fn empty_previews_explain_equality_filters_and_staleness() {
    let mut app = test_app();
    for (left, right, whitespace, message) in [
        ("", "", Whitespace::Exact, "Both panels are empty"),
        ("same\n", "same\n", Whitespace::Exact, "are identical — 1 line."),
        ("a b\n", "ab\n", Whitespace::All, "ignoring whitespace"),
    ] {
        app.panels[0].replace(left.into());
        app.panels[1].replace(right.into());
        ask_for_the_pair(&mut app);
        app.preferences.settings.whitespace = whitespace;
        let mut cached = rendered_for(app.current_key());
        cached.lines = Vec::new().into();
        app.renders.cache.insert(app.shown, cached);
        let text = empty_preview_text(&mut app);
        assert!(text.contains(message), "{text}");
        assert!(!text.contains("Copy diff"));
        assert!(app.clipboard_diff().is_none());
    }

    app.panels[1].text.push_str("different\n");
    app.touch_edit(1);
    let text = empty_preview_text(&mut app);
    assert!(text.contains("Comparison out of date"), "{text}");
    assert!(!text.contains("No differences") && !text.contains("identical"));
    assert!(!text.contains("Copy diff"));
    assert!(app.clipboard_diff().is_none());
}

#[test]
fn an_empty_merge_preview_offers_copy_only_for_a_current_patch() {
    let mut app = merging_app("same\n", "same\n", Vec::new());
    app.panels[1].resniff();
    let text = empty_preview_text(&mut app);
    assert!(text.contains("Your result already matches"), "{text}");
    assert!(!text.contains("Copy diff"));

    app.panels[1].replace("changed\n".into());
    let mut cached = rendered_for(app.current_key());
    cached.lines = Vec::new().into();
    cached.patch = b"--- a\n+++ b\n@@ -1 +1 @@\n-same\n+changed\n".as_slice().into();
    cached.problem = Some("The changes have no displayable rows.".into());
    app.renders.cache.insert(app.shown, cached);
    let text = empty_preview_text(&mut app);
    assert!(text.contains("no displayable rows") && text.contains("Copy diff"), "{text}");
    assert!(!text.contains("No differences"));
    assert!(app.clipboard_diff().unwrap().ends_with("-same\n+changed\n"));

    app.touch_panel(1);
    let text = empty_preview_text(&mut app);
    assert!(text.contains("Comparison out of date") && !text.contains("Copy diff"), "{text}");
    assert!(app.clipboard_diff().is_none());
}

/// Match the cached comparison width: the card's gutters and border, and the scrollbar.
fn diff_screen(app: &App) -> egui::Rect {
    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(app.columns as f32 * 8.0 + 32.0, 860.0))
}

fn empty_preview_text(app: &mut App) -> String {
    let ctx = diff_test_context(app);
    ctx.enable_accesskit();
    let screen = diff_screen(app);
    let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.unwrap();
    assert!(take_controls(&update).is_empty());
    node_texts(&update).join("\n")
}

#[test]
fn changing_an_unrelated_panel_keeps_the_active_pair_key_stable() {
    let mut app = test_app();
    app.panels.push(Panel::empty());
    let before = app.current_key();

    app.panels[2].text = "unrelated\n".into();
    app.touch_panel(2);

    assert_eq!(before, app.current_key());
}

#[test]
fn compare_does_not_reload_an_unrelated_missing_panel() {
    let ctx = egui::Context::default();
    let mut app = test_app();
    app.panels.push(Panel::empty());
    app.panels[0].text = "a\n".into();
    app.panels[1].text = "b\n".into();
    app.panels[2].path = Some(temp_path("missing-unrelated"));
    app.renders.simulate_running(app.current_key(), Duration::ZERO); // keep this test from spawning delta

    app.compare_now(&ctx);

    assert_eq!(app.current_messages(), []);
}

#[test]
fn explicit_compare_retries_an_exact_failed_render_once() {
    let ctx = egui::Context::default();
    let mut app = test_app();
    app.panels[0].text = "left\n".into();
    app.panels[1].text = "right\n".into();
    let key = app.current_key();
    app.renders.fail(key.clone(), "delta exited with status 2".into());

    app.schedule(&ctx);
    assert!(app.renders.in_flight().is_none(), "automatic retries stay suppressed");
    assert!(app.renders.failure(&key).is_some());

    app.compare_now(&ctx);
    assert_eq!(app.renders.in_flight(), Some(&key));
    assert!(app.renders.failure(&key).is_none());
}

/// A render that lands after the panels moved on is about to be replaced,
/// so it must not be laid out first -- that freeze, 0.7 s at 4 MB, landed
/// on every keystroke that outran a render. Nor may its failure be said or
/// remembered: it is about inputs nobody is looking at, and it must not stop
/// the current panels from rendering.
#[test]
fn a_result_overtaken_by_an_edit_is_dropped_before_it_is_drawn() {
    let ctx = egui::Context::default();
    let mut app = test_app();
    app.panels[0].text = "left\n".into();
    app.panels[1].text = "right\n".into();
    let overtaken = app.current_key();
    app.panels[1].text = "right, edited\n".into();
    app.touch_edit(1);
    assert!(app.auto_renders(), "a render of the edit follows by itself");

    for outcome in [Ok(rendered_for(overtaken.clone())), Err("delta exited with status 2".into())] {
        app.renders.complete(&overtaken, outcome);
        app.poll();

        assert!(app.renders.in_flight().is_none(), "the slot stayed taken");
        assert!(app.shown_diff().is_none(), "an overtaken result reached the cache");
        assert_eq!(app.current_messages(), [], "an overtaken failure was said");
        assert!(app.renders.failure(&overtaken).is_none(), "an overtaken failure was remembered");
    }
    app.schedule(&ctx);
    assert_eq!(app.renders.in_flight(), Some(&app.current_key()), "the edit was not rendered");
}

/// A context that tells when a job wants a frame drawn, which is when it is over
/// and its answer can be read. It does so once, so every job needs its own.
fn woken_context() -> (egui::Context, Receiver<()>) {
    let ctx = egui::Context::default();
    let (woken, wakes) = channel();
    ctx.set_request_repaint_callback(move |_| {
        let _ = woken.send(());
    });
    (ctx, wakes)
}

const JOB_IS_STUCK: Duration = Duration::from_secs(20);

/// A replaced job goes on until it notices, and may answer after the one that
/// took its place has started with the same key.
#[test]
fn a_replaced_job_cannot_answer_for_the_one_that_took_its_place() {
    let mut app = test_app();
    ask_for_the_pair(&mut app);
    let key = app.current_key();
    let with_patch = |patch: &[u8]| Cached { patch: patch.into(), ..rendered_for(key.clone()) };

    for late in [Ok(with_patch(b"late")), Err(DeltaError::Refused { code: Some(2), message: "late".into() })] {
        let ((old_ctx, old_ends), (release, held)) = (woken_context(), channel::<()>());
        app.renders.run(&old_ctx, key.clone(), move |_| {
            held.recv().unwrap();
            late
        });
        let ((ctx, ends), (answer, waiting)) = (woken_context(), channel());
        app.renders.run(&ctx, key.clone(), move |_| Ok(waiting.recv().unwrap()));

        release.send(()).unwrap();
        old_ends.recv_timeout(JOB_IS_STUCK).expect("the replaced job ends");
        app.poll();
        assert_eq!(app.renders.in_flight(), Some(&key), "the replacement was taken for finished");
        assert_eq!(app.current_messages(), []);

        answer.send(with_patch(b"wanted")).unwrap();
        ends.recv_timeout(JOB_IS_STUCK).expect("the replacement ends");
        app.poll();
        assert!(app.renders.in_flight().is_none());
        assert_eq!(&*app.shown_diff().unwrap().patch, b"wanted");
    }
}

/// A release build unwinds, so a bug in one comparison ends its thread and not
/// the window, which must not go on waiting for it.
#[test]
fn a_comparison_that_dies_is_a_failed_one_and_the_next_can_start() {
    let (ctx, ends) = woken_context();
    let mut app = test_app();
    app.panels[0].text = "left\n".into();
    app.panels[1].text = "right\n".into();
    let key = app.current_key();
    app.renders.run(&ctx, key.clone(), |_| panic!("planted by the test"));

    ends.recv_timeout(JOB_IS_STUCK).expect("a dead job still draws a frame");
    app.poll();
    assert!(app.renders.in_flight().is_none(), "the window still waits for the dead job");
    let failure = message(&mut app, "stopped before it was finished");
    assert_eq!((failure.tone, failure.remedy), (Tone::Error, Some(Remedy::TryAgain)));

    app.schedule(&ctx);
    assert!(app.renders.in_flight().is_none(), "it was started again unasked");
    app.apply_remedy(Remedy::TryAgain, &ctx);
    assert_eq!(app.renders.in_flight(), Some(&key));
    assert_eq!(app.current_messages(), []);
}

/// The other half of attribution: a failure of the panels as they are is
/// remembered, so the next frame does not spawn the same render again --
/// the loop that once ran at ~7,500 subprocesses a second.
#[test]
fn a_failure_of_the_current_panels_is_still_attributed() {
    let ctx = egui::Context::default();
    let mut app = test_app();
    app.panels[0].text = "left\n".into();
    app.panels[1].text = "right\n".into();
    let current = app.current_key();
    app.renders.complete(&current, Err("delta exited with status 2".into()));
    app.poll();

    assert_eq!(app.renders.failure(&current), Some("delta exited with status 2"));
    app.schedule(&ctx);
    assert!(app.renders.in_flight().is_none(), "a failed render was started again unasked");
}

/// Nothing replaces an overtaken result of a large and slow pair until
/// Compare, so it is the newest diff there will be: dropping it would make
/// the Compare that started it look as if it had done nothing. Once a newer
/// render has been asked for, it is overtaken after all.
#[test]
fn an_overtaken_result_is_kept_when_nothing_will_replace_it() {
    let mut app = test_app();
    let line = "a line of text to compare\n";
    app.panels[0].text = line.repeat(AUTO_RENDER_BYTES / (2 * line.len()) + 1);
    app.panels[1].text = format!("{}tail\n", app.panels[0].text);
    assert!(!app.auto_renders());
    let asked_for = app.current_key();
    app.panels[1].text.push_str("typed\n");
    app.touch_edit(1);
    let slow = Cached { took: QUICK_COMPARISON, ..rendered_for(asked_for.clone()) };
    app.renders.complete(&asked_for, Ok(slow));
    app.poll();
    assert_eq!(app.shown_diff().map(|c| &c.key), Some(&asked_for));
    assert!(!app.is_fresh(), "and it is still marked out of date");

    let typed = app.current_key();
    app.panels[1].text.push_str("more\n");
    app.touch_edit(1);
    app.renders.requested = true;
    app.renders.complete(&typed, Ok(rendered_for(typed.clone())));
    app.poll();
    assert_eq!(app.shown_diff().map(|c| &c.key), Some(&asked_for), "kept a result Compare will replace");
}

/// The render running when the panels change is of no further use, so
/// waiting it out only delays the one that is wanted -- by seconds, on a
/// dense pair. Once it has run `ABANDON_AFTER` the next render to be due
/// cancels it and takes the slot; before that it is left alone, which is
/// what stops a held key restarting delta at key-repeat rate.
#[test]
fn a_render_overtaken_by_an_edit_is_abandoned_for_the_current_one() {
    let ctx = egui::Context::default();
    let mut app = test_app();
    app.panels[0].text = "left\n".into();
    app.panels[1].text = "right\n".into();
    let key = app.current_key();
    let running = app.renders.simulate_running(key.clone(), Duration::ZERO);
    app.panels[1].text = "right, edited\n".into();
    app.touch_panel(1);
    let wanted = app.current_key();

    app.schedule(&ctx);
    assert!(!running.is_cancelled(), "abandoned before it had run ABANDON_AFTER");
    assert_ne!(app.renders.in_flight(), Some(&wanted));

    let running = app.renders.simulate_running(key, ABANDON_AFTER);
    app.schedule(&ctx);
    assert!(running.is_cancelled(), "the overtaken render was left running");
    assert_eq!(app.renders.in_flight(), Some(&wanted));
    let replacement = app.renders.running_cancel();
    assert!(!replacement.is_cancelled());

    // Already rendering exactly this: nothing is abandoned or restarted.
    app.schedule(&ctx);
    assert!(!replacement.is_cancelled());
    assert_eq!(app.renders.in_flight(), Some(&wanted));
}

#[test]
fn small_pairs_wait_less_after_typing() {
    assert_eq!(edit_debounce(0), SMALL_PAIR_EDIT_DEBOUNCE);
    assert_eq!(edit_debounce(SMALL_PAIR_BYTES - 1), SMALL_PAIR_EDIT_DEBOUNCE);
    assert_eq!(edit_debounce(SMALL_PAIR_BYTES), EDIT_DEBOUNCE);
    assert!(SMALL_PAIR_EDIT_DEBOUNCE < EDIT_DEBOUNCE);
    const { assert!(SMALL_PAIR_BYTES < AUTO_RENDER_BYTES) };
}

/// A timeout is the one failure with a remedy inside the app, so the banner
/// names it; every other failure reads exactly as delta or git put it.
#[test]
fn a_timeout_says_what_to_try_instead() {
    let timeout = DeltaError::TimedOut { program: "delta", after: Duration::from_secs(71) };
    let message = describe_render_failure(&timeout);
    assert!(message.starts_with("delta did not finish within 71 seconds"), "{message}");
    assert!(message.contains(Context::Tight.label()), "{message}");
    assert!(message.contains("smaller inputs"), "{message}");
    let refused = DeltaError::Refused { code: Some(2), message: "unexpected argument".into() };
    assert_eq!(describe_render_failure(&refused), refused.to_string());
}

/// What egui takes a display frame to last.
const FRAME: f64 = 1.0 / 60.0;

/// Draw a frame that begins at `now`, and say how soon the window wants another.
fn frame_at(app: &mut App, ctx: &egui::Context, now: f64, width: f32, events: Vec<egui::Event>) -> Duration {
    let mut input = screen_input(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 860.0)));
    (input.time, input.events) = (Some(now), events);
    drawn_frame(app, ctx, input).viewport_output[&egui::ViewportId::ROOT].repaint_delay
}

/// eframe draws a frame when egui asked for one, or for an event, and forgets
/// what was asked for before. egui wants to be woken one frame early.
#[test]
fn a_comparison_starts_as_soon_as_the_documented_wait_is_over() {
    let more_text = "a word\n".repeat(SMALL_PAIR_BYTES / 14 + 1);
    let typed = || vec![egui::Event::Text("x".into())];
    for (what, text, width, events, wait) in [
        ("typing", "a word\n", 1240.0, typed(), SMALL_PAIR_EDIT_DEBOUNCE),
        ("typing into more text", &more_text, 1240.0, typed(), EDIT_DEBOUNCE),
        ("resizing", "a word\n", 1000.0, Vec::new(), RESIZE_DEBOUNCE),
    ] {
        let mut app = test_app();
        let ctx = diff_test_context(&app);
        for n in 0..3 {
            frame_at(&mut app, &ctx, f64::from(n) * FRAME, 1240.0, Vec::new());
        }
        // Up to date, and without a worker that could wake the window.
        for panel in &mut app.panels {
            panel.text = text.into();
        }
        let key = app.current_key();
        app.renders.cache.insert(app.shown, rendered_for(key));

        let changed = 1.0;
        frame_at(&mut app, &ctx, changed, width, events);
        // The pointer moves shortly before the wait is over.
        let mut now = changed + wait.as_secs_f64() - 0.02;
        loop {
            let next = frame_at(&mut app, &ctx, now, width, Vec::new());
            if app.renders.in_flight().is_some() {
                break;
            }
            now += next.as_secs_f64().max(FRAME);
            assert!(now < changed + 5.0, "{what}: the window went to sleep without a comparison");
        }
        let late = now - changed - wait.as_secs_f64();
        assert!((0.0..2.0 * FRAME).contains(&late), "{what}: {:.0} ms late after waiting {wait:?}", late * 1e3);
    }
}

/// `git difftool` opens one window per file, so a wait here is paid once a file.
#[test]
fn a_window_opened_with_files_compares_once_and_from_its_first_frame() {
    let delta = Delta::discover().expect("these tests require `delta` on PATH");
    let dir = tempfile::tempdir().unwrap();
    let files = [("a.txt", "one\ntwo\n"), ("b.txt", "one\n2\n")]
        .map(|(name, text)| super::window::file(dir.path(), name, text));
    for (width, settings_open, combine) in [
        (1240.0, false, false), (720.0, false, false), (1240.0, true, false), (1240.0, false, true),
    ] {
        let case = format!("{width} wide, Settings open: {settings_open}, combining: {combine}");
        let settings = Settings { settings_open, inherit_gitconfig: false, ..Settings::default() };
        let launch = Launch { files: files.to_vec(), combine, ..Launch::default() };
        let mut app = test_app_with_launch(delta.clone(), settings, launch);
        app.catalog_started = true;
        let ctx = diff_test_context(&app);
        frame_at(&mut app, &ctx, 0.0, width, Vec::new());
        let asked_for = app.renders.in_flight().cloned().unwrap_or_else(|| panic!("{case}: nothing was started"));

        let deadline = Instant::now() + Duration::from_secs(20);
        let mut now = 0.0;
        while now < 1.0 || app.renders.in_flight().is_some() {
            assert!(Instant::now() < deadline, "{case}: the comparison never ended");
            std::thread::sleep(Duration::from_millis(5));
            now += 0.1;
            frame_at(&mut app, &ctx, now, width, Vec::new());
            assert!(app.renders.in_flight().is_none_or(|key| *key == asked_for), "{case}: compared twice");
        }
        assert!(app.is_fresh() && app.shown_diff().is_some_and(|cached| cached.key == asked_for), "{case}");
    }
}

/// More text than is compared unasked, compared by hand in `took`.
fn large_pair(took: Duration) -> App {
    let mut app = test_app();
    for panel in &mut app.panels {
        panel.replace("a line of text to compare\n".repeat(AUTO_RENDER_BYTES / 26));
    }
    assert!(!app.auto_renders(), "how long it takes was not known yet");
    finish(&mut app, took);
    app
}

/// The comparison that runs, or else one of the panels as they are, takes `took`.
fn finish(app: &mut App, took: Duration) {
    let key = match app.renders.in_flight() {
        Some(_) => stand_in(app, took).0,
        None => app.current_key(),
    };
    app.renders.simulate_running(key.clone(), took);
    app.renders.complete(&key, Ok(Cached { took, ..rendered_for(key.clone()) }));
    app.poll();
}

/// Put a comparison that never ends in place of the running one.
fn stand_in(app: &mut App, elapsed: Duration) -> (RenderKey, Cancel) {
    let key = app.renders.in_flight().cloned().expect("a comparison is running");
    app.renders.running_cancel().cancel();
    let cancel = app.renders.simulate_running(key.clone(), elapsed);
    (key, cancel)
}

/// Type into B, and let the wait after it pass.
fn type_and_pause(app: &mut App, ctx: &egui::Context) {
    app.panels[1].text.push_str("typed\n");
    app.touch_edit(1);
    app.now += EDIT_DEBOUNCE.as_secs_f64();
    app.tick(ctx);
}

#[test]
fn a_large_pair_is_compared_again_by_itself_as_long_as_that_is_quick() {
    let ctx = egui::Context::default();
    for (took, again) in [(QUICK_COMPARISON - Duration::from_millis(1), true), (QUICK_COMPARISON, false)] {
        let mut app = large_pair(took);
        assert!(app.is_fresh());
        type_and_pause(&mut app, &ctx);
        assert_eq!(app.renders.in_flight(), again.then_some(&app.current_key()), "it had taken {took:?}");
    }
}

/// Two slow comparisons are what one edit too many may cost. They must not go
/// on at every pause in typing.
#[test]
fn a_large_pair_that_became_slow_waits_for_compare_again() {
    let ctx = egui::Context::default();
    let mut app = large_pair(Duration::from_millis(40));
    type_and_pause(&mut app, &ctx);
    let (_, slow) = stand_in(&mut app, ABANDON_AFTER);

    type_and_pause(&mut app, &ctx);
    assert!(slow.is_cancelled(), "an overtaken comparison ran on");
    let (replacement, cancel) = stand_in(&mut app, ABANDON_AFTER);
    assert_eq!(replacement, app.current_key());

    type_and_pause(&mut app, &ctx);
    assert!(!cancel.is_cancelled(), "another slow comparison was started unasked");
    finish(&mut app, Duration::from_secs(4));
    app.tick(&ctx);
    assert!(app.renders.in_flight().is_none(), "another slow comparison was started unasked");
    assert_eq!(app.shown_diff().map(|cached| &cached.key), Some(&replacement), "the newest diff there is was dropped");
    assert!(!app.is_fresh());

    // Compared by hand, it turns out to be quick again.
    app.compare_now(&ctx);
    finish(&mut app, Duration::from_millis(40));
    type_and_pause(&mut app, &ctx);
    assert_eq!(app.renders.in_flight(), Some(&app.current_key()));
}

/// No other comparison follows it, so its diff is the newest there will be.
#[test]
fn a_large_pair_shows_the_diff_that_turned_out_to_be_slow() {
    let ctx = egui::Context::default();
    let mut app = large_pair(Duration::from_millis(40));
    type_and_pause(&mut app, &ctx);
    let slow = app.renders.in_flight().cloned();
    app.panels[1].text.push_str("typed\n");
    app.touch_edit(1);
    finish(&mut app, Duration::from_secs(4));
    assert_eq!(app.shown_diff().map(|cached| &cached.key), slow.as_ref());
    assert!(!app.is_fresh());
}

/// Typing can overtake a comparison that is still quick. That must not end in
/// front of an old diff.
#[test]
fn a_quick_large_pair_catches_up_with_typing_that_overtook_it() {
    let ctx = egui::Context::default();
    let mut app = large_pair(Duration::from_millis(400));
    type_and_pause(&mut app, &ctx);
    stand_in(&mut app, ABANDON_AFTER);
    type_and_pause(&mut app, &ctx);
    stand_in(&mut app, ABANDON_AFTER);
    type_and_pause(&mut app, &ctx);
    assert_ne!(app.renders.in_flight(), Some(&app.current_key()));

    finish(&mut app, Duration::from_millis(400));
    app.tick(&ctx);
    assert_eq!(app.renders.in_flight(), Some(&app.current_key()));
}

#[test]
fn a_large_pair_stays_known_through_a_reload_and_a_swap_but_not_with_another_text() {
    let dir = tempfile::tempdir().unwrap();
    let text = "a line of text to compare\n".repeat(AUTO_RENDER_BYTES / 26);
    let path = super::window::file(dir.path(), "b.txt", &text);
    let mut app = test_app();
    app.panels[0].replace(text.clone());
    app.panels[1].bind(path.clone()).unwrap();
    finish(&mut app, Duration::from_millis(40));
    assert!(app.auto_renders());

    std::fs::write(&path, format!("{text}saved again\n")).unwrap();
    assert!(app.panels[1].reload() == Reload::Changed);
    app.touch_panel(1);
    assert!(app.auto_renders(), "a saved file is still the same file");
    app.set_reference(1);
    assert_eq!(app.pair(), (1, 0));
    assert!(app.auto_renders(), "the other way round is still the same pair");

    app.panels[1].bind(path).unwrap();
    app.touch_panel(1);
    assert!(!app.auto_renders(), "a file opened anew can hold anything");
}

#[test]
fn a_failure_makes_a_large_pair_wait_only_if_it_took_long() {
    let mut app = large_pair(Duration::from_millis(40));
    for (took, by_itself) in [(Duration::from_millis(20), true), (Duration::from_secs(71), false)] {
        app.panels[1].text.push_str("typed\n");
        app.touch_edit(1);
        let key = app.current_key();
        app.renders.simulate_running(key.clone(), took);
        app.renders.complete(&key, Err("delta exited with status 2".into()));
        app.poll();
        assert_eq!(app.auto_renders(), by_itself, "it had failed after {took:?}");
    }
}

/// The window may be covered when a comparison ends, and look at it much later.
#[test]
fn a_comparison_carries_the_time_that_git_and_delta_took() {
    let delta = Delta::discover().expect("these tests require `delta` on PATH");
    let started = Instant::now();
    let cached = render_job(
        &delta, &Input::new("left\n"), &Input::new("right\n"),
        &Options { inherit_gitconfig: false, ..Options::default() }, RenderKey::default(), false, &Cancel::default(),
    ).unwrap();
    let elapsed = started.elapsed();
    assert!(!cached.took.is_zero() && cached.took <= elapsed, "{:?} of {elapsed:?}", cached.took);
}

/// A syntax theme delta does not know leaves the diff in delta's dark default,
/// in a light window too, with no word about it: delta exits 0 and the only
/// trace is a line on its stderr.
#[test]
fn a_warning_from_a_successful_render_is_shown_once() {
    let delta = Delta::discover().expect("these tests require `delta` on PATH");
    let mut app = test_app();
    app.preferences.settings.inherit_gitconfig = false;
    app.preferences.settings.syntax_theme = Some("no-such-theme".into());
    app.panels[0].text = "let greeting = \"hi\";\n".into();
    app.panels[1].text = "let greeting = \"hello\";\n".into();
    let render = |app: &App| render_job(
        &delta, &app.panels[0].snapshot(), &app.panels[1].snapshot(),
        &app.effective_options(), app.current_key(), false, &Cancel::default(),
    ).expect("delta succeeds and falls back to its default theme");

    let cached = render(&app);
    assert!(
        cached.warnings.iter().any(|w| w.contains("no-such-theme")),
        "delta's stderr was dropped: {:?}", cached.warnings,
    );
    assert!(!cached.is_blank(), "the diff is still drawn");
    app.renders.complete(&app.current_key(), Ok(cached));
    app.poll();
    let warning = message(&mut app, "no-such-theme");
    assert!(warning.text.starts_with("delta rendered this with a warning: "), "{warning:?}");

    // Closed, and the next render -- the next keystroke -- says it again, or
    // the one after a render that had nothing to say.
    app.messages.close(&warning);
    let quiet = app.current_key();
    app.renders.complete(&quiet, Ok(rendered_for(quiet.clone())));
    app.poll();
    assert_eq!(app.current_messages(), []);
    app.panels[1].text.push_str("// more\n");
    app.touch_edit(1);
    let cached = render(&app);
    assert!(!cached.warnings.is_empty());
    app.renders.complete(&app.current_key(), Ok(cached));
    app.poll();
    assert_eq!(app.current_messages(), [], "a closed warning came straight back");
}

/// Replacing the font set discards the glyph atlas one pass later. Rows
/// shaped before then point into the old one -- changing only the interface
/// font turned the diff into wrong glyphs -- and a probe taken before then
/// measures the outgoing font, so the warning ran one change behind.
#[test]
fn replaced_fonts_drop_shaped_rows_and_measurements_once_they_are_live() {
    let mut app = test_app();
    cache_long_diff(&mut app, 40, Vec::new());
    let ctx = diff_test_context(&app);
    ctx.enable_accesskit();
    // Prevent warmup from spawning `/nonexistent/delta` and injecting an error
    // banner (whose `request_discard` would advance an extra pass mid-check).
    app.renders.simulate_running(app.current_key(), Duration::ZERO);
    for _ in 0..3 {
        app_ui_test_pass(&mut app, &ctx, Vec::new());
    }
    let key = app.current_key();
    if let Some(cached) = app.renders.cache.get_mut(&app.shown) {
        cached.key = key;
    }
    app.pending_resize = None;
    app.renders.requested = false;
    app_ui_test_pass(&mut app, &ctx, Vec::new());
    assert!(!shaped_chunks(&app).is_empty());
    // Two things only a rebuilt layout and a fresh measurement replace.
    let stale = Probe { space: -1.0, fixed_pitch: false };
    app.probe = Some(stale);
    app.find_matches = Some(diff_view::Matches::empty("marks the layout"));

    app.installed.0.ui = Some(fonts::Face {
        family: "the face before".into(), path: "/nonexistent/before.ttf".into(), index: 0,
    });
    app_ui_test_pass(&mut app, &ctx, Vec::new());
    assert!(app.fonts_replaced.is_some());
    assert_eq!(app.probe, Some(stale), "measured before the new faces were live");
    assert!(app.find_matches.is_some(), "reshaped with the faces on their way out");

    app_ui_test_pass(&mut app, &ctx, Vec::new());
    assert!(app.fonts_replaced.is_none());
    assert!(app.find_matches.is_none(), "the rows shaped by the old faces were kept");
    assert!(!shaped_chunks(&app).is_empty());
    assert!(app.probe.is_some_and(|probe| probe.space > 0.0));
}

/// ⌘F on a bar that already held a query left the caret at its end, so
/// the next query was appended to the last one and matched nothing.
#[test]
fn opening_find_again_selects_the_query_so_typing_replaces_it() {
    let mut app = test_app();
    ask_for_the_pair(&mut app);
    app.renders.cache.insert(app.shown, Cached {
        patch: Box::default(),
        key: app.current_key(),
        lines: ansi::parse(b"region=ap-south\nstatus=retry\n").into(),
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
    app.find_query = "ap-south".into();
    app.open_find();
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.preferences.settings.mono_pt);
    for _ in 0..3 {
        find_test_pass(&mut app, &ctx, Vec::new());
    }
    find_test_pass(&mut app, &ctx, vec![egui::Event::Text("status=retry".into())]);
    assert_eq!(app.find_query, "status=retry");

    // The same again while the bar is open and the field has lost its selection.
    app.open_find();
    find_test_pass(&mut app, &ctx, Vec::new());
    find_test_pass(&mut app, &ctx, vec![egui::Event::Text("region".into())]);
    assert_eq!(app.find_query, "region");
}

/// Compare steady frames with and without the full accessibility tree.
#[test]
#[ignore = "local timing probe, run explicitly in release"]
fn many_hunks_frame_cost() {
    for count in [100, 1_000, 10_000] {
        for accessible in [false, true] {
            let mut app = merging_many(count);
            let screen = diff_screen(&app);
            let ctx = diff_test_context(&app);
            if accessible {
                ctx.enable_accesskit();
            }
            let mut samples = Vec::new();
            for pass in 0..34 {
                let start = Instant::now();
                let mut out = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
                out.textures_delta.clear();
                if pass >= 3 {
                    samples.push(start.elapsed());
                }
                assert_eq!(out.platform_output.accesskit_update.is_some(), accessible);
            }
            assert!(app.prepared.is_some());
            assert!(app.is_fresh());
            samples.sort_unstable();
            eprintln!("{count} hunks, AccessKit {accessible}, median {:?}", samples[samples.len() / 2]);
        }
    }
}

/// Time the whole headless window, including layout, while editing one panel.
/// Keep the other panel empty and check that no render worker contributes.
#[test]
#[ignore = "local timing probe, run explicitly in release"]
fn editor_frame_cost() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1240.0, 860.0));
    for kb in [500, 1000] {
        for single_line in [false, true] {
            let text = if single_line {
                "a".repeat(kb * 1000)
            } else {
                let body = "a".repeat(92);
                (0..kb * 10).map(|i| format!("{i:06} {body}\n")).collect()
            };
            assert_eq!(text.len(), kb * 1000);
            for accessible in [false, true] {
                let mut app = test_app();
                let ctx = diff_test_context(&app);
                if accessible {
                    ctx.enable_accesskit();
                }
                let frame = |app: &mut App, events| {
                    let mut input = screen_input(screen);
                    input.events = events;
                    let mut frame = eframe::Frame::_new_kittest();
                    let start = Instant::now();
                    eframe::App::raw_input_hook(app, &ctx, &mut input);
                    let mut out = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
                    out.textures_delta.clear();
                    let elapsed = start.elapsed();
                    assert!(app.renders.in_flight().is_none());
                    assert_eq!(out.platform_output.accesskit_update.is_some(), accessible);
                    elapsed
                };
                for _ in 0..3 {
                    frame(&mut app, Vec::new());
                }
                app.panels[0].replace(text.clone());
                app.focus_panel = Some(0);
                let first = frame(&mut app, Vec::new());
                let mut steady = Vec::new();
                let mut edits = Vec::new();
                for pass in 0..8 {
                    let idle = frame(&mut app, Vec::new());
                    let edit = frame(&mut app, vec![egui::Event::Text("x".into())]);
                    assert_eq!(app.panels[0].text.len(), text.len() + pass + 1);
                    if pass > 0 {
                        steady.push(idle);
                        edits.push(edit);
                    }
                }
                steady.sort_unstable();
                edits.sort_unstable();
                eprintln!(
                    "{kb} KB, single line {single_line}, AccessKit {accessible}, first {first:?}, \
                     median idle {:?}, median edit {:?}",
                    steady[steady.len() / 2], edits[edits.len() / 2],
                );
            }
        }
    }
}

/// A measurement, not a regression test: what the first frame of a large
/// diff costs the UI thread, what it leaves resident, and what every later
/// frame costs. The numbers in `docs/research.md` come from
/// `DELGUI_MEASURE_KB=4000 cargo test --release -p delgui large_diff_frame_cost -- --ignored --nocapture`,
/// with `DELGUI_MEASURE_MERGE=1` for a result being built.
///
/// One size per process: the allocator keeps what an earlier size freed
/// resident, so a second size measured in the same process reads low.
#[test]
#[ignore = "a measurement; run by hand in release"]
fn large_diff_frame_cost() {
    let kilobytes = std::env::var("DELGUI_MEASURE_KB")
        .ok()
        .and_then(|kb| kb.parse::<usize>().ok())
        .unwrap_or(1000);
    let merging = std::env::var_os("DELGUI_MEASURE_MERGE").is_some();
    let delta = Delta::discover().expect("this measurement requires `delta` on PATH");
    let mut app = test_app_with_launch(delta, Settings::default(), Launch::default());
    app.preferences.settings.inherit_gitconfig = false;
    let (left, right) = repeated_example_pair(kilobytes * 1000);
    app.panels[0].text = left;
    app.panels[1].text = right;
    app.panels[0].edited = true;
    app.panels[1].edited = true;
    app.columns = 160;
    if merging {
        app.start_result(Some(0));
    }
    let opts = app.effective_options();
    let (l, r) = (
        app.panels[app.reference].snapshot(),
        app.panels[app.shown].snapshot(),
    );
    let cached =
        render_job(&app.delta, &l, &r, &opts, app.current_key(), merging, &Cancel::default())
            .expect("render");
    let (rows, hunks) = (cached.lines.len(), cached.hunks.len());
    assert_eq!(cached.problem, None);
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.preferences.settings.mono_pt);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    let frame = |app: &mut App| {
        let started = Instant::now();
        let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
        output.textures_delta.clear();
        started.elapsed()
    };
    // Fonts and the atlas are warmed on an empty diff, so the first
    // measured frame is only the diff's own cost.
    frame(&mut app);
    app.renders.cache.insert(app.shown, cached);
    let before = resident_mb();
    let first = frame(&mut app);
    let after_first = resident_mb();
    let shaped_first = app.prepared.as_ref().map_or(0, |p| p.layout.shaped_rows());
    let mut steady = std::time::Duration::ZERO;
    for _ in 0..10 {
        steady += frame(&mut app);
    }
    let end = app.prepared.as_ref().map_or(0.0, |p| p.layout.height());
    app.navigation.restore_offset = Some(end);
    let mut scrolled = std::time::Duration::ZERO;
    for _ in 0..3 {
        scrolled = scrolled.max(frame(&mut app));
    }
    let at_end = resident_mb();
    let shaped_end = app.prepared.as_ref().map_or(0, |p| p.layout.shaped_rows());
    eprintln!(
        "{kilobytes} KB a side{}, {rows} rows, {hunks} differences: first frame {:.1} ms \
         (+{:.0} MB resident, {shaped_first} rows shaped), later frames {:.2} ms, jump to \
         the end {:.1} ms (scrolled to {:.0} of {end:.0} px, {shaped_end} rows shaped, \
         +{:.0} MB resident in all)",
        if merging { ", building a result" } else { "" },
        first.as_secs_f64() * 1e3,
        after_first - before,
        steady.as_secs_f64() * 1e3 / 10.0,
        scrolled.as_secs_f64() * 1e3,
        app.navigation.diff_offset,
        at_end - before,
    );
}
