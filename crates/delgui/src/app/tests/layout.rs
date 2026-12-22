use super::*;

/// Test against actual `TextEdit` galleys, including physical-pixel rounding.
#[test]
fn an_editor_viewport_ends_on_a_row_boundary() {
    for size in [10.0, 12.5, 16.0, 24.0] {
        for scale in [1.0, 1.5, 2.0] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(scale);
            ctx.set_fonts(crate::fonts::test_definitions());
            crate::theme::install(&ctx, 13.0, size);
            let mut text = "a row\n".repeat(40);
            let mut output = ctx.run_ui(Default::default(), |ui| {
                ui.set_max_height(203.0);
                let height = whole_rows(ui, EDITOR_PAD);
                let edit = egui::TextEdit::multiline(&mut text)
                    .font(TextStyle::Monospace).show(ui);
                let row = edit.galley.rows[1].pos.y - edit.galley.rows[0].pos.y;
                let rows = (height - EDITOR_PAD) / row;
                assert!((rows - rows.round()).abs() < 0.001,
                    "{size} pt at {scale}x: {height} clips row {rows} (pitch {row})");
            });
            output.textures_delta.clear();
        }
    }
}

#[test]
fn compact_source_cards_share_a_top_and_fit_their_row() {
    for (ui_pt, mono_pt) in [(13.0, 12.5), (20.0, 24.0)] {
        let mut app = test_app();
        for (i, panel) in app.panels.iter_mut().enumerate() {
            panel.text = "line of content\n".repeat(40);
            panel.path = Some(PathBuf::from(format!("input-{i}.rs")));
            panel.resniff();
        }
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, ui_pt, mono_pt);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(720.0, 480.0));
        let mut bounds = egui::Rect::NOTHING;
        let mut output = ctx.run_ui(screen_input(screen), |ui| {
            ui.set_max_height(106.0);
            bounds = ui.available_rect_before_wrap();
            app.panel_row(ui, &ctx);
        });
        output.textures_delta.clear();
        let [a, b] = app.panel_rects.as_slice() else { panic!("two cards") };
        assert!((a.top() - b.top()).abs() < 0.1, "cards are staggered: {a:?}, {b:?}");
        assert!(a.bottom() <= bounds.bottom() + 0.1, "first card clips: {a:?}, {bounds:?}");
        assert!(b.bottom() <= bounds.bottom() + 0.1, "second card clips: {b:?}, {bounds:?}");
    }
}

#[test]
fn panel_width_policy_scrolls_instead_of_crushing_dense_rows() {
    assert_eq!(panel_card_width(600.0, 2), 296.0);
    assert_eq!(panel_card_width(600.0, 6), 280.0);
    assert!(panel_card_width(1_440.0, 2) > 600.0);
}

#[test]
fn a_newly_added_panel_scrolls_into_the_minimum_width_viewport() {
    let mut app = test_app();
    while app.panels.len() < MAX_PANELS {
        app.add_panel();
    }
    let added = MAX_PANELS - 1;
    assert_eq!(app.focus_panel, Some(added));
    assert_eq!(app.reveal_panel, Some(added));

    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, 20.0, 24.0);
    ctx.enable_accesskit();
    let screen =
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(720.0, 480.0));
    let mut last_update = None;
    // `scroll_to_me` is resolved when the ScrollArea ends and its offset is
    // visible on the following pass. A third pass proves the landed state is
    // stable rather than only protected by egui's newly-focused grace pass.
    for _ in 0..3 {
        let mut output = ctx.run_ui(screen_input(screen), |ui| app.panel_row(ui, &ctx));
        last_update = output.platform_output.accesskit_update.take();
        output.textures_delta.clear();
    }

    assert_eq!(ctx.memory(|memory| memory.focused()), Some(app.panels[added].editor_id()));
    assert!(app.reveal_panel.is_none());
    let card = app.panel_rects[added];
    assert!(
        card.left() >= screen.left() && card.right() <= screen.right(),
        "new Panel F card {card:?} stayed outside the 720-point viewport {screen:?}",
    );
    let update = last_update.expect("AccessKit tree update");
    let editor = update
        .nodes
        .iter()
        .find(|(_, node)| {
            node.label()
                .is_some_and(|label| label.starts_with("Panel F editor"))
        })
        .and_then(|(_, node)| node.bounds())
        .expect("bounded Panel F editor");
    assert!(
        editor.x0 >= f64::from(screen.left()) && editor.x1 <= f64::from(screen.right()),
        "focused Panel F editor {editor:?} stayed outside the 720-point viewport",
    );
}

#[test]
fn a_long_panel_name_leaves_every_header_item_inside_the_card() {
    let mut app = test_app();
    let long_name = format!("{}-implementation.rs", "very-long-component-name".repeat(8));
    let path = PathBuf::from("/tmp").join(&long_name);
    let panel = &mut app.panels[0];
    panel.path = Some(path);
    panel.text = "fn main() {}\n".into();
    panel.edited = true;
    panel.language = Some("rs".into());
    panel.resniff();

    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, 12.5);
    ctx.enable_accesskit();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::Vec2::new(600.0, 360.0),
        )),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.panel_row(ui, &ctx));
    let update = output
        .platform_output
        .accesskit_update
        .take()
        .expect("AccessKit tree update");
    output.textures_delta.clear();
    let card = app.panel_rects[0];
    assert!(card.is_positive(), "the first panel card was not laid out");

    let bounds = |text: &str| {
        update
            .nodes
            .iter()
            .find_map(|(_, node)| {
                (node.role() != egui::accesskit::Role::TextRun
                    && (node.label() == Some(text) || node.value() == Some(text)))
                .then(|| node.bounds())
                .flatten()
            })
            .unwrap_or_else(|| {
                let available = update
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| node.label().or(node.value()))
                    .collect::<Vec<_>>();
                panic!("no bounded header node saying {text:?}; available: {available:?}")
            })
    };
    let metadata = [
        "BASELINE",
        "EDITED",
        "1 line",
        "Panel A language: rs",
        "Panel A options",
    ];
    for text in metadata {
        let item = bounds(text);
        assert!(
            item.x0 + 0.5 >= f64::from(card.left()) && item.x1 <= f64::from(card.right()) + 0.5,
            "{text:?} at {}..{} escaped card {}..{}",
            item.x0,
            item.x1,
            card.left(),
            card.right(),
        );
    }
    let name = bounds(&long_name);
    let baseline = bounds("BASELINE");
    assert!(
        name.x0 + 0.5 >= f64::from(card.left()) && name.x1 <= baseline.x0 + 0.5,
        "name {}..{} did not truncate before baseline {}..{}",
        name.x0,
        name.x1,
        baseline.x0,
        baseline.x1,
    );
}

#[test]
fn panel_header_distinguishes_active_paused_and_failed_follow() {
    for (watch, edited, unreadable, label) in [
        (false, false, false, None),
        (true, false, false, Some("FOLLOWING")),
        (true, true, false, Some("FOLLOW PAUSED")),
        (true, false, true, Some("RELOAD FAILED")),
    ] {
        let mut app = test_app();
        app.panels[1] = file_panel("saved text");
        app.panels[1].watch = watch;
        app.panels[1].edited = edited;
        app.panels[1].disk_stale = unreadable.then(|| "Could not read it.".into());
        let (ctx, screen) = modal_test_context();
        let mut output = ctx.run_ui(screen_input(screen), |ui| app.panel_row(ui, &ctx));
        output.textures_delta.clear();
        let update = output.platform_output.accesskit_update.unwrap();
        for state in ["FOLLOWING", "FOLLOW PAUSED", "RELOAD FAILED"] {
            let visible = update.nodes.iter().any(|(_, node)| {
                node.label() == Some(state) || node.value() == Some(state)
            });
            assert_eq!(visible, label == Some(state), "expected {label:?}, checking {state}");
        }
    }
}

#[test]
fn combine_stays_reachable_for_an_empty_pair() {
    let mut app = test_app();
    app.add_panel();
    app.panels[2].text = "seed from panel C\n".into();
    app.panels[2].resniff();
    assert!(app.panels[app.reference].text.is_empty());
    assert!(app.panels[app.shown].text.is_empty());
    assert_eq!(app.result_seed_indices().collect::<Vec<_>>(), vec![2]);

    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, 12.5);
    ctx.enable_accesskit();
    let mut output = ctx.run_ui(Default::default(), |ui| app.pair_strip(ui, &ctx));
    let update = output
        .platform_output
        .accesskit_update
        .take()
        .expect("AccessKit tree update");
    output.textures_delta.clear();
    let combine = update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Combine…"))
        .expect("the Combine menu button");
    assert!(
        !combine.1.is_disabled(),
        "Start empty and panel C were hidden behind a disabled menu"
    );
    assert!(
        update.nodes.iter().any(|(_, node)| {
            node.role() == egui::accesskit::Role::TabList
                && node.label() == Some("Comparison candidates")
        }),
        "the candidate selector has no tab-list semantics",
    );
    assert_eq!(
        update
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == egui::accesskit::Role::Tab)
            .count(),
        2,
        "every non-baseline candidate should be an accessible tab",
    );
    let tabs = update
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == egui::accesskit::Role::Tab)
        .map(|(_, node)| node)
        .collect::<Vec<_>>();
    assert!(
        tabs.iter().all(|node| node.is_selected().is_some()),
        "every accessible tab must publish selected or not-selected state",
    );
    assert_eq!(
        tabs.iter()
            .filter(|node| node.is_selected() == Some(true))
            .count(),
        1,
        "exactly one comparison candidate is selected",
    );
    assert!(
        tabs.iter().all(|node| node.toggled().is_none()),
        "Tab nodes must not retain Button::selectable's toggled state",
    );

    app.start_result(None);
    let result = app.result_panel().expect("Start empty created a result");
    assert!(app.panels[result].text.is_empty());
    app.start_result(Some(2));
    assert_eq!(app.panels[result].text, "seed from panel C\n");
}

#[test]
fn candidate_arrows_move_exactly_once_and_wrap() {
    fn pass(
        app: &mut App,
        ctx: &egui::Context,
        input: egui::RawInput,
    ) -> egui::accesskit::TreeUpdate {
        let mut output = ctx.run_ui(input, |ui| app.pair_strip(ui, ctx));
        let update = output
            .platform_output
            .accesskit_update
            .take()
            .expect("AccessKit tree update");
        output.textures_delta.clear();
        update
    }

    let mut app = test_app();
    while app.panels.len() < 5 {
        app.add_panel();
    }
    for (i, panel) in app.panels.iter_mut().enumerate() {
        panel.text = format!("panel {i}\n");
        panel.resniff();
    }
    app.reference = 0;
    app.shown = 1;

    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, 20.0, 24.0);
    ctx.enable_accesskit();
    let screen =
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(720.0, 480.0));
    let initial = pass(&mut app, &ctx, screen_input(screen));
    let tab = |prefix: &str| {
        initial
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == egui::accesskit::Role::Tab
                    && node
                        .label()
                        .is_some_and(|label| label.starts_with(prefix))
            })
            .map(|(id, _)| *id)
            .unwrap_or_else(|| panic!("candidate tab {prefix}"))
    };
    let first = tab("B ·");
    let second = tab("C ·");
    let last = tab("E ·");

    let focus = |target| {
        let mut input = screen_input(screen);
        input
            .events
            .push(egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Focus,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: target,
                    data: None,
                },
            ));
        input
    };
    assert_eq!(pass(&mut app, &ctx, focus(first)).focus, first);

    let arrow_right = || {
        let mut input = screen_input(screen);
        input.events.push(egui::Event::Key {
            key: Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        input
    };
    let moved = pass(&mut app, &ctx, arrow_right());
    assert_eq!(app.shown, 2, "one Right arrow selects the next candidate");
    assert_eq!(moved.focus, second, "focus must not skip a second tab");

    assert_eq!(pass(&mut app, &ctx, focus(last)).focus, last);
    let wrapped = pass(&mut app, &ctx, arrow_right());
    assert_eq!(app.shown, 1, "Right from the last candidate wraps first");
    assert_eq!(wrapped.focus, first);
}

#[test]
fn a_two_panel_pair_consumes_an_unneeded_reveal_request() {
    let mut app = test_app();
    app.reveal_pair = Some(app.shown);
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, 12.5);
    let mut output = ctx.run_ui(Default::default(), |ui| app.pair_strip(ui, &ctx));
    output.textures_delta.clear();
    assert!(app.reveal_pair.is_none());
}

#[test]
fn compact_windows_keep_source_and_result_editors_visible() {
    assert_eq!(source_panel_sizes(600.0), (130.0, 96.0, 130.0));
    assert_eq!(
        source_panel_sizes(900.0),
        (270.0, 160.0, f32::INFINITY)
    );
    assert_eq!(
        effective_result_placement(700.0, ResultPlacement::Right),
        ResultPlacement::Bottom
    );
    assert_eq!(
        effective_result_placement(1_200.0, ResultPlacement::Right),
        ResultPlacement::Right
    );
    // Both of these are given the space *left* at their call site, not the
    // window height -- 504 under the pair strip on a default 860 window.
    assert_eq!(
        result_panel_sizes(280.0, ResultPlacement::Bottom),
        (128.0, 128.0, 152.0)
    );
    let (default, min, max) = result_panel_sizes(504.0, ResultPlacement::Bottom);
    assert!((default - 226.8).abs() < 0.01, "{default}");
    assert_eq!(min, 150.0);
    assert_eq!(max, 376.0);
}

#[test]
fn compact_maximum_font_result_keeps_actions_and_one_editor_row_visible() {
    let mut app = test_app();
    app.panels[0].text = "result\n".into();
    app.panels[1].text = "candidate\n".into();
    app.start_result(Some(0));

    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, 20.0, 24.0);
    ctx.enable_accesskit();
    // A 128-point outer bottom panel leaves 104 points after its symmetric
    // 12-point frame margins. This is the exact compact floor.
    let screen = egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::Vec2::new(696.0, MIN_RESULT_OUTER_HEIGHT - 24.0),
    );
    let mut output = ctx.run_ui(screen_input(screen), |ui| app.result_band(ui, &ctx));
    let update = output
        .platform_output
        .accesskit_update
        .take()
        .expect("AccessKit tree update");
    output.textures_delta.clear();

    for name in ["Save", "Result status and destination"] {
        let node = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|label| label == name || label.starts_with(name))
            })
            .unwrap_or_else(|| panic!("visible {name}"));
        let bounds = node.1.bounds().unwrap_or_else(|| panic!("{name} bounds"));
        assert_inside_screen(screen, bounds, name);
        assert!(bounds.y1 > bounds.y0, "{name} has no visible height");
    }
    let editor = update
        .nodes
        .iter()
        .find(|(_, node)| {
            node.label()
                .is_some_and(|label| label.starts_with("Result editor"))
        })
        .expect("visible Result editor")
        .1
        .bounds()
        .expect("Result editor bounds");
    // TextEdit advertises its full six-row content rectangle inside a
    // scroll viewport. Only the intersection must be on-screen, and it
    // must contain at least one complete maximum-scale row.
    let visible_height = editor.y1.min(f64::from(screen.bottom()))
        - editor.y0.max(f64::from(screen.top()));
    assert!(visible_height >= 32.0, "only {visible_height} pt of the result editor is visible");
}

/// The regression the shares replaced: both defaults used to be constants,
/// so every pixel a taller window added went to the diff. At 1130 that left
/// the panels showing seven lines of a thirteen-line file above 230 of empty
/// card, and the result band -- the buffer actually being authored -- at
/// four or five visible lines whatever the screen.
#[test]
fn a_taller_window_gives_the_editors_more_room() {
    let panels = |h: f32| source_panel_sizes(h).0;
    let result = |h: f32| result_panel_sizes(h, ResultPlacement::Bottom).0;
    assert!(panels(1_300.0) > panels(900.0));
    assert!(result(1_300.0) > result(900.0));
    // Bounded at both ends: never below what the old constants gave, and
    // never so far that the diff becomes the smaller half of the window.
    assert_eq!(panels(700.0), 260.0);
    assert_eq!(panels(5_000.0), 420.0);
    assert_eq!(result(700.0), 315.0);
    assert_eq!(result(5_000.0), 520.0);
    // The floor is the old compact size, and the minimum never exceeds the
    // default: a band that cannot be shrunk to fit is how a short window
    // loses the diff entirely.
    let (default, min, max) = result_panel_sizes(200.0, ResultPlacement::Bottom);
    assert_eq!((default, min, max), (128.0, 128.0, 128.0));
    // A side placement is not a share: it already shows the whole result,
    // and its width comes straight out of the column count delta lays the
    // diff out against.
    assert_eq!(
        result_panel_sizes(5_000.0, ResultPlacement::Right),
        (440.0, 260.0, f32::INFINITY)
    );
}
