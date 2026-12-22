use super::*;

#[cfg(target_os = "macos")]
#[test]
fn application_quit_reaches_the_close_guard_once_even_while_minimized() {
    let mut app = test_app();
    app.panels[0].text = "unsaved".into();
    let (ctx, screen) = modal_test_context();
    let mut frame = eframe::Frame::_new_kittest();
    crate::menu::connect(&ctx);
    crate::menu::request_quit();
    crate::menu::request_quit();
    let mut input = screen_input(screen);
    input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().minimized = Some(true);
    eframe::App::raw_input_hook(&mut app, &ctx, &mut input);
    assert_eq!(input.viewport().events, [egui::ViewportEvent::Close]);
    let output = ctx.run_logic(&input, |ctx| eframe::App::logic(&mut app, ctx, &mut frame));
    let commands = &output.viewport_commands[&egui::ViewportId::ROOT];
    assert!(commands.contains(&egui::ViewportCommand::CancelClose));
    assert!(commands.contains(&egui::ViewportCommand::Minimized(false)));
    assert!(asks_to_quit(&app));
    let mut next = screen_input(screen);
    eframe::App::raw_input_hook(&mut app, &ctx, &mut next);
    assert!(!next.viewport().close_requested());
    assert_eq!(app.panels[0].text, "unsaved");

    crate::menu::request_quit();
    let mut concurrent = close_request(screen);
    eframe::App::raw_input_hook(&mut app, &ctx, &mut concurrent);
    assert_eq!(concurrent.viewport().events, [egui::ViewportEvent::Close]);
}

#[test]
fn global_captures_restore_a_covered_window_and_keep_each_proposal() {
    use egui::ViewportCommand::{Focus, Minimized, Visible};
    let mut app = test_app();
    app.panels[0].text = "original".into();
    let ctx = egui::Context::default();
    let mut input = egui::RawInput { focused: false, ..Default::default() };
    let window = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    window.minimized = Some(true);
    window.occluded = Some(true);

    let output = ctx.run_logic(&input, |ctx| {
        app.apply_global_captures(ctx, vec![Ok(Some("first".into())), Ok(Some("second".into()))]);
    });
    assert_eq!(output.viewport_commands[&egui::ViewportId::ROOT], [Visible(true), Minimized(false), Focus]);
    assert_eq!(app.panels.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["original", "first", "second"]);
    assert_eq!((app.reference, app.shown, app.focused), (0, 2, 2));

    // A modal holds the capture back, and the window still comes forward to
    // show what is in the way.
    app.dialog = Some(Dialog::Help);
    let output = ctx.run_logic(&input, |ctx| {
        app.apply_global_captures(ctx, vec![Ok(Some("while help is open".into()))]);
    });
    assert_eq!(output.viewport_commands[&egui::ViewportId::ROOT], [Visible(true), Minimized(false), Focus]);
    assert_eq!(app.panels.len(), 3);
    let output = ctx.run_logic(&input, |ctx| app.apply_global_captures(ctx, Vec::new()));
    assert!(output.viewport_commands.is_empty(), "no capture, no raise");
}

/// eframe skips `ui` for a minimized or covered window and decides a close
/// request on what `logic` sent. The guard lived only in `ui`, so a close
/// from the window manager, an accessibility tool, or ⌘Q aimed at a
/// covered key window took the pasted note with it, unasked.
#[test]
fn a_close_request_while_the_window_is_hidden_is_held_and_brings_it_back() {
    use egui::ViewportCommand::{CancelClose, Close, Focus, Minimized, Visible};
    for window in HIDDEN_WINDOWS {
        let mut app = test_app();
        app.panels[0].text = "pasted note\n".into();
        let (ctx, screen) = modal_test_context();
        let commands = logic_only_close(&mut app, &ctx, window);
        for command in [CancelClose, Visible(true), Minimized(false), Focus] {
            assert!(commands.contains(&command), "{window:?}: no {command:?} in {commands:?}");
        }
        assert!(asks_to_quit(&app) && !app.closing, "{window:?}");
        assert_eq!(app.panels[0].text, "pasted note\n");

        // eframe does not replay the request once the window is drawn
        // again, so the prompt has to stand without it -- and must not
        // close or cancel anything on its own.
        let drawn = drawn_frame(&mut app, &ctx, screen_input(screen));
        let commands = &drawn.viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(!commands.contains(&CancelClose) && !commands.contains(&Close), "{window:?}: {commands:?}");
        let texts = node_texts(&drawn.platform_output.accesskit_update.unwrap());
        for label in ["Keep working Esc", "Discard and quit"] {
            assert!(texts.iter().any(|text| text == label), "{window:?}: no {label} in {texts:?}");
        }
        assert!(asks_to_quit(&app) && !app.closing, "{window:?}");
    }
}

/// The control: a hidden window with nothing to lose closes as asked, and
/// is not brought forward on its way out.
#[test]
fn a_hidden_close_with_nothing_unsaved_still_quits() {
    use egui::ViewportCommand::{CancelClose, Focus, Minimized};
    for window in HIDDEN_WINDOWS {
        let mut app = test_app();
        assert!(app.unsaved_panels().is_empty());
        let commands = logic_only_close(&mut app, &egui::Context::default(), window);
        assert!(
            !commands.iter().any(|command| matches!(command, CancelClose | Focus | Minimized(false))),
            "{window:?}: {commands:?}",
        );
        assert!(!asks_to_quit(&app));
    }
}

/// Held from `logic` whatever the window reports, since eframe 0.37 can
/// skip `ui` for a window that never says it is hidden -- but a window not
/// known to be out of sight is not raised: only a prompt that would
/// otherwise wait unseen is worth taking focus for.
#[test]
fn a_visible_close_is_held_without_taking_focus() {
    use egui::ViewportCommand::{CancelClose, Focus};
    for window in [(None, None), (Some(false), Some(false))] {
        let mut app = test_app();
        app.panels[0].text = "pasted note\n".into();
        let commands = logic_only_close(&mut app, &egui::Context::default(), window);
        assert!(commands.contains(&CancelClose) && !commands.contains(&Focus), "{window:?}: {commands:?}");
    }

    // A drawn close frame holds the request once in `logic` and does not
    // re-check or emit a second `CancelClose` in `ui`.
    let mut app = test_app();
    app.panels[0].text = "pasted note\n".into();
    let (ctx, screen) = modal_test_context();
    let drawn = drawn_frame(&mut app, &ctx, close_request(screen));
    let commands = &drawn.viewport_output[&egui::ViewportId::ROOT].commands;
    assert_eq!(commands.iter().filter(|c| **c == CancelClose).count(), 1, "{commands:?}");
    assert!(!commands.contains(&Focus), "{commands:?}");
    let texts = node_texts(&drawn.platform_output.accesskit_update.unwrap());
    assert_eq!(texts.iter().filter(|text| *text == "Keep working Esc").count(), 1, "{texts:?}");
    assert!(asks_to_quit(&app) && !app.closing && !app.close_allowed);
    assert_eq!(app.panels[0].text, "pasted note\n");
}

/// Git acts on the exit status, which is stored as the window closes. A
/// hidden close kept the value the last drawn frame published -- "resolved",
/// even after Git's file changed underneath -- and closed without asking.
#[test]
fn a_hidden_close_of_a_git_merge_asks_and_reports_the_current_resolution() {
    use egui::ViewportCommand::{CancelClose, Focus};
    for window in HIDDEN_WINDOWS {
        let dir = temp_path("mergetool-hidden-close");
        std::fs::create_dir_all(&dir).unwrap();
        let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
        std::fs::write(&base, "").unwrap();
        std::fs::write(&local, "ours\n").unwrap();
        std::fs::write(&remote, "theirs\n").unwrap();
        let merged = dir.join("MERGED");
        let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
        let ctx = egui::Context::default();

        let commands = logic_only_close(&mut app, &ctx, window);
        assert!(commands.contains(&CancelClose) && commands.contains(&Focus), "{window:?}: {commands:?}");
        assert!(asks_to_quit(&app) && !resolved.load(Ordering::Relaxed), "{window:?}");

        app.dialog = None;
        let result = app.result_panel().unwrap();
        app.panels[result].text = "resolved text\n".into();
        app.panels[result].dirty = true;
        assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
        assert!(resolved.load(Ordering::Relaxed));
        std::fs::write(&merged, "edited outside\n").unwrap();
        let commands = logic_only_close(&mut app, &ctx, window);
        assert!(commands.contains(&CancelClose), "{window:?}: {commands:?}");
        assert!(asks_to_quit(&app) && !resolved.load(Ordering::Relaxed), "{window:?}");

        // Git's file holds the merge again: nothing to ask, and Git is told.
        app.dialog = None;
        std::fs::write(&merged, "resolved text\n").unwrap();
        let commands = logic_only_close(&mut app, &ctx, window);
        assert!(!commands.contains(&CancelClose) && !commands.contains(&Focus), "{window:?}: {commands:?}");
        assert!(!asks_to_quit(&app) && resolved.load(Ordering::Relaxed), "{window:?}");
        std::fs::remove_dir_all(dir).ok();
    }
}

/// The question before a save takes the quit prompt's place, and cancels a close
/// for itself only in a frame where it is drawn.
#[test]
fn a_hidden_close_during_the_question_before_a_save_is_held() {
    use egui::ViewportCommand::{CancelClose, Focus, Minimized, Visible};
    for window in HIDDEN_WINDOWS {
        let mut app = test_app();
        app.dialog = Some(Dialog::SaveUnfinished {
            path: temp_path("save-question-hidden-close"), action: SaveAction::Save, then: Then::Stay, unfinished: Unfinished::Empty,
        });
        let commands = logic_only_close(&mut app, &egui::Context::default(), window);
        for command in [CancelClose, Visible(true), Minimized(false), Focus] {
            assert!(commands.contains(&command), "{window:?}: no {command:?} in {commands:?}");
        }
        assert!(!app.closing && asks_about_unfinished(&app), "{window:?}");
    }
}

/// The prompt a hidden close leaves waiting is answered in a later, drawn
/// frame, and eframe does not replay the request it held -- so the answer's
/// own `Close` is the only way out, and nothing after it may cancel that:
/// not the next pass run without drawing, not a second close request.
/// Every quitting answer, including the two that save without a dialog: a
/// result already bound to a file, and Git's target.
#[test]
fn answering_a_held_hidden_close_closes_the_window() {
    use egui::ViewportCommand::{CancelClose, Close};
    let (ctx, screen) = modal_test_context();
    // Apply `set_fonts` once so the built font atlas survives per-case
    // `Memory` resets instead of rebuilding `Fonts` six times.
    ctx.run_ui(screen_input(screen), |_| {}).textures_delta.clear();
    for window in HIDDEN_WINDOWS {
        for answer in ["Discard and quit", "Save and quit", "Save and return to Git"] {
            ctx.memory_mut(|m| *m = Default::default());
            crate::theme::install(&ctx, 20.0, 24.0);
            let dir = temp_path("hidden-close-answered");
            std::fs::create_dir_all(&dir).unwrap();
            let saved = dir.join("result.txt");
            let merged = dir.join("MERGED");
            let (mut app, resolved) = match answer {
                "Discard and quit" => {
                    let mut app = test_app();
                    app.panels[0].text = "pasted note\n".into();
                    (app, None)
                }
                "Save and quit" => {
                    let mut app = test_app();
                    app.start_result(None);
                    let result = app.result_panel().unwrap();
                    assert_eq!(app.save_result_to(result, saved.clone(), SaveAction::SaveAs), SaveOutcome::Saved);
                    app.panels[result].text = "edited after saving\n".into();
                    app.result_edited(result);
                    (app, None)
                }
                _ => {
                    let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
                    std::fs::write(&base, "base\n").unwrap();
                    std::fs::write(&local, "ours\n").unwrap();
                    std::fs::write(&remote, "theirs\n").unwrap();
                    let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
                    let result = app.result_panel().unwrap();
                    app.panels[result].text = "merged\n".into();
                    app.panels[result].dirty = true;
                    (app, Some(resolved))
                }
            };
            assert!(logic_only_close(&mut app, &ctx, window).contains(&CancelClose), "{window:?} {answer}");
            assert!(asks_to_quit(&app), "{window:?} {answer}");

            let drawn = drawn_frame(&mut app, &ctx, screen_input(screen));
            let update = drawn.platform_output.accesskit_update.unwrap();
            let button = update.nodes.iter()
                .find(|(_, node)| node.label().is_some_and(|label| {
                    label == answer || label.starts_with(&format!("{answer} "))
                }))
                .unwrap_or_else(|| panic!("{window:?}: no {answer} in {:?}", node_texts(&update)))
                .0;
            let mut click = screen_input(screen);
            click.events.push(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click, target_tree: egui::accesskit::TreeId::ROOT,
                target_node: button, data: None,
            }));
            let answered = drawn_frame(&mut app, &ctx, click);
            let commands = &answered.viewport_output[&egui::ViewportId::ROOT].commands;
            assert!(commands.contains(&Close) && !commands.contains(&CancelClose), "{window:?} {answer}: {commands:?}");
            assert!(app.closing && !asks_to_quit(&app), "{window:?} {answer}");

            // The `Close` comes back as a close request, possibly in a pass
            // that does not draw the window, possibly twice.
            let commands = logic_only_close(&mut app, &ctx, window);
            assert!(!commands.contains(&CancelClose), "{window:?} {answer}: {commands:?}");
            let again = drawn_frame(&mut app, &ctx, close_request(screen));
            let commands = &again.viewport_output[&egui::ViewportId::ROOT].commands;
            assert!(!commands.contains(&CancelClose), "{window:?} {answer}: {commands:?}");

            match answer {
                "Save and quit" => assert_eq!(std::fs::read_to_string(&saved).unwrap(), "edited after saving\n"),
                "Save and return to Git" => {
                    assert_eq!(std::fs::read_to_string(&merged).unwrap(), "merged\n");
                    assert!(resolved.unwrap().load(Ordering::Relaxed), "{window:?}: Git is told it is resolved");
                }
                _ => {}
            }
            std::fs::remove_dir_all(dir).ok();
        }
    }
}

/// The capture shortcut is pressed from another application, so the window
/// it reaches may be a hidden one with a held close's prompt waiting in it.
/// Nothing lands under that prompt, but it has to come into view: dropped
/// unseen, the shortcut looked broken and the question stayed out of sight.
#[test]
fn a_capture_under_a_waiting_quit_prompt_brings_the_prompt_into_view() {
    use egui::ViewportCommand::{Focus, Minimized, Visible};
    for window in HIDDEN_WINDOWS {
        let mut app = test_app();
        app.panels[0].text = "pasted note\n".into();
        let ctx = egui::Context::default();
        logic_only_close(&mut app, &ctx, window);
        assert!(asks_to_quit(&app), "{window:?}");

        let mut input = egui::RawInput { focused: false, ..Default::default() };
        let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        (viewport.minimized, viewport.occluded) = window;
        let output = ctx.run_logic(&input, |ctx| {
            app.apply_global_captures(ctx, vec![Ok(Some("captured".into()))]);
        });
        let commands = output.viewport_commands.get(&egui::ViewportId::ROOT).cloned().unwrap_or_default();
        assert_eq!(commands, [Visible(true), Minimized(false), Focus], "{window:?}");
        assert_eq!(app.panels.len(), 2, "{window:?}: nothing lands under the prompt");
        assert_eq!(app.panels[1].text, "", "{window:?}: nor in the empty panel");
        assert!(asks_to_quit(&app), "{window:?}");
    }
}

/// Git reads the exit status, and both ways out of a merge session give it
/// through this one function -- `main` once `run_native` returns, `on_exit`
/// as a fallback if macOS ends the loop without returning.
#[test]
fn git_hears_failure_exactly_when_the_merge_is_unresolved() {
    assert_eq!(mergetool_exit_status(Some(false)), Some(1));
    assert_eq!(mergetool_exit_status(Some(true)), None);
    assert_eq!(mergetool_exit_status(None), None, "not a merge session");
}

/// Even when the loop ends without a window close, `on_exit` must settle
/// from Git's file again in case it changed since the last drawn frame.
/// Returning paths (`returns_to_main = true`, i.e. normal window closes and
/// Linux) still refresh `resolved` for `main` without arming `Drop` to exit
/// early.
#[test]
fn exiting_without_a_close_request_tells_git_what_its_file_holds() {
    assert_eq!(test_app().drop_exit_status_for_git(false), None, "not a merge session");

    let dir = temp_path("mergetool-exit-status");
    std::fs::create_dir_all(&dir).unwrap();
    let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
    std::fs::write(&base, "base\n").unwrap();
    std::fs::write(&local, "ours\n").unwrap();
    std::fs::write(&remote, "theirs\n").unwrap();
    let merged = dir.join("MERGED");
    let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
    assert!(!app.close_allowed);
    assert_eq!(app.drop_exit_status_for_git(false), Some(1), "nothing saved yet");
    assert!(!resolved.load(Ordering::Relaxed));
    assert_eq!(app.drop_exit_status_for_git(true), None, "normal close exits from main");
    assert!(!resolved.load(Ordering::Relaxed));

    let result = app.result_panel().unwrap();
    app.panels[result].text = "merged\n".into();
    app.panels[result].dirty = true;
    assert_eq!(app.save_result(SaveAction::Save), SaveOutcome::Saved);
    assert_eq!(app.drop_exit_status_for_git(false), None);
    assert!(resolved.load(Ordering::Relaxed));

    // Rewritten by another program after the save, with no frame since.
    std::fs::write(&merged, "edited outside\n").unwrap();
    assert!(resolved.load(Ordering::Relaxed), "what the last frame published");
    assert_eq!(app.drop_exit_status_for_git(true), None, "returning path leaves exit to main");
    assert!(!resolved.load(Ordering::Relaxed), "and still refreshes the flag `main` reads");
    assert_eq!(app.drop_exit_status_for_git(false), Some(1));

    // Edited again in the window after a save that still stands.
    std::fs::write(&merged, "merged\n").unwrap();
    app.panels[result].verify_last_save();
    app.panels[result].text.push_str("more\n");
    app.panels[result].dirty = true;
    assert_eq!(app.drop_exit_status_for_git(false), Some(1));

    // Once a close request is allowed through, `close_allowed` is set so
    // `on_exit` lets `run_native` return to `main`.
    app.closing = true;
    assert!(!logic_only_close(&mut app, &egui::Context::default(), HIDDEN_WINDOWS[0])
        .contains(&egui::ViewportCommand::CancelClose));
    assert!(app.close_allowed);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn unavailable_global_capture_keeps_the_fallback_in_help_after_dismissal() {
    let message = crate::hotkey::unavailable_message("shortcut already in use");
    let mut app = test_app_with_launch(test_delta(), Settings::default(), Launch {
        hotkey: Some(Err(message.clone())), ..Default::default()
    });
    assert!(message.contains(keys::paste_panel_label()));
    let (ctx, screen) = modal_test_context();
    let mut first = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
    first.textures_delta.clear();
    let visible = |update: egui::accesskit::TreeUpdate| update.nodes.iter().any(|(_, node)| {
        node.label() == Some(message.as_str()) || node.value() == Some(message.as_str())
    });
    assert!(visible(first.platform_output.accesskit_update.unwrap()));
    for shown in app.current_messages() {
        app.messages.close(&shown);
    }
    assert_eq!(app.current_messages(), []);
    app.dialog = Some(Dialog::Help);
    let mut output = ctx.run_ui(screen_input(screen), |_| app.help_modal(&ctx));
    output.textures_delta.clear();
    assert!(visible(output.platform_output.accesskit_update.unwrap()));
}

/// Reported from a background-driven session: after a click on Keep
/// working, a close request in the very next frame showed no prompt.
#[test]
fn a_close_request_right_after_keep_working_is_guarded_again() {
    let mut app = test_app();
    app.panels[0].text = "unsaved note\n".into();
    let (ctx, screen) = modal_test_context();
    let pass = |app: &mut App, input: egui::RawInput| {
        let mut frame = eframe::Frame::_new_kittest();
        let mut output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
        output.textures_delta.clear();
        output
    };
    pass(&mut app, screen_input(screen));
    let opened = pass(&mut app, close_request(screen));
    assert!(asks_to_quit(&app), "the first close request is held");
    assert!(opened.viewport_output[&egui::ViewportId::ROOT].commands
        .contains(&egui::ViewportCommand::CancelClose));
    let settled = pass(&mut app, screen_input(screen));
    let keep = labelled_bounds(&settled.platform_output.accesskit_update.unwrap(), "Keep working")
        .expect("Keep working is drawn")
        .center();

    let mut click = screen_input(screen);
    click.events = vec![
        egui::Event::PointerMoved(keep),
        egui::Event::PointerButton {
            pos: keep, button: egui::PointerButton::Primary, pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos: keep, button: egui::PointerButton::Primary, pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    pass(&mut app, click);
    assert!(!asks_to_quit(&app), "Keep working dismisses the prompt");

    // No pointer event, key or idle frame in between.
    let again = pass(&mut app, close_request(screen));
    assert!(asks_to_quit(&app), "the next close request must be held too");
    assert!(again.viewport_output[&egui::ViewportId::ROOT].commands
        .contains(&egui::ViewportCommand::CancelClose));
    let after = pass(&mut app, screen_input(screen));
    assert!(asks_to_quit(&app), "and the prompt must stay up");
    assert!(labelled_bounds(&after.platform_output.accesskit_update.unwrap(), "Keep working").is_some());
    assert_eq!(app.panels[0].text, "unsaved note\n");
}

/// The one way found to make a close request vanish: the click that
/// answers the prompt and the next close request reach the same frame. A
/// window that draws only when an event arrives can hold the button
/// release until the close request wakes it, and the two then cancel out --
/// the request reopens a prompt the click closes in the same pass.
#[test]
fn a_close_request_sharing_a_frame_with_keep_working_keeps_the_prompt() {
    let mut app = test_app();
    app.panels[0].text = "unsaved note\n".into();
    let (ctx, screen) = modal_test_context();
    let pass = |app: &mut App, input: egui::RawInput| {
        let mut frame = eframe::Frame::_new_kittest();
        let mut output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
        output.textures_delta.clear();
        output
    };
    pass(&mut app, screen_input(screen));
    pass(&mut app, close_request(screen));
    let settled = pass(&mut app, screen_input(screen));
    let keep = labelled_bounds(&settled.platform_output.accesskit_update.unwrap(), "Keep working")
        .expect("Keep working is drawn")
        .center();
    let button = |pressed| egui::Event::PointerButton {
        pos: keep, button: egui::PointerButton::Primary, pressed,
        modifiers: egui::Modifiers::NONE,
    };

    let mut press = screen_input(screen);
    press.events = vec![egui::Event::PointerMoved(keep), button(true)];
    pass(&mut app, press);
    assert!(asks_to_quit(&app));
    let mut release_and_close = close_request(screen);
    release_and_close.events = vec![button(false)];
    let output = pass(&mut app, release_and_close);

    assert!(asks_to_quit(&app), "the close request must not be swallowed by the click");
    assert!(output.viewport_output[&egui::ViewportId::ROOT].commands
        .contains(&egui::ViewportCommand::CancelClose));
    let after = pass(&mut app, screen_input(screen));
    assert!(labelled_bounds(&after.platform_output.accesskit_update.unwrap(), "Keep working").is_some());
}
