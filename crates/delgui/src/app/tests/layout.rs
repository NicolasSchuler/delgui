use std::path::Path;

use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

use super::window::{
    Window, click, file, handle, names, open, open_sized, place_of, places, plain, press, rectangles, says, settle, texts,
    type_into,
};
use super::*;

const WIDE: Vec2 = Vec2::new(1240.0, 860.0);
/// The smallest a window can be.
const SMALL: Vec2 = Vec2::new(720.0, 480.0);
/// The smallest, the usual and the largest pair of an interface and a text font.
const FONTS: [(f32, f32); 3] = [(10.0, 9.0), (13.0, 12.5), (20.0, 24.0)];

fn fonts_of((ui_pt, mono_pt): (f32, f32)) -> Settings {
    Settings { ui_pt, mono_pt, ..plain() }
}

/// Three versions of a text, as Git hands them to a merge tool. The last two differ from the
/// first in the same three places.
fn versions(dir: &Path) -> Vec<PathBuf> {
    [("base.py", "old"), ("ours.py", "ours"), ("theirs.py", "theirs")].map(|(name, side)| {
        let row = |i| if i % 20 == 10 { format!("row {i}, {side}\n") } else { format!("row {i}\n") };
        file(dir, name, &(0..60).map(row).collect::<String>())
    }).to_vec()
}

fn merge(dir: &Path) -> Launch {
    let merged = file(dir, "merged.py", "<<<<<<<\n");
    Launch { files: versions(dir), mergetool: Some(MergeTool { merged, resolved: Arc::default() }), ..Launch::default() }
}

fn comparison(files: &[PathBuf]) -> Launch {
    Launch { files: files.to_vec(), ..Launch::default() }
}

fn drag(window: &mut Window, panel: &str, by: Vec2) {
    let from = handle(window, panel).center();
    window.hover_at(from);
    window.drag_at(from);
    window.step();
    window.hover_at(from + by);
    window.step();
    window.step();
    window.drop_at(from + by);
    settle(window);
}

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
            app.panel_row(ui);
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
fn panels_that_fit_side_by_side_have_no_scrollbar_under_them() {
    // A scrollbar takes its room from the cards above it.
    let dir = tempfile::tempdir().unwrap();
    let files = versions(dir.path());
    for width in [1_000.0, 1_240.0, 1_361.0, 1_600.0] {
        let [two, three] = [2, 3].map(|count| {
            let window = open_sized(Vec2::new(width, 860.0), plain(), comparison(&files[..count]));
            assert_eq!(window.state().panel_rects.len(), count);
            window.state().panel_rects[0].height()
        });
        assert_eq!(three, two, "three cards at {width}");
    }
    for count in 1..=MAX_PANELS {
        let gaps = 8.0 * (count - 1) as f32;
        for tenths in 6_000..30_000 {
            let available = tenths as f32 / 10.0;
            let card = panel_card_width(available, count);
            assert!(card <= 280.0 || card * count as f32 + gaps <= available, "{count} cards of {card} in {available}");
        }
    }
}

/// A scrollbar takes its room inside a card, whatever the card shows.
#[test]
fn every_card_ends_at_the_margin_of_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let files = versions(dir.path());
    let same = [files[0].clone(), files[0].clone()];
    for (state, launch) in [
        ("nothing to compare", comparison(&[])), ("no differences", comparison(&same)),
        ("a diff", comparison(&files[..2])), ("a merge", merge(dir.path())),
    ] {
        let mut window = open_sized(SMALL, plain(), launch);
        for (fonts, size) in FONTS.into_iter().flat_map(|fonts| [(fonts, SMALL), (fonts, WIDE)]) {
            (window.state_mut().preferences.settings.ui_pt, window.state_mut().preferences.settings.mono_pt) = fonts;
            window.set_size(size);
            settle(&mut window);
            let right = rectangles(&window).into_iter().map(|(clip, shape)| (clip.intersect(shape.rect), shape.fill))
                .filter(|(_, fill)| *fill == Tokens::dark().surface_sunken).map(|(seen, _)| seen.right()).fold(0.0, f32::max);
            assert!((right - (size.x - 16.0)).abs() <= 1.0, "{state} at {fonts:?} in {size:?}: a card ends at {right}");
        }
    }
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
        let mut output = ctx.run_ui(screen_input(screen), |ui| app.panel_row(ui));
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
    let mut output = ctx.run_ui(input, |ui| app.panel_row(ui));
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
    let metadata = ["EDITED", "Panel A language: rs", "Panel A options"];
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
    let (name, edited) = (bounds(&long_name), bounds("EDITED"));
    assert!(
        name.x0 + 0.5 >= f64::from(card.left()) && name.x1 <= edited.x0 + 0.5,
        "name {}..{} did not give way to EDITED at {}",
        name.x0,
        name.x1,
        edited.x0,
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
        let mut output = ctx.run_ui(screen_input(screen), |ui| app.panel_row(ui));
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

/// What the parts of a window with two source panels need at least, in these fonts.
fn least_heights(ui_pt: f32, mono_pt: f32) -> Least {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, ui_pt, mono_pt);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(720.0, 480.0));
    let mut least = None;
    let mut output = ctx.run_ui(screen_input(screen), |ui| {
        least = Some(Least::of(ui, 2, render::row_height(mono_pt * 1.36, 1.0), 0.0));
    });
    output.textures_delta.clear();
    least.unwrap()
}

/// What is left of `available` for the diff, with a result at the bottom or without one.
fn diff_height(available: f32, building: bool, open: bool, least: Least) -> f32 {
    let below = available - source_panel_sizes(available, building, open, least).start - least.strip;
    let result = result_panel_sizes(Vec2::new(1240.0, below), ResultPlacement::Bottom, least);
    below - if building { result.start } else { 0.0 }
}

#[test]
fn a_taller_window_never_shows_less_of_any_part() {
    for (ui_pt, mono_pt) in FONTS {
        let least = least_heights(ui_pt, mono_pt);
        for (building, open) in [(false, false), (true, false), (true, true)] {
            let parts = |available: f32| {
                let sources = source_panel_sizes(available, building, open, least).start;
                let below = Vec2::new(1240.0, available - sources - least.strip);
                let result = result_panel_sizes(below, ResultPlacement::Bottom, least).start;
                [sources, if building { result } else { 0.0 }, diff_height(available, building, open, least)]
            };
            for available in 380..2_000 {
                let (now, taller) = (parts(available as f32), parts(available as f32 + 1.0));
                for (what, (now, taller)) in ["sources", "result", "diff"].iter().zip(now.into_iter().zip(taller)) {
                    assert!(taller >= now - 0.01,
                        "{ui_pt}/{mono_pt} pt, building {building}: the {what} goes from {now} to {taller} at {available}");
                }
            }
        }
    }
}

/// Every part is of use at once in the smallest window, in any font it can be drawn in.
#[test]
fn a_take_button_with_a_row_of_its_difference_fits_the_smallest_window() {
    // The rest of 480 points is the toolbar.
    for ((ui_pt, mono_pt), available) in FONTS.into_iter().zip([440.0, 434.0, 419.0]) {
        let least = least_heights(ui_pt, mono_pt);
        let sources = source_panel_sizes(available, true, false, least);
        let below = available - sources.start - least.strip;
        let result = result_panel_sizes(Vec2::new(720.0, below), ResultPlacement::Bottom, least);
        assert!(sources.start >= least.headers, "{ui_pt} pt: {sources:?} cuts the headers, {least:?}");
        assert!(result.start >= least.result, "{ui_pt} pt: {result:?} has no line of text, {least:?}");
        let diff = below - result.start;
        assert!(diff >= least.diff, "{ui_pt} pt: the diff has {diff} of {} it needs", least.diff);
    }
}

#[test]
fn a_result_at_the_side_leaves_the_diff_its_width() {
    assert_eq!(effective_result_placement(700.0, ResultPlacement::Right), ResultPlacement::Bottom);
    assert_eq!(effective_result_placement(1_200.0, ResultPlacement::Right), ResultPlacement::Right);
    let least = least_heights(13.0, 12.5);
    for side in [ResultPlacement::Left, ResultPlacement::Right] {
        for width in 760..3_000 {
            let width = width as f32;
            let size = result_panel_sizes(Vec2::new(width, 600.0), side, least);
            assert!(size.min <= size.start && size.start <= size.max, "{size:?} at {width}");
            assert!(width - size.max >= 360.0, "{size:?} can take all of {width}");
        }
        // Its width comes straight out of the column count delta lays the diff out against,
        // so in a wide window it stops growing.
        assert_eq!(result_panel_sizes(Vec2::new(5_000.0, 600.0), side, least).start, 440.0);
    }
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
    let screen = egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::Vec2::new(688.0, least_heights(20.0, 24.0).result - RESULT_MARGIN.sum().y),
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
    // The editor advertises all of its text, of which a scroll viewport shows
    // a part. Only the intersection must be on-screen, and it must contain at
    // least one complete maximum-scale row.
    let visible_height = editor.y1.min(f64::from(screen.bottom()))
        - editor.y0.max(f64::from(screen.top()));
    assert!(visible_height >= 32.0, "only {visible_height} pt of the result editor is visible");
}

/// Until there is a result, the texts are half of what someone came for. At a constant
/// height every point a taller window has would go to the diff: at 1130 the panels showed
/// seven lines of a thirteen-line file above 230 points of empty card.
#[test]
fn a_taller_window_gives_the_editors_more_room() {
    let least = least_heights(13.0, 12.5);
    let sources = |h: f32, building: bool| source_panel_sizes(h, building, false, least).start;
    let result = |h: f32| result_panel_sizes(Vec2::new(1240.0, h), ResultPlacement::Bottom, least).start;
    assert!(sources(1_300.0, false) > sources(900.0, false));
    assert!(sources(1_300.0, true) >= sources(900.0, true) + 3.0 * least.line, "lines around the one that is marked");
    assert!(result(1_300.0) > result(900.0));
    // And never so much that the diff becomes the smaller half of the window.
    assert_eq!(sources(5_000.0, false), 420.0 - f32::from(HALF_GAP));
    assert_eq!(result(5_000.0), 520.0);
}

#[test]
fn the_smallest_merge_window_shows_a_take_button_with_its_difference_and_a_line_of_the_result() {
    let dir = tempfile::tempdir().unwrap();
    for fonts in FONTS {
        let window = open_sized(SMALL, fonts_of(fonts), merge(dir.path()));
        let app = window.state();
        let (diff, take) = (place_of(&window, "Diff scroll region"), place_of(&window, "Use B's version"));
        let row = app.diff_row(&window.ctx);
        assert!(diff.top() <= take.top() && take.bottom() + row <= diff.bottom() + 0.5,
            "{fonts:?}: the button is at {take:?}, its row needs {row} more, and the diff is {diff:?}");
        let line = window.ctx.fonts_mut(|f| f.row_height(&app.mono_font()));
        let result = place_of(&window, "Result editor");
        assert!(result.top() + EDITOR_PAD + line <= SMALL.y - RESULT_MARGIN.sum().y / 2.0 + 0.5, "{fonts:?}: {result:?}");
    }
}

/// Take the first difference on offer and save the result, after which a message says so.
fn take_and_save(window: &mut Window) {
    let take = names(window, "Use B's version")[0].clone();
    click(window, &take);
    save_unfinished(window);
    assert!(says(window, "Dismiss message"));
}

/// A merge with conflicts left is only saved after a question.
fn save_unfinished(window: &mut Window) {
    press(window, Modifiers::COMMAND, Key::S);
    click(window, "Save anyway");
}

/// Messages and the row for Find stand above the diff, in the room it was given.
#[test]
fn neither_a_message_nor_find_takes_the_last_take_button_out_of_view() {
    let dir = tempfile::tempdir().unwrap();
    for fonts in [FONTS[0], FONTS[1], (20.0, 12.5)] {
        let mut window = open_sized(SMALL, fonts_of(fonts), merge(dir.path()));
        let parts = |window: &Window| {
            (window.state().panel_rects.clone(), ["Next difference", "Diff scroll region", "Result editor"].map(|part| place_of(window, part)))
        };
        let check = |window: &Window, what: &str| {
            let (diff, take) = (place_of(window, "Diff scroll region"), place_of(window, "Use B's version"));
            let row = window.state().diff_row(&window.ctx);
            assert!(diff.top() <= take.top() && take.bottom() + row <= diff.bottom() + 0.5,
                "{fonts:?}, {what}: the button is at {take:?}, its row needs {row} more, and the diff is {diff:?}");
            // The card ends where its place does, or its scrollbar and its edge would be covered.
            let card = rectangles(window).into_iter().map(|(_, shape)| shape.rect).filter(|rect| rect.contains_rect(diff))
                .min_by(|a, b| a.area().total_cmp(&b.area())).unwrap();
            let end = handle(window, "result-bottom").center().y - f32::from(DIFF_MARGIN.bottom);
            assert!((card.bottom() - end).abs() <= 1.0, "{fonts:?}, {what}: {card:?} does not end at {end}");
        };
        take_and_save(&mut window);
        check(&window, "with a message");
        click(&mut window, "Dismiss message");
        let before = parts(&window);
        press(&mut window, Modifiers::COMMAND, Key::F);
        assert!(says(&window, "Find in diff"));
        check(&window, "with Find open");
        press(&mut window, Modifiers::NONE, Key::Escape);
        assert_eq!(parts(&window), before, "{fonts:?}: after both are gone");
    }
}

#[test]
fn where_there_is_room_a_message_takes_it_from_the_diff_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), merge(dir.path()));
    let edges = |window: &Window| ["panels-building", "result-bottom"].map(|panel| handle(window, panel));
    let (before, diff) = (edges(&window), place_of(&window, "Diff scroll region"));
    take_and_save(&mut window);
    assert_eq!(edges(&window), before);
    let now = place_of(&window, "Diff scroll region");
    assert!(now.top() > diff.top() && now.bottom() == diff.bottom(), "{diff:?} became {now:?}");
    assert!(!names(&window, "Next difference").is_empty());
}

#[test]
fn a_higher_window_never_shows_less_of_the_diff() {
    let sizes = (SMALL.y as usize..1_400).step_by(23).map(|height| Vec2::new(SMALL.x, height as f32));
    the_diff_never_shrinks(sizes, |before, now| now.y >= before.y - 0.5);
}

#[test]
fn a_wider_window_never_shows_less_of_the_diff() {
    // At 760 the result leaves the bottom for its side, and the diff gets taller for it.
    let sizes = (SMALL.x as usize..1_800).step_by(20).map(|width| Vec2::new(width as f32, WIDE.y));
    the_diff_never_shrinks(sizes, |before, now| now.x * now.y >= before.x * before.y);
}

fn the_diff_never_shrinks(sizes: impl Iterator<Item = Vec2> + Clone, shows_as_much: impl Fn(Vec2, Vec2) -> bool) {
    let dir = tempfile::tempdir().unwrap();
    let files = versions(dir.path());
    let sides = ResultPlacement::ALL.map(|placement| (placement, merge(dir.path())));
    for (placement, launch) in sides.into_iter().chain([(ResultPlacement::Bottom, comparison(&files))]) {
        let settings = Settings { result_placement: placement, ..plain() };
        let what = if launch.mergetool.is_some() { "building" } else { "comparing" };
        let mut window = open_sized(SMALL, settings, launch);
        let mut before = Vec2::ZERO;
        for size in sizes.clone() {
            window.set_size(size);
            // A scrollbar that comes or goes makes room in the frame after.
            window.run_steps(3);
            let now = place_of(&window, "Diff scroll region").size();
            assert!(shows_as_much(before, now), "{what}, {placement:?}: {before:?} became {now:?} at {size:?}");
            before = now;
        }
    }
}

#[test]
fn the_diff_gets_two_fifths_of_a_merge_window_and_half_of_a_comparison() {
    let dir = tempfile::tempdir().unwrap();
    let files = versions(dir.path());
    for (launch, least) in [(merge(dir.path()), 0.4), (comparison(&files[..2]), 0.49)] {
        let window = open(plain(), launch);
        let share = place_of(&window, "Diff scroll region").height() / WIDE.y;
        assert!(share >= least, "the diff has {share} of the window, not {least}");
    }
}

#[test]
fn a_window_made_small_and_large_again_is_split_as_before() {
    let dir = tempfile::tempdir().unwrap();
    for placement in ResultPlacement::ALL {
        let mut window = open(Settings { result_placement: placement, ..plain() }, merge(dir.path()));
        let split = |window: &Window| {
            (window.state().panel_rects.clone(), ["Diff scroll region", "Result editor"].map(|part| place_of(window, part)))
        };
        let before = split(&window);
        for size in [SMALL, WIDE] {
            window.set_size(size);
            settle(&mut window);
        }
        assert_eq!(split(&window), before, "{placement:?}");
    }
}

/// egui takes a panel to be as high as what is in it, and the result shows whole lines only.
/// With lines of another height, or a header one point taller, its edge would move and never
/// come back, and under its last line there would be a strip of bare window.
#[test]
fn the_edge_of_the_result_is_where_it_was_left_whatever_is_in_it() {
    let dir = tempfile::tempdir().unwrap();
    for (placement, panel) in [
        (ResultPlacement::Bottom, "result-bottom"), (ResultPlacement::Left, "result-left"), (ResultPlacement::Right, "result-right"),
    ] {
        let mut window = open(Settings { result_placement: placement, ..plain() }, merge(dir.path()));
        let edge = |window: &Window| handle(window, panel).center();
        let before = (edge(&window), place_of(&window, "Result editor"));
        for mono_pt in [14.0, 24.0, 12.5] {
            window.state_mut().preferences.settings.mono_pt = mono_pt;
            settle(&mut window);
            let band = rectangles(&window).into_iter().map(|(_, shape)| shape).filter(|shape| shape.fill == Tokens::dark().surface_raised);
            let bottom = band.map(|shape| shape.rect.bottom()).fold(0.0, f32::max);
            assert_eq!(bottom, WIDE.y, "{placement:?} in a font of {mono_pt} pt: the band ends above the edge of the window");
        }
        assert_eq!((edge(&window), place_of(&window, "Result editor")), before, "{placement:?}, after other fonts");
        for name in ["Save", "Copy", "Result options"] {
            let button = places(&window).into_iter().find(|(role, label, _)| *role == Role::Button && label.starts_with(name)).unwrap().2;
            window.hover_at(button.center());
            window.run_steps(2);
            assert_eq!(edge(&window), before.0, "{placement:?}, with the pointer on {name}");
        }
        drag(&mut window, panel, Vec2::splat(-7.0));
        let moved = before.0 - edge(&window);
        let moved = if placement == ResultPlacement::Bottom { moved.y } else { moved.x };
        assert!((moved - 7.0).abs() <= 1.0, "{placement:?}: 7 points of the pointer moved the edge by {moved}");
    }
}

#[test]
fn a_dragged_split_is_remembered_apart_for_comparing_and_for_building_a_result() {
    let dir = tempfile::tempdir().unwrap();
    let files = versions(dir.path());
    let mut window = open(plain(), comparison(&files));
    let edge = |window: &Window, panel: &str| handle(window, panel).center().y;
    let same = |a: f32, b: f32| (a - b).abs() <= 1.0;
    let start = edge(&window, "panels");
    drag(&mut window, "panels", Vec2::new(0.0, 90.0));
    let comparing = edge(&window, "panels");
    assert!(same(comparing, start + 90.0), "dragged from {start} to {comparing}");

    click(&mut window, "Combine…");
    click(&mut window, "Start empty");
    let start = edge(&window, "panels-building");
    assert!(start < comparing - 60.0, "the texts keep {start} of the window while a result is built");
    drag(&mut window, "panels-building", Vec2::new(0.0, 40.0));
    let building = edge(&window, "panels-building");
    assert!(same(building, start + 40.0), "dragged from {start} to {building}");
    let result = edge(&window, "result-bottom");
    drag(&mut window, "result-bottom", Vec2::new(0.0, -60.0));
    assert!(same(edge(&window, "result-bottom"), result - 60.0));

    // Neither size fits into a window this small. It is not the smaller one that is kept.
    for size in [SMALL, WIDE] {
        window.set_size(size);
        settle(&mut window);
    }
    assert!(same(edge(&window, "panels-building"), building) && same(edge(&window, "result-bottom"), result - 60.0));
    click(&mut window, "Result options");
    click(&mut window, "Remove the result panel");
    assert!(same(edge(&window, "panels"), comparing), "{} was {comparing}", edge(&window, "panels"));
}

#[test]
fn a_source_card_too_low_for_a_line_of_text_shows_its_header_alone() {
    let dir = tempfile::tempdir().unwrap();
    let window = open(plain(), merge(dir.path()));
    assert_eq!(names(&window, "Panel A editor").len(), 1);

    // In between, the cards are taller than their headers, but not by a line.
    for height in [SMALL.y, 700.0, 712.0] {
        let window = open_sized(Vec2::new(SMALL.x, height), plain(), merge(dir.path()));
        assert_eq!(names(&window, "Panel A editor"), Vec::<String>::new(), "at a height of {height}");
        let card = window.state().panel_rects[0];
        let name = texts(&window).into_iter().find(|text| text.says == "base.py").expect("the name of panel A").row;
        assert!((name.center().y - card.center().y).abs() <= 1.0, "{name:?} is not in the middle of {card:?}");
    }
}

#[test]
fn a_panel_added_while_building_in_a_short_window_can_be_typed_into() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open_sized(SMALL, plain(), Launch { combine: true, ..comparison(&versions(dir.path())[..2]) });
    let diff = place_of(&window, "Diff scroll region").height();
    click(&mut window, "+ Panel");
    window.event(egui::Event::Text("typed".into()));
    settle(&mut window);
    let added = window.state().panels.iter().position(|panel| panel.text == "typed");
    assert!(added.is_some_and(|i| !window.state().panels[i].result), "the text went to {added:?}");
    assert!(place_of(&window, "Diff scroll region").height() < diff, "the row did not open");
}

#[test]
fn a_merge_message_says_only_what_the_result_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = open(plain(), merge(dir.path()));
    let message = |window: &Window| says(window, &window.state().merge_status().expect("a merge has a status").text);
    assert!(says(&window, "3 conflicts left · not saved") && !message(&window), "at the start");
    click(&mut window, "Use B's version");
    assert!(says(&window, "2 conflicts left · not saved") && !message(&window), "after a take");
    save_unfinished(&mut window);
    assert!(says(&window, "Close this window to return to Git") && message(&window), "after a save");
    type_into(&mut window, "Result editor", "typed ");
    settle(&mut window);
    assert!(says(&window, "not saved") && !message(&window), "after an edit");
}

#[test]
fn the_last_column_of_the_diff_is_in_view_with_and_without_a_scrollbar() {
    let dir = tempfile::tempdir().unwrap();
    for fonts in FONTS {
        for size in [SMALL, WIDE, Vec2::new(1_001.0, 600.0)] {
            let columns = [2, 300].map(|rows| {
                let files = ["old", "new"].map(|side| {
                    file(dir.path(), &format!("{side}.txt"), &(0..rows).map(|i| format!("{side} {i}\n")).collect::<String>())
                });
                let window = open_sized(size, fonts_of(fonts), comparison(&files));
                let app = window.state();
                let glyph = window.ctx.fonts_mut(|f| f.glyph_width(&app.mono_font(), ' '));
                let diff = place_of(&window, "Diff scroll region");
                assert!(app.columns as f32 * glyph <= diff.width() + 0.01,
                    "{fonts:?}, {size:?}, {rows} rows: {} columns of {glyph} in {}", app.columns, diff.width());
                app.columns
            });
            assert_eq!(columns[0], columns[1], "{fonts:?}, {size:?}: a scrollbar changes the layout");
        }
    }
}

#[test]
fn the_toolbar_ends_where_the_cards_do() {
    for ui_pt in [10.0, 13.0, 20.0] {
        let mut window = open_sized(SMALL, Settings { ui_pt, ..plain() }, Launch::default());
        for width in [720.0, 900.0, 1_240.0, 1_600.0] {
            window.set_size(Vec2::new(width, 700.0));
            settle(&mut window);
            let (help, card) = (place_of(&window, "Help"), window.state().panel_rects[1]);
            assert!((help.right() - card.right()).abs() <= 0.5, "{ui_pt} pt, {width}: {} and {}", help.right(), card.right());
        }
    }
}

#[test]
fn the_view_buttons_stay_where_they_are_while_a_comparison_runs() {
    let dir = tempfile::tempdir().unwrap();
    let files = versions(dir.path());
    for ui_pt in [10.0, 13.0, 20.0] {
        let mut window = open(Settings { ui_pt, ..plain() }, comparison(&files[..2]));
        let buttons = |window: &Window| ["Side by side", "Numbers", "Wrap"].map(|name| place_of(window, name));
        let before = buttons(&window);
        assert_eq!(names(&window, "Compare").len(), 1);
        let app = window.state_mut();
        let key = app.current_key();
        app.renders.simulate_running(key, Duration::ZERO);
        window.step();
        assert_eq!(names(&window, "Rendering…").len(), 1);
        assert_eq!(buttons(&window), before, "{ui_pt} pt");
    }
}

#[test]
fn the_words_and_names_of_the_strip_stand_at_even_distances() {
    let dir = tempfile::tempdir().unwrap();
    let files = versions(dir.path());
    for (size, ui_pt) in [(SMALL, 10.0), (SMALL, 13.0), (WIDE, 13.0), (WIDE, 20.0)] {
        let window = open_sized(size, Settings { ui_pt, ..plain() }, comparison(&files[..2]));
        let drawn = texts(&window);
        let strip = ["COMPARING", "A · base.py", "→", "B · ours.py"].map(|says| {
            // An arrow has no letters, so it is not among the texts.
            drawn.iter().find(|text| text.says == says).map_or_else(|| place_of(&window, says), |text| text.row)
        });
        for pair in strip.windows(2) {
            let gap = pair[1].left() - pair[0].right();
            assert!((gap - 8.0).abs() <= 0.6, "{ui_pt} pt, {size:?}: a gap of {gap} in {strip:?}");
        }
    }
}

#[test]
fn where_names_do_not_fit_the_strip_only_the_tab_that_is_on_keeps_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let files: Vec<_> = (1..=6).map(|n| file(dir.path(), &format!("version-{n}.py"), &format!("{n}\n"))).collect();
    let window = open_sized(SMALL, plain(), comparison(&files));
    let tabs: Vec<_> = places(&window).into_iter().filter(|(role, ..)| *role == Role::Tab).collect();
    assert_eq!(tabs.iter().map(|(_, name, _)| name.as_str()).collect::<Vec<_>>(),
        ["B · version-2.py", "C · version-3.py", "D · version-4.py", "E · version-5.py", "F · version-6.py"]);
    let swap = place_of(&window, "Swap");
    let drawn = texts(&window);
    for (i, (_, name, tab)) in tabs.iter().enumerate() {
        assert!(tab.right() <= swap.left(), "{name:?} at {tab:?} is cut off at {}", swap.left());
        let text = drawn.iter().find(|text| tab.contains(text.row.center())).unwrap();
        assert_eq!(text.says, if i == 0 { name.clone() } else { name[..1].to_owned() });
    }
}

/// At any width a card can have, in any font, whatever has to be said about the panel.
#[test]
fn nothing_in_a_panel_header_overlaps() {
    let dir = tempfile::tempdir().unwrap();
    for folder in ["left", "right"] {
        std::fs::create_dir(dir.path().join(folder)).unwrap();
    }
    let long = "application-production-eu-central-1-failover.config.generated.yaml";
    let files: Vec<_> = [
        ("left/CMakeLists.txt", "a\n"), ("right/CMakeLists.txt", "b\n"), (long, "c\n"), ("a.py", "d\n"), ("Dockerfile", "e\n"), ("notes", "f\n"),
    ].map(|(name, text)| file(dir.path(), name, text)).to_vec();
    for ui_pt in [10.0, 13.0, 20.0] {
        for count in [2, 3, 6] {
            let mut window = open_sized(SMALL, Settings { ui_pt, ..plain() }, comparison(&files[..count]));
            for (width, state) in [(720.0, 0), (830.0, 1), (900.0, 2), (1_240.0, 0), (1_600.0, 2)] {
                for panel in &mut window.state_mut().panels {
                    (panel.edited, panel.watch) = (state >= 1, state == 2);
                }
                window.set_size(Vec2::new(width, 700.0));
                window.run_steps(3);
                let drawn = texts(&window);
                for (i, card) in window.state().panel_rects.iter().enumerate() {
                    if !card.is_positive() {
                        // Panels scrolled wholly out of the strip have no visible header.
                        continue;
                    }
                    let header = egui::Rect::from_min_size(card.min, Vec2::new(card.width(), 30.0 + ui_pt));
                    let mut row: Vec<_> = drawn.iter().filter(|text| text.seen.is_positive() && header.contains(text.row.center())).collect();
                    row.sort_by(|a, b| a.seen.left().total_cmp(&b.seen.left()));
                    let said: Vec<_> = row.iter().map(|text| (&text.says, text.seen.x_range())).collect();
                    for pair in row.windows(2) {
                        assert!(pair[0].seen.right() <= pair[1].seen.left() + 0.5, "{ui_pt} pt, panel {i} of {count} at {width}: {said:?}");
                    }
                    let last = row.last().map_or(0.0, |text| text.seen.right());
                    assert!(last <= card.right(), "{ui_pt} pt, panel {i} of {count} at {width}: {said:?} leaves {card:?}");
                }
            }
        }
    }
}

#[test]
fn a_long_file_name_is_whole_where_it_fits_and_otherwise_loses_its_middle() {
    let dir = tempfile::tempdir().unwrap();
    let files = ["eu-central-1", "us-east-1"].map(|region| {
        file(dir.path(), &format!("application-production-{region}-failover.config.generated.yaml"), region)
    });
    for (size, whole) in [(Vec2::new(1_600.0, 860.0), true), (SMALL, false)] {
        let window = open_sized(size, plain(), comparison(&files));
        // Once in its card and once in the strip, where its letter comes first.
        for (i, letter) in [(0, "A"), (1, "B")] {
            let name = files[i].file_name().unwrap().to_str().unwrap();
            for (prefix, card) in [(String::new(), true), (format!("{letter} · "), false)] {
                let full = format!("{prefix}{name}");
                let drawn: Vec<_> = texts(&window).into_iter()
                    .filter(|text| text.says.starts_with(&format!("{prefix}appl")) && window.state().panel_rects[i].contains(text.row.center()) == card)
                    .map(|text| text.says).collect();
                let [drawn] = &drawn[..] else { panic!("{full:?} is drawn as {drawn:?}") };
                if whole {
                    assert_eq!(*drawn, full);
                } else {
                    assert!(drawn.contains('…') && drawn.ends_with(".yaml") && drawn.chars().count() < full.chars().count(), "{drawn:?}");
                }
                // Someone who hears the name hears all of it, and can ask where the file is.
                let node = window.get_all_by(|node| [node.label(), node.value()].contains(&Some(full.clone()))
                    && node.role() != Role::TextRun).next().unwrap_or_else(|| panic!("no {full:?}"));
                assert!(node.accesskit_node().description().unwrap().starts_with(files[i].to_str().unwrap()));
            }
        }
    }
}

#[test]
fn next_difference_stays_where_it_is_while_the_counter_grows() {
    let dir = tempfile::tempdir().unwrap();
    let text = |side: &str| (0..600).map(|i| if i % 50 == 25 { format!("{side} {i}\n") } else { format!("row {i}\n") }).collect::<String>();
    let files = ["old", "new"].map(|side| file(dir.path(), &format!("{side}.txt"), &text(side)));
    let mut window = open(plain(), comparison(&files));
    let next = place_of(&window, "Next difference");
    for n in 2..=12 {
        click(&mut window, "Next difference");
        assert!(names(&window, &format!("Difference {n} of 12")).len() == 1, "{:?}", names(&window, "Difference "));
        assert_eq!(place_of(&window, "Next difference"), next, "at {n} of 12");
    }
}

/// Column telemetry lives in Diagnostics rather than crowding the navigation row,
/// and the navigation controls stay clear of Copy diff even in a narrow window.
#[test]
fn the_width_of_the_diff_is_said_in_diagnostics_and_nav_stays_clear_of_copy() {
    let dir = tempfile::tempdir().unwrap();
    let files = versions(dir.path());
    for (size, ui_pt, ignore) in [(WIDE, 13.0, false), (SMALL, 20.0, true)] {
        let settings = Settings { ui_pt, ignore_blank_lines: ignore, ignore_cr_at_eol: ignore, settings_open: true, ..plain() };
        let mut window = open_sized(size, settings, comparison(&files[..2]));
        let columns = format!("{} columns", window.state().columns);
        assert!(!texts(&window).iter().any(|text| text.says == columns), "{columns:?} should not crowd the nav row");
        let next = if names(&window, "Next block").is_empty() { "Next difference" } else { "Next block" };
        let (next, copy) = (place_of(&window, next), place_of(&window, "Copy diff"));
        assert!(next.right() <= copy.left(), "{next:?} runs into {copy:?}");
        assert!((copy.right() - window.state().panel_rects[1].right()).abs() <= 0.5);
        window.get_by_label("Diagnostics").focus();
        press(&mut window, egui::Modifiers::NONE, egui::Key::Enter);
        assert!(says(&window, &columns), "{columns:?} missing in Diagnostics");
    }
}

#[test]
fn at_a_side_the_result_shows_its_state_and_all_its_buttons() {
    let dir = tempfile::tempdir().unwrap();
    for (placement, panel) in [(ResultPlacement::Left, "result-left"), (ResultPlacement::Right, "result-right")] {
        for width in [1_000.0, WIDE.x] {
            let window = open_sized(Vec2::new(width, 700.0), Settings { result_placement: placement, ..plain() }, merge(dir.path()));
            let edge = handle(&window, panel).center().x;
            let band = if placement == ResultPlacement::Left { 0.0..=edge } else { edge..=width };
            let state = texts(&window).into_iter().find(|text| text.says == "3 conflicts left · not saved").expect("the state of the result");
            assert_eq!(state.seen, state.row, "{placement:?} at {width}: the state is cut off");
            for name in ["Save", "Copy", "Result options"] {
                let button = places(&window).into_iter().find(|(role, label, _)| *role == Role::Button && label.starts_with(name)).unwrap().2;
                assert!(band.contains(&button.left()) && band.contains(&button.right()), "{placement:?} at {width}: {name} at {button:?}");
            }
        }
    }
}
