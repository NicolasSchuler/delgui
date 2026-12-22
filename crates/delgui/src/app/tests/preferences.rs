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
    assert_eq!(app.notice.as_deref(), Some(VIEW_OVERRIDES_GITCONFIG));

    app.preferences.settings.inherit_gitconfig = true;
    app.resume_gitconfig();
    assert!(app.preferences.settings.side_by_side, "the toolbar must show the two columns delta will draw");
    assert!(app.effective_options().to_args().contains(&"--side-by-side".into()));
    assert_eq!(app.notice, None, "the override notice is no longer true");
    assert_eq!(app.preferences.features.iter().collect::<Vec<_>>(), ["blue-additions"]);

    // Some other notice is not this one's to clear, and a first switch-on
    // with nothing set aside still starts from the gitconfig's own list.
    app.preferences.features.clear();
    app.notice = Some("something else".into());
    app.resume_gitconfig();
    assert_eq!(app.notice.as_deref(), Some("something else"));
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
        assert!(on.to_args().contains(&format!("--wrap-max-lines={}", delgui_core::delta::WRAP_MAX_LINES)));
        assert_ne!(on.fingerprint(), off.fingerprint());
        app.handle_keys(&ctx, vec![Action::ToggleWrap]);
        assert_eq!(app.effective_options().fingerprint(), off.fingerprint());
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
    let app = test_app_with_settings(Settings {
        features: Some(vec!["delgui-test-feature-that-does-not-exist".into()]),
        ..Settings::default()
    });
    assert!(app.preferences.features.is_empty());
    assert!(
        app.notice
            .as_deref()
            .is_some_and(|notice| notice.contains("no longer defined"))
    );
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
    let expected = (
        settings.ui_font.clone(),
        settings.ui_font_strong.clone(),
        settings.mono_font.clone(),
        15.0,
        14.0,
    );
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
    eframe::App::save(&mut app, &mut storage);
    assert_eq!(Settings::load(Some(&file)).original.mono_pt, 11.0);
    std::fs::remove_dir_all(dir).ok();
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
    let loaded = Settings::load(Some(&file));
    let fallback = loaded.settings.ui_font.clone();
    assert_ne!(fallback, original.ui_font);
    let mut app = test_app_with_launch(test_delta(), loaded.settings, Launch {
        settings_file: Some(file.clone()),
        settings_before_repairs: Some(loaded.original),
        ..Launch::default()
    });
    eframe::App::save(&mut app, &mut TestStorage::default());

    let saved = Settings::load(Some(&file)).original;
    assert_eq!(saved.ui_font, fallback);
    assert!(saved.ui_font_strong.is_none());
    assert!(saved.mono_font.is_none());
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
