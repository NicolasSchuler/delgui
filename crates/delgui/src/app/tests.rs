//! Shared fixtures for headless window, document and comparison tests.

mod accessibility;
mod closing;
mod columns;
mod comparison;
mod current;
mod dialogs;
mod drawer;
mod editor;
mod find;
mod following;
mod font_list;
mod git;
mod inputs;
mod interaction;
mod journeys;
mod layout;
mod lifecycle;
mod look;
mod manual;
mod merging;
mod messages;
mod navigation;
mod painter;
mod panels;
mod preferences;
mod random_use;
mod result;
mod transitions;
mod undo;
mod window;

use super::dialogs::Then;
use super::merge_session::Unfinished;
use super::settings_view::shell_quote;
use super::*;
use crate::settings::ThemeChoice;
use delgui_core::delta::{Granularity, IgnoreRules, Whitespace};
use std::collections::HashMap;

fn test_delta() -> Delta {
    Delta {
        path: PathBuf::from("delgui-test-delta-does-not-exist"),
        version: (0, 19, 0),
        version_string: "delta test".into(),
    }
}

fn test_app_with_launch(delta: Delta, settings: Settings, launch: Launch) -> App {
    App::new_with_environment(delta, settings, launch, Vec::new(), DeltaConfig::default())
}

fn test_app_with_settings(settings: Settings) -> App {
    test_app_with_launch(test_delta(), settings, Launch::default())
}

fn test_app() -> App {
    test_app_with_settings(Settings::default())
}

/// `docs::reference` prints the pipeline of a dark window with the default
/// settings and no gitconfig, so such a window has to render with exactly that.
/// The reference once printed core's `Options::default()` instead, a pipeline
/// with side-by-side off that the app never ran.
#[test]
fn a_fresh_window_renders_with_the_documented_options() {
    let mut app = test_app();
    app.preferences.appearance = Some(Appearance::Dark);
    let documented = crate::docs::documented_options(&Settings::default());
    assert_eq!(app.effective_options().fingerprint(), documented.fingerprint());
}

/// What each platform reports for a window eframe does not draw: macOS
/// tracks only occlusion after startup, so minimized and covered look
/// alike; X11 reports a minimized window as one.
const HIDDEN_WINDOWS: [(Option<bool>, Option<bool>); 2] =
    [(Some(false), Some(true)), (Some(true), None)];

/// A close request in the frame eframe runs instead of drawing a hidden
/// window (`update_logic_only`): `logic` alone, and the root viewport's
/// commands from it, which are all eframe consults to decide the request.
fn logic_only_close(
    app: &mut App,
    ctx: &egui::Context,
    (minimized, occluded): (Option<bool>, Option<bool>),
) -> Vec<egui::ViewportCommand> {
    let mut input = egui::RawInput { focused: false, ..Default::default() };
    let window = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    (window.minimized, window.occluded) = (minimized, occluded);
    window.events.push(egui::ViewportEvent::Close);
    let mut frame = eframe::Frame::_new_kittest();
    let mut output = ctx.run_logic(&input, |ctx| eframe::App::logic(app, ctx, &mut frame));
    output.viewport_commands.remove(&egui::ViewportId::ROOT).unwrap_or_default()
}

/// A drawn frame as eframe runs one (`EpiIntegration::update`): the input hook,
/// `logic`, then `ui`, all three in one pass.
fn drawn_frame(app: &mut App, ctx: &egui::Context, mut input: egui::RawInput) -> egui::FullOutput {
    let mut frame = eframe::Frame::_new_kittest();
    eframe::App::raw_input_hook(app, ctx, &mut input);
    let mut output = ctx.run_ui(input, |ui| {
        eframe::App::logic(app, ui.ctx(), &mut frame);
        eframe::App::ui(app, ui, &mut frame);
    });
    output.textures_delta.clear();
    output
}

/// What the window would say now, the most important first.
fn said(app: &mut App) -> Vec<String> {
    app.current_messages().into_iter().map(|message| message.text).collect()
}

/// The message with `words` in it, or a failed test that lists what is said instead.
#[track_caller]
fn message(app: &mut App, words: &str) -> Message {
    let listed = app.current_messages();
    listed.iter().find(|message| message.text.contains(words)).cloned()
        .unwrap_or_else(|| panic!("no message says {words:?}: {listed:#?}"))
}

fn asks_to_quit(app: &App) -> bool {
    matches!(app.dialog, Some(Dialog::Quit { .. }))
}

fn asks_about_unfinished(app: &App) -> bool {
    matches!(app.dialog, Some(Dialog::SaveUnfinished { .. }))
}

/// A session for a merge that has nothing to decide, whatever its result holds.
fn settled_session(tool: MergeTool) -> MergeSession {
    let nothing = [Panel::empty(), Panel::empty(), Panel::empty()];
    MergeSession::open(tool, Versions::compare(&test_delta(), &nothing, &Options::default()))
}

fn modal_test_context() -> (egui::Context, egui::Rect) {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, 20.0, 24.0);
    ctx.enable_accesskit();
    let screen =
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(720.0, 480.0));
    (ctx, screen)
}

fn screen_input(screen: egui::Rect) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(screen),
        ..Default::default()
    }
}

fn assert_inside_screen(screen: egui::Rect, bounds: egui::accesskit::Rect, what: &str) {
    assert!(
        bounds.x0 >= f64::from(screen.left())
            && bounds.x1 <= f64::from(screen.right())
            && bounds.y0 >= f64::from(screen.top())
            && bounds.y1 <= f64::from(screen.bottom()),
        "{what} {bounds:?} escaped {screen:?}",
    );
}

fn test_mergetool_app(files: &[PathBuf], merged: PathBuf) -> (App, Arc<AtomicBool>) {
    let resolved = Arc::new(AtomicBool::new(false));
    let app = App::new_with_environment(
        Delta {
            path: PathBuf::from("delgui-test-delta-does-not-exist"),
            version: (0, 19, 0),
            version_string: "delta test".into(),
        },
        Settings::default(),
        Launch {
            files: files.to_vec(),
            mergetool: Some(MergeTool {
                merged,
                resolved: Arc::clone(&resolved),
            }),
            ..Launch::default()
        },
        Vec::new(),
        DeltaConfig::default(),
    );
    (app, resolved)
}

#[derive(Default)]
struct TestStorage(std::collections::BTreeMap<String, String>);

impl eframe::Storage for TestStorage {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }

    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.to_owned(), value);
    }

    fn remove_string(&mut self, key: &str) {
        self.0.remove(key);
    }

    fn flush(&mut self) {}
}

fn find_test_pass(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
    let mut input = screen_input(screen);
    input.events = events;
    let mut output = ctx.run_ui(input, |ui| app.diff_area(ui, ctx, 8.0));
    output.textures_delta.clear();
}

fn render_test_pair(app: &mut App, delta: &Delta) {
    let cached = render_job(
        delta, &app.panels[app.reference].snapshot(), &app.panels[app.shown].snapshot(),
        &app.effective_options(), app.current_key(), app.merging(), &Cancel::default(),
    ).unwrap();
    app.renders.cache.insert(app.shown, cached);
}

/// As after Compare: the pair on screen is compared, even with its panels empty.
fn ask_for_the_pair(app: &mut App) {
    let (a, b) = app.pair();
    app.asked = Some(SourcePair::of(app.panels[a].id(), app.panels[b].id()));
}

/// `rows` numbered rows, rendered and cached for the shown pair.
fn cache_long_diff(app: &mut App, rows: usize, hunks: Vec<(Hunk, Range<usize>)>) {
    ask_for_the_pair(app);
    let text = (0..rows).map(|i| format!("row {i}\n")).collect::<String>();
    app.renders.cache.insert(app.shown, Cached {
        patch: Box::default(),
        key: app.current_key(),
        lines: ansi::parse(text.as_bytes()).into(),
        columns: app.columns,
        options: Options::default(),
        hunks,
        problem: None,
        warnings: Vec::new(),
        changes: 0,
        effects: None,
        fit: Default::default(),
        took: Duration::ZERO,
    });
}

fn diff_test_context(app: &App) -> egui::Context {
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::fonts::test_definitions());
    crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.preferences.settings.mono_pt);
    ctx
}

fn shaped_chunks(app: &App) -> Vec<Range<usize>> {
    app.prepared.as_ref().expect("a prepared diff").layout.shaped_chunks()
}

/// A result being built from `count` one-line differences, rendered as two
/// rows each with nothing between them.
fn merging_many(count: usize) -> App {
    let base = (0..count).map(|i| format!("old {i}\n")).collect::<String>();
    let cand = (0..count).map(|i| format!("new {i}\n")).collect::<String>();
    let hunks = (0..count)
        .map(|i| (hunk(i..i + 1, i..i + 1), 2 * i..2 * i + 2))
        .collect();
    let mut app = merging_app(&base, &cand, hunks);
    let text = (0..count)
        .map(|i| format!("-old {i}\n+new {i}\n"))
        .collect::<String>();
    app.renders.cache.get_mut(&1).unwrap().lines = ansi::parse(text.as_bytes()).into();
    app
}

fn take_controls(update: &egui::accesskit::TreeUpdate) -> Vec<String> {
    update
        .nodes
        .iter()
        .filter_map(|(_, node)| node.label())
        .filter(|label| label.starts_with("Use B's version"))
        .map(str::to_owned)
        .collect()
}

fn temp_path(label: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time went backwards")
        .as_nanos();
    std::env::temp_dir().join(format!("delgui-{label}-{}-{nonce}", std::process::id()))
}

fn file_panel(text: &str) -> Panel {
    let mut p = Panel::empty();
    p.text = text.to_string();
    p.path = Some(PathBuf::from("/tmp/thing.rs"));
    p.resniff();
    p
}

fn app_ui_test_pass(
    app: &mut App,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> egui::accesskit::TreeUpdate {
    app_ui_test_output(app, ctx, events).accesskit_update.unwrap()
}

fn app_ui_test_output(
    app: &mut App,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> egui::PlatformOutput {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1_240.0, 860.0));
    let mut input = screen_input(screen);
    input.events = events;
    // Separate TextEdit undo snapshots without sleeps.
    input.time = Some(ctx.cumulative_frame_nr() as f64 * 1.1);
    drawn_frame(app, ctx, input).platform_output
}

fn rendered_for(key: RenderKey) -> Cached {
    Cached {
        patch: Box::default(),
        key,
        lines: ansi::parse(b"-left\n+right\n").into(),
        hunks: Vec::new(),
        problem: None,
        warnings: Vec::new(),
        changes: 0,
        effects: None,
        fit: Default::default(),
        columns: 120,
        options: Options::default(),
        took: Duration::ZERO,
    }
}

/// A panel with hunks in the cache, as if a merge-mode render had landed.
fn merging_app(base: &str, cand: &str, hunks: Vec<(Hunk, Range<usize>)>) -> App {
    let mut app = test_app();
    app.panels.push(Panel::empty());
    app.panels[2].result = true;
    app.panels[2].text = base.into();
    app.panels[1].text = cand.into();
    app.reference = 2;
    app.shown = 1;
    app.result.building = true;
    let key = app.current_key();
    app.renders.cache.insert(
        1,
        Cached {
            patch: Box::default(),
            key,
            lines: Vec::new().into(),
            columns: app.columns,
            options: Options::default(),
            hunks,
            problem: None,
            warnings: Vec::new(),
            changes: 0,
            effects: None,
            fit: Default::default(),
            took: Duration::ZERO,
        },
    );
    app
}

fn hunk(old: Range<usize>, new: Range<usize>) -> Hunk {
    Hunk {
        old,
        new,
        context: String::new(),
    }
}

fn close_request(screen: egui::Rect) -> egui::RawInput {
    let mut input = screen_input(screen);
    input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap()
        .events.push(egui::ViewportEvent::Close);
    input
}

fn labelled_bounds(update: &egui::accesskit::TreeUpdate, label: &str) -> Option<egui::Rect> {
    let named = |matches: &dyn Fn(&str) -> bool| update.nodes.iter().find_map(|(_, node)| {
        let bounds = matches(node.label().or(node.value())?).then(|| node.bounds())??;
        Some(egui::Rect::from_min_max(
            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
        ))
    });
    // The exact name first, so that a longer one that begins the same way, like
    // a new row of the shortcut list, is not measured in its place.
    named(&|name| name == label).or_else(|| named(&|name| name.starts_with(&format!("{label} "))))
}

/// The control named `label`, as assistive technology sees it.
fn control(update: &egui::accesskit::TreeUpdate, label: &str) -> (egui::accesskit::NodeId, egui::accesskit::Node) {
    update.nodes.iter().find(|(_, node)| node.label() == Some(label))
        .unwrap_or_else(|| panic!("there is no {label:?} in {:?}", node_texts(update))).clone()
}

/// Click the control named `label` in the next pass of the whole window.
fn click(app: &mut App, ctx: &egui::Context, label: &str) {
    let (target_node, _) = control(&app_ui_test_pass(app, ctx, Vec::new()), label);
    app_ui_test_pass(app, ctx, vec![egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click, target_tree: egui::accesskit::TreeId::ROOT, target_node, data: None,
    })]);
}

/// What the settings drawer says, drawn on its own so no fonts are scanned.
fn settings_texts(app: &mut App) -> Vec<String> {
    let ctx = diff_test_context(app);
    let light = app.preferences.appearance == Some(Appearance::Light);
    ctx.set_theme(if light { egui::Theme::Light } else { egui::Theme::Dark });
    ctx.enable_accesskit();
    let mut output = ctx.run_ui(Default::default(), |ui| app.settings_drawer(ui));
    output.textures_delta.clear();
    node_texts(&output.platform_output.accesskit_update.unwrap())
}

fn node_texts(update: &egui::accesskit::TreeUpdate) -> Vec<String> {
    update.nodes.iter()
        .filter_map(|(_, node)| node.label().or(node.value()).map(str::to_owned))
        .collect()
}

/// The example pair repeated to `bytes`, every line tagged with its copy so
/// no two copies are identical: four independent changes per thirteen lines,
/// which is the dense, many-hunk shape a large real diff has.
fn repeated_example_pair(bytes: usize) -> (String, String) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).expect("example file");
    let (before, after) = (read("config_before.rs"), read("config_after.rs"));
    let (mut left, mut right) = (String::new(), String::new());
    let mut copy = 0;
    while left.len() < bytes {
        for line in before.lines() {
            left.push_str(&format!("{line} // {copy}\n"));
        }
        for line in after.lines() {
            right.push_str(&format!("{line} // {copy}\n"));
        }
        copy += 1;
    }
    (left, right)
}

/// Resident memory of this process, from `ps`, in megabytes.
fn resident_mb() -> f64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout).trim().parse::<f64>().unwrap_or(0.0) / 1024.0
}
