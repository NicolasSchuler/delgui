use egui_kittest::kittest::{NodeT as _, Queryable as _};

use super::window::{Window, click, is_on, plain, show};
use super::*;

/// After the toolbar turned Side by side off -- which switches inheritance
/// off -- ticking the gitconfig back on drew two columns under a toolbar
/// still saying one, left the override notice up, and reset the presets.
#[test]
fn resuming_the_gitconfig_brings_the_toolbar_notice_and_presets_with_it() {
    let ctx = egui::Context::default();
    let mut app = test_app();
    app.preferences.gitconfig = DeltaConfig::default();
    app.preferences.gitconfig.settings.insert("side-by-side".into(), "true".into());
    for preset in ["plain", "blue-additions"] {
        app.preferences.gitconfig.features.insert(preset.into(), Default::default());
    }
    app.preferences.gitconfig.active = vec!["plain".into()];
    app.preferences.settings.inherit_gitconfig = true;
    app.preferences.settings.side_by_side = true;
    // The user's own choice of presets, not the gitconfig's.
    app.preferences.features = ["blue-additions".to_string()].into_iter().collect();

    app.handle_keys(&ctx, vec![Action::ToggleSideBySide]);
    assert!(!app.preferences.settings.inherit_gitconfig && !app.preferences.settings.side_by_side);
    assert!(app.preferences.features.is_empty(), "no preset applies without the gitconfig");
    assert_eq!(said(&mut app), [VIEW_OVERRIDES_GITCONFIG]);

    app.preferences.settings.inherit_gitconfig = true;
    app.resume_gitconfig();
    assert!(app.preferences.settings.side_by_side, "the toolbar must show the two columns delta will draw");
    assert!(app.effective_options().to_args().contains(&"--side-by-side".into()));
    assert_eq!(app.current_messages(), [], "the override notice is no longer true");
    assert_eq!(app.preferences.features.iter().collect::<Vec<_>>(), ["blue-additions"]);

    // Some other message is not this one's to clear, and a first switch-on
    // with nothing set aside still starts from the gitconfig's own list.
    app.preferences.features.clear();
    app.messages.report(About::Note, Tone::Info, "something else", None);
    app.resume_gitconfig();
    assert_eq!(said(&mut app), ["something else"]);
    assert_eq!(app.preferences.features.iter().collect::<Vec<_>>(), ["plain"]);
}

#[test]
fn view_toggles_preserve_unrelated_gitconfig_settings() {
    let ctx = egui::Context::default();
    for action in [Action::ToggleSideBySide, Action::ToggleLineNumbers, Action::ToggleWrap] {
        let mut app = test_app();
        app.preferences.gitconfig = DeltaConfig::default();
        app.preferences.gitconfig.settings.insert("syntax-theme".into(), "GitHub".into());
        app.preferences.features.push("decorations".into());
        app.handle_keys(&ctx, vec![action]);
        assert!(app.preferences.settings.inherit_gitconfig, "{action:?} dropped unrelated settings");
        assert!(app.preferences.features.iter().any(|name| name == "decorations"));
    }
    let mut app = test_app();
    app.preferences.gitconfig = DeltaConfig::default();
    app.preferences.gitconfig.settings.insert("side-by-side".into(), "true".into());
    app.preferences.settings.side_by_side = true;
    app.handle_keys(&ctx, vec![Action::ToggleSideBySide]);
    assert!(!app.preferences.settings.inherit_gitconfig, "delta cannot negate inherited side-by-side");

    let mut app = test_app();
    app.preferences.gitconfig = DeltaConfig::default();
    app.preferences.gitconfig.settings.insert("line-numbers".into(), "true".into());
    app.preferences.settings.line_numbers = true;
    app.preferences.settings.side_by_side = true;
    app.handle_keys(&ctx, vec![Action::ToggleLineNumbers]);
    assert!(app.preferences.settings.inherit_gitconfig, "empty side-by-side number formats suffice");
    app.preferences.settings.side_by_side = false;
    app.preferences.settings.line_numbers = true;
    app.handle_keys(&ctx, vec![Action::ToggleLineNumbers]);
    assert!(!app.preferences.settings.inherit_gitconfig, "unified numbers have no negative flag");

    let mut app = test_app();
    app.preferences.gitconfig = DeltaConfig::default();
    app.preferences.gitconfig.settings.insert("line-numbers".into(), "true".into());
    app.preferences.settings.side_by_side = true;
    app.preferences.settings.line_numbers = false;
    app.handle_keys(&ctx, vec![Action::ToggleSideBySide]);
    assert!(!app.preferences.settings.inherit_gitconfig, "unified mode must preserve Numbers off");

    for limit in ["0", "5"] {
        let mut app = test_app();
        app.preferences.gitconfig = DeltaConfig::default();
        app.preferences.gitconfig.settings.insert("wrap-max-lines".into(), limit.into());
        app.preferences.settings.wrap = false;
        let off = app.effective_options();
        assert!(off.to_args().contains(&"--wrap-max-lines=0".into()));
        app.handle_keys(&ctx, vec![Action::ToggleWrap]);
        assert!(app.preferences.settings.inherit_gitconfig);
        let on = app.effective_options();
        assert!(on.to_args().contains(&format!("--wrap-max-lines={}", delgui_core::fit::MIN_WRAP_LINES)));
        assert_ne!(on.fingerprint(), off.fingerprint());
        app.handle_keys(&ctx, vec![Action::ToggleWrap]);
        assert_eq!(app.effective_options().fingerprint(), off.fingerprint());
    }
}

/// A restart has nothing but the saved preferences. One that is not handed on
/// keeps its tick and changes nothing.
#[test]
fn every_saved_choice_about_the_diff_reaches_git_or_delta() {
    type Choose = fn(&mut Settings);
    let asked = |settings: Settings| {
        let themes = vec![("Nord".into(), true)];
        App::new_with_environment(test_delta(), settings, Launch::default(), themes, DeltaConfig::default())
            .effective_options().fingerprint()
    };
    let default = asked(Settings::default());
    let choices: [(&str, Choose); 12] = [
        ("side_by_side", |saved| saved.side_by_side ^= true),
        ("line_numbers", |saved| saved.line_numbers ^= true),
        ("wrap", |saved| saved.wrap ^= true),
        ("hunk_headers", |saved| saved.hunk_headers ^= true),
        ("context", |saved| saved.context = Context::Whole),
        ("whitespace", |saved| saved.whitespace = Whitespace::All),
        ("granularity", |saved| saved.granularity = Granularity::Word),
        ("ignore_blank_lines", |saved| saved.ignore_blank_lines ^= true),
        ("ignore_cr_at_eol", |saved| saved.ignore_cr_at_eol ^= true),
        ("ignore_matching", |saved| saved.ignore_matching = "^//".into()),
        ("syntax_theme", |saved| saved.syntax_theme = Some("Nord".into())),
        ("inherit_gitconfig", |saved| saved.inherit_gitconfig ^= true),
    ];
    let mut seen = vec![default];
    for (name, choose) in choices {
        let mut saved = Settings::default();
        choose(&mut saved);
        let asked = asked(saved);
        assert!(!seen.contains(&asked), "{name} changes nothing: {asked:?}");
        seen.push(asked);
    }
}

/// delta wraps side by side only. In one column the toggle would change nothing
/// that anyone can see.
#[test]
fn wrap_is_disabled_in_one_column_and_says_why() {
    let mut app = test_app();
    let ctx = diff_test_context(&app);
    ctx.enable_accesskit();
    let wrap = |app: &mut App| control(&app_ui_test_pass(app, &ctx, Vec::new()), "Wrap").1;
    assert!(!wrap(&mut app).is_disabled());

    app.handle_keys(&ctx, vec![Action::ToggleSideBySide]);
    let button = wrap(&mut app);
    assert!(button.is_disabled());
    assert_eq!(button.description(), Some(ONE_COLUMN_NEVER_WRAPS));
    app.handle_keys(&ctx, vec![Action::ToggleWrap]);
    assert!(app.preferences.settings.wrap, "its shortcut still changed the setting");

    app.handle_keys(&ctx, vec![Action::ToggleSideBySide]);
    let button = wrap(&mut app);
    assert!(!button.is_disabled());
    assert_eq!(button.toggled(), Some(egui::accesskit::Toggled::True), "the choice has to come back");
}

/// A window with its background, the themes delta knows and what the user's
/// configuration and `BAT_THEME` say.
fn themed_app(appearance: Appearance, configured: Option<&str>, bat_theme: Option<&str>) -> App {
    let mut app = test_app();
    app.preferences.appearance = Some(appearance);
    app.preferences.themes = [
        ("Dracula", true), ("GitHub", false), ("Monokai Extended", true), ("Solarized (light)", false), ("ansi", true),
    ].map(|(name, dark)| (name.to_owned(), dark)).into();
    if let Some(name) = configured {
        app.preferences.gitconfig.settings.insert("syntax-theme".into(), name.into());
    }
    app.preferences.gitconfig.bat_theme = bat_theme.map(str::to_owned);
    app
}

/// A dark theme's colours on a white background, or delta's dark default in
/// place of a theme it does not know, are close to invisible.
#[test]
fn an_inherited_theme_that_does_not_suit_the_window_gives_way_to_deltas_default() {
    use Appearance::{Dark, Light};
    let (dark, light) = (Some("Monokai Extended"), Some("GitHub"));
    for (appearance, configured, bat_theme, used) in [
        (Light, Some("Dracula"), None, light),
        (Dark, Some("Solarized (light)"), None, dark),
        (Light, None, Some("Dracula"), light),
        (Light, Some("no-such-theme"), None, light),
        (Dark, None, Some("no-such-theme"), dark),
        // Names are case-sensitive in delta.
        (Dark, Some("dracula"), None, dark),
        (Light, Some(""), None, light),
        // One that suits the window is delta's to read, and nothing is stated.
        (Dark, Some("Dracula"), None, None),
        (Light, None, Some("Solarized (light)"), None),
        (Light, None, None, None),
        // The gitconfig wins over the variable, here as in delta.
        (Light, Some("GitHub"), Some("Dracula"), None),
        (Light, Some("Dracula"), Some("GitHub"), light),
        // These two have no background of their own.
        (Light, Some("ansi"), None, None),
        (Light, Some("none"), None, None),
    ] {
        let app = themed_app(appearance, configured, bat_theme);
        assert_eq!(
            app.effective_options().syntax_theme.as_deref(), used,
            "{appearance:?} window, gitconfig {configured:?}, BAT_THEME {bat_theme:?}",
        );
    }

    // Set by a preset, and only while that preset is ticked.
    let mut app = themed_app(Light, None, None);
    let preset = [("syntax-theme".to_owned(), "Dracula".to_owned())].into();
    app.preferences.gitconfig.features.insert("night".into(), preset);
    assert_eq!(app.effective_options().syntax_theme, None);
    app.preferences.features = vec!["night".into()];
    assert_eq!(app.effective_options().syntax_theme.as_deref(), light);

    // Without delta's list there is no telling which themes it knows.
    let mut app = themed_app(Light, Some("Dracula"), None);
    app.preferences.themes.clear();
    assert_eq!(app.effective_options().syntax_theme, None);
}

#[test]
fn a_theme_picked_in_settings_is_used_whatever_the_background() {
    for appearance in [Appearance::Dark, Appearance::Light] {
        for name in ["Dracula", "Solarized (light)"] {
            let mut app = themed_app(appearance, Some("no-such-theme"), Some("no-such-theme"));
            app.preferences.settings.syntax_theme = Some(name.into());
            assert_eq!(app.effective_options().syntax_theme.as_deref(), Some(name));
        }
    }
}

#[test]
fn a_picked_theme_made_for_the_other_background_is_pointed_out() {
    use Appearance::{Dark, Light};
    for (appearance, name, warning) in [
        (Light, "Dracula", Some("Dracula is a dark theme.")),
        (Dark, "GitHub", Some("GitHub is a light theme.")),
        (Dark, "Dracula", None),
        // It draws with the window's own colours, whichever background it is listed for.
        (Light, "ansi", None),
    ] {
        let mut app = themed_app(appearance, None, None);
        app.preferences.settings.syntax_theme = Some(name.into());
        let said = settings_texts(&mut app).into_iter().find(|text| text.contains(" is a "));
        assert_eq!(said.as_deref(), warning, "{name} in a {appearance:?} window");
    }
}

/// Unread, neither of them can be unsuitable.
#[test]
fn themes_from_outside_count_only_with_the_gitconfig() {
    let mut app = themed_app(Appearance::Light, Some("Dracula"), Some("Dracula"));
    app.preferences.settings.inherit_gitconfig = false;
    let options = app.effective_options();
    assert_eq!(options.syntax_theme, None);
    assert!(options.inherited.is_empty());
}

#[test]
fn settings_name_a_replaced_theme_and_how_to_keep_it() {
    let note = |app: &mut App| settings_texts(app).into_iter().find(|text| text.contains(" asks for "));
    let mut app = themed_app(Appearance::Dark, Some("Solarized (light)"), None);
    assert_eq!(note(&mut app).as_deref(), Some(
        "Your gitconfig asks for Solarized (light), a light theme. This dark window uses delta's default, \
         Monokai Extended. To use Solarized (light) anyway, pick it in the list."
    ));
    app.preferences.settings.syntax_theme = Some("Solarized (light)".into());
    assert_eq!(note(&mut app), None, "it is not replaced any more");

    let mut app = themed_app(Appearance::Dark, None, Some("no-such-theme"));
    assert_eq!(note(&mut app).as_deref(), Some(
        "BAT_THEME asks for no-such-theme, a theme delta does not know. This window uses delta's default, \
         Monokai Extended. You can pick another one in the list."
    ));
    assert_eq!(note(&mut themed_app(Appearance::Dark, Some("Dracula"), None)), None);
    assert_eq!(note(&mut themed_app(Appearance::Dark, Some(""), None)), None, "there is no name to give");
}

/// delgui has defaults of its own for a few options. The user's configuration
/// goes before them, whether it is a plain setting or in a ticked preset.
#[test]
fn an_option_set_in_the_gitconfig_is_not_stated_again() {
    let stated = |app: &App, option: &str| app.effective_options().to_args().iter().any(|arg| arg.contains(option));
    let set = |value: &str| -> delgui_core::config::Settings {
        [
            ("line-numbers-zero-style", value), ("line-numbers-left-format", value), ("keep-plus-minus-markers", "false"),
        ].map(|(key, value)| (key.to_owned(), value.to_owned())).into()
    };
    for (line_numbers, options) in [
        (true, vec!["--line-numbers-zero-style", "--line-numbers-left-format"]),
        (false, vec!["--keep-plus-minus-markers"]),
    ] {
        let mut app = test_app();
        app.preferences.settings.side_by_side = false;
        app.preferences.settings.line_numbers = line_numbers;
        for option in &options {
            assert!(stated(&app, option), "{option} is one of delgui's defaults");
        }
        app.preferences.gitconfig.settings = set("blue");
        for option in &options {
            assert!(!stated(&app, option), "{option} overrides the gitconfig");
        }
        app.preferences.gitconfig.settings.clear();
        app.preferences.gitconfig.features.insert("mine".into(), set("yellow"));
        for option in &options {
            assert!(stated(&app, option), "{option} gives way to a preset that is not ticked");
        }
        app.preferences.features = vec!["mine".into()];
        for option in &options {
            assert!(!stated(&app, option), "{option} overrides a ticked preset");
        }
    }
}

#[test]
fn disabled_gitconfig_never_reactivates_saved_features() {
    let app = test_app_with_settings(Settings {
        inherit_gitconfig: false,
        features: Some(vec!["private-preset".into()]),
        ..Settings::default()
    });
    assert!(app.preferences.features.is_empty());
    assert!(!app.preferences.settings.inherit_gitconfig);
    assert!(
        !app.effective_options()
            .to_args()
            .iter()
            .any(|arg| arg.contains("private-preset"))
    );
}

#[test]
fn an_explicit_empty_feature_selection_survives_startup() {
    let app = test_app_with_settings(Settings {
        features: Some(Vec::new()),
        ..Settings::default()
    });
    assert!(app.preferences.features.is_empty());
}

#[test]
fn a_saved_feature_removed_from_gitconfig_is_disabled() {
    let mut app = test_app_with_settings(Settings {
        features: Some(vec!["delgui-test-feature-that-does-not-exist".into()]),
        ..Settings::default()
    });
    assert!(app.preferences.features.is_empty());
    message(&mut app, "no longer defined");
}

#[test]
fn selected_features_are_persisted() {
    let mut app = test_app();
    app.preferences.features = ["chosen".to_string()].into_iter().collect();
    let mut storage = TestStorage::default();

    eframe::App::save(&mut app, &mut storage);
    let loaded: Settings = eframe::get_value(&storage, eframe::APP_KEY).unwrap();

    assert_eq!(loaded.features, Some(vec!["chosen".into()]));
}

#[test]
fn app_starts_with_the_fonts_main_already_installed() {
    let settings = Settings {
        ui_pt: 15.0,
        mono_pt: 14.0,
        ..Settings::default()
    };
    let expected = (settings.font_set(DEFAULT_TAB_WIDTH), 15.0, 14.0);
    let app = test_app_with_settings(settings);
    assert_eq!(app.installed, expected);
}

#[test]
fn a_removed_saved_feature_is_named() {
    let (quiet, loud) = ("quiet".to_string(), "loud".to_string());
    assert_eq!(features_gone_notice(&[]), None);
    assert_eq!(
        features_gone_notice(&[&quiet]).as_deref(),
        Some("The saved delta feature “quiet” is no longer defined by your gitconfig, so it was disabled."),
    );
    let both = features_gone_notice(&[&quiet, &loud]).unwrap();
    assert!(both.contains("“quiet”, “loud” are no longer defined"), "{both}");
}

/// Autosave and close both write through delgui's profile transaction.
#[test]
fn saving_rereads_the_preferences_file_another_window_wrote() {
    let dir = temp_path("two-windows");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("app.ron");
    let mut app = test_app_with_launch(test_delta(), Settings::default(), Launch {
        settings_file: Some(file.clone()), ..Launch::default()
    });
    let other_window = Settings { theme: ThemeChoice::Light, ..Settings::default() };
    let stored = HashMap::from([(
        eframe::APP_KEY.to_owned(), ron::ser::to_string(&other_window).unwrap(),
    )]);
    std::fs::write(&file, ron::ser::to_string(&stored).unwrap()).unwrap();

    app.preferences.settings.mono_pt = 20.0;
    let mut storage = TestStorage::default();
    eframe::App::save(&mut app, &mut storage);
    assert!(eframe::Storage::get_string(&storage, eframe::APP_KEY).is_none());
    let saved = Settings::load(Some(&file)).original;
    assert_eq!(saved.theme, ThemeChoice::Light, "the other window's change was overwritten");
    assert_eq!(saved.mono_pt, 20.0);

    // Once saved, this window's change is no longer news: if the other
    // window changes the same preference later, that is the newer choice.
    let later = Settings { mono_pt: 11.0, ..other_window };
    let stored = HashMap::from([(
        eframe::APP_KEY.to_owned(), ron::ser::to_string(&later).unwrap(),
    )]);
    std::fs::write(&file, ron::ser::to_string(&stored).unwrap()).unwrap();
    app.preferences.settings.wrap = !app.preferences.settings.wrap;
    eframe::App::save(&mut app, &mut storage);
    let saved = Settings::load(Some(&file)).original;
    assert_eq!((saved.mono_pt, saved.wrap), (11.0, app.preferences.settings.wrap));
    std::fs::remove_dir_all(dir).ok();
}

fn app_with_profile(file: &Path) -> App {
    let loaded = Settings::load(Some(file));
    test_app_with_launch(test_delta(), loaded.settings, Launch {
        settings_file: Some(file.into()),
        settings_before_repairs: Some(loaded.original),
        ..Launch::default()
    })
}

/// delta leaves out a name that nobody defined without a word, which can be a typing mistake.
#[test]
fn a_preset_without_a_section_says_whether_delta_knows_it() {
    let gitconfig = DeltaConfig { active: vec!["line-numbers".into(), "decorations".into()], ..DeltaConfig::default() };
    let settings = Settings { inherit_gitconfig: true, settings_open: true, ..plain() };
    let window = show(
        App::new_with_environment(test_delta(), settings, Launch::default(), Vec::new(), gitconfig), Vec2::new(1240.0, 860.0),
    );
    let hint = |name: &str| window.get_by_label(name).accesskit_node().description().unwrap_or_default();
    assert_eq!(hint("line-numbers"), "a preset built into delta");
    assert!(hint("decorations").ends_with("delta ignores it."), "{:?}", hint("decorations"));
}

/// One column without numbers, and whatever else the gitconfig wants.
fn one_column() -> Settings {
    Settings { side_by_side: false, line_numbers: false, inherit_gitconfig: true, features: Some(Vec::new()), ..plain() }
}

/// A window that found `settings` in its preferences file, under this gitconfig. All
/// of the Settings drawer has room in it.
fn started_with(settings: &Settings, gitconfig: DeltaConfig, file: &Path) -> Window {
    // A save writes only what has changed, so there must not be a file yet.
    let _ = std::fs::remove_file(file);
    settings.save_to(file, settings).unwrap();
    let loaded = Settings::load(Some(file));
    let launch = Launch { settings_file: Some(file.into()), settings_before_repairs: Some(loaded.original), ..Launch::default() };
    show(App::new_with_environment(test_delta(), loaded.settings, launch, Vec::new(), gitconfig), Vec2::new(1240.0, 1400.0))
}

/// What the preferences file holds after the window has saved.
fn saved(window: &mut Window) -> Settings {
    eframe::App::save(&mut **window.state_mut(), &mut TestStorage::default());
    let file = window.state().settings_file.clone();
    Settings { settings_open: false, ..Settings::load(file.as_deref()).original }
}

/// Whether Side by side and Numbers are on, as their buttons say.
fn view_modes(window: &Window) -> [bool; 2] {
    ["Side by side", "Numbers"].map(|name| is_on(window, name))
}

/// delta has no option that turns an inherited view mode off, so a button that says "off"
/// beside two columns is a wrong label. It took Wrap with it, and the count of cut lines.
#[test]
fn a_view_mode_from_the_gitconfig_shows_from_the_first_frame_and_is_not_saved_as_a_choice() {
    for (key, expected) in [("side-by-side", [true, false]), ("line-numbers", [false, true])] {
        let dir = tempfile::tempdir().unwrap();
        let mut gitconfig = DeltaConfig::default();
        gitconfig.settings.insert(key.into(), "true".into());
        let mut window = started_with(&one_column(), gitconfig, &dir.path().join("app.ron"));
        assert_eq!(view_modes(&window), expected, "{key}");
        let options = window.state().effective_options();
        assert_eq!([options.side_by_side, options.line_numbers], expected);

        // Written down, it would hold in every other repository as well.
        window.state_mut().preferences.settings.mono_pt = 20.0;
        assert_eq!(saved(&mut window), Settings { mono_pt: 20.0, ..one_column() });

        // Turned off here, it is a choice.
        click(&mut window, if expected[0] { "Side by side" } else { "Numbers" });
        assert_eq!(view_modes(&window), [false, false]);
        assert_eq!(saved(&mut window), Settings { mono_pt: 20.0, inherit_gitconfig: false, ..one_column() });
    }
}

/// The next window has to look like this one did at the end.
#[test]
fn a_view_mode_is_saved_as_soon_as_it_no_longer_comes_from_the_gitconfig_alone() {
    for (key, button, [side_by_side, line_numbers]) in [("side-by-side", "Side by side", [true, false]), ("line-numbers", "Numbers", [false, true])] {
        let dir = tempfile::tempdir().unwrap();
        let start = || {
            let mut gitconfig = DeltaConfig::default();
            gitconfig.settings.insert(key.into(), "true".into());
            let settings = Settings { settings_open: true, ..one_column() };
            started_with(&settings, gitconfig, &dir.path().join("app.ron"))
        };
        let on_without_the_gitconfig = Settings { side_by_side, line_numbers, inherit_gitconfig: false, ..one_column() };

        // Off, which ends the inheritance, and on again before anything was saved.
        let mut window = start();
        click(&mut window, button);
        click(&mut window, button);
        assert_eq!(saved(&mut window), on_without_the_gitconfig, "{key}");

        let mut window = start();
        click(&mut window, "Use my [delta] gitconfig");
        assert_eq!(view_modes(&window), [side_by_side, line_numbers]);
        assert_eq!(saved(&mut window), on_without_the_gitconfig, "{key}");

        // A reset is about what the drawer shows, so here the gitconfig is still the reason.
        let mut window = start();
        click(&mut window, "Reset to defaults…");
        click(&mut window, "Reset settings");
        assert_eq!(view_modes(&window), [side_by_side, line_numbers]);
        let after = saved(&mut window);
        assert_eq!((after.side_by_side, after.line_numbers, after.inherit_gitconfig), (false, false, true), "{key}");
        click(&mut window, "Undo reset");
        assert_eq!(view_modes(&window), [side_by_side, line_numbers]);
        assert_eq!(saved(&mut window), one_column(), "{key}");
    }
}

/// A preset is a choice, and what it brings along is not another one.
#[test]
fn a_view_mode_from_a_preset_is_saved_only_when_it_outlives_the_preset() {
    let dir = tempfile::tempdir().unwrap();
    let mut gitconfig = DeltaConfig::default();
    gitconfig.settings.insert("line-numbers".into(), "true".into());
    gitconfig.features.insert("wide".into(), [("side-by-side".to_owned(), "true".to_owned())].into());
    let mut window = started_with(&Settings { settings_open: true, ..one_column() }, gitconfig, &dir.path().join("app.ron"));
    click(&mut window, "wide");
    assert_eq!(view_modes(&window), [true, true]);
    assert_eq!(saved(&mut window), Settings { features: Some(vec!["wide".into()]), ..one_column() });
    click(&mut window, "wide");
    assert_eq!(view_modes(&window), [true, true], "the view stays as it is");
    assert_eq!(saved(&mut window), Settings { side_by_side: true, ..one_column() });

    // Side by side has an override for the numbers, so these are off and on by choice.
    click(&mut window, "Numbers");
    assert_eq!(saved(&mut window), Settings { side_by_side: true, ..one_column() });
    click(&mut window, "Numbers");
    assert_eq!(saved(&mut window), Settings { side_by_side: true, line_numbers: true, ..one_column() });
}

#[test]
fn a_save_without_a_change_leaves_the_file_alone() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("app.ron");
    let mut app = app_with_profile(&file);
    for mono_pt in [20.0, 21.0] {
        app.preferences.settings.mono_pt = mono_pt;
        eframe::App::save(&mut app, &mut TestStorage::default());
        assert_eq!(Settings::load(Some(&file)).original.mono_pt, mono_pt);
        // Without the file, a second write cannot go unnoticed.
        std::fs::remove_file(&file).unwrap();
        eframe::App::save(&mut app, &mut TestStorage::default());
        assert!(!file.exists(), "written again although nothing had changed");
    }
}

#[test]
fn a_save_that_failed_is_tried_again_without_another_change() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("delgui");
    let file = folder.join("app.ron");
    let mut app = app_with_profile(&file);
    app.preferences.settings.mono_pt = 20.0;
    std::fs::write(&folder, "in the way").unwrap();
    eframe::App::save(&mut app, &mut TestStorage::default());
    assert!(!file.exists());

    std::fs::remove_file(&folder).unwrap();
    eframe::App::save(&mut app, &mut TestStorage::default());
    assert_eq!(Settings::load(Some(&file)).original.mono_pt, 20.0);
}

/// Left as it is, it would be reported at every start.
#[test]
fn an_unreadable_profile_is_replaced_by_the_first_save() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("app.ron");
    std::fs::write(&file, "not a settings file").unwrap();
    let mut app = app_with_profile(&file);
    eframe::App::save(&mut app, &mut TestStorage::default());
    assert!(Settings::load(Some(&file)).notices.is_empty());
}

#[test]
fn opening_and_saving_a_profile_persists_missing_font_repairs() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("app.ron");
    let missing = fonts::Face {
        family: "Delgui Test Missing Font".into(),
        path: dir.path().join("uninstalled.ttf"),
        index: 0,
    };
    let original = Settings {
        ui_font: Some(missing.clone()),
        ui_font_strong: Some(missing.clone()),
        mono_font: Some(missing),
        ..Settings::default()
    };
    original.save_to(&file, &original).unwrap();
    let mut launch = Launch::default();
    let settings = launch.load_settings(Some(file.clone()));
    let fallback = settings.ui_font.clone();
    assert_ne!(fallback, original.ui_font);
    assert_eq!(launch.notices, ["interface", "diff"].map(|part| format!(
        "The {part} font Delgui Test Missing Font can no longer be read, so delgui went back to its default font."
    )));
    let mut app = test_app_with_launch(test_delta(), settings, launch);
    eframe::App::save(&mut app, &mut TestStorage::default());

    let again = Settings::load(Some(&file));
    let saved = again.original;
    assert_eq!(saved.ui_font, fallback);
    assert!(saved.ui_font_strong.is_none());
    assert!(saved.mono_font.is_none());
    assert_eq!(again.notices, [""; 0], "nothing is left to repair");
}

#[test]
fn catalog_scan_stays_idle_until_settings_opens_and_clears_on_disconnect() {
    let closed = test_app();
    assert!(!closed.catalog_started);
    assert!(closed.catalog_rx.is_none());

    let mut open = test_app_with_settings(Settings {
        settings_open: true,
        ..Settings::default()
    });
    assert!(!open.catalog_started);
    assert!(open.catalog_rx.is_none());

    let (tx, rx) = channel::<Vec<Family>>();
    drop(tx);
    open.catalog_started = true;
    open.catalog_rx = Some(rx);
    let ctx = egui::Context::default();
    open.poll_catalog(&ctx);
    assert!(open.catalog_rx.is_none());
}

#[test]
fn opening_settings_starts_catalog_scan_and_completion_requests_repaint() {
    let ctx = egui::Context::default();
    for _ in 0..3 {
        ctx.run_ui(Default::default(), |_ui| {}).textures_delta.clear();
    }
    assert!(!ctx.has_requested_repaint());
    let mut app = test_app();
    app.show_settings = true;
    app.ensure_catalog(&ctx);
    assert!(app.catalog_started);
    assert!(app.catalog_rx.is_some());

    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while Instant::now() < deadline && !ctx.has_requested_repaint() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(
        ctx.has_requested_repaint(),
        "font catalog completion never requested a repaint"
    );
    app.poll_catalog(&ctx);
    assert!(app.catalog_rx.is_none());
}
