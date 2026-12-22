//! Choosing a font in the settings: what the lists offer, in which order, and
//! how they are used with the keyboard alone.
//!
//! The fonts are the bundled ones, written to files under other names.

use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

use super::window::{Window, click, file, names, open, plain, press, says, settle};
use super::*;
use crate::app::font_list::DRAWN_NAMES_LIMIT;
use crate::fonts::Face;

/// `Mono 1` to `Mono 20` look like Hack, and `Sans 1` to `Sans 300` like Ubuntu.
fn catalog(dir: &Path) -> Vec<Family> {
    let bundled = egui::FontDefinitions::default().font_data;
    let mut families = Vec::new();
    for (font, name, count) in [("Hack", "Mono", 20), ("Ubuntu-Light", "Sans", 300)] {
        let path = dir.join(format!("{name}.ttf"));
        std::fs::write(&path, &bundled[font].font).unwrap();
        families.extend((1..=count).map(|number| Family {
            regular: Face { family: format!("{name} {number}"), path: path.clone(), index: 0 },
            strong: None,
            fixed_pitch: font == "Hack",
        }));
    }
    families
}

/// The settings with that catalog and an open find bar.
fn settings_open(dir: &Path) -> Window {
    let files = vec![file(dir, "a.txt", "old\n"), file(dir, "b.txt", "new\n")];
    let mut window = open(Settings { settings_open: true, ..plain() }, Launch { files, ..Launch::default() });
    let app = window.state_mut();
    (app.catalog, app.catalog_started, app.catalog_rx) = (catalog(dir), true, None);
    app.show_find = true;
    settle(&mut window);
    window
}

/// The fonts that are on screen in an open list, from top to bottom.
fn offered(window: &Window) -> Vec<String> {
    let mut lines: Vec<_> = ["Mono ", "Sans ", "Hack (", "Ubuntu Light ("].into_iter()
        .flat_map(|name| window.query_all_by(move |node| node.label().is_some_and(|label| label.starts_with(name))))
        .map(|node| (node.rect().top(), node.accesskit_node().label().unwrap()))
        .collect();
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines.into_iter().map(|(_, name)| name).collect()
}

/// The button that opens the list for the diff. Its row is called the same.
fn diff_font(window: &Window) -> egui_kittest::Node<'_> {
    window.get_by_role_and_label(Role::ComboBox, "Diff font")
}

fn mono_font(window: &Window) -> Option<&str> {
    window.state().preferences.settings.mono_font.as_ref().map(|face| face.family.as_str())
}

#[test]
fn the_list_for_the_diff_begins_with_the_fixed_width_fonts() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = settings_open(dir.path());
    click(&mut window, "Diff font");
    assert_eq!(offered(&window)[..3], ["Hack (bundled)", "Mono 1", "Mono 2"]);
    window.get_by_label("FIXED WIDTH");
    assert_eq!(names(&window, "OTHER FONTS"), [""; 0], "that is further down");

    // Both groups are on screen where few fonts match.
    window.event(egui::Event::Text("120 sans".into()));
    settle(&mut window);
    assert_eq!(offered(&window), ["Sans 120"], "both words are in the name");
    assert_eq!(names(&window, "FIXED WIDTH"), [""; 0]);
    window.get_by_label("OTHER FONTS");
    assert!(says(&window, "does not line up"));
    press(&mut window, Modifiers::COMMAND, Key::A);
    window.event(egui::Event::Text("O 20".into()));
    settle(&mut window);
    assert_eq!(offered(&window), ["Mono 20"], "whatever case it is typed in");
}

#[test]
fn the_list_for_the_interface_begins_with_the_font_used_without_a_choice() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = settings_open(dir.path());
    let default = crate::fonts::default_ui_face();
    if let Some(face) = &default {
        window.state_mut().catalog.push(Family { regular: face.clone(), strong: None, fixed_pitch: false });
    }
    window.state_mut().preferences.settings.ui_font = None;
    click(&mut window, "Interface font");
    let first = default.map_or("Ubuntu Light (bundled)".to_owned(), |face| face.family);
    window.get_by_label("Ubuntu Light (bundled)");
    let top = |name: &str| window.query_all_by(|node| node.label().as_deref() == Some(name)).map(|node| node.rect().top()).fold(f32::MAX, f32::min);
    assert!(top(&first) <= top("Ubuntu Light (bundled)") && top("Ubuntu Light (bundled)") < top("Mono 1"));
}

#[test]
fn a_font_is_found_and_chosen_with_the_keyboard_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = settings_open(dir.path());
    diff_font(&window).focus();
    window.step();
    press(&mut window, Modifiers::NONE, Key::Enter);
    window.event(egui::Event::Text("mono 1".into()));
    settle(&mut window);
    assert_eq!(offered(&window).len(), 11, "Mono 1 and Mono 10 to 19");
    press(&mut window, Modifiers::NONE, Key::ArrowDown);
    press(&mut window, Modifiers::NONE, Key::ArrowDown);
    press(&mut window, Modifiers::NONE, Key::ArrowUp);
    assert_eq!(mono_font(&window), None, "nothing is chosen on the way");
    press(&mut window, Modifiers::NONE, Key::Enter);
    assert_eq!(mono_font(&window), Some("Mono 10"));
    assert_eq!(offered(&window), [""; 0], "the list has closed");
    assert!(diff_font(&window).is_focused(), "and the keyboard is where it was");
    assert_eq!(diff_font(&window).value().as_deref(), Some("Mono 10"));

    // Opened again, it begins at that font and not at the top.
    press(&mut window, Modifiers::NONE, Key::Enter);
    press(&mut window, Modifiers::NONE, Key::ArrowDown);
    press(&mut window, Modifiers::NONE, Key::Enter);
    assert_eq!(mono_font(&window), Some("Mono 11"));
}

#[test]
fn esc_closes_the_font_list_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = settings_open(dir.path());
    click(&mut window, "Diff font");
    press(&mut window, Modifiers::NONE, Key::ArrowDown);
    press(&mut window, Modifiers::NONE, Key::Escape);
    assert_eq!(offered(&window), [""; 0]);
    assert_eq!(mono_font(&window), None);
    assert!(diff_font(&window).is_focused());
    assert!(window.state().show_find && window.state().show_settings);
    press(&mut window, Modifiers::NONE, Key::Escape);
    assert!(!window.state().show_find, "the next one is for the window again");
}

/// Hundreds of fonts are a list of a dozen lines, and the marked one is always
/// among them.
#[test]
fn the_arrows_scroll_a_long_list_and_a_screen_reader_follows_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = settings_open(dir.path());
    click(&mut window, "Diff font");
    let marked = |window: &Window| {
        let root = window.root();
        let focused = root.accesskit_node().tree_state.focus().unwrap();
        focused.label()
    };
    assert_eq!(marked(&window).as_deref(), Some("Search fonts"));
    assert!(offered(&window).len() <= 14);
    for (key, times, expected) in [
        (Key::ArrowDown, 1, "Mono 1"), (Key::PageDown, 1, "Mono 12"), (Key::PageDown, 2, "Sans 14"),
        (Key::ArrowUp, 3, "Sans 11"), (Key::PageUp, 9, "Hack (bundled)"), (Key::PageDown, 40, "Sans 300"),
    ] {
        for _ in 0..times {
            window.key_press(key);
            window.step();
        }
        settle(&mut window);
        assert_eq!(marked(&window).as_deref(), Some(expected));
        assert!(offered(&window).contains(&expected.to_owned()) && offered(&window).len() <= 14, "{:?}", offered(&window));
    }
    window.event(egui::Event::Text("mono".into()));
    settle(&mut window);
    assert_eq!(marked(&window).as_deref(), Some("Search fonts"), "typing is read out letter by letter");
}

/// Draw frames until the names on screen are pictures, and return how many
/// pictures there are.
fn wait_for_names(window: &mut Window) -> usize {
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        let list = window.state().font_list.as_ref().unwrap();
        if list.is_drawn() {
            return list.drawn_names();
        }
        assert!(Instant::now() < deadline, "only {} names are drawn", list.drawn_names());
        window.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn only_the_names_on_screen_are_drawn_and_few_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = settings_open(dir.path());
    let textures = |window: &Window| window.ctx.tex_manager().read().num_allocated();
    let before = textures(&window);
    click(&mut window, "Diff font");
    let first = wait_for_names(&mut window);
    assert!((10..=14).contains(&first), "{first} names are drawn, and 321 are offered");
    for _ in 0..9 {
        press(&mut window, Modifiers::NONE, Key::PageDown);
        let drawn = wait_for_names(&mut window);
        assert!(drawn <= DRAWN_NAMES_LIMIT, "{drawn} names are kept");
    }
    press(&mut window, Modifiers::NONE, Key::Escape);
    assert!(window.state().font_list.is_none());
    window.step();
    assert_eq!(textures(&window), before, "a closed list keeps no pictures");
}
