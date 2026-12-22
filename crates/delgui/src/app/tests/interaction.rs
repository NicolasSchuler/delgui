use super::*;

#[test]
fn toolbar_controls_share_a_center_at_normal_and_large_font_sizes() {
    for width in [1_240.0, 720.0] {
        for ui_pt in [13.0, 20.0] {
            for state in ["empty", "ready", "rendering"] {
                let mut app = test_app();
                if state != "empty" {
                    app.panels[0].text = "left".into();
                    app.panels[1].text = "right".into();
                }
                if state == "rendering" {
                    app.renders.simulate_running(app.current_key(), Duration::ZERO);
                }
                let ctx = egui::Context::default();
                ctx.set_fonts(crate::fonts::test_definitions());
                crate::theme::install(&ctx, ui_pt, 12.5);
                ctx.enable_accesskit();
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 480.0));
                let mut output = ctx.run_ui(screen_input(screen), |ui| app.toolbar(ui, &ctx));
                output.textures_delta.clear();
                let update = output.platform_output.accesskit_update.unwrap();
                let bounds = |name: &str| {
                    update.nodes.iter().find_map(|(_, node)| {
                        node.label().filter(|label| label.starts_with(name))
                            .and_then(|_| node.bounds())
                    }).unwrap_or_else(|| panic!("missing toolbar action {name}"))
                };
                let compare = bounds(if state == "rendering" { "Rendering…" } else { "Compare" });
                let center = (compare.y0 + compare.y1) / 2.0;
                for name in ["Side by side", "Numbers", "Wrap", "Settings", "+ Panel", "Help"] {
                    let other = bounds(name);
                    let difference = ((other.y0 + other.y1) / 2.0 - center).abs();
                    assert!(
                        difference <= 1.0,
                        "{width}pt / {ui_pt}pt / {state}: {name} is {difference}pt off Compare's center",
                    );
                }
                assert_inside_screen(screen, compare, "Compare");
                for name in ["Settings", "+ Panel", "Help"] {
                    assert_inside_screen(screen, bounds(name), name);
                }
                assert!(bounds("+ Panel").x1 <= bounds("Settings").x0);
                assert!(bounds("Settings").x1 <= bounds("Help").x0);
                assert!(compare.x1 <= bounds("+ Panel").x0);
            }
        }
    }
}

#[test]
fn toolbar_tab_order_follows_its_visual_order() {
    let mut app = test_app();
    app.panels[0].text = "left".into();
    app.panels[1].text = "right".into();
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, 20.0, 12.5);
    ctx.enable_accesskit();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
    let expected = ["Compare", "Side by side", "Numbers", "Wrap", "+ Panel", "Settings", "Help"];
    for name in expected {
        let mut input = screen_input(screen);
        input.events.push(egui::Event::Key {
            key: Key::Tab, physical_key: None, pressed: true, repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let mut output = ctx.run_ui(input, |ui| app.toolbar(ui, &ctx));
        let update = output.platform_output.accesskit_update.take().expect("AccessKit tree");
        output.textures_delta.clear();
        let focused = ctx.memory(|memory| memory.focused()).expect("Tab focused a control");
        let label = update.nodes.iter().find(|(id, _)| *id == focused.accesskit_id())
            .and_then(|(_, node)| node.label())
            .unwrap_or("<unlabelled>");
        assert!(label.starts_with(name), "expected {name:?}, Tab reached {label:?}");
    }
}

#[test]
fn enter_shortcuts_do_not_activate_a_focused_toolbar_button() {
    for focused in ["Help", "Compare"] {
        for taking in [false, true] {
            let mut app = merging_app("a\n", "b\n", vec![(hunk(0..1, 0..1), 0..2)]);
            app.renders.cache.get_mut(&1).unwrap().lines = ansi::parse(b"-a\n+b\n").into();
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::fonts::test_definitions());
            crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.preferences.settings.mono_pt);
            ctx.enable_accesskit();
            // Let real panel sizing establish columns before making this
            // fixture fresh. No test subprocess is needed during warmup.
            app.renders.simulate_running(app.current_key(), Duration::ZERO);
            for _ in 0..3 {
                app_ui_test_pass(&mut app, &ctx, Vec::new());
            }
            app.renders.finish();
            let key = app.current_key();
            app.renders.cache.get_mut(&app.shown).unwrap().key = key;
            let initial = app_ui_test_pass(&mut app, &ctx, Vec::new());
            let target = initial.nodes.iter().find(|(_, node)| {
                node.label().is_some_and(|label| label.starts_with(focused))
            }).unwrap().0;
            app_ui_test_pass(&mut app, &ctx, vec![egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Focus,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: target,
                data: None,
            })]);
            let modifiers = if taking {
                egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT)
            } else {
                egui::Modifiers::COMMAND
            };
            app_ui_test_pass(&mut app, &ctx, vec![
                egui::Event::ModifiersChanged(modifiers),
                egui::Event::Key {
                    key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers,
                },
            ]);
            assert_eq!(app.panels[app.reference].text, if taking { "b\n" } else { "a\n" });
            assert!(!matches!(app.dialog, Some(Dialog::Help)), "Enter shortcut also activated {focused}");
            assert!(!ctx.input(|input| input.key_pressed(Key::Enter)));
            if taking {
                // No release: egui derives repeat=true for a held chord.
                app_ui_test_pass(&mut app, &ctx, vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::Key {
                        key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers,
                    },
                ]);
                assert!(!matches!(app.dialog, Some(Dialog::Help)), "held Take activated {focused}");
                assert!(!ctx.input(|input| input.key_pressed(Key::Enter)));
            }
        }
    }
}

#[test]
fn full_shortcut_chords_undo_and_redo_takes_from_the_diff() {
    let mut app = merging_app("a\n", "b\n", vec![(hunk(0..1, 0..1), 0..2)]);
    app.renders.cache.get_mut(&1).unwrap().lines = ansi::parse(b"-a\n+b\n").into();
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.preferences.settings.mono_pt);
    ctx.enable_accesskit();
    app.renders.simulate_running(app.current_key(), Duration::ZERO);
    for _ in 0..3 {
        app_ui_test_pass(&mut app, &ctx, Vec::new());
    }
    // Warmup measured the column count after this fixture was prepared.
    app.renders.cache.get_mut(&1).unwrap().key = app.current_key();
    app.take_hunk(0, &ctx);
    let result = app.result_panel().unwrap();
    assert_eq!(app.panels[result].text, "b\n");
    ctx.memory_mut(|memory| memory.request_focus(render::diff_region_id()));
    for (shift, expected) in [(false, "a\n"), (true, "b\n")] {
        let modifiers = egui::Modifiers { shift, ..egui::Modifiers::COMMAND };
        app_ui_test_pass(&mut app, &ctx, vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers },
            egui::Event::Key { key: Key::Z, physical_key: None, pressed: false, repeat: false, modifiers },
            egui::Event::ModifiersChanged(egui::Modifiers::NONE),
        ]);
        assert!(!ctx.text_edit_focused());
        assert_eq!(app.panels[result].text, expected, "take history shortcut was lost after modifier release");
        assert!(!ctx.input(|input| input.key_pressed(Key::Z)));
    }
}

#[test]
fn loaded_large_inputs_explain_compare_without_starting_an_automatic_render() {
    let dir = temp_path("large-ready-state");
    std::fs::create_dir_all(&dir).unwrap();
    let left = dir.join("left.txt");
    let right = dir.join("right.txt");
    let line = format!("{}\n", "a line of text to compare; ".repeat(10));
    let content = line.repeat(AUTO_RENDER_BYTES / (2 * line.len()) + 1);
    std::fs::write(&left, &content).unwrap();
    std::fs::write(&right, &content).unwrap();
    let large = test_app_with_launch(
        test_delta(),
        Settings::default(),
        Launch { files: vec![left, right], ..Launch::default() },
    );
    assert!(large.compares());
    assert!(large.pair_bytes() > AUTO_RENDER_BYTES);
    let mut half = test_app();
    half.panels[0].text = "left\n".into();
    let mut rendering = test_app();
    rendering.panels[0].text = "left\n".into();
    rendering.panels[1].text = "right\n".into();
    rendering.renders.simulate_running(rendering.current_key(), Duration::ZERO);
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    ctx.enable_accesskit();
    ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
    for (mut app, title, explanation, pending) in [
        (Box::new(test_app()), "Nothing to compare yet", "Put text in two panels", false),
        (Box::new(half), "Add the other version", "Panel B is still empty", false),
        (Box::new(large), "Ready to compare", "Automatic comparison is paused for large inputs", false),
        (Box::new(rendering), "Comparing…", "Preparing the differences", true),
    ] {
        ctx.memory_mut(|m| *m = Default::default());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.preferences.settings.mono_pt);
        for _ in 0..2 {
            let tree = app_ui_test_pass(&mut app, &ctx, Vec::new());
            let contains = |expected: &str| tree.nodes.iter().any(|(_, node)| {
                node.label().or(node.value()).is_some_and(|text| text.contains(expected))
            });
            assert!(contains(title), "missing state: {title}");
            assert!(contains(explanation), "missing next step: {explanation}");
            if title == "Ready to compare" {
                assert!(contains(keys::compare_label()));
                assert!(!contains("Nothing to compare yet"));
            }
            assert_eq!(app.renders.in_flight().is_some(), pending, "empty-state copy changed rendering policy");
            assert!(!app.renders.requested);
        }
    }
    std::fs::remove_dir_all(dir).ok();
}

/// The first screen names the shortcuts overlay, so it has to open it: as
/// text, that row told a newcomer about a list they could only reach by
/// already knowing its chord or spotting the `?`.
#[test]
fn the_empty_screen_opens_the_shortcuts_overlay_and_explains_the_baseline() {
    let mut app = test_app();
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.preferences.settings.mono_pt);
    ctx.enable_accesskit();
    let tree = app_ui_test_pass(&mut app, &ctx, Vec::new());
    assert!(tree.nodes.iter().any(|(_, node)| {
        node.label().or(node.value()).is_some_and(|text| text.starts_with("Click a panel's letter"))
    }), "the baseline tip is missing");
    let link = tree.nodes.iter().find(|(_, node)| {
        node.role() == egui::accesskit::Role::Link && node.label() == Some("keyboard shortcuts")
    }).expect("the shortcuts row is a link").0;
    assert!(!matches!(app.dialog, Some(Dialog::Help)));
    app_ui_test_pass(&mut app, &ctx, vec![egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: link,
        data: None,
    })]);
    assert!(matches!(app.dialog, Some(Dialog::Help)), "clicking the shortcuts row did not open the overlay");
}

#[test]
fn native_panel_paste_preserves_selected_text_and_opens_each_candidate() {
    use egui::{Event, Modifiers};
    for platform in [Modifiers::MAC_CMD, Modifiers::CTRL] {
        let mut app = test_app();
        let (ctx, _) = modal_test_context();
        let command = Modifiers::COMMAND.plus(platform);
        let shifted = command.plus(Modifiers::SHIFT);
        app_ui_test_pass(&mut app, &ctx, Vec::new());
        assert!(ctx.memory(|memory| memory.has_focus(app.panels[0].editor_id())));
        app_ui_test_pass(&mut app, &ctx, vec![
            Event::ModifiersChanged(command),
            Event::Paste("original query".into()),
            Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: command },
            Event::Key { key: Key::A, physical_key: None, pressed: false, repeat: false, modifiers: command },
            Event::ModifiersChanged(shifted),
        ]);
        let first = app.panels[0].editor_id();
        let selection = || egui::TextEdit::load_state(&ctx, first).unwrap()
            .cursor.char_range().unwrap();
        let selected = selection();
        assert!(!selected.is_empty());
        // winit consulted the clipboard on V-down. Only the V-up survives
        // as a key event, and here both modifiers were held last frame.
        app_ui_test_pass(&mut app, &ctx, vec![
            Event::Paste("second query".into()),
            Event::Key { key: Key::V, physical_key: None, pressed: false, repeat: false, modifiers: shifted },
            Event::ModifiersChanged(Modifiers::NONE),
        ]);
        assert_eq!(app.pair(), (0, 1));
        assert_eq!(app.panels[0].text, "original query");
        assert_eq!(selection(), selected);
        assert_eq!(app.panels[1].text, "second query");
        app_ui_test_pass(&mut app, &ctx, Vec::new());
        assert!(ctx.memory(|memory| memory.has_focus(app.panels[1].editor_id())));
        // Both paste forms can arrive together. The editor handles its own
        // paste before focus moves to the new candidate.
        app_ui_test_pass(&mut app, &ctx, vec![
            Event::ModifiersChanged(command), Event::Paste("!".into()),
            Event::ModifiersChanged(shifted), Event::Paste("third query".into()),
            Event::ModifiersChanged(Modifiers::NONE),
        ]);
        assert_eq!(app.pair(), (0, 2));
        assert_eq!(app.panels[0].text, "original query");
        assert!(app.panels[1].text.contains("second query") && app.panels[1].text.contains('!'));
        assert_eq!(app.panels[2].text, "third query");
    }
}

#[test]
fn native_panel_paste_leaves_modal_and_focus_loss_events_alone() {
    use egui::{Event, Modifiers};
    let mut app = test_app();
    let ctx = egui::Context::default();
    let shifted = Modifiers::COMMAND.plus(Modifiers::SHIFT);
    for (modal, events) in [
        (true, vec![Event::ModifiersChanged(shifted), Event::Paste("in dialog".into())]),
        (false, vec![Event::ModifiersChanged(shifted), Event::WindowFocused(false),
                     Event::WindowFocused(true), Event::Paste("regular paste".into())]),
    ] {
        app.dialog = modal.then_some(Dialog::Help);
        let mut input = egui::RawInput { events: events.clone(), ..Default::default() };
        eframe::App::raw_input_hook(&mut app, &ctx, &mut input);
        assert_eq!(input.events, events);
        assert!(app.panel_pastes.take().is_empty());
    }
}

#[test]
fn editor_shortcuts_keep_newlines_undo_and_same_frame_save_correct() {
    let dir = temp_path("editor-shortcuts");
    std::fs::create_dir_all(&dir).unwrap();
    let saved = dir.join("result.txt");
    let mut app = merging_app("result\n", "candidate\n", vec![(hunk(0..1, 0..1), 0..2)]);
    app.renders.cache.get_mut(&1).unwrap().lines = ansi::parse(b"-result\n+candidate\n").into();
    app.panels[0].text = "source\n".into();
    let result = app.result_panel().unwrap();
    assert_eq!(app.save_result_to(result, saved.clone(), SaveAction::SaveAs), SaveOutcome::Saved);
    app.renders.simulate_running(app.current_key(), Duration::ZERO);
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.preferences.settings.mono_pt);
    ctx.enable_accesskit();
    for _ in 0..3 {
        app_ui_test_pass(&mut app, &ctx, Vec::new());
    }
    let focus = |app: &mut App, prefix: &str| {
        let tree = app_ui_test_pass(app, &ctx, Vec::new());
        let target = tree.nodes.iter().find(|(_, node)| {
            node.label().is_some_and(|label| label.starts_with(prefix))
        }).unwrap().0;
        app_ui_test_pass(app, &ctx, vec![egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Focus,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: target,
            data: None,
        })]);
    };
    let chord = |key, shift| {
        let modifiers = egui::Modifiers { shift, ..egui::Modifiers::COMMAND };
        vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
            egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
            egui::Event::ModifiersChanged(egui::Modifiers::NONE),
        ]
    };

    for (label, panel) in [("Panel A editor", 0), ("Result editor", result)] {
        focus(&mut app, label);
        let before = app.panels[panel].text.clone();
        app_ui_test_pass(&mut app, &ctx, chord(Key::Enter, false));
        assert_eq!(app.panels[panel].text, before, "Compare inserted a newline in {label}");
    }

    focus(&mut app, "Result editor");
    app_ui_test_pass(&mut app, &ctx, vec![egui::Event::Text("typed".into())]);
    let before_save = app.panels[result].text.clone();
    let mut edit_and_save = vec![egui::Event::Text(" and saved".into())];
    edit_and_save.extend(chord(Key::S, false));
    app_ui_test_pass(&mut app, &ctx, edit_and_save);
    let after_save = app.panels[result].text.clone();
    assert_ne!(after_save, before_save);
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), after_save);
    assert!(!app.panels[result].dirty);

    app_ui_test_pass(&mut app, &ctx, chord(Key::Z, false));
    assert_eq!(app.panels[result].text, before_save, "TextEdit lost its undo chord");
    app_ui_test_pass(&mut app, &ctx, Vec::new());
    app_ui_test_pass(&mut app, &ctx, chord(Key::Z, true));
    assert_eq!(app.panels[result].text, after_save, "TextEdit lost its redo chord");

    // Take while the result editor retains focus; it must not also insert
    // Enter before deciding whether the cached hunk is still applicable.
    app.panels[result].text = "result\n".into();
    let key = app.current_key();
    app.renders.cache.get_mut(&app.shown).unwrap().key = key;
    app_ui_test_pass(&mut app, &ctx, chord(Key::Enter, true));
    assert_eq!(app.panels[result].text, "candidate\n");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn source_panel_height_stays_bounded_across_frames_and_candidate_changes() {
    let mut app = test_app();
    while app.panels.len() < 6 {
        app.add_panel();
    }
    for (i, panel) in app.panels.iter_mut().enumerate() {
        panel.text = format!("panel {i}\n").repeat(20);
        panel.resniff();
    }
    app.renders.simulate_running(app.current_key(), Duration::ZERO);
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.preferences.settings.mono_pt);
    ctx.enable_accesskit();
    for frame in 0..12 {
        if frame == 5 {
            app.shown = 5;
            app.reveal_panel = Some(5);
        }
        app_ui_test_pass(&mut app, &ctx, Vec::new());
        let height = app.panel_rects.iter().map(|rect| rect.height()).fold(0.0, f32::max);
        assert!(height <= 270.0, "frame {frame}: source card grew to {height}pt");
    }
}

#[test]
fn stale_status_stays_inside_even_a_short_diff_region() {
    for height in [20.0, 50.0, 120.0] {
        let app = test_app();
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, 20.0, 24.0);
        ctx.enable_accesskit();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, height));
        for _ in 0..3 {
            let mut output = ctx.run_ui(screen_input(screen), |ui| {
                ui.set_min_size(screen.size());
                app.stale_pill(ui, &ui::tokens(ui));
            });
            output.textures_delta.clear();
            let update = output.platform_output.accesskit_update.unwrap();
            for (_, node) in update.nodes.iter().filter(|(_, node)| {
                node.value().is_some_and(|text| text.starts_with("Out of date"))
            }) {
                assert_inside_screen(screen, node.bounds().unwrap(), "stale diff status");
            }
            if height >= 50.0 {
                assert!(update.nodes.iter().any(|(_, node)| {
                    node.value().is_some_and(|text| text.starts_with("Out of date"))
                }), "stale state should remain visible when it fits");
            }
        }
    }
}
