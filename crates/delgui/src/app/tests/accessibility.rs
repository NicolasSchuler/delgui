use super::window::{Window, click, file, focused, open, plain};
use super::*;

/// Two panels with this much text each, drawn until they are at rest.
fn window_with(bytes: usize, reader: bool) -> (App, egui::Context, egui::Rect) {
    let mut app = test_app();
    let text = "a line of ordinary text\n".repeat(bytes / 24);
    app.panels[0].replace(text.clone());
    app.panels[1].replace(text);
    let (ctx, screen) = modal_test_context();
    if !reader {
        ctx.disable_accesskit();
    }
    // The two are compared at once, and what that shows changes the window.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut at_rest = 0;
    while at_rest < 3 {
        assert!(Instant::now() < deadline, "the comparison never ended");
        drawn_frame(&mut app, &ctx, screen_input(screen));
        at_rest = if app.renders.in_flight().is_some() { 0 } else { at_rest + 1 };
        std::thread::sleep(Duration::from_millis(1));
    }
    (app, ctx, screen)
}

/// Whether a frame with these events tells a screen reader anything, and how
/// soon the window wants to draw the next one. Frames are 10 ms apart.
fn tree_after(app: &mut App, ctx: &egui::Context, screen: egui::Rect, events: Vec<egui::Event>) -> (bool, Duration) {
    let time = Some(ctx.input(|input| input.time) + 0.01);
    let output = drawn_frame(app, ctx, egui::RawInput { events, time, ..screen_input(screen) });
    let next = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    (output.platform_output.accesskit_update.is_some(), next)
}

fn wheel() -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, -20.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn pointing_and_scrolling_over_large_files_leave_the_screen_readers_tree_alone() {
    let (mut app, ctx, screen) = window_with(200_000, true);
    for event in [wheel(), egui::Event::PointerMoved(egui::pos2(300.0, 200.0))] {
        assert!(!tree_after(&mut app, &ctx, screen, vec![event.clone()]).0, "{event:?} listed every row again");
    }
    // egui draws a few more frames by itself. Then the pointer has rested, and
    // the window must have asked for the frame that says what is under it now.
    let mut rested = Duration::MAX;
    for frame in 1.. {
        let (listed, next) = tree_after(&mut app, &ctx, screen, Vec::new());
        if listed {
            assert!(frame > 10, "listed every row again {frame} frames after a movement");
            break;
        }
        assert!(frame < 20, "the tree is missing although the pointer rests");
        rested = next;
    }
    assert!(rested <= Duration::from_millis(150), "nothing brings the tree up to date");
}

#[test]
fn a_screen_reader_hears_of_everything_but_pointer_movement() {
    let (mut app, ctx, screen) = window_with(200_000, true);
    let moved = egui::Event::PointerMoved(egui::pos2(300.0, 200.0));
    let key = |pressed| egui::Event::Key {
        key: Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE,
    };
    let click = |pressed| egui::Event::PointerButton {
        pos: egui::pos2(300.0, 200.0), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
    };
    for event in [key(true), key(false), click(true), click(false), egui::Event::Text("x".into())] {
        assert!(!tree_after(&mut app, &ctx, screen, vec![moved.clone()]).0);
        assert!(tree_after(&mut app, &ctx, screen, vec![moved.clone(), event.clone()]).0, "{event:?}");
    }

    let (mut small, ctx, screen) = window_with(5_000, true);
    assert!(tree_after(&mut small, &ctx, screen, vec![moved]).0, "small files cost nothing worth saving");
}

/// The window turns the tree on when something attaches and off when it leaves.
#[test]
fn leaving_out_the_tree_never_turns_it_on_for_nobody() {
    let (mut app, ctx, screen) = window_with(200_000, false);
    for frame in 0..40 {
        let events = if frame % 20 == 0 { vec![wheel()] } else { Vec::new() };
        assert!(!tree_after(&mut app, &ctx, screen, events).0);
    }

    ctx.enable_accesskit();
    assert!(tree_after(&mut app, &ctx, screen, Vec::new()).0);
    assert!(!tree_after(&mut app, &ctx, screen, vec![wheel()]).0);
    let listed = (0..20).any(|_| tree_after(&mut app, &ctx, screen, Vec::new()).0);
    assert!(listed, "the tree is missing although the pointer rests");
    ctx.disable_accesskit();
    for frame in 0..60 {
        let events = if frame % 20 == 19 { vec![wheel()] } else { Vec::new() };
        assert!(!tree_after(&mut app, &ctx, screen, events).0, "turned on again after it was detached");
    }
}

/// Tab from the start until it comes round, and every stop on the way.
fn tab_stops(window: &mut Window) -> Vec<(egui::accesskit::Role, String, egui::Rect)> {
    let mut stops: Vec<(egui::accesskit::Role, String, egui::Rect)> = Vec::new();
    for _ in 0..200 {
        window.key_press(Key::Tab);
        window.step();
        window.step();
        let (role, name) = focused(window);
        let id = window.ctx.memory(|memory| memory.focused());
        let Some(rect) = id.and_then(|id| window.ctx.read_response(id)).map(|response| response.rect) else { continue };
        if stops.first() == Some(&(role, name.clone(), rect)) {
            return stops;
        }
        stops.push((role, name, rect));
    }
    panic!("Tab never comes round: {stops:#?}");
}

#[test]
fn every_tab_stop_has_a_name_also_the_handles_between_the_parts_of_the_window() {
    use egui::accesskit::Role;
    let dir = tempfile::tempdir().unwrap();
    let files: Vec<_> = [("a.txt", "one\ntwo\nthree\n"), ("b.txt", "one\nTWO\nthree\n")]
        .into_iter().map(|(name, text)| file(dir.path(), name, text)).collect();
    for (placement, combine) in [(ResultPlacement::Bottom, false), (ResultPlacement::Bottom, true), (ResultPlacement::Right, true)] {
        let settings = Settings { result_placement: placement, ..plain() };
        let mut window = open(settings, Launch { files: files.clone(), combine, ..Launch::default() });
        click(&mut window, "Settings");
        let stops = tab_stops(&mut window);
        let nameless: Vec<_> = stops.iter().filter(|(_, name, _)| name.trim().is_empty()).collect();
        assert!(nameless.is_empty(), "{nameless:?} of {} stops have no name", stops.len());
        let mut handles: Vec<_> = stops.iter().filter(|(role, ..)| *role == Role::Splitter).map(|(_, name, _)| &name[..]).collect();
        handles.sort_unstable();
        let expected = ["Resize Settings", "Resize the panels", "Resize the result"];
        assert_eq!(handles, expected[..if combine { 3 } else { 2 }], "{placement:?}");
    }
}
