use super::*;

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
    assert_eq!(reading.whitespace, Whitespace::All);
    assert_eq!(reading.context, Context::Whole.lines());
    // Trimmed, because a pattern typed with a stray space is not a pattern
    // for a line that begins with one.
    assert_eq!(reading.ignore_matching.as_deref(), Some("^build"));
    assert!(reading.ignoring().is_some());

    app.panels[0].result = true;
    app.reference = 0;
    app.result.building = true;
    assert!(app.merging());
    let building = app.effective_options();
    assert_eq!(building.whitespace, Whitespace::Exact);
    assert!(!building.ignore_blank_lines);
    assert!(!building.ignore_cr_at_eol);
    assert_eq!(building.ignore_matching, None);
    assert_eq!(building.context, 0, "each change has to be takeable alone");
    assert_eq!(building.ignoring(), None);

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
    assert_eq!(app.effective_options().ignore_matching, None);
    assert_eq!(app.effective_options().ignoring(), None);
}

/// An empty delta render means equality only for the exact revision that
/// produced it. Editing either side must immediately withdraw that claim.
#[test]
fn identical_then_edit_does_not_report_no_differences_from_stale_cache() {
    let mut app = test_app();
    app.panels[0].text = "same\n".into();
    app.panels[1].text = "same\n".into();
    app.compared = true;
    app.renders.cache.insert(
        app.shown,
        Cached {
            patch: Box::default(),
            key: app.current_key(),
            lines: Vec::new().into(),
            columns: app.columns,
            hunks: Vec::new(),
            problem: None,
            warnings: Vec::new(),
            changes: 0,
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
    app.compared = true;
    for (left, right, whitespace, message) in [
        ("", "", Whitespace::Exact, "Both panels are empty"),
        ("same\n", "same\n", Whitespace::Exact, "are identical — 1 line."),
        ("a b\n", "ab\n", Whitespace::All, "ignoring whitespace"),
    ] {
        app.panels[0].replace(left.into());
        app.panels[1].replace(right.into());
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

/// Match the cached comparison width, including the two 12-point gutters.
fn diff_screen(app: &App) -> egui::Rect {
    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(app.columns as f32 * 8.0 + 24.0, 860.0))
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

    assert!(app.error.is_none());
}

#[test]
fn explicit_compare_retries_an_exact_failed_render_once() {
    let ctx = egui::Context::default();
    let mut app = test_app();
    app.panels[0].text = "left\n".into();
    app.panels[1].text = "right\n".into();
    app.compared = true;
    let key = app.current_key();
    app.renders.failed = Some(key.clone());

    app.schedule(&ctx);
    assert!(app.renders.in_flight().is_none(), "automatic retries stay suppressed");
    assert_eq!(app.renders.failed.as_ref(), Some(&key));

    app.compare_now(&ctx);
    assert_eq!(app.renders.in_flight(), Some(&key));
    assert!(app.renders.failed.is_none());
}

/// A render that lands after the panels moved on is about to be replaced,
/// so it must not be laid out first -- that freeze, 0.7 s at 4 MB, landed
/// on every keystroke that outran a render. Nor may its failure reach the
/// banner or `failed`: it is about inputs nobody is looking at, and
/// remembering it must not stop the current panels from rendering.
#[test]
fn a_result_overtaken_by_an_edit_is_dropped_before_it_is_drawn() {
    let ctx = egui::Context::default();
    let mut app = test_app();
    app.panels[0].text = "left\n".into();
    app.panels[1].text = "right\n".into();
    app.compared = true;
    let overtaken = app.current_key();
    app.renders.simulate_running(overtaken.clone(), Duration::ZERO);
    app.panels[1].text = "right, edited\n".into();
    app.touch_edit(1);
    assert!(app.auto_renders(), "a render of the edit follows by itself");

    app.renders.complete(Job::Done(rendered_for(overtaken.clone()), Duration::ZERO));
    app.renders.complete(Job::Failed(overtaken, "delta exited with status 2".into(), Duration::ZERO));
    app.poll();

    assert!(app.renders.in_flight().is_none(), "the slot stayed taken");
    assert!(app.shown_diff().is_none(), "an overtaken result reached the cache");
    assert!(app.error.is_none(), "an overtaken failure reached the banner");
    assert!(app.renders.failed.is_none(), "an overtaken failure was remembered");
    app.schedule(&ctx);
    assert_eq!(app.renders.in_flight(), Some(&app.current_key()), "the edit was not rendered");
}

#[test]
fn queued_completion_cannot_claim_a_replacement_with_the_same_key() {
    let mut app = test_app();
    let key = app.current_key();
    let mut previous = rendered_for(key.clone());
    previous.patch = b"previous".as_slice().into();
    app.renders.cache.insert(app.shown, previous);
    app.error = Some("existing error".into());

    for job in [
        Job::Done(rendered_for(key.clone()), Duration::ZERO),
        Job::Failed(key.clone(), "obsolete failure".into(), Duration::ZERO),
    ] {
        let token = app.renders.simulate_running(key.clone(), Duration::ZERO);
        app.renders.complete_with_token(token.clone(), job);
        token.cancel();
    }
    let replacement = app.renders.simulate_running(key.clone(), Duration::ZERO);
    app.poll();
    assert_eq!(app.renders.in_flight(), Some(&key));
    assert_eq!(&*app.shown_diff().unwrap().patch, b"previous");
    assert_eq!(app.error.as_deref(), Some("existing error"));
    assert!(app.renders.failed.is_none());

    let mut current = rendered_for(key);
    current.patch = b"new".as_slice().into();
    app.renders.complete_with_token(replacement, Job::Done(current, Duration::ZERO));
    app.poll();
    assert!(app.renders.in_flight().is_none());
    assert_eq!(&*app.shown_diff().unwrap().patch, b"new");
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
    app.compared = true;
    let current = app.current_key();
    app.renders.simulate_running(current.clone(), Duration::ZERO);
    app.renders.complete(Job::Failed(current.clone(), "delta exited with status 2".into(), Duration::ZERO));
    app.poll();

    assert_eq!(app.renders.failed.as_ref(), Some(&current));
    assert!(app.renders.failure.is_some());
    app.schedule(&ctx);
    assert!(app.renders.in_flight().is_none(), "a failed render was started again unasked");
}

/// Over the auto-render ceiling nothing replaces an overtaken result until
/// Compare, so it is the newest diff there will be: dropping it would make
/// the Compare that started it look as if it had done nothing. Once a newer
/// render has been asked for, it is overtaken after all.
#[test]
fn an_overtaken_result_is_kept_when_nothing_will_replace_it() {
    let mut app = test_app();
    let line = "a line of text to compare\n";
    app.panels[0].text = line.repeat(AUTO_RENDER_BYTES / (2 * line.len()) + 1);
    app.panels[1].text = format!("{}tail\n", app.panels[0].text);
    app.compared = true;
    assert!(!app.auto_renders());
    let asked_for = app.current_key();
    app.renders.simulate_running(asked_for.clone(), Duration::ZERO);
    app.panels[1].text.push_str("typed\n");
    app.touch_edit(1);
    app.renders.complete(Job::Done(rendered_for(asked_for.clone()), Duration::ZERO));
    app.poll();
    assert_eq!(app.shown_diff().map(|c| &c.key), Some(&asked_for));
    assert!(!app.is_fresh(), "and it is still marked out of date");

    let typed = app.current_key();
    app.panels[1].text.push_str("more\n");
    app.touch_edit(1);
    app.renders.requested = true;
    app.renders.complete(Job::Done(rendered_for(typed), Duration::ZERO));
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
    app.compared = true;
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

#[test]
fn auto_render_waits_for_both_debounces_and_respects_the_size_limit() {
    let small = AUTO_RENDER_BYTES - 1;
    let large = AUTO_RENDER_BYTES + 1;

    assert!(
        !should_auto_render(true, false, small),
        "typing had not settled"
    );
    assert!(
        !should_auto_render(false, true, small),
        "resizing had not settled"
    );
    assert!(
        should_auto_render(true, true, small),
        "a settled small edit should render"
    );
    assert!(
        !should_auto_render(true, true, large),
        "large inputs require Compare"
    );
}

/// A gitconfig `syntax-theme` delta does not know drew the diff in delta's
/// default theme -- a dark one, in a light window -- with no word about it:
/// delta exits 0 and the only trace is a line on its stderr.
#[test]
fn a_warning_from_a_successful_render_is_shown_once() {
    let delta = Delta::discover().expect("these tests require `delta` on PATH");
    let mut app = test_app();
    app.preferences.settings.inherit_gitconfig = false;
    app.preferences.settings.syntax_theme = Some("no-such-theme".into());
    app.panels[0].text = "let greeting = \"hi\";\n".into();
    app.panels[1].text = "let greeting = \"hello\";\n".into();
    app.compared = true;
    let render = |app: &App| render_job(
        &delta, &app.panels[0].snapshot(), &app.panels[1].snapshot(),
        &app.effective_options(), app.current_key(), false, &Cancel::default(),
    ).expect("delta succeeds and falls back to its default theme");

    let cached = render(&app);
    assert!(
        cached.warnings.iter().any(|w| w.contains("no-such-theme")),
        "delta's stderr was dropped: {:?}", cached.warnings,
    );
    assert!(!render::is_empty(&cached.lines), "the diff is still drawn");
    app.renders.complete(Job::Done(cached, Duration::ZERO));
    app.poll();
    let notice = app.notice.take().expect("a notice");
    assert!(notice.starts_with("delta rendered this with a warning: "), "{notice}");
    assert!(notice.contains("no-such-theme"), "{notice}");

    // Dismissed, and the next render -- the next keystroke -- says it again.
    app.panels[1].text.push_str("// more\n");
    app.touch_edit(1);
    let cached = render(&app);
    assert!(!cached.warnings.is_empty());
    app.renders.complete(Job::Done(cached, Duration::ZERO));
    app.poll();
    assert_eq!(app.notice, None, "a dismissed warning came straight back");
}

/// Replacing the font set discards the glyph atlas one pass later. Rows
/// shaped before then point into the old one -- changing only the interface
/// font turned the diff into wrong glyphs -- and a probe taken before then
/// measures the outgoing font, so the warning ran one change behind.
#[test]
fn replaced_fonts_drop_shaped_rows_and_measurements_once_they_are_live() {
    let mut app = test_app();
    cache_long_diff(&mut app, 40, Vec::new());
    app.compared = true;
    let ctx = diff_test_context(&app);
    ctx.enable_accesskit();
    for _ in 0..3 {
        app_ui_test_pass(&mut app, &ctx, Vec::new());
    }
    assert!(!shaped_chunks(&app).is_empty());
    // Two things only a rebuilt layout and a fresh measurement replace.
    let stale = Probe { space: -1.0, fixed_pitch: false, cjk_ratio: None };
    app.probe = Some(stale);
    app.find_matches = Some(("marks the layout".into(), Vec::new()));

    app.installed.0 = Some(Face {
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
    app.renders.cache.insert(app.shown, Cached {
        patch: Box::default(),
        key: app.current_key(),
        lines: ansi::parse(b"region=ap-south\nstatus=retry\n").into(),
        columns: app.columns,
        hunks: Vec::new(),
        problem: None,
        warnings: Vec::new(),
        changes: 0,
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
    app.compared = true;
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
