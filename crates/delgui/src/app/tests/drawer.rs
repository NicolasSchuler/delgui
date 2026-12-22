//! The Settings drawer, used the way a person does: what each control changes, the
//! way back to the defaults, what is off while a result is built, and where Esc and
//! the keyboard go.

use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

use super::window::{Window, click, file, is_on, names, open, open_sized, plain, press, says, settle, text};
use super::*;
use crate::fonts::Face;

/// Two files, and a drawer with something to choose in each of its lists.
fn drawer(dir: &Path, settings: Settings, launch: Launch) -> Window {
    let files = vec![file(dir, "a.txt", "one\ntwo\n"), file(dir, "b.txt", "one\nthree\n")];
    let mut window = open(Settings { settings_open: true, ..settings }, Launch { files, ..launch });
    let path = dir.join("Hack.ttf");
    std::fs::write(&path, &egui::FontDefinitions::default().font_data["Hack"].font).unwrap();
    let app = window.state_mut();
    app.catalog = vec![Family {
        regular: Face { family: "Some Mono".into(), path, index: 0 }, strong: None, fixed_pitch: true,
    }];
    (app.catalog_started, app.catalog_rx) = (true, None);
    app.preferences.themes = vec![("Nord".into(), true), ("GitHub".into(), false)];
    app.preferences.gitconfig.features = [("review".to_owned(), [("syntax-theme".to_owned(), "Nord".to_owned())].into())].into();
    settle(&mut window);
    window
}

/// What can be pressed, dragged or typed into in the drawer: everything there is
/// from its close button to its last one.
fn controls(window: &Window) -> Vec<String> {
    let all: Vec<_> = window.get_all_by(|_| true).map(|node| node.accesskit_node())
        .filter(|node| matches!(
            node.role(),
            Role::Button | Role::CheckBox | Role::RadioButton | Role::ComboBox | Role::Slider | Role::SpinButton | Role::TextInput
        ))
        .filter_map(|node| node.label()).collect();
    let place = |name: &str| all.iter().position(|label| label == name).unwrap_or_else(|| panic!("no {name:?} in {all:?}"));
    all[place("Close settings")..=place("Reset to defaults…")].to_vec()
}

/// A window with room to spare changes nothing in the drawer. A row that centres
/// itself in all the room that is left would be far below the others.
#[test]
fn a_tall_window_does_not_pull_the_rows_of_the_drawer_apart() {
    let rows = |height: f32| {
        let settings = Settings { settings_open: true, ..plain() };
        let mut window = open_sized(Vec2::new(1240.0, height), settings, Launch::default());
        settle(&mut window);
        controls(&window).into_iter()
            .map(|name| (window.get_all_by_label(&name).map(|node| node.rect()).collect::<Vec<_>>(), name))
            .collect::<Vec<_>>()
    };
    assert_eq!(rows(2100.0), rows(860.0));
}

fn focused(window: &Window) -> Option<String> {
    window.query_by(|node| node.is_focused()).and_then(|node| node.accesskit_node().label())
}

/// Type into the field or the number of this name, and leave it with Return.
fn enter(window: &mut Window, role: Role, name: &str, typed: &str) {
    window.get_by_role_and_label(role, name).focus();
    window.step();
    window.event(egui::Event::Text(typed.into()));
    window.step();
    press(window, Modifiers::NONE, Key::Enter);
}

/// What the question before a reset says it would change.
fn asked(window: &mut Window) -> Vec<String> {
    click(window, "Reset to defaults…");
    let Some(Dialog::ResetSettings { changes }) = &window.state().dialog else { panic!("it does not ask") };
    assert!(says(window, &changes.join(", ")), "the question does not name {changes:?}");
    changes.iter().map(|name| (*name).to_owned()).collect()
}

struct Nowhere;

impl eframe::Storage for Nowhere {
    fn get_string(&self, _: &str) -> Option<String> { None }
    fn set_string(&mut self, _: &str, _: String) { panic!("the profile is the only store") }
    fn remove_string(&mut self, _: &str) {}
    fn flush(&mut self) {}
}

/// Every control in the drawer, with the preference that it is for.
#[test]
fn every_control_changes_what_it_says_a_restart_keeps_it_and_a_reset_brings_it_back() {
    type Act = fn(&mut Window);
    let acts: [(&str, &str, Act); 17] = [
        ("App theme: ", "App theme", |window| click(window, "App theme: Light")),
        ("Interface font", "Interface font", |window| {
            click(window, "Interface font");
            click(window, "Some Mono");
        }),
        ("Interface size", "Interface size", |window| {
            window.get_by_role_and_label(Role::Slider, "Interface size").focus();
            press(window, Modifiers::NONE, Key::ArrowRight);
        }),
        ("Interface size in points", "Interface size", |window| enter(window, Role::SpinButton, "Interface size in points", "14")),
        ("Diff font", "Diff font", |window| {
            click(window, "Diff font");
            click(window, "Some Mono");
        }),
        ("Diff size", "Diff size", |window| {
            window.get_by_role_and_label(Role::Slider, "Diff size").focus();
            press(window, Modifiers::NONE, Key::ArrowLeft);
        }),
        ("Diff size in points", "Diff size", |window| enter(window, Role::SpinButton, "Diff size in points", "11")),
        ("Syntax theme", "Syntax theme", |window| {
            click(window, "Syntax theme");
            click(window, "GitHub");
        }),
        ("Show context: ", "Show", |window| click(window, "Show context: Whole file")),
        ("Whitespace: ", "Whitespace", |window| click(window, "Whitespace: Ignore all")),
        ("Ignore blank lines", "Ignore blank lines", |window| click(window, "Ignore blank lines")),
        ("Ignore Windows line endings", "Ignore Windows line endings", |window| click(window, "Ignore Windows line endings")),
        ("Ignore lines matching regular expression", "Ignore lines matching", |window| {
            enter(window, Role::TextInput, "Ignore lines matching regular expression", "^#");
        }),
        ("Highlight: ", "Highlight", |window| click(window, "Highlight: Words")),
        ("Hunk headers", "Hunk headers", |window| click(window, "Hunk headers")),
        ("review", "Features from your gitconfig", |window| click(window, "review")),
        ("Use my [delta] gitconfig", "Use my [delta] gitconfig", |window| click(window, "Use my [delta] gitconfig")),
    ];

    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("app.ron");
    let launch = Launch { settings_file: Some(profile.clone()), ..Launch::default() };
    let mut window = drawer(dir.path(), Settings::default(), launch);
    // A new control needs a line in the list above.
    let is = |control: &str, name: &str| if control.ends_with(": ") { name.starts_with(control) } else { name == control };
    let (known, others): (Vec<_>, Vec<_>) = controls(&window).into_iter()
        .partition(|name| acts.iter().any(|(control, ..)| is(control, name)));
    assert_eq!(others, ["Close settings", "Diagnostics", "Reset to defaults…"]);
    for (control, ..) in &acts {
        assert!(known.iter().any(|name| is(control, name)), "the drawer has no {control:?}");
    }
    assert!(window.get_by_label("Reset to defaults…").accesskit_node().is_disabled(), "there is nothing to reset");

    let defaults = window.state().persisted();
    let mut before = defaults.clone();
    let mut changed: Vec<&str> = Vec::new();
    for (control, preference, act) in acts {
        act(&mut window);
        let after = window.state().persisted();
        assert_eq!(before.differences(&after), [preference], "{control}");
        before = after;
        changed.push(preference);
    }
    eframe::App::save(window.state_mut(), &mut Nowhere);
    let loaded = Settings::load(Some(&profile));
    assert_eq!((loaded.original, loaded.notices), (before.clone(), Vec::new()));

    let mut named = asked(&mut window);
    click(&mut window, "Reset settings");
    assert_eq!(window.state().persisted(), defaults);
    changed.dedup();
    changed.sort_unstable();
    named.sort_unstable();
    assert_eq!(named, changed, "the question names other things than were changed");
    click(&mut window, "Undo reset");
    assert_eq!(window.state().persisted(), before);
}

/// The drawer's own settings are the ones it shows. The toolbar's modes, the place of
/// the result and the drawer itself are kept with them, but chosen elsewhere.
#[test]
fn a_reset_asks_first_and_leaves_what_is_not_in_the_drawer() {
    let dir = tempfile::tempdir().unwrap();
    let chosen = Settings {
        theme: ThemeChoice::Light, ui_pt: 15.0, context: Context::Tight, side_by_side: false, line_numbers: false, wrap: false,
        result_placement: ResultPlacement::Left, ..plain()
    };
    let mut window = drawer(dir.path(), chosen, Launch::default());
    let before = window.state().persisted();
    for answer in ["Cancel", "Esc", "Return"] {
        assert_eq!(asked(&mut window), ["App theme", "Interface size", "Show", "Use my [delta] gitconfig"]);
        assert_eq!(focused(&window).as_deref(), Some("Cancel Esc"), "Return would reset them");
        match answer {
            "Esc" => press(&mut window, Modifiers::NONE, Key::Escape),
            "Return" => press(&mut window, Modifiers::NONE, Key::Enter),
            _ => click(&mut window, "Cancel"),
        }
        assert!(!window.state().modal_active() && window.state().show_settings, "{answer}");
        assert_eq!(window.state().persisted(), before, "{answer}");
        assert_eq!(names(&window, "Undo reset"), [""; 0], "{answer}");
    }

    asked(&mut window);
    click(&mut window, "Reset settings");
    let kept = Settings {
        side_by_side: false, line_numbers: false, wrap: false, result_placement: ResultPlacement::Left,
        settings_open: true, features: Some(Vec::new()), ..Settings::default()
    };
    assert_eq!(window.state().persisted(), kept);
    // The diff follows at once.
    let options = window.state().effective_options();
    assert!(options.inherit_gitconfig && !options.side_by_side && options.context == Context::default().lines());
}

/// With the gitconfig back on, delta draws side by side whatever the toolbar says. So
/// that is a consequence of the reset, and the question has it.
#[test]
fn a_reset_that_turns_the_gitconfig_on_names_the_modes_it_brings_along() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = drawer(dir.path(), Settings { side_by_side: false, theme: ThemeChoice::System, ..plain() }, Launch::default());
    let gitconfig = &mut window.state_mut().preferences.gitconfig;
    gitconfig.settings.insert("side-by-side".into(), "true".into());
    gitconfig.active = vec!["review".into()];
    let before = window.state().persisted();
    assert_eq!(asked(&mut window), ["Use my [delta] gitconfig", "Side by side"]);
    click(&mut window, "Reset settings");
    assert!(is_on(&window, "Side by side") && is_on(&window, "review"));
    click(&mut window, "Undo reset");
    assert!(!is_on(&window, "Side by side"));
    assert_eq!(window.state().persisted(), before);
}

#[test]
fn undoing_a_reset_keeps_what_was_chosen_since_and_ends_with_the_drawer() {
    let dir = tempfile::tempdir().unwrap();
    let chosen = Settings { ui_pt: 15.0, mono_pt: 20.0, ..plain() };
    let mut window = drawer(dir.path(), chosen, Launch::default());
    let before = window.state().persisted();
    asked(&mut window);
    click(&mut window, "Reset settings");
    click(&mut window, "App theme: Light");
    click(&mut window, "Wrap");
    enter(&mut window, Role::SpinButton, "Diff size in points", "10");
    click(&mut window, "Undo reset");
    assert_eq!(window.state().persisted(), Settings { theme: ThemeChoice::Light, wrap: false, mono_pt: 10.0, ..before });

    asked(&mut window);
    click(&mut window, "Reset settings");
    window.get_by_label("Undo reset");
    click(&mut window, "Close settings");
    click(&mut window, "Settings");
    assert_eq!(names(&window, "Undo reset"), [""; 0], "it is still offered after closing");
}

#[test]
fn after_a_reset_by_keyboard_the_next_return_can_undo_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = drawer(dir.path(), Settings { ui_pt: 15.0, ..plain() }, Launch::default());
    let before = window.state().persisted();
    window.get_by_label("Reset to defaults…").focus();
    press(&mut window, Modifiers::NONE, Key::Enter);
    assert_eq!(focused(&window).as_deref(), Some("Cancel Esc"));
    press(&mut window, Modifiers::SHIFT, Key::Tab);
    assert_eq!(focused(&window).as_deref(), Some("Reset settings"));
    press(&mut window, Modifiers::NONE, Key::Enter);
    assert_eq!(focused(&window).as_deref(), Some("Undo reset"));
    press(&mut window, Modifiers::NONE, Key::Enter);
    assert_eq!(window.state().persisted(), before);
    assert_eq!(focused(&window).as_deref(), Some("Reset to defaults…"));
}

/// A take has to copy a difference exactly, so these do not count while a result is
/// built. Left enabled, they would look like switches that are broken.
#[test]
fn what_has_no_effect_while_a_result_is_built_is_off_says_why_and_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let chosen = Settings {
        context: Context::Whole, whitespace: Whitespace::All, granularity: Granularity::Line, ignore_blank_lines: true,
        ignore_cr_at_eol: true, ignore_matching: "^#".into(), hunk_headers: true, ..plain()
    };
    let mut window = drawer(dir.path(), chosen, Launch { combine: true, ..Launch::default() });
    let before = window.state().persisted();
    let pattern = |window: &Window| window.get_by_label("Ignore lines matching regular expression").value().unwrap_or_default();
    let rows = [
        ("Show context: Differences only", "Show context: Whole file"), ("Whitespace: Exact", "Whitespace: Ignore all"),
        ("", "Ignore blank lines"), ("", "Ignore Windows line endings"), ("", "Hunk headers"),
    ];
    assert!(window.state().merging());
    for (in_effect, chosen) in rows {
        assert!(in_effect.is_empty() || is_on(&window, in_effect), "{in_effect} is what the result is built with");
        assert!(!is_on(&window, chosen), "{chosen} looks as if it had an effect");
        for name in [in_effect, chosen].into_iter().filter(|name| !name.is_empty()) {
            let node = window.get_by_label(name).accesskit_node();
            assert!(node.is_disabled(), "{name} can be pressed");
            assert!(node.description().is_some_and(|why| why.contains("while you build a result")), "{name}: {:?}", node.description());
        }
    }
    let field = window.get_by_label("Ignore lines matching regular expression").accesskit_node();
    assert!(field.is_disabled() && field.description().is_some_and(|why| why.contains("while you build a result")));
    assert_eq!(pattern(&window), "");
    // Highlight is about colour only, so it stays a choice.
    assert!(is_on(&window, "Highlight: Whole lines"));
    click(&mut window, "Highlight: Words");
    assert_eq!(window.state().persisted(), Settings { granularity: Granularity::Word, ..before.clone() });

    click(&mut window, "Stop building");
    assert!(!window.state().merging());
    for (in_effect, chosen) in rows {
        assert!(in_effect.is_empty() || !is_on(&window, in_effect));
        assert!(is_on(&window, chosen) && !window.get_by_label(chosen).accesskit_node().is_disabled(), "{chosen} did not come back");
    }
    assert_eq!(pattern(&window), "^#");
}

/// Whoever reports a wrong diff needs these, and nobody needs them to choose a theme.
#[test]
fn the_command_and_the_versions_are_folded_away_until_they_are_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = drawer(dir.path(), plain(), Launch::default());
    let version = window.state().delta.version_string.clone();
    let shown = |window: &Window| {
        ["git '--no-pager'", concat!("delgui ", env!("CARGO_PKG_VERSION")), &version].map(|part| says(window, part))
    };
    let fold = |window: &Window| window.get_by_label("Diagnostics").accesskit_node().data().is_expanded();
    assert_eq!((shown(&window), fold(&window)), ([false; 3], Some(false)));
    window.get_by_label("Diagnostics").focus();
    press(&mut window, Modifiers::NONE, Key::Enter);
    assert_eq!((shown(&window), fold(&window)), ([true; 3], Some(true)));
    window.get_by_label("Copy pipeline shape").scroll_to_me();
    settle(&mut window);
    let command = window::copied(&mut window, "Copy pipeline shape");
    assert_eq!(command, window.state().command_line());
}

/// Typing is over with the first Esc. It must not take the drawer along.
#[test]
fn esc_leaves_a_field_first_then_closes_settings_and_gives_the_keyboard_back() {
    let dir = tempfile::tempdir().unwrap();
    for (role, name) in [(Role::TextInput, "Ignore lines matching regular expression"), (Role::SpinButton, "Diff size in points")] {
        let mut window = drawer(dir.path(), Settings { settings_open: false, ..plain() }, Launch::default());
        click(&mut window, "Close settings");
        let editor = "Panel A editor, a.txt";
        window.get_by_label(editor).focus();
        window.step();
        press(&mut window, Modifiers::COMMAND, Key::Comma);
        assert!(window.state().show_settings);
        window.get_by_role_and_label(role, name).focus();
        window.step();
        window.event(egui::Event::Text("9".into()));
        press(&mut window, Modifiers::NONE, Key::Escape);
        assert!(window.state().show_settings, "Esc in {name} closed the drawer");
        assert_eq!(focused(&window), None, "{name}");
        press(&mut window, Modifiers::NONE, Key::Escape);
        assert!(!window.state().show_settings, "the second Esc did nothing after {name}");
        assert_eq!(focused(&window).as_deref(), Some(editor), "{name}");
        window.event(egui::Event::Text("typed ".into()));
        settle(&mut window);
        assert!(text(&window, 0).contains("typed "));
    }
}

#[test]
fn the_keyboard_goes_back_to_where_settings_was_opened_from_unless_it_is_elsewhere() {
    let dir = tempfile::tempdir().unwrap();
    for (inside, closed_with, back) in [
        (Some("Hunk headers"), Key::Escape, "Settings"), (Some("Hunk headers"), Key::Comma, "Settings"),
        (Some("Close settings"), Key::Enter, "Settings"), (Some("Numbers"), Key::Escape, "Numbers"), (None, Key::Escape, "Settings"),
    ] {
        let mut window = drawer(dir.path(), plain(), Launch::default());
        click(&mut window, "Close settings");
        window.get_by_role_and_label(Role::Button, "Settings").focus();
        press(&mut window, Modifiers::NONE, Key::Enter);
        assert!(window.state().show_settings);
        if let Some(inside) = inside {
            window.get_by_label(inside).focus();
            window.step();
        }
        press(&mut window, if closed_with == Key::Comma { Modifiers::COMMAND } else { Modifiers::NONE }, closed_with);
        assert!(!window.state().show_settings, "{closed_with:?} on {inside:?}");
        assert_eq!(focused(&window).as_deref(), Some(back), "{closed_with:?} on {inside:?}");
    }
}

#[test]
fn esc_closes_one_thing_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = drawer(dir.path(), plain(), Launch::default());
    window.state_mut().open_find();
    settle(&mut window);
    let open = |window: &Window| (egui::Popup::is_any_open(&window.ctx), window.state().show_find, window.state().show_settings);
    for menu in ["Syntax theme", "Panel B options"] {
        click(&mut window, menu);
        assert_eq!(open(&window), (true, true, true), "{menu}");
        press(&mut window, Modifiers::NONE, Key::Escape);
        assert_eq!(open(&window), (false, true, true), "{menu}");
    }
    press(&mut window, Modifiers::NONE, Key::Escape);
    assert_eq!(open(&window), (false, false, true));
    // A question over the drawer is answered first as well.
    click(&mut window, "Reset to defaults…");
    press(&mut window, Modifiers::NONE, Key::Escape);
    assert!(!window.state().modal_active() && window.state().show_settings);
    press(&mut window, Modifiers::NONE, Key::Escape);
    assert_eq!(open(&window), (false, false, false));
}

/// Over the diff in a narrow window it is another kind of area to egui.
#[test]
fn esc_closes_settings_that_lie_over_a_narrow_window() {
    let mut window = open_sized(Vec2::new(720.0, 480.0), plain(), Launch::default());
    window.get_by_label("Settings").focus();
    press(&mut window, Modifiers::NONE, Key::Enter);
    window.get_by_label("Ignore blank lines").focus();
    window.step();
    press(&mut window, Modifiers::NONE, Key::Escape);
    assert!(!window.state().show_settings);
    assert_eq!(focused(&window).as_deref(), Some("Settings"));
}
