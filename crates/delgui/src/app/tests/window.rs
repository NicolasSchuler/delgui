//! A whole window without a desktop: the real [`App`] with the real delta and
//! git, drawing real frames, driven by the names a screen reader announces.
//!
//! The other fixtures call `App` methods or set its fields. A test on a
//! [`Window`] only clicks, types, drops and reads, so it fails when a control is
//! no longer wired to what its name says. It also keeps the accessibility tree
//! that a screen reader would see, and that tree panics on a focus it does not
//! contain, the way the platform's own adapter does.
//!
//! No dialog opens and no clipboard is read: see [`crate::desktop::answers`].

use std::path::{Path, PathBuf};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

use super::*;

pub(super) type Window = Harness<'static, Eframe>;

/// The app with what eframe has around it and kittest leaves out. The app sees the
/// input before egui does: there it claims ⌘⇧V, and refuses a paste that is too large.
/// And what it copies is on the clipboard for the next paste.
pub(super) struct Eframe(App);

impl std::ops::Deref for Eframe {
    type Target = App;

    fn deref(&self) -> &App {
        &self.0
    }
}

impl std::ops::DerefMut for Eframe {
    fn deref_mut(&mut self) -> &mut App {
        &mut self.0
    }
}

impl eframe::App for Eframe {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        eframe::App::raw_input_hook(&mut self.0, ctx, input);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::App::save(&mut self.0, storage);
    }

    fn on_exit(&mut self) {
        eframe::App::on_exit(&mut self.0);
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let events = ctx.input_mut(|input| std::mem::take(&mut input.events));
        let mut input = egui::RawInput { events, ..Default::default() };
        self.raw_input_hook(ctx, &mut input);
        ctx.input_mut(|now| now.events = input.events);
        eframe::App::logic(&mut self.0, ctx, frame);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        eframe::App::ui(&mut self.0, ui, frame);
        ui.ctx().output(|output| {
            for command in &output.commands {
                if let egui::OutputCommand::CopyText(text) = command {
                    desktop::answers::copy(text);
                }
            }
        });
    }
}

/// The preferences most window tests want: nobody's gitconfig, always dark.
pub(super) fn plain() -> Settings {
    Settings { inherit_gitconfig: false, theme: ThemeChoice::Dark, ..Settings::default() }
}

/// A window at its default size, at rest.
pub(super) fn open(settings: Settings, launch: Launch) -> Window {
    open_sized(Vec2::new(1240.0, 860.0), settings, launch)
}

pub(super) fn open_sized(size: Vec2, settings: Settings, launch: Launch) -> Window {
    open_with(Delta::discover().expect("these tests need `delta` on PATH"), size, settings, launch)
}

pub(super) fn open_with(delta: Delta, size: Vec2, settings: Settings, launch: Launch) -> Window {
    show(App::new_with_environment(delta, settings, launch, Vec::new(), DeltaConfig::default()), size)
}

/// This app in a window, at rest.
pub(super) fn show(app: App, size: Vec2) -> Window {
    let mut window = Harness::builder()
        .with_size(size)
        .with_theme(egui::Theme::Dark)
        .with_os(egui::os::OperatingSystem::Mac)
        .renderer(painter::Painter::default())
        .build_eframe(|cc| {
            let settings = &app.preferences.settings;
            cc.egui_ctx.set_fonts(fonts::test_definitions());
            crate::theme::install(&cc.egui_ctx, settings.ui_pt, settings.mono_pt);
            cc.egui_ctx.set_theme(settings.theme.preference());
            cc.egui_ctx.all_styles_mut(|style| style.visuals.text_cursor.blink = false);
            Eframe(app)
        });
    settle(&mut window);
    window
}

/// Draw frames until nothing has been rendering or waiting for a few in a row.
pub(super) fn settle(window: &mut Window) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut quiet = 0;
    while quiet < 4 {
        assert!(Instant::now() < deadline, "the window never came to rest");
        window.step();
        let app = window.state();
        let busy = app.renders.in_flight().is_some() || app.pending_resize.is_some() || app.pending_edit.is_some();
        quiet = if busy { 0 } else { quiet + 1 };
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Whether a button that stays pressed, a radio button or a box is on.
pub(super) fn is_on(window: &Window, name: &str) -> bool {
    window.get_by_label(name).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

/// The names on screen that start with `prefix`.
pub(super) fn names(window: &Window, prefix: &str) -> Vec<String> {
    window.get_all_by(|_| true)
        .filter_map(|node| node.accesskit_node().label())
        .filter(|name| name.starts_with(prefix))
        .collect()
}

/// The role and the name of the control that has the keyboard.
pub(super) fn focused(window: &Window) -> (egui::accesskit::Role, String) {
    let focused = window.get_all_by(|_| true).find(|node| node.accesskit_node().is_focused()).expect("the window itself, if nothing else");
    let node = focused.accesskit_node();
    (node.role(), node.label().unwrap_or_default())
}

/// Whether some text on screen, a name or a plain label, contains `part`.
pub(super) fn says(window: &Window, part: &str) -> bool {
    window.get_all_by(|_| true).any(|node| {
        let node = node.accesskit_node();
        [node.label(), node.value()].into_iter().flatten().any(|text| text.contains(part))
    })
}

/// Everything on screen that has a place: its role, its name or its text, and where it is.
pub(super) fn places(window: &Window) -> Vec<(egui::accesskit::Role, String, egui::Rect)> {
    window.get_all_by(|_| true)
        .filter(|node| node.accesskit_node().bounding_box().is_some())
        .map(|node| {
            let rect = node.rect();
            let node = node.accesskit_node();
            (node.role(), node.label().or(node.value()).unwrap_or_default(), rect)
        })
        .collect()
}

pub(super) fn place_of(window: &Window, name: &str) -> egui::Rect {
    places(window).into_iter().find(|(_, label, _)| label.starts_with(name))
        .unwrap_or_else(|| panic!("nothing is called {name:?}")).2
}

/// The handle that resizes the panels, the result or the docked Settings.
pub(super) fn handle(window: &Window, panel: &str) -> egui::Rect {
    window.ctx.read_response(egui::Id::new(panel).with("__resize")).unwrap_or_else(|| panic!("no handle on {panel}")).rect
}

/// Click the first enabled control whose name starts with `prefix`, scrolling
/// to it first, and let the window come to rest.
pub(super) fn click(window: &mut Window, prefix: &str) {
    let enabled = |node: &egui_kittest::kittest::AccessKitNode<'_>| {
        !node.is_disabled() && node.label().is_some_and(|name| name.starts_with(prefix))
    };
    let Some(control) = window.query_all_by(enabled).next() else {
        panic!("nothing enabled is called {prefix:?}; on screen: {:#?}", names(window, ""));
    };
    control.scroll_to_me();
    settle(window);
    window.query_all_by(enabled).next().expect("scrolling keeps the control").click();
    settle(window);
}

/// What egui hears of a key that is pressed and let go with these modifiers held.
///
/// egui-winit keeps the presses that copy, cut and paste to itself and sends an event
/// for each instead, for a paste only if the clipboard holds text.
pub(super) fn keystroke(mut modifiers: egui::Modifiers, key: Key) -> Vec<egui::Event> {
    // The window believes it is on a Mac, where ⌘ is both of them.
    modifiers.mac_cmd = modifiers.command;
    let turned = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    let down = match key {
        Key::C if modifiers.command => Some(egui::Event::Copy),
        Key::X if modifiers.command => Some(egui::Event::Cut),
        Key::V if modifiers.command => {
            desktop::clipboard_text().map(|text| egui::Event::Paste(text.replace("\r\n", "\n")))
        }
        _ => Some(turned(true)),
    };
    let held = [egui::Event::ModifiersChanged(modifiers)].into_iter().chain(down);
    held.chain([turned(false), egui::Event::ModifiersChanged(egui::Modifiers::NONE)]).collect()
}

/// Press a shortcut and let the window come to rest.
pub(super) fn press(window: &mut Window, modifiers: egui::Modifiers, key: Key) {
    keystroke(modifiers, key).into_iter().for_each(|event| window.event(event));
    settle(window);
}

/// A place in the first line that is in view of the control whose name starts with
/// `prefix`. An editor is as tall as all of its text.
fn first_line(window: &Window, prefix: &str) -> egui::Pos2 {
    let named = |i: usize| if window.state().panels[i].result { "Result editor".into() } else { format!("Panel {} editor", title(i)) };
    let editor = (0..window.state().panels.len()).find(|&i| prefix.starts_with(&named(i)));
    let in_view = editor.and_then(|i| window.ctx.read_response(window.state().panels[i].editor_id()));
    let rect = in_view.map_or_else(|| place_of(window, prefix), |editor| editor.interact_rect);
    egui::pos2(rect.center().x, rect.top() + rect.height().min(32.0) / 2.0)
}

/// Click into the first line in view of the editor whose name starts with `editor`,
/// behind the end of a short one.
pub(super) fn click_first_line(window: &mut Window, editor: &str) {
    let pos = first_line(window, editor);
    window.hover_at(pos);
    for pressed in [true, false] {
        let (button, modifiers) = (egui::PointerButton::Primary, egui::Modifiers::NONE);
        window.event(egui::Event::PointerButton { pos, button, pressed, modifiers });
    }
    window.step();
}

/// Click into the editor whose name starts with `editor` and type.
pub(super) fn type_into(window: &mut Window, editor: &str, typed: &str) {
    click_first_line(window, editor);
    window.event(egui::Event::Text(typed.into()));
    window.step();
}

/// Click into the editor whose name starts with `editor` and paste.
pub(super) fn paste_into(window: &mut Window, editor: &str, pasted: &str) {
    click(window, editor);
    window.event(egui::Event::Paste(pasted.into()));
    settle(window);
}

/// Press the copy button called exactly `name`, and what it put on the clipboard.
pub(super) fn copied(window: &mut Window, name: &str) -> String {
    window.get_all_by(|node| node.label().as_deref() == Some(name)).next()
        .unwrap_or_else(|| panic!("no {name}")).click();
    window.step();
    let text = window.output().platform_output.commands.iter().find_map(|command| match command {
        egui::OutputCommand::CopyText(text) => Some(text.clone()),
        _ => None,
    });
    settle(window);
    text.unwrap_or_else(|| panic!("{name} copied nothing"))
}

/// Ask the window to close, the way its close button does.
pub(super) fn request_close(window: &mut Window) {
    window.input_mut().viewports.get_mut(&egui::ViewportId::ROOT).unwrap()
        .events.push(egui::ViewportEvent::Close);
    settle(window);
}

pub(super) fn text(window: &Window, panel: usize) -> &str {
    &window.state().panels[panel].text
}

#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|error| error.to_string())
    }
}

/// Drop files with the pointer over the control whose name starts with `target`.
pub(super) fn drop_on(window: &mut Window, target: &str, files: &[PathBuf]) {
    let at = first_line(window, target);
    drop_at(window, Some(at), files);
    settle(window);
}

/// Drop files at a point, or without any: a file manager's drag can end without
/// the window ever hearing where the pointer is.
pub(super) fn drop_at(window: &mut Window, at: Option<egui::Pos2>, files: &[PathBuf]) {
    match at {
        Some(at) => window.hover_at(at),
        None => window.remove_cursor(),
    }
    window.step();
    // As egui does it: a drop ends the drag.
    window.input_mut().hovered_files.clear();
    window.input_mut().dropped_files =
        files.iter().map(|path| Arc::new(Dropped(path.clone())) as egui::DroppedFileHandle).collect();
}

/// Drag this many files over the window, or none any more. As in [`drop_at`], the
/// pointer can be anywhere.
pub(super) fn drag_over(window: &mut Window, at: Option<egui::Pos2>, files: usize) {
    match at {
        Some(at) => window.hover_at(at),
        None => window.remove_cursor(),
    }
    window.input_mut().hovered_files = vec![egui::HoveredFile::default(); files];
    settle(window);
}

pub(super) fn file(dir: &Path, name: &str, contents: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, contents).unwrap();
    path
}

/// Every filled or outlined rectangle that is drawn, with the area it may be drawn in.
pub(super) fn rectangles(window: &Window) -> Vec<(egui::Rect, egui::epaint::RectShape)> {
    fn collect(clip: egui::Rect, shape: &egui::Shape, all: &mut Vec<(egui::Rect, egui::epaint::RectShape)>) {
        match shape {
            egui::Shape::Rect(rect) => all.push((clip, rect.clone())),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(clip, shape, all)),
            _ => {}
        }
    }
    let mut all = Vec::new();
    for clipped in &window.output().shapes {
        collect(clipped.clip_rect, &clipped.shape, &mut all);
    }
    all
}

/// The first row of a drawn text.
pub(super) struct Text {
    pub(super) says: String,
    pub(super) row: egui::Rect,
    /// The part of the row that is not cut off.
    pub(super) seen: egui::Rect,
    pub(super) baseline: f32,
    pub(super) points: f32,
    pub(super) colour: egui::Color32,
}

pub(super) fn texts(window: &Window) -> Vec<Text> {
    fn collect(clip: egui::Rect, shape: &egui::Shape, all: &mut Vec<Text>) {
        match shape {
            egui::Shape::Text(text) => {
                let Some(row) = text.galley.rows.first() else { return };
                // Symbols like ⌘ come from another face, which has a baseline of its own.
                let Some(letter) = row.glyphs.iter().rev().find(|glyph| glyph.chr.is_alphanumeric()) else { return };
                let format = &text.galley.job.sections[0].format;
                // A text that names no colour of its own is painted in the control's.
                let own = if format.color == egui::Color32::PLACEHOLDER { text.fallback_color } else { format.color };
                let row_rect = row.rect().translate(text.pos.to_vec2());
                all.push(Text {
                    says: text.galley.text().into(),
                    row: row_rect,
                    seen: row_rect.intersect(clip),
                    baseline: text.pos.y + row.pos.y + letter.pos.y,
                    points: format.font_id.size,
                    colour: text.override_text_color.unwrap_or(own),
                });
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(clip, shape, all)),
            _ => {}
        }
    }
    let mut all = Vec::new();
    for clipped in &window.output().shapes {
        collect(clipped.clip_rect, &clipped.shape, &mut all);
    }
    all
}

/// Compare a drawn picture with the committed one of that name, and say what is
/// different. `DELGUI_BLESS=1` replaces the committed one instead.
///
/// One pixel in ten thousand may move by more than a rounding error, which is
/// what different processors need.
pub(super) fn differs_from_golden(name: &str, now: &image::RgbaImage) -> Option<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(format!("{name}.png"));
    if std::env::var_os("DELGUI_BLESS").is_some() {
        now.save(&path).unwrap();
        return None;
    }
    let golden = image::open(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display())).into_rgba8();
    if golden.dimensions() != now.dimensions() {
        return Some(format!("{name}: {:?} became {:?}", golden.dimensions(), now.dimensions()));
    }
    let moved = golden.pixels().zip(now.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 4))
        .count();
    let allowed = (now.width() * now.height()) as usize / 10_000;
    if moved <= allowed {
        return None;
    }
    let seen = std::env::temp_dir().join(format!("delgui-{name}-now.png"));
    now.save(&seen).unwrap();
    Some(format!("{name}: {moved} pixels changed ({allowed} may); drawn now: {}", seen.display()))
}
