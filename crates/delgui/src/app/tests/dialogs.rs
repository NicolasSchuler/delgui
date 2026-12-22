use super::*;

#[test]
fn settings_drawer_stays_inside_its_supported_narrow_width() {
    for ui_pt in [13.0, 20.0] {
        let mut app = test_app();
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, ui_pt, 12.5);
        ctx.enable_accesskit();
        let mut drawer_rect = egui::Rect::NOTHING;
        let mut left = 0.0;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.set_max_width(208.0);
            left = ui.cursor().left();
            ui.set_clip_rect(egui::Rect::from_min_size(
                ui.cursor().left_top(),
                egui::Vec2::new(208.0, ui.clip_rect().height()),
            ));
            app.settings_drawer(ui);
            drawer_rect = ui.min_rect();
        });
        // Unwrapped, not iterated: `as_ref().into_iter()` over a `None`
        // update is an empty scan, and an empty scan finds no offenders.
        // Every assertion below would then pass without having looked at
        // anything.
        let update = output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit tree update");
        let past = |edge: &dyn Fn(&egui::accesskit::Rect) -> bool| {
            update
                .nodes
                .iter()
                .filter_map(|(_, node)| {
                    let bounds = node.bounds()?;
                    edge(&bounds)
                        .then(|| node.label().or(node.value()).unwrap_or("").to_owned())
                })
                .collect::<Vec<_>>()
        };
        let right_edge = f64::from(left + 208.0);
        let left_edge = f64::from(left);
        let offenders = past(&|b| b.x1 > right_edge);
        let clipped_left = past(&|b| b.x0 < left_edge);
        output.textures_delta.clear();
        assert!(drawer_rect.left() >= left);
        assert!(
            clipped_left.is_empty(),
            "{ui_pt} pt settings content was clipped on the left: {clipped_left:?}",
        );
        // At the default type scale, nothing overflows -- and this is the
        // assertion with teeth. `drawer_rect` has none: the drawer's scroll
        // area does not auto-shrink, so its `min_rect` is the width it was
        // given whatever it holds, which is why the widgets themselves have
        // to be asked where they ended up.
        //
        // At the largest UI font the drawer does not promise this, and
        // asserting it would be asserting against the design: a native
        // combo box or a checkbox with a long label has no narrower form to
        // take, which is why `settings_drawer` enables the horizontal axis
        // and calls it a last resort. Note egui widens a `Ui` to fit an
        // over-wide child (`Region::expand_to_include_rect`), so the first
        // control that overflows takes the wrapped prose after it along.
        if ui_pt == 13.0 {
            assert!(
                offenders.is_empty(),
                "{ui_pt} pt settings content overflowed {}: {offenders:?}",
                left + 208.0,
            );
        }
        assert!(
            drawer_rect.right() <= left + 208.0,
            "{ui_pt} pt settings rect {drawer_rect:?} exceeded {}",
            left + 208.0,
        );
    }
}

#[test]
fn help_is_a_named_scrollable_modal_with_a_visible_close_action() {
    let mut app = test_app();
    app.dialog = Some(Dialog::Help);
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, 20.0, 24.0);
    ctx.enable_accesskit();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(720.0, 480.0));
    let input = egui::RawInput {
        screen_rect: Some(screen),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |_ui| app.help_modal(&ctx));
    let update = output
        .platform_output
        .accesskit_update
        .take()
        .expect("AccessKit tree update");
    output.textures_delta.clear();

    let dialog = update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Keyboard and gestures"))
        .expect("named help dialog");
    assert_eq!(dialog.1.role(), egui::accesskit::Role::Dialog);
    assert!(dialog.1.is_modal());

    let close = update
        .nodes
        .iter()
        .find(|(_, node)| {
            node.label()
                .is_some_and(|label| label == "Close" || label.starts_with("Close "))
        })
        .and_then(|(_, node)| node.bounds())
        .unwrap_or_else(|| {
            let available = update
                .nodes
                .iter()
                .filter_map(|(_, node)| {
                    node.label()
                        .or(node.value())
                        .map(|text| (node.role(), text.to_owned(), node.bounds()))
                })
                .collect::<Vec<_>>();
            panic!("bounded Close action; available: {available:?}")
        });
    assert!(
        close.x0 >= f64::from(screen.left())
            && close.x1 <= f64::from(screen.right())
            && close.y0 >= f64::from(screen.top())
            && close.y1 <= f64::from(screen.bottom()),
        "Close action {close:?} escaped the 720×480 viewport",
    );
    assert!(
        update
            .nodes
            .iter()
            .any(|(_, node)| node.role() == ui::scroll_region_role()),
        "long help contents have no accessible scroll region",
    );
    let safe = app.modal_focus.expect("help established a focus contract").2;
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(safe));
}

#[test]
fn destructive_alert_keeps_actions_visible_with_long_names_at_max_font() {
    let mut app = test_app();
    while app.panels.len() < MAX_PANELS {
        app.add_panel();
    }
    for (i, panel) in app.panels.iter_mut().enumerate() {
        panel.path = Some(PathBuf::from(format!(
            "/root/{}/same.rs",
            format!("segment-{i}-").repeat(28),
        )));
        panel.text = "unsaved\n".into();
        panel.edited = true;
        panel.resniff();
    }
    app.request_destructive(DestructiveAction::LoadFiles(
        (0..MAX_PANELS)
            .map(|i| (i, PathBuf::from(format!("replacement-{i}"))))
            .collect(),
    ));

    let (ctx, screen) = modal_test_context();
    let mut output = ctx.run_ui(screen_input(screen), |_ui| app.destructive_modal(&ctx));
    let update = output
        .platform_output
        .accesskit_update
        .take()
        .expect("AccessKit tree update");
    output.textures_delta.clear();

    let dialog = update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Replace unsaved panel contents?"))
        .expect("action-specific destructive alert");
    assert_eq!(dialog.1.role(), egui::accesskit::Role::AlertDialog);
    assert!(dialog.1.is_modal());
    assert_inside_screen(
        screen,
        dialog.1.bounds().expect("destructive alert bounds"),
        "destructive alert",
    );

    for label in ["Replace panels", "Cancel"] {
        let (id, node) = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|name| name == label || name.starts_with(&format!("{label} ")))
            })
            .unwrap_or_else(|| panic!("visible {label} action"));
        assert_inside_screen(
            screen,
            node.bounds().unwrap_or_else(|| panic!("{label} bounds")),
            label,
        );
        if label == "Cancel" {
            let safe = app.modal_focus.expect("destructive focus contract").2;
            assert_eq!(*id, safe.accesskit_id());
            assert_eq!(ctx.memory(|memory| memory.focused()), Some(safe));
        }
    }
    let details = update
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == ui::scroll_region_role()
                && node.label() == Some("Destructive action details")
        })
        .expect("accessible destructive details");
    assert_inside_screen(
        screen,
        details.1.bounds().expect("destructive details bounds"),
        "destructive details",
    );
}

#[test]
fn quit_alert_keeps_actions_visible_with_a_long_git_target_at_max_font() {
    let dir = temp_path("long-quit-modal");
    std::fs::create_dir_all(&dir).unwrap();
    let base = dir.join("base");
    let local = dir.join("local");
    let remote = dir.join("remote");
    for (path, text) in [(&base, "base\n"), (&local, "local\n"), (&remote, "remote\n")] {
        std::fs::write(path, text).unwrap();
    }
    let merged = PathBuf::from(format!(
        "/tmp/{}/MERGED",
        "very-long-segment/".repeat(70),
    ));
    let (mut app, _) = test_mergetool_app(&[base, local, remote], merged);
    let result = app.result_panel().unwrap();
    app.panels[result].text = "unwritten result\n".into();
    app.panels[result].dirty = true;
    app.dialog = Some(Dialog::Quit { target_changed: false });

    let (ctx, screen) = modal_test_context();
    let mut output = ctx.run_ui(screen_input(screen), |_ui| app.quit_guard(&ctx));
    let update = output
        .platform_output
        .accesskit_update
        .take()
        .expect("AccessKit tree update");
    output.textures_delta.clear();

    let dialog = update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Unresolved Git merge"))
        .expect("unresolved merge alert");
    assert_inside_screen(
        screen,
        dialog.1.bounds().expect("quit alert bounds"),
        "quit alert",
    );
    for label in [
        "Save to Git target and quit",
        "Quit unresolved",
        "Keep working",
    ] {
        let (id, node) = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|name| name == label || name.starts_with(&format!("{label} ")))
            })
            .unwrap_or_else(|| panic!("visible {label} action"));
        assert_inside_screen(
            screen,
            node.bounds().unwrap_or_else(|| panic!("{label} bounds")),
            label,
        );
        if label == "Keep working" {
            let safe = app.modal_focus.expect("quit focus contract").2;
            assert_eq!(*id, safe.accesskit_id());
            assert_eq!(ctx.memory(|memory| memory.focused()), Some(safe));
        }
    }
    let details = update
        .nodes
        .iter()
        .find(|(_, node)| {
            node.role() == ui::scroll_region_role()
                && node.label() == Some("Unsaved work details")
        })
        .expect("accessible unsaved-work details");
    assert_inside_screen(
        screen,
        details.1.bounds().expect("quit details bounds"),
        "quit details",
    );

    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn quit_alert_honors_its_displayed_save_shortcut() {
    let dir = temp_path("quit-save-shortcut");
    std::fs::create_dir_all(&dir).unwrap();
    let base = dir.join("base");
    let local = dir.join("local");
    let remote = dir.join("remote");
    for (path, text) in [(&base, "base\n"), (&local, "local\n"), (&remote, "remote\n")] {
        std::fs::write(path, text).unwrap();
    }
    let merged = dir.join("MERGED");
    let (mut app, resolved) =
        test_mergetool_app(&[base, local, remote], merged.clone());
    let result = app.result_panel().unwrap();
    app.panels[result].text = "saved by shortcut\n".into();
    app.panels[result].dirty = true;
    app.dialog = Some(Dialog::Quit { target_changed: false });

    let (ctx, screen) = modal_test_context();
    let mut first = ctx.run_ui(screen_input(screen), |_ui| app.quit_guard(&ctx));
    first.textures_delta.clear();

    let mut input = screen_input(screen);
    input
        .events
        .push(egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
    input.events.push(egui::Event::Key {
        key: Key::S,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    });
    let mut output = ctx.run_ui(input, |_ui| app.quit_guard(&ctx));
    assert_eq!(std::fs::read_to_string(&merged).unwrap(), "saved by shortcut\n");
    assert!(app.closing);
    assert!(!asks_to_quit(&app));
    assert!(resolved.load(Ordering::Relaxed));
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Close),
    );
    output.textures_delta.clear();

    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn destructive_alert_restores_a_stable_editor_after_cancel() {
    let mut app = test_app();
    app.panels[0].text = "unsaved\n".into();
    app.panels[0].resniff();
    app.request_destructive(DestructiveAction::Clear(0));
    let stable = app.panels[0].editor_id();
    let transient = egui::Id::new("vanished-popup-item");

    let (ctx, screen) = modal_test_context();
    ctx.memory_mut(|memory| memory.request_focus(transient));
    let render = |ui: &mut egui::Ui, app: &mut App| {
        ui.interact(
            egui::Rect::from_min_size(egui::pos2(8.0, 8.0), egui::vec2(40.0, 24.0)),
            stable,
            egui::Sense::click(),
        );
        app.destructive_modal(&ctx);
    };

    let mut first = ctx.run_ui(screen_input(screen), |ui| render(ui, &mut app));
    let safe = app.modal_focus.expect("destructive focus contract").2;
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(safe));
    first.textures_delta.clear();

    let mut escape = screen_input(screen);
    escape.events.push(egui::Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    let mut second = ctx.run_ui(escape, |ui| render(ui, &mut app));
    assert!(app.dialog.is_none());
    second.textures_delta.clear();

    let mut third = ctx.run_ui(screen_input(screen), |ui| render(ui, &mut app));
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(stable));
    third.textures_delta.clear();

    let mut fourth = ctx.run_ui(screen_input(screen), |ui| render(ui, &mut app));
    assert_eq!(
        ctx.memory(|memory| memory.focused()),
        Some(stable),
        "restored focus survived egui's dead-man pass",
    );
    fourth.textures_delta.clear();
}

/// The drawer's own default width has to be one the fields fit in side by
/// side, or the measurement that decides it is doing nothing: a drawer that
/// stacks at its default width stacks always, until the user drags it.
#[test]
fn the_settings_drawer_aligns_its_fields_at_its_default_width() {
    let mut app = test_app();
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, 12.5);
    ctx.enable_accesskit();
    let mut output = ctx.run_ui(Default::default(), |ui| {
        // What `settings_drawer` is handed inside the panel: the default
        // width less the frame's symmetric margin.
        ui.set_max_width(SETTINGS_DRAWER_WIDTH - 32.0);
        app.settings_drawer(ui);
    });
    // Cleared before anything that can fail: dropping an unapplied
    // `TexturesDelta` panics in a destructor, which aborts the process and
    // hides whatever the real failure was.
    output.textures_delta.clear();
    let update = output
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("AccessKit tree update");
    for name in ["Interface font", "Diff font", "Syntax theme", "Ignore lines matching regular expression"] {
        assert!(update.nodes.iter().any(|(_, node)| node.label() == Some(name)),
            "settings control {name:?} has no accessible name");
    }
    assert!(update.nodes.iter().any(|(_, node)| {
        node.role() == egui::accesskit::Role::RadioButton
            && node.label() == Some("Appearance theme: System")
            && node.toggled() == Some(egui::accesskit::Toggled::True)
    }));
    // A plain label's text is its node's *value*; a button's is its name.
    let first = |text: &str| {
        update
            .nodes
            .iter()
            .filter(|(_, node)| node.value() == Some(text) || node.label() == Some(text))
            .filter_map(|(_, node)| node.bounds())
            .min_by(|a, b| a.y0.total_cmp(&b.y0))
            .unwrap_or_else(|| panic!("no node saying {text:?}"))
    };
    // The first "Theme" is the appearance one; its control is the theme
    // choice, whose first button is `ThemeChoice::System`.
    let label = first("Theme");
    let control = first(&format!("Appearance theme: {}", ThemeChoice::ALL[0].label()));
    assert!(
        label.y0 < control.y1 && control.y0 < label.y1,
        "the label spans {}..{} and its control {}..{}: stacked, not aligned",
        label.y0,
        label.y1,
        control.y0,
        control.y1,
    );
}

/// Both ran off the overlay's right edge: the capture notice lost the end
/// of its first line and the baseline row ended in "compared ag".
#[test]
fn long_help_rows_and_the_capture_notice_wrap_inside_the_overlay() {
    let message = crate::hotkey::unavailable_message(
        "⌘⇧D is already in use, possibly by another delgui window",
    );
    let baseline_row = keys::help_rows().into_iter()
        .find(|row| row.describe.contains("baseline"))
        .expect("the baseline row")
        .describe;
    for (ui_pt, size) in [
        (crate::settings::DEFAULT_UI_PT, egui::vec2(1_240.0, 860.0)),
        (20.0, egui::vec2(720.0, 480.0)),
    ] {
        let mut app = test_app_with_launch(test_delta(), Settings::default(), Launch {
            hotkey: Some(Err(message.clone())), ..Default::default()
        });
        app.dialog = Some(Dialog::Help);
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, ui_pt, 12.5);
        ctx.enable_accesskit();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut update = None;
        for _ in 0..3 {
            let mut output = ctx.run_ui(screen_input(screen), |_| app.help_modal(&ctx));
            output.textures_delta.clear();
            update = output.platform_output.accesskit_update;
        }
        let update = update.expect("AccessKit tree update");
        let dialog = labelled_bounds(&update, "Keyboard and gestures").expect("help dialog");
        for text in [baseline_row, message.as_str()] {
            let row = labelled_bounds(&update, text)
                .unwrap_or_else(|| panic!("{text:?} is in the overlay"));
            assert!(
                row.left() >= dialog.left() && row.right() <= dialog.right(),
                "at {ui_pt} pt {text:?} spans {:?}, outside the overlay's {:?}",
                row.x_range(), dialog.x_range(),
            );
        }
        // A description that wraps takes its own height, below the row
        // above it and above the row below.
        let rows: Vec<egui::Rect> = keys::help_rows().iter()
            .map(|row| labelled_bounds(&update, row.describe).expect("every row is laid out"))
            .collect();
        let shortest = rows.iter().map(|row| row.height()).fold(f32::INFINITY, f32::min);
        if ui_pt == 20.0 {
            assert!(rows.iter().any(|row| row.height() > 1.5 * shortest), "nothing wrapped");
        }
        for pair in rows.windows(2) {
            assert!(
                pair[1].top() >= pair[0].bottom(),
                "at {ui_pt} pt a row at {:?} overlaps the one above at {:?}",
                pair[1].y_range(), pair[0].y_range(),
            );
        }
    }
}
