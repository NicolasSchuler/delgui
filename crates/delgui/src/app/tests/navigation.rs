use super::*;

#[test]
fn navigation_clamps_a_cursor_left_over_from_a_longer_render() {
    assert_eq!(moved_cursor(99, 2, -1), 0);
    assert_eq!(moved_cursor(99, 2, 1), 0);
}

#[test]
fn clipboard_diff_labels_the_pair_and_preserves_the_filtered_signed_hunks() {
    let mut app = test_app();
    let delta = Delta::discover().expect("the test suite needs delta");
    app.preferences.settings.inherit_gitconfig = false;
    app.preferences.settings.context = Context::Tight;
    app.preferences.settings.whitespace = Whitespace::All;
    app.reference = 1;
    app.shown = 0;
    app.panels[1].text = "x = 1\nunchanged\nMeet Tuesday".into();
    app.panels[0].text = "x=1\nunchanged\nMeet Thursday".into();
    render_test_pair(&mut app, &delta);
    let text = app.clipboard_diff().unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 7);
    assert_eq!(lines[0], "--- B (baseline) · Pasted text");
    assert_eq!(lines[1], "+++ A (candidate) · Pasted text");
    assert!(lines[2].starts_with("@@ -3 +3 @@"));
    assert_eq!(lines[3], "-Meet Tuesday");
    assert_eq!(lines[5], "+Meet Thursday");
    // Git localizes the explanation after the missing-final-newline marker.
    assert!(lines[4].starts_with("\\ ") && lines[6] == lines[4]);
    app.touch_edit(0);
    assert_eq!(app.clipboard_diff(), None);
}

/// The signs are part of delta's rows there. What is found, copied and counted
/// is still the text of the panels.
#[test]
fn signs_in_front_of_the_lines_change_neither_find_nor_copy_nor_navigation() {
    let delta = Delta::discover().expect("the test suite needs delta");
    let mut app = test_app();
    app.preferences.settings.inherit_gitconfig = false;
    app.preferences.settings.side_by_side = false;
    app.preferences.settings.context = Context::Tight;
    app.panels[0].text = "one\nkeep\ntwo\n".into();
    app.panels[1].text = "ONE\nkeep\nTWO\n".into();
    app.show_find = true;
    app.find_query = "TWO".into();
    let ctx = diff_test_context(&app);
    find_test_pass(&mut app, &ctx, Vec::new()); // settles the column count
    let mut seen = Vec::new();
    for line_numbers in [true, false] {
        app.preferences.settings.line_numbers = line_numbers;
        render_test_pair(&mut app, &delta);
        find_test_pass(&mut app, &ctx, Vec::new());
        let cached = app.shown_diff().unwrap();
        assert_eq!(cached.problem, None);
        let rows = cached.lines.iter().map(|line| line.plain_text().trim_end().to_owned()).collect::<Vec<_>>();
        let hunks = cached.hunks.iter().map(|(_, span)| rows[span.clone()].to_vec()).collect::<Vec<_>>();
        if !line_numbers {
            assert_eq!(hunks, [["-one", "+ONE"], ["-two", "+TWO"]]);
        }
        seen.push((
            hunks.len(), app.find_matches.as_ref().unwrap().places.clone(), app.clipboard_diff().expect("a current diff"),
        ));
    }
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[0].1.len(), 1, "Find has to see the candidate's line once");
}

#[test]
fn find_can_expand_a_miss_to_whole_file_without_retyping() {
    let mut app = test_app();
    app.preferences.settings.inherit_gitconfig = false;
    app.preferences.settings.side_by_side = true;
    app.preferences.settings.context = Context::Tight;
    app.panels[0].text = "retry_delay=20\nretry_limit=3\n".into();
    app.panels[1].text = "retry_delay=20\nretry_limit=5\n".into();
    app.show_find = true;
    app.find_query = "retry_delay".into();
    let ctx = diff_test_context(&app);
    ctx.enable_accesskit();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 480.0));
    let pass = |app: &mut App, input| {
        let mut output = ctx.run_ui(input, |ui| app.diff_area(ui, &ctx, 8.0));
        output.textures_delta.clear();
        output.platform_output.accesskit_update.unwrap()
    };
    pass(&mut app, screen_input(screen)); // establish the viewport's render width
    let delta = Delta::discover().expect("the test suite needs delta");
    render_test_pair(&mut app, &delta);
    let tree = pass(&mut app, screen_input(screen));
    assert!(tree.nodes.iter().any(|(_, n)| n.label() == Some("No matches in differences only")));
    let button = tree.nodes.iter().find(|(_, n)| n.label() == Some("Search whole file")).unwrap().0;
    let mut input = screen_input(screen);
    input.events.push(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click, target_tree: egui::accesskit::TreeId::ROOT,
        target_node: button, data: None,
    }));
    pass(&mut app, input);
    assert!(app.renders.requested);
    assert_eq!(app.preferences.settings.context, Context::Whole);
    let waiting = pass(&mut app, screen_input(screen));
    assert!(waiting.nodes.iter().any(|(_, n)| n.label() == Some("No matches in differences only")));
    render_test_pair(&mut app, &delta);
    let whole = pass(&mut app, screen_input(screen));
    assert_eq!(app.find_query, "retry_delay");
    assert!(whole.nodes.iter().any(|(_, n)| n.label() == Some("1 of 2 · whole file")));

    // The stored Whole file preference cannot expand a take's zero-context diff.
    app.panels[app.reference].result = true;
    app.result.building = true;
    render_test_pair(&mut app, &delta);
    let merge = pass(&mut app, screen_input(screen));
    assert!(merge.nodes.iter().any(|(_, n)| n.label() == Some("No matches in differences only")));
    assert!(!merge.nodes.iter().any(|(_, n)| n.label() == Some("Search whole file")));
}

#[test]
fn refining_find_targets_the_current_query_and_keeps_navigation_working() {
    let mut app = test_app();
    let text = (0..160)
        .map(|i| match i {
            0 => "a\n".to_string(),
            80 | 120 => "ab\n".to_string(),
            _ => format!("row {i}\n"),
        })
        .collect::<String>();
    ask_for_the_pair(&mut app);
    app.renders.cache.insert(app.shown, Cached {
        patch: Box::default(),
        key: app.current_key(),
        lines: ansi::parse(text.as_bytes()).into(),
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
    app.show_find = true;
    app.find_query = "a".into();
    app.focus_find = true;
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.preferences.settings.mono_pt);
    for _ in 0..3 {
        find_test_pass(&mut app, &ctx, Vec::new());
    }

    // Exercise TextEdit's mutation in the same frame as searching. Setting
    // find_query before the frame would miss the original ordering defect.
    // The arrow first: opening the bar selects the query, and refining it
    // starts by putting the caret at its end.
    find_test_pass(&mut app, &ctx, vec![
        egui::Event::Key {
            key: Key::ArrowRight, physical_key: None, pressed: true, repeat: false,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::Text("b".into()),
    ]);
    assert_eq!(app.find_query, "ab");
    let row_height = app.preferences.settings.mono_pt * 1.36;
    // Three rows of what comes before stay in view above the match.
    assert_eq!(app.navigation.restore_offset, None);
    assert_eq!(app.navigation.diff_offset, 77.0 * row_height);

    app.navigation.pending_find_move = -1;
    find_test_pass(&mut app, &ctx, Vec::new());
    assert_eq!(app.navigation.find_cursor, 1);
    assert_eq!(app.navigation.restore_offset, None);
    assert_eq!(app.navigation.diff_offset, 117.0 * row_height);
    app.navigation.pending_find_move = 1;
    find_test_pass(&mut app, &ctx, Vec::new());
    assert_eq!(app.navigation.find_cursor, 0);
    assert_eq!(app.navigation.restore_offset, None);
    assert_eq!(app.navigation.diff_offset, 77.0 * row_height);
}

#[test]
fn find_reuses_matches_until_the_layout_or_query_changes() {
    let mut app = test_app();
    app.show_find = true;
    app.find_query = "target".into();
    let key = app.current_key();
    ask_for_the_pair(&mut app);
    app.renders.cache.insert(app.shown, Cached {
        patch: Box::default(),
        key, lines: ansi::parse(b"target\nother\ntarget\n").into(),
        columns: app.columns, options: Options::default(), hunks: Vec::new(), problem: None, warnings: Vec::new(), changes: 0, effects: None, fit: Default::default(),
        took: Duration::ZERO,
    });
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.preferences.settings.mono_pt);
    find_test_pass(&mut app, &ctx, Vec::new());
    let places = |app: &App| app.find_matches.as_ref().unwrap().places.as_ptr_range();
    let first = places(&app);
    assert_eq!(app.find_matches.as_ref().unwrap().places.len(), 2);
    find_test_pass(&mut app, &ctx, Vec::new());
    assert_eq!(places(&app), first);
    app.find_query = "other".into();
    find_test_pass(&mut app, &ctx, Vec::new());
    assert_eq!(app.find_matches.as_ref().unwrap().places.len(), 1);
    app.renders.cache.remove(&app.shown);
    find_test_pass(&mut app, &ctx, Vec::new());
    assert!(app.find_matches.is_none());
}

#[test]
fn find_feedback_is_a_polite_accessibility_status() {
    let mut app = test_app();
    app.show_find = true;
    app.find_query = "absent".into();
    ask_for_the_pair(&mut app);
    app.renders.cache.insert(app.shown, Cached {
        patch: Box::default(),
        key: app.current_key(), lines: ansi::parse(b"present\n").into(),
        columns: app.columns, options: Options::default(), hunks: Vec::new(), problem: None, warnings: Vec::new(), changes: 0, effects: None, fit: Default::default(),
        took: Duration::ZERO,
    });
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.preferences.settings.mono_pt);
    ctx.enable_accesskit();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
    let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
    let update = output.platform_output.accesskit_update.take().unwrap();
    output.textures_delta.clear();
    assert!(update.nodes.iter().any(|(_, node)| {
        node.role() == egui::accesskit::Role::Status
            && node.label() == Some("No matches in shown context")
            && node.live() == Some(egui::accesskit::Live::Polite)
    }));
}

#[test]
fn find_in_a_result_uses_the_drawn_body_after_hunk_controls() {
    for (ui_pt, mono_pt) in [(13.0, 12.5), (20.0, 24.0)] {
        let hunks = (0..60)
            .map(|i| (hunk(i..i + 1, i..i + 1), 2 * i..2 * i + 2))
            .collect();
        let mut app = merging_app("base\n", "candidate\n", hunks);
        app.preferences.settings.mono_pt = mono_pt;
        let text = (0..60)
            .map(|i| {
                if i == 40 {
                    "-TARGET\n+new\n".to_string()
                } else {
                    format!("-old {i}\n+new {i}\n")
                }
            })
            .collect::<String>();
        app.renders.cache.get_mut(&1).unwrap().lines = ansi::parse(text.as_bytes()).into();
        app.show_find = true;
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, ui_pt, mono_pt);
        for _ in 0..3 {
            find_test_pass(&mut app, &ctx, Vec::new());
        }

        app.find_query = "TARGET".into();
        app.navigation.find_jump = true;
        find_test_pass(&mut app, &ctx, Vec::new());
        let (top, total) = app.hunk_boxes[40];
        let row_height = mono_pt * 1.36;
        let above = (top + total - 2.0 * row_height - app.navigation.diff_offset) / row_height;
        assert_eq!(app.navigation.restore_offset, None);
        assert_eq!(app.navigation.hunk_cursor, 40, "what is found is what the keyboard takes");
        // Three rows, or half of what is left in a view with fewer than seven.
        assert!((2.0..3.1).contains(&above), "{above} rows are in view above the match");
    }
}

/// The first frame of a long diff shapes the rows on screen and a viewport
/// either side -- where it used to shape all of them, 0.9 s and 1.4 GB for
/// 41,200 rows -- and jumping to the end shapes the end and lets the start
/// go, so memory follows the viewport rather than the diff.
#[test]
fn a_long_diff_is_shaped_only_where_it_is_looked_at() {
    let mut app = test_app();
    cache_long_diff(&mut app, 20_000, Vec::new());
    let ctx = diff_test_context(&app);
    find_test_pass(&mut app, &ctx, Vec::new());
    assert_eq!(shaped_chunks(&app), vec![0..192], "one chunk covers a 480 px window");
    assert_eq!(app.prepared.as_ref().unwrap().layout.shapes(), 1);

    app.navigation.restore_offset = Some(app.prepared.as_ref().unwrap().layout.height());
    for _ in 0..3 {
        find_test_pass(&mut app, &ctx, Vec::new());
    }
    let shaped = shaped_chunks(&app);
    assert_eq!(shaped.last().map(|rows| rows.end), Some(20_000), "the end is shaped");
    assert!(!shaped.contains(&(0..192)), "the start was let go: {shaped:?}");
    assert!(
        shaped.iter().map(Range::len).sum::<usize>() <= 2 * 192,
        "{shaped:?} is more than the viewport needs"
    );
}

/// Both jumps are arithmetic on rows that have never been shaped, and the
/// row they land on is shaped by the frame that draws it.
#[test]
fn find_and_next_change_land_on_rows_that_were_never_shaped() {
    let mut app = test_app();
    cache_long_diff(
        &mut app,
        20_000,
        vec![
            (hunk(10..12, 10..12), 10..14),
            (hunk(14_990..14_992, 14_990..14_992), 15_000..15_004),
        ],
    );
    let ctx = diff_test_context(&app);
    let line_height = render::row_height(app.preferences.settings.mono_pt * 1.36, 1.0);
    find_test_pass(&mut app, &ctx, Vec::new());
    assert_eq!(app.hunk_boxes, vec![(10.0 * line_height, 4.0 * line_height), (15_000.0 * line_height, 4.0 * line_height)]);

    app.move_change(1);
    find_test_pass(&mut app, &ctx, Vec::new());
    assert_eq!(app.navigation.hunk_cursor, 1);
    assert_eq!(app.navigation.restore_offset, None);
    assert_eq!(app.navigation.diff_offset, 15_000.0 * line_height);
    assert!(shaped_chunks(&app).contains(&(14_976..15_168)));

    app.show_find = true;
    app.find_query = "row 12345".into();
    app.navigation.find_jump = true;
    find_test_pass(&mut app, &ctx, Vec::new());
    assert_eq!(app.navigation.restore_offset, None);
    assert_eq!(app.navigation.diff_offset, 12_342.0 * line_height);
    assert!(shaped_chunks(&app).contains(&(12_288..12_480)));
}

/// Only the take controls near the viewport are drawn, however many
/// differences there are -- drawing every one every frame is what made
/// merge mode's frame time grow with them -- while the counter, the walk
/// and the hunk geometry still cover every difference.
#[test]
fn merge_mode_draws_only_the_controls_near_the_viewport() {
    let count = 300;
    let mut app = merging_many(count);
    let ctx = diff_test_context(&app);
    ctx.enable_accesskit();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
    let pass = |app: &mut App| {
        let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
        output.textures_delta.clear();
        output.platform_output.accesskit_update.take().expect("AccessKit tree update")
    };
    // The first pass measures a control row; the second is laid out with it.
    pass(&mut app);
    let update = pass(&mut app);
    let drawn = take_controls(&update);
    assert!(
        !drawn.is_empty() && drawn.len() < 30,
        "{} of {count} take controls were drawn",
        drawn.len()
    );
    assert!(update.nodes.iter().any(|(_, node)| {
        node.role() == egui::accesskit::Role::Status
            && node.label().is_some_and(|label| label.starts_with("Difference 1 of 300:"))
    }));

    // Every difference is placed, and the control row each is placed with
    // is the one that was measured.
    let line_height = render::row_height(app.preferences.settings.mono_pt * 1.36, 1.0);
    let gap = app.hunk_control_height.expect("a control row was measured");
    assert_eq!(app.hunk_boxes.len(), count);
    for (n, &(top, height)) in app.hunk_boxes.iter().enumerate() {
        assert!((height - (gap + 2.0 * line_height)).abs() < 0.01);
        assert!((top - n as f32 * height).abs() < 0.5, "hunk {n} is at {top}");
    }

    // Walking to a difference far below brings its control into being.
    let target = 200;
    let location = location(&app.renders.cache[&1].hunks[target].0);
    assert!(!drawn.iter().any(|label| label.contains(&format!("at {location} —"))));
    app.navigation.hunk_cursor = target - 1;
    app.move_change(1);
    let mut update = pass(&mut app);
    for _ in 0..3 {
        update = pass(&mut app);
    }
    assert_eq!(app.navigation.hunk_cursor, target);
    assert!((app.navigation.diff_offset - (app.hunk_boxes[target].0 - 3.0 * line_height)).abs() < 0.5);
    assert!(
        take_controls(&update)
            .iter()
            .any(|label| label.contains(&format!("at {location} —"))),
        "the control for difference {target} is not drawn where Next difference went"
    );
}

/// The geometry a take restores the viewport with is arithmetic, so it
/// exists for a difference whose control is culled -- the usual case, since
/// a take that moves the viewport is one made above it.
#[test]
fn a_take_above_the_viewport_keeps_the_rows_on_screen_in_place() {
    let mut app = merging_many(300);
    let ctx = diff_test_context(&app);
    find_test_pass(&mut app, &ctx, Vec::new());
    app.navigation.restore_offset = Some(app.hunk_boxes[150].0);
    for _ in 0..3 {
        find_test_pass(&mut app, &ctx, Vec::new());
    }
    let offset = app.navigation.diff_offset;
    assert!(offset > 0.0);
    let (top, height) = app.hunk_boxes[100];
    // The synthetic comparison must match the measured window width.
    app.renders.cache.get_mut(&1).unwrap().key = app.current_key();
    app.take_hunk(100, &ctx);
    assert_eq!(app.navigation.pending_offset, Some((offset - height).max(top)));
}

#[test]
fn joined_blocks_label_navigation_honestly_and_offer_differences_only_inline() {
    let mut app = test_app();
    app.panels[0].replace("a\nb\nc\nd\n".into());
    app.panels[1].replace("A\nb\nc\nD\n".into());
    app.preferences.settings.context = Context::Normal;
    let ctx = diff_test_context(&app);
    ctx.enable_accesskit();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 480.0));
    let pass = |app: &mut App, input| {
        let mut output = ctx.run_ui(input, |ui| app.diff_area(ui, &ctx, 8.0));
        output.textures_delta.clear();
        output.platform_output.accesskit_update.unwrap()
    };
    pass(&mut app, screen_input(screen));
    let delta = Delta::discover().expect("the test suite needs delta");
    render_test_pair(&mut app, &delta);
    let tree = pass(&mut app, screen_input(screen));
    let next_block = tree.nodes.iter().find(|(_, n)| n.label() == Some("Next block")).expect("Next block button");
    assert!(next_block.1.is_disabled());
    assert!(
        next_block.1.description().is_some_and(|d| d.contains("Differences only")),
        "disabled block nav publishes AccessKit description: {:?}",
        next_block.1.description(),
    );
    // Navigation chord explains the no-op instead of doing nothing silently.
    assert!(app.why_nothing_happens(Action::NextChange, false).is_some_and(|why| why.contains("one block")));
    let show_tight = tree
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Show differences only"))
        .expect("inline Show differences only action")
        .0;
    let mut input = screen_input(screen);
    input.events.push(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: show_tight,
        data: None,
    }));
    pass(&mut app, input);
    assert_eq!(app.preferences.settings.context, Context::Tight);
    render_test_pair(&mut app, &delta);
    let split = pass(&mut app, screen_input(screen));
    let next_diff = split.nodes.iter().find(|(_, n)| n.label() == Some("Next difference")).expect("Next difference");
    assert!(!next_diff.1.is_disabled());
}

#[test]
fn disabled_find_buttons_identical_status_and_tiny_note_pill_are_accessible() {
    let mut app = test_app();
    app.panels[0].replace("same\n".into());
    app.panels[1].replace("same\n".into());
    app.show_find = true;
    app.find_query = "missing".into();
    let ctx = diff_test_context(&app);
    ctx.enable_accesskit();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 480.0));
    let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
    output.textures_delta.clear();
    let delta = Delta::discover().expect("the test suite needs delta");
    render_test_pair(&mut app, &delta);
    let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.unwrap();
    assert!(
        update.nodes.iter().any(|(_, n)| {
            n.role() == egui::accesskit::Role::Status
                && n.live() == Some(egui::accesskit::Live::Polite)
                && n.label().is_some_and(|l| l.starts_with("No differences."))
        }),
        "identical comparison should emit a polite status announcement"
    );

    // Tiny viewport cannot paint the note pill, yet must still announce `key_note`.
    app.key_note = Some(("Only one difference".into(), app.now));
    let tiny = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 12.0));
    let mut output = ctx.run_ui(screen_input(tiny), |ui| app.diff_area(ui, &ctx, 8.0));
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.unwrap();
    assert!(
        update.nodes.iter().any(|(_, n)| {
            n.role() == egui::accesskit::Role::Status
                && n.live() == Some(egui::accesskit::Live::Polite)
                && n.label() == Some("Only one difference")
        }),
        "key_note should still be announced when the pill cannot fit"
    );
}

#[test]
fn find_disabled_buttons_publish_reason_and_take_shortcut_explains_reveal_and_flashes() {
    let mut app = merging_many(40);
    app.show_find = true;
    app.find_query = "absent".into();
    let ctx = diff_test_context(&app);
    ctx.enable_accesskit();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 480.0));
    let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.unwrap();
    let prev = update.nodes.iter().find(|(_, n)| n.label() == Some("Previous")).expect("Find Previous");
    assert!(prev.1.is_disabled());
    assert_eq!(prev.1.description(), Some("No matches"));

    // Reveal-only Take press on an out-of-view hunk explains why it scrolled instead of taking.
    app.renders.cache.get_mut(&1).unwrap().key = app.current_key();
    app.navigation.hunk_cursor = 35;
    app.navigation.in_view = 0..0;
    app.handle_keys(&ctx, vec![Action::TakeCurrentDifference]);
    assert!(
        app.key_note.as_ref().is_some_and(|(why, _)| why.contains("Scrolled to difference")),
        "reveal-only take press should explain itself: {:?}",
        app.key_note,
    );

    // Taking a hunk flashes a polite confirmation.
    app.take_hunk(0, &ctx);
    assert!(
        app.flash.as_ref().is_some_and(|(text, _)| text == "Took B's version"),
        "take_hunk should set a confirmation flash: {:?}",
        app.flash,
    );
}
