use egui::Modifiers;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

use super::window::{Window, click, drop_on, file, open, open_sized, plain, press, rectangles, request_close, settle, texts, type_into};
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
    app.dialog = Some(Dialog::Quit { target_changed: false, refused: None });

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
        "Save and return to Git",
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
    app.dialog = Some(Dialog::Quit { target_changed: false, refused: None });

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
            && node.label() == Some("App theme: System")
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
    // The control is the theme choice, whose first button is `ThemeChoice::System`.
    let label = first("App theme");
    let control = first(&format!("App theme: {}", ThemeChoice::ALL[0].label()));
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

/// How a button of a dialog is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Drawn {
    Blue,
    /// Red words without a frame.
    Red,
    /// Plain words without a frame.
    Quiet,
    /// A grey button with a border.
    Framed,
}

/// The control that has the keyboard: its name and place.
fn focused(window: &Window) -> (String, egui::Rect) {
    let node = window.query_by(|node| node.is_focused()).expect("something has the keyboard");
    (node.accesskit_node().label().unwrap_or_default(), node.rect())
}

/// The buttons of the open dialog in the order Tab reaches them, ending with the one
/// that has the keyboard now. Tab stays inside a dialog, so these are all of them.
fn dialog_buttons(window: &mut Window) -> Vec<(String, Drawn)> {
    let t = Tokens::dark();
    let start = focused(window);
    let mut buttons = Vec::new();
    while buttons.last() != Some(&start) {
        assert!(buttons.len() < 9, "Tab never came back to {start:?}: {buttons:?}");
        press(window, Modifiers::NONE, Key::Tab);
        buttons.push(focused(window));
    }
    assert!(buttons.is_sorted_by_key(|(_, rect)| (rect.top(), rect.left())), "Tab goes from left to right: {buttons:?}");
    let (frames, words) = (rectangles(window), texts(window));
    buttons.into_iter().map(|(name, button)| {
        let is_its_frame = |rect: egui::Rect| (rect.min - button.min).length() < 2.0 && (rect.max - button.max).length() < 2.0;
        let fill = frames.iter().rfind(|(_, shape)| is_its_frame(shape.rect)).map_or(egui::Color32::TRANSPARENT, |(_, shape)| shape.fill);
        let colour = words.iter().rfind(|text| button.contains(text.row.center())).expect("a button says something").colour;
        let drawn = if (fill, colour) == (t.accent_solid, t.on_accent) {
            Drawn::Blue
        } else if fill.a() == 0 && colour == t.danger {
            Drawn::Red
        } else if fill.a() == 0 && colour == t.text_primary {
            Drawn::Quiet
        } else if [t.hover_fill, t.active_fill].contains(&fill) {
            Drawn::Framed
        } else {
            panic!("{name:?} has the fill {fill:?} and words in {colour:?}");
        };
        (name, drawn)
    }).collect()
}

/// Everything an answer could change: the texts, the files, and whether the window stays.
fn work(window: &Window, dir: &Path) -> (Vec<String>, Vec<(PathBuf, String)>, bool) {
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path())
        .map(|path| (path.clone(), std::fs::read_to_string(path).unwrap())).collect();
    files.sort();
    (window.state().panels.iter().map(|panel| panel.text.clone()).collect(), files, window.state().closing)
}

/// Asks a question and leaves it, once with Return and once with Esc. The dialog has
/// these buttons in this order, and opens with the keyboard on the last one.
fn ask_and_leave(window: &mut Window, dir: &Path, question: impl Fn(&mut Window), expected: &[(&str, Drawn)]) {
    for key in [Key::Enter, Key::Escape] {
        question(window);
        let before = work(window, dir);
        let buttons = dialog_buttons(window);
        assert_eq!(buttons.iter().map(|(name, drawn)| (name.as_str(), *drawn)).collect::<Vec<_>>(), expected);
        press(window, Modifiers::NONE, key);
        assert!(!window.state().modal_active(), "{key:?} did not leave {expected:?}");
        assert!(work(window, dir) == before, "{key:?} at {expected:?} changed something");
    }
}

const CANCEL: (&str, Drawn) = ("Cancel Esc", Drawn::Framed);
const KEEP: (&str, Drawn) = ("Keep working Esc", Drawn::Framed);

fn three_files(dir: &Path) -> Vec<PathBuf> {
    vec![file(dir, "a.txt", "one\ntwo\n"), file(dir, "b.txt", "one\n2\n"), file(dir, "c.txt", "1\ntwo\n")]
}

fn choose(window: &mut Window, menu: &str, item: &str) {
    click(window, menu);
    click(window, item);
}

#[test]
fn a_question_about_a_panel_recommends_nothing_and_is_left_unharmed() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: three_files(dir.path()), ..Launch::default() });
    type_into(&mut window, "Panel B editor", "typed ");
    settle(&mut window);
    let new = file(dir.path(), "new.txt", "new\n");
    ask_and_leave(&mut window, dir.path(), |w| drop_on(w, "Panel B editor", std::slice::from_ref(&new)), &[("Replace panel", Drawn::Red), CANCEL]);
    for (item, verb) in [
        ("Reload from disk", "Discard and reload"), ("Clear panel", "Clear panel"), ("Remove panel", "Remove panel"),
    ] {
        ask_and_leave(&mut window, dir.path(), |w| choose(w, "Panel B options", item), &[(verb, Drawn::Red), CANCEL]);
    }
    ask_and_leave(&mut window, dir.path(), request_close, &[("Discard and quit", Drawn::Red), KEEP]);
    ask_and_leave(&mut window, dir.path(), |w| click(w, "Help"), &[("Close Esc", Drawn::Framed)]);
}

#[test]
fn a_question_about_a_result_recommends_only_saving_it_and_is_left_unharmed() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), Launch { files: three_files(dir.path()), combine: true, ..Launch::default() });
    click(&mut window, "Use B's version");
    let save = keys::save_label();
    ask_and_leave(&mut window, dir.path(), |w| {
        click(w, "Result options");
        click(w, "Start over from");
        click(w, "Start empty");
    },
        &[("Save result, then continue", Drawn::Blue), ("Start over", Drawn::Red), CANCEL]);
    ask_and_leave(&mut window, dir.path(), request_close,
        &[(&format!("Save and quit {save}"), Drawn::Blue), ("Discard and quit", Drawn::Red), KEEP]);
    // Another panel is lost whatever is done with the result, so saving does not quit.
    type_into(&mut window, "Panel B editor", "typed ");
    settle(&mut window);
    ask_and_leave(&mut window, dir.path(), request_close,
        &[(&format!("Save result {save}"), Drawn::Blue), ("Discard and quit", Drawn::Red), KEEP]);
}

#[test]
fn a_question_about_a_git_merge_recommends_only_keeping_the_work_and_is_left_unharmed() {
    let dir = tempfile::tempdir().unwrap();
    let merged = file(dir.path(), "merged.txt", "<<<<<<<\n");
    let tool = MergeTool { merged: merged.clone(), resolved: Arc::default() };
    let mut window = open(plain(), Launch { files: three_files(dir.path()), mergetool: Some(tool), ..Launch::default() });
    let save = keys::save_label();
    // A save with a conflict nobody has decided is more often a slip than a decision.
    ask_and_leave(&mut window, dir.path(), |w| press(w, Modifiers::COMMAND, Key::S),
        &[("Save anyway", Drawn::Quiet), ("Go back Esc", Drawn::Framed)]);
    click(&mut window, "Use B's version");
    let save_and_quit = format!("Save and return to Git {save}");
    ask_and_leave(&mut window, dir.path(), request_close,
        &[(&save_and_quit, Drawn::Blue), ("Quit unresolved", Drawn::Red), KEEP]);
    press(&mut window, Modifiers::COMMAND, Key::S);
    type_into(&mut window, "Result editor", "typed ");
    settle(&mut window);
    ask_and_leave(&mut window, dir.path(), request_close,
        &[("Save disk copy…", Drawn::Quiet), (&save_and_quit, Drawn::Blue), ("Quit unresolved", Drawn::Red), KEEP]);
    type_into(&mut window, "Panel B editor", "typed ");
    settle(&mut window);
    ask_and_leave(&mut window, dir.path(), request_close,
        &[("Save disk copy…", Drawn::Quiet), (&format!("Save to Git target {save}"), Drawn::Blue), ("Discard and quit unresolved", Drawn::Red), KEEP]);
    // The result cannot be saved over another program's change. That one can be kept.
    std::fs::write(&merged, "changed by another program\n").unwrap();
    ask_and_leave(&mut window, dir.path(), request_close,
        &[("Save disk copy…", Drawn::Blue), ("Discard and quit unresolved", Drawn::Red), KEEP]);
}

/// How much room the buttons need depends on the font and on where they wrap, and is
/// only known once they are drawn. The first frame has to be right all the same.
#[test]
fn a_dialog_stays_on_screen_and_in_place_from_its_first_frame() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("a-long-folder-name-".repeat(12));
    std::fs::create_dir(&folder).unwrap();
    let merged = file(&folder, "merged.txt", "<<<<<<<\n");
    let (mut app, _) = test_mergetool_app(&three_files(dir.path()), merged);
    let result = app.result_panel().unwrap();
    for text in ["saved\n", "not saved\n"] {
        app.panels[result].text = text.into();
        app.panels[result].dirty = true;
        if text == "saved\n" {
            assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
        }
    }
    app.panels[1].text.push_str("typed\n");
    app.panels[1].edited = true;
    let answers = ["Save disk copy…", "Save to Git target", "Discard and quit unresolved", "Keep working"];
    let mut stays = |size: Vec2, ui_pt: f32, dialog: Dialog, name: &str, buttons: &[&str]| {
        app.dialog = Some(dialog);
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, ui_pt, 12.5);
        ctx.enable_accesskit();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let cards = [(); 3].map(|()| {
            let mut output = ctx.run_ui(screen_input(screen), |_| {
                app.quit_guard(&ctx);
                app.help_modal(&ctx);
            });
            output.textures_delta.clear();
            let update = output.platform_output.accesskit_update.expect("AccessKit tree update");
            let card = labelled_bounds(&update, name).expect("the dialog");
            assert!(screen.contains_rect(card), "at {ui_pt} pt {card:?} is not inside {screen:?}");
            for label in buttons {
                let button = labelled_bounds(&update, label).unwrap_or_else(|| panic!("no {label:?}"));
                assert!(card.contains_rect(button), "at {ui_pt} pt {label:?} at {button:?} is not inside {card:?}");
            }
            card
        });
        assert!(cards.iter().all(|card| *card == cards[0]), "at {ui_pt} pt in {size:?} {name:?} moved: {cards:?}");
    };
    for size in [Vec2::new(720.0, 480.0), Vec2::new(1240.0, 860.0)] {
        for ui_pt in [10.0, 13.0, 20.0] {
            stays(size, ui_pt, Dialog::Quit { target_changed: false, refused: None }, "Unresolved Git merge", &answers);
            stays(size, ui_pt, Dialog::Help, "Keyboard and gestures", &["Close"]);
        }
    }
}

/// The way out is the last button. On a line of its own it looks like something else.
#[test]
fn the_answers_to_a_question_about_a_git_merge_stand_in_one_row() {
    for ui_pt in [10.0, 13.0, 20.0] {
        let dir = tempfile::tempdir().unwrap();
        let merged = file(dir.path(), "merged.txt", "<<<<<<<\n");
        let tool = MergeTool { merged, resolved: Arc::default() };
        let launch = Launch { files: three_files(dir.path()), mergetool: Some(tool), ..Launch::default() };
        let mut window = open_sized(Vec2::new(1240.0, 860.0), Settings { ui_pt, ..plain() }, launch);
        click(&mut window, "Use B's version");
        click(&mut window, "Save");
        click(&mut window, "Undo");
        request_close(&mut window);
        let rows: Vec<_> = ["Save disk copy…", "Save and return to Git ", "Quit unresolved", "Keep working"].iter().map(|name| {
            let button = window.get_all_by(|node| node.label().is_some_and(|label| label.starts_with(name))).last();
            button.unwrap_or_else(|| panic!("no {name}")).rect().center().y.round()
        }).collect();
        assert!(rows.iter().all(|row| *row == rows[0]), "{ui_pt} pt: {rows:?}");
    }
}
