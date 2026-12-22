//! The screenshots in `docs/images/`, drawn from the real `App` without a window.
//!
//! Captured by hand they drifted: the README's hero predated the "4 changes in
//! 1 block" note the guide's tour points at, and a capture shows whatever the
//! maintainer's `[delta]` gitconfig adds. Here the app is built from the same
//! parts `main` uses -- the font stack, the theme and `Launch` --
//! but with an empty gitconfig and no saved preferences, and `egui_kittest`'s
//! wgpu renderer draws each frame into an offscreen texture. No window opens,
//! the desktop's focus is never taken, the clipboard is never read, and the
//! inputs come from `examples/` or the two paste blocks in `docs/guide.md`.
//!
//! Not part of the suite: what a scene draws follows the installed delta and
//! fonts, so every scene is ignored. Run with `--ignored` anyway, a scene still
//! writes nothing unless `DELGUI_SHOWCASE_DIR` names a directory for it, the way
//! `docs.rs` blesses nothing without `DELGUI_BLESS`. `scripts/showcase.sh` sets
//! it to a fresh temporary directory, runs every scene in an isolated
//! environment, and compresses the results into `docs/images/` only once all of
//! them have been written.

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::*;
use crate::settings::ThemeChoice;

/// Retina density, so the text survives GitHub scaling the image down to the
/// ~880 CSS px of a README column.
const PIXELS_PER_POINT: f32 = 2.0;

/// The window width in points, pinned by two measurements.
///
/// delta must wrap no line of the example pair side by side. The longest, 69
/// columns, is only on the right, and delta 0.23 draws the pair unwrapped at
/// `--width=149` and wraps it at 148. The app's column count is the window less
/// 56 pt of margins, over 7.53 pt for a column of 12.5 pt Hack -- egui's bundled
/// face, so that arithmetic holds on every machine -- which puts 149 columns at
/// 1178 pt. And the count must leave 2 pt to spare, because it does not subtract
/// the diff card's 1 pt stroke: at 1200 (152.01 columns) the last column ran
/// under the edge fade, over a horizontal scrollbar. 1206 is 152.8, three
/// columns clear of the wrap.
const WIDTH: f32 = 1206.0;

/// The hero's height: the panels at their default height, and the whole
/// fifteen-row diff below them with a little room to spare.
const HERO_HEIGHT: f32 = 700.0;

/// The merge scene's height. The result band takes 45% of what the panels
/// leave, and its viewport is sized in whole rows, so the editor needs fifteen:
/// thirteen lines, the empty one after the last newline where a caret at the
/// end sits, and one more for the frame's 6 pt bottom margin. At 1020 it got
/// fourteen, and with the result focused the ring lost its bottom edge, the
/// caret was cut and a scrollbar track showed. 1036 is the first height that
/// holds all fifteen; 1052 leaves room for an interface font a little taller
/// than this machine's. The three differences left after the take fit above
/// the band with room to spare.
const MERGE_HEIGHT: f32 = 1052.0;

/// The variable `scripts/showcase.sh` names its output directory in.
const OUTPUT_DIR: &str = "DELGUI_SHOWCASE_DIR";

/// The directory the scenes write into, or `None` -- said on stderr -- when they
/// were run any other way than by `scripts/showcase.sh`.
///
/// Never `docs/images/` itself: an `--ignored` run of the whole suite would
/// otherwise replace the committed images with uncompressed ones, drawn in
/// whatever environment the run happened to have.
fn output_dir() -> Option<PathBuf> {
    let dir = std::env::var_os(OUTPUT_DIR).map(PathBuf::from);
    if dir.is_none() {
        eprintln!("skipped: {OUTPUT_DIR} is unset, so there is nowhere to draw the screenshots; run scripts/showcase.sh");
    }
    dir
}

#[derive(Clone, Copy)]
enum Scene {
    Compare,
    Merge,
    Tutorial,
}

impl Scene {
    fn size(self) -> Vec2 {
        match self {
            Self::Compare => Vec2::new(WIDTH, HERO_HEIGHT),
            Self::Merge => Vec2::new(WIDTH, MERGE_HEIGHT),
            // Stay above the compact split so both retry limits and the
            // complete four-line result are visible at the same time.
            Self::Tutorial => Vec2::new(920.0, 788.0),
        }
    }

    fn window(self) -> egui::Rect {
        egui::Rect::from_min_size(egui::Pos2::ZERO, self.size())
    }
}

/// Open the example files or paste the tutorial snippets, then wait for delta.
fn shoot(theme: ThemeChoice, scene: Scene) -> Harness<'static, App> {
    // delta falls back to it for the syntax theme even under --no-gitconfig, so
    // the images would carry this machine's taste rather than delta's default.
    assert!(
        std::env::var_os("BAT_THEME").is_none(),
        "BAT_THEME is set, and delta would draw with it; run scripts/showcase.sh, which unsets it",
    );
    let delta = Delta::discover().expect("the screenshots are drawn by the installed delta");
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let settings = Settings {
        theme,
        // A gitconfig preset would put the maintainer's taste in the README.
        inherit_gitconfig: false,
        result_placement: ResultPlacement::Bottom,
        ..Settings::default()
    };
    let launch = match scene {
        Scene::Compare | Scene::Merge => Launch {
            files: vec![examples.join("config_before.rs"), examples.join("config_after.rs")],
            combine: matches!(scene, Scene::Merge),
            ..Launch::default()
        },
        Scene::Tutorial => Launch::default(),
    };
    // The theme list only fills the Settings drawer's picker, which no scene
    // opens. Empty keeps `delta --list-syntax-themes`, and any theme installed
    // on this machine, out of the picture.
    let mut app = App::new_with_environment(
        delta, settings.clone(), launch, Vec::new(), DeltaConfig::default(),
    );
    if matches!(scene, Scene::Tutorial) {
        for text in crate::docs::tutorial_inputs() {
            app.paste_into_new_panel(Some(text.into()));
        }
        app.start_result(Some(0));
    }
    let mut harness = Harness::builder()
        .with_size(scene.size())
        .with_pixels_per_point(PIXELS_PER_POINT)
        .with_theme(match theme {
            ThemeChoice::Light => egui::Theme::Light,
            ThemeChoice::Dark | ThemeChoice::System => egui::Theme::Dark,
        })
        // kittest defaults to Linux, and egui's own text editing and the
        // command modifier follow this.
        .with_os(egui::os::OperatingSystem::Mac)
        .wgpu()
        .build_eframe(|cc| {
            // As `main` does it, fonts first: the type scale names a family that
            // exists only once the faces are registered. Without the system UI
            // font in front of egui's bundled ones, ⏎ and ⌘ are tofu boxes.
            cc.egui_ctx.set_fonts(fonts::definitions(
                settings.ui_font.as_ref(),
                settings.ui_font_strong.as_ref(),
                settings.mono_font.as_ref(),
            ));
            crate::theme::install(&cc.egui_ctx, settings.ui_pt, settings.mono_pt);
            // A blinking caret is drawn or not by the clock, so a scene with a
            // focused text field -- the result, which Combine… focuses -- would
            // differ from run to run by whether it shows one.
            cc.egui_ctx.all_styles_mut(|s| s.visuals.text_cursor.blink = false);
            app
        });
    settle(&mut harness);
    let app = harness.state();
    assert_eq!(
        (app.error.as_deref(), app.startup_error.as_deref(), app.notice.as_deref()),
        (None, None, None),
        "a banner would be in the picture",
    );
    // delta ends a wrapped line with ↵, or with ↴ when the overflow is short
    // enough to be right-aligned on the row below -- which is how a window a
    // column too narrow wraps.
    let rows = &app.renders.cache[&app.shown].lines;
    assert!(
        !rows.iter().any(|row| row.plain_text().contains(['↵', '↴'])),
        "delta wrapped a line at {} columns; widen the scene",
        app.columns,
    );
    harness
}

/// Steps the app until its current comparison has been rendered and laid out.
///
/// The app's own pipeline, not a render injected beside it: the first frame
/// measures the columns, the resize debounce passes, `schedule` runs delta on
/// its thread and `poll` lays the result out. Waiting on that result rather
/// than for a fixed time is what keeps a slow machine from shooting an empty
/// diff, and a fast one from waiting.
fn settle(harness: &mut Harness<'static, App>) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        harness.step();
        let app = harness.state();
        assert!(app.renders.failed.is_none(), "delta failed: {:?}", app.error);
        if settled(app) {
            break;
        }
        assert!(Instant::now() < deadline, "the diff never settled; in flight: {}", app.renders.in_flight().is_some());
        std::thread::sleep(Duration::from_millis(10));
    }
    // A few more passes: merge mode measures its control rows the first time it
    // draws them and places the sections with that height from the next.
    harness.run_ok();
}

/// The current comparison has been rendered at the current width and laid out.
fn settled(app: &App) -> bool {
    let key = app.current_key();
    app.renders.in_flight().is_none()
        && app.pending_resize.is_none()
        && app.renders.cache.get(&app.shown).is_some_and(|cached| cached.key == key)
        && app.prepared.as_ref().is_some_and(|prepared| prepared.render_key == key)
}

/// `rect`, the bounds of an AccessKit node, is entirely inside `within`.
///
/// egui publishes a node for every widget it laid out this frame, clipped or
/// not, so the node existing says only that it was placed; this is the part
/// that says it can be seen.
fn assert_inside(rect: egui::Rect, within: egui::Rect, what: &str, where_: &str) {
    assert!(
        rect.is_positive() && within.expand(0.5).contains_rect(rect),
        "{what} at {rect:?} is not inside {where_} at {within:?}",
    );
}

/// The result editor is shown whole, not cut off by the band's scroll viewport.
///
/// egui records each widget's rect clipped to its parent's clip rect, and that
/// differs from the rect itself exactly when part of the widget is out of view.
/// Which is what a band a row too short did: the focus ring lost its bottom
/// edge, the caret on the last line was cut and a scrollbar track showed.
fn assert_result_unclipped(harness: &Harness<'static, App>) {
    let i = harness.state().result_panel().expect("a result panel");
    let editor = harness.ctx.read_response(harness.state().panels[i].editor_id()).expect("the result editor was laid out");
    assert!(
        editor.interact_rect.expand(0.5).contains_rect(editor.rect),
        "the result editor at {:?} is cut off by its viewport at {:?}; raise the scene height",
        editor.rect,
        editor.interact_rect,
    );
}

/// The frame as it is now, drawn offscreen.
fn render(harness: &mut Harness<'static, App>) -> image::RgbaImage {
    harness.render().expect("wgpu could not draw the frame offscreen")
}

/// Writes a scene's images once every one of them has been drawn and checked,
/// so a scene that fails leaves nothing behind.
fn write(dir: &Path, images: impl IntoIterator<Item = (&'static str, image::RgbaImage)>) {
    for (name, image) in images {
        let path = dir.join(name);
        image.save(&path).unwrap_or_else(|e| panic!("could not write {}: {e}", path.display()));
    }
}

/// The README's example, with the note about grouping explained in the manual.
#[test]
#[ignore = "draws docs/images; run deliberately with scripts/showcase.sh"]
fn hero() {
    let Some(dir) = output_dir() else { return };
    let images = [(ThemeChoice::Dark, "delgui.png"), (ThemeChoice::Light, "delgui-light.png")].map(
        |(theme, name)| {
            let mut harness = shoot(theme, Scene::Compare);
            let note = harness.get_by_label("4 differences in 1 block").rect();
            assert_inside(note, Scene::Compare.window(), "the note the tour describes", "the window");
            (name, render(&mut harness))
        },
    );
    write(&dir, images);
}

/// Keep the same checks on the visible count, Undo and take controls for both
/// walkthroughs, even though the two results have very different lengths.
fn after_first_take(theme: ThemeChoice, scene: Scene, left: usize) -> image::RgbaImage {
    fn take_control(node: &egui_kittest::kittest::AccessKitNode<'_>) -> bool {
        node.label().is_some_and(|label| label.starts_with("Use B's version"))
    }
    let mut harness = shoot(theme, scene);
    assert_eq!(harness.query_all_by(take_control).count(), left + 1, "every difference has a take control");
    // A pointer click, as the reader would make it -- which also takes
    // focus from the result editor, as any click outside it does. Then
    // the pointer leaves: kittest paints a cursor wherever one hovers,
    // and the control that moves up under it would show its hover state
    // and, a moment later, its tooltip.
    harness.get_all_by(take_control).next().expect("a first take control").click();
    harness.remove_cursor();
    settle(&mut harness);

    let window = scene.window();
    let label = format!("{left} difference{} from B", if left == 1 { "" } else { "s" });
    let count = harness.get_by_label(&label).rect();
    assert_inside(count, window, "the strip's count of what is left", "the window");
    let undo = harness.get_by_role_and_label(egui::accesskit::Role::Button, "Undo");
    assert!(!undo.accesskit_node().is_disabled(), "Undo is offered after the take");
    let diff = harness.get_by_label("Diff scroll region").rect();
    let editor = harness
        .get_by(|node| node.label().is_some_and(|label| label.starts_with("Result editor,")))
        .rect();
    let controls: Vec<_> = harness.query_all_by(take_control).map(|node| node.rect()).collect();
    assert_eq!(controls.len(), left, "a take control for each difference left");
    for control in controls {
        assert_inside(control, diff, "a take control", "the diff's viewport");
        assert_inside(control, window, "a take control", "the window");
        assert!(control.bottom() <= editor.top(), "a take control at {control:?} is not above the result");
    }
    assert_result_unclipped(&harness);
    render(&mut harness)
}

/// Start with A and take B's greeting. Three differences remain.
#[test]
#[ignore = "draws docs/images; run deliberately with scripts/showcase.sh"]
fn merge() {
    let Some(dir) = output_dir() else { return };
    let images = [(ThemeChoice::Dark, "merge.png"), (ThemeChoice::Light, "merge-light.png")].map(
        |(theme, name)| (name, after_first_take(theme, Scene::Merge, 3)),
    );
    write(&dir, images);
}

/// Keep B's timeout and A's retry count, just as in the tutorial.
#[test]
#[ignore = "draws docs/images; run deliberately with scripts/showcase.sh"]
fn tutorial() {
    let Some(dir) = output_dir() else { return };
    let images = [(ThemeChoice::Dark, "tutorial.png"), (ThemeChoice::Light, "tutorial-light.png")].map(
        |(theme, name)| (name, after_first_take(theme, Scene::Tutorial, 1)),
    );
    write(&dir, images);
}
