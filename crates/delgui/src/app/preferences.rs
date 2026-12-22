//! Derive effective comparison options and saved preferences from the same
//! choices. Only a successfully discovered catalog can invalidate a choice.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use delgui_core::config::{self, DeltaConfig};
use delgui_core::delta::{Appearance, Delta, DeltaError, IgnoreRules, Options};
use crate::settings::{Context, Settings};
use super::{comparison_mode, features_gone_notice};

/// The options a set of preferences asks for, before anything a single render
/// decides.
///
/// Named in full rather than with `..`: a new setting does not compile until
/// it is either handed to delta here or listed as something else.
fn preferred_options(settings: &Settings) -> Options {
    let Settings {
        side_by_side, line_numbers, wrap, hunk_headers, whitespace, granularity,
        ignore_blank_lines, ignore_cr_at_eol, ignore_matching, syntax_theme, inherit_gitconfig,
        // Decided per render, in `render_options` and `App::effective_options`.
        context: _, features: _,
        // Nothing delta or git is told.
        theme: _, ui_font: _, ui_font_strong: _, mono_font: _, ui_pt: _, mono_pt: _,
        settings_open: _, result_placement: _,
    } = settings;
    let pattern = ignore_matching.trim();
    Options {
        side_by_side: *side_by_side,
        line_numbers: *line_numbers,
        wrap: *wrap,
        hunk_headers: *hunk_headers,
        ignore: IgnoreRules {
            whitespace: *whitespace,
            blank_lines: *ignore_blank_lines,
            cr_at_eol: *ignore_cr_at_eol,
            matching: (!pattern.is_empty()).then(|| pattern.to_owned()),
        },
        granularity: *granularity,
        syntax_theme: syntax_theme.clone(),
        inherit_gitconfig: *inherit_gitconfig,
        ..Options::default()
    }
}

/// The context width a render uses: the Show setting, or none while merging.
///
/// Zero while merging, because at git's default of three a thirteen-line file
/// with four independent changes is one hunk -- a single take for the whole
/// file, which is no way to pick anything.
pub(super) fn render_context(chosen: Context, merging: bool) -> Context {
    if merging { Context::Tight } else { chosen }
}

/// What one render passes: the preferences, plus everything building a result
/// forces. Forced here rather than on `settings`, which are saved verbatim:
/// building a result once would otherwise rewrite the user's own defaults for
/// good. What only a running window knows -- the column count, the appearance,
/// the language hint, the ticked presets -- is the caller's to fill in.
///
/// `docs::reference` prints the pipeline this leads to.
pub(crate) fn render_options(settings: &Settings, merging: bool) -> Options {
    let mut options = comparison_mode(merging).options(&preferred_options(settings));
    if !merging {
        options.context = settings.context.lines();
    }
    options
}

/// View modes that are on although nobody chose them here.
#[derive(Clone, Copy, Default)]
struct Raised {
    side_by_side: bool,
    line_numbers: bool,
}

/// Raise the toolbar's toggles to what the gitconfig will draw regardless.
/// `raised` are those it has switched on before, and the outcome is those that
/// are on because of it now.
///
/// delta has no flag that says no to an inherited `side-by-side`, nor to
/// inherited line numbers outside it, so with inheritance on an "off"
/// button there is not a choice -- it is a wrong label. Wrap is left alone:
/// both of its positions are stated to delta outright.
fn raise_inherited_view_modes(gitconfig: &DeltaConfig, features: &[String], settings: &mut Settings, raised: Raised) -> Raised {
    if !settings.inherit_gitconfig {
        return Raised::default();
    }
    let inherited = gitconfig.inherited_view_modes(features.iter().map(String::as_str));
    let side_by_side = inherited.side_by_side && (raised.side_by_side || !settings.side_by_side);
    settings.side_by_side |= side_by_side;
    let line_numbers = inherited.line_numbers
        && (raised.line_numbers || !(settings.line_numbers || settings.side_by_side));
    settings.line_numbers |= line_numbers;
    Raised { side_by_side, line_numbers }
}

/// The extensions and whole file names delta knows, in lower case and sorted.
/// Only asked for once there is a name to look up: see `App::look_up_languages`.
/// Failed discovery is sticky until the user explicitly retries.
#[derive(Default)]
pub(super) enum Languages {
    #[default]
    Idle,
    Loading(Receiver<Result<Vec<String>, DeltaError>>),
    Ready(Vec<String>),
    Failed,
}

impl Languages {
    /// None while delta has not answered, or could not.
    pub(super) fn known(&self) -> &[String] {
        match self {
            Self::Ready(names) => names,
            Self::Idle | Self::Loading(_) | Self::Failed => &[],
        }
    }

    pub(super) fn request(&mut self, delta: &Delta, ctx: &egui::Context) {
        if matches!(self, Self::Idle) {
            let (tx, rx) = channel();
            let delta = delta.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(delta.languages());
                ctx.request_repaint();
            });
            *self = Self::Loading(rx);
        }
        if let Self::Loading(rx) = self {
            *self = match rx.try_recv() {
                Ok(Ok(extensions)) => Self::Ready(extensions),
                Err(TryRecvError::Empty) => return,
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => Self::Failed,
            };
        }
    }
}

/// Themes that draw with the terminal's sixteen colours instead of their own.
/// delta lists them as dark, but delgui supplies those colours to suit whichever
/// background it has.
const PALETTE_THEMES: [&str; 3] = ["ansi", "base16", "base16-256"];

/// How a syntax theme goes with the background of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ThemeFit {
    Fits,
    /// Made for the other background: a dark one in a light window or the reverse.
    OtherBackground,
    /// delta does not know it, and would use the same other one in either window.
    Unknown,
}

/// Where a syntax theme that was not chosen in delgui comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ThemeSource {
    Gitconfig,
    BatTheme,
}

/// An inherited syntax theme that this window does not use, and what it uses
/// instead: delta's own default for its background.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ReplacedTheme<'a> {
    name: &'a str,
    source: ThemeSource,
    fit: ThemeFit,
    appearance: Appearance,
}

impl ReplacedTheme<'_> {
    /// What Settings says about it. `None` for a theme set to nothing at all,
    /// which nobody is waiting to see.
    pub(super) fn note(&self) -> Option<String> {
        let source = match self.source {
            ThemeSource::Gitconfig => "Your gitconfig",
            ThemeSource::BatTheme => "BAT_THEME",
        };
        let (name, default) = (self.name, self.appearance.default_syntax_theme());
        let (window, other) = match self.appearance {
            Appearance::Dark => ("dark", "light"),
            Appearance::Light => ("light", "dark"),
        };
        match self.fit {
            ThemeFit::Unknown if !name.is_empty() => Some(format!(
                "{source} asks for {name}, a theme delta does not know. This window uses \
                 delta's default, {default}. You can pick another one in the list."
            )),
            ThemeFit::OtherBackground => Some(format!(
                "{source} asks for {name}, a {other} theme. This {window} window uses \
                 delta's default, {default}. To use {name} anyway, pick it in the list."
            )),
            ThemeFit::Unknown | ThemeFit::Fits => None,
        }
    }
}

/// What delta and Git have to offer in Settings. Asking either can fail, and the
/// window opens all the same.
pub(crate) struct Catalogs {
    pub(crate) themes: Result<Vec<(String, bool)>, DeltaError>,
    pub(crate) config: Result<DeltaConfig, DeltaError>,
}

impl Catalogs {
    pub(crate) fn look_up(delta: &Delta) -> Self {
        Self { themes: delta.syntax_themes(), config: config::discover(None) }
    }
}

pub(super) struct Preferences {
    /// The choices as they are now, which is also what gets saved.
    pub(super) settings: Settings,
    /// Light or dark, as the window is drawn. Follows `settings.theme`.
    pub(super) appearance: Option<Appearance>,
    pub(super) themes: Vec<(String, bool)>,
    pub(super) gitconfig: DeltaConfig,
    // Later delta features take precedence. Sorting the selection for display
    // or saving changes what delta draws.
    pub(super) features: Vec<String>,
    pub(super) ignore_draft: String,
    pub(super) config_available: bool,
    pub(super) themes_available: bool,
    retry: Option<Receiver<Catalogs>>,
    raised: Raised,
    /// The choices before the last reset and right after it, for as long as it can
    /// be undone.
    reset: Option<Box<(Settings, Settings)>>,
}

impl Preferences {
    pub(super) fn load(
        mut settings: Settings,
        themes: Result<Vec<(String, bool)>, DeltaError>,
        config: Result<DeltaConfig, DeltaError>,
        notices: &mut Vec<String>,
    ) -> Self {
        let themes_available = themes.is_ok();
        let themes = match themes {
            Ok(themes) => {
                if settings.sanitise_syntax_theme(&themes) {
                    notices.push(if settings.inherit_gitconfig {
                        "The saved delta syntax theme is no longer available, so delgui returned to your gitconfig."
                    } else {
                        "The saved delta syntax theme is no longer available, so delgui returned to delta's default."
                    }.into());
                }
                themes
            }
            Err(_) => Vec::new(),
        };
        let config_available = config.is_ok();
        let gitconfig = config.unwrap_or_default();
        let mut features = Vec::new();
        if settings.inherit_gitconfig {
            features = settings.features.clone().unwrap_or_else(|| gitconfig.active.clone());
            if config_available {
                let selectable = gitconfig.selectable_features();
                let gone = features.iter().filter(|name| !selectable.contains(name)).collect::<Vec<_>>();
                if let Some(notice) = features_gone_notice(&gone) {
                    notices.push(notice);
                }
                features.retain(|name| selectable.contains(name));
            }
        }
        let raised = raise_inherited_view_modes(&gitconfig, &features, &mut settings, Raised::default());
        Self {
            appearance: None,
            ignore_draft: settings.ignore_matching.clone(),
            themes,
            settings,
            gitconfig,
            features,
            config_available,
            themes_available,
            retry: None,
            raised,
            reset: None,
        }
    }

    /// How many columns delta gives a tab with these choices.
    pub(super) fn tab_width(&self) -> usize {
        let mut options = Options { features: self.features.clone(), ..preferred_options(&self.settings) };
        self.inherit(&mut options);
        options.tab_width()
    }

    /// Whether a syntax theme suits the window. `None` while either is unknown.
    pub(super) fn theme_fit(&self, name: &str) -> Option<ThemeFit> {
        let dark = self.appearance?.is_dark();
        if self.themes.is_empty() {
            return None;
        }
        Some(if name == "none" || PALETTE_THEMES.contains(&name) {
            ThemeFit::Fits
        } else {
            match self.themes.iter().find(|(known, _)| known == name) {
                None => ThemeFit::Unknown,
                Some((_, theme)) if *theme != dark => ThemeFit::OtherBackground,
                Some(_) => ThemeFit::Fits,
            }
        })
    }

    /// The inherited theme that would not suit the window, if there is one. A
    /// theme picked in Settings is always used as it is.
    pub(super) fn replaced_theme<'a>(&'a self, inherited: &'a config::Settings) -> Option<ReplacedTheme<'a>> {
        if self.settings.syntax_theme.is_some() || !self.settings.inherit_gitconfig {
            return None;
        }
        let configured = inherited.get("syntax-theme").map(|name| (name.as_str(), ThemeSource::Gitconfig));
        let (name, source) = configured
            .or_else(|| Some((self.gitconfig.bat_theme.as_deref()?, ThemeSource::BatTheme)))?;
        let fit = self.theme_fit(name).filter(|fit| *fit != ThemeFit::Fits)?;
        Some(ReplacedTheme { name, source, fit, appearance: self.appearance? })
    }

    /// Fill in what depends on the configuration delta is going to read.
    pub(super) fn inherit(&self, options: &mut Options) {
        options.inherited = self.gitconfig.inherited_by(options);
        if let Some(replaced) = self.replaced_theme(&options.inherited) {
            options.syntax_theme = Some(replaced.appearance.default_syntax_theme().into());
        }
    }

    pub(super) fn retrying(&self) -> bool {
        self.retry.is_some()
    }

    pub(super) fn retry_catalogs(&mut self, delta: &Delta, ctx: &egui::Context) {
        if self.retrying() {
            return;
        }
        let (tx, rx) = channel();
        let delta = delta.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Catalogs::look_up(&delta));
            ctx.request_repaint();
        });
        self.retry = Some(rx);
    }

    /// Once a retry is over, the choices it could not keep. Whether the lists
    /// are there now is in `themes_available` and `config_available`.
    pub(super) fn poll_retry(&mut self) -> Option<Vec<String>> {
        let catalogs = match self.retry.as_ref()?.try_recv() {
            Ok(catalogs) => catalogs,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                self.retry = None;
                return Some(Vec::new());
            }
        };
        // Apply the new catalogs to the choices made up to now, including
        // changes made while the worker was running. Keep uncommitted text.
        let mut notices = Vec::new();
        let mut updated = Self::load(
            self.persisted(self.settings.settings_open), catalogs.themes, catalogs.config, &mut notices,
        );
        updated.ignore_draft = std::mem::take(&mut self.ignore_draft);
        updated.appearance = self.appearance;
        updated.reset = self.reset.take();
        *self = updated;
        Some(notices)
    }

    pub(super) fn pause_features(&mut self) {
        // What is on screen stays, and nothing but the settings keeps it there now.
        self.raised = Raised::default();
        if self.config_available {
            self.settings.features = Some(std::mem::take(&mut self.features));
        } else {
            self.features.clear();
        }
    }

    pub(super) fn resume_features(&mut self) -> Vec<String> {
        if !self.config_available {
            self.features = self.settings.features.clone().unwrap_or_default();
            return Vec::new();
        }
        self.features = self.settings.features.take().unwrap_or_else(|| self.gitconfig.active.clone());
        let selectable = self.gitconfig.selectable_features();
        let gone: Vec<String> = self
            .features
            .iter()
            .filter(|name| !selectable.contains(name))
            .cloned()
            .collect();
        self.features.retain(|name| selectable.contains(name));
        gone
    }

    pub(super) fn adopt_inherited_view_modes(&mut self) {
        self.raised = raise_inherited_view_modes(&self.gitconfig, &self.features, &mut self.settings, self.raised);
    }

    /// Tick or untick a preset. It can force a view mode as well.
    pub(super) fn choose_feature(&mut self, name: &str, on: bool) {
        if on {
            self.features.push(name.into());
        } else {
            self.features.retain(|selected| selected != name);
        }
        self.adopt_inherited_view_modes();
    }

    /// Someone may have pressed the button of a view mode, which makes it a choice.
    /// The arguments are what Side by side and Numbers were `before`.
    pub(super) fn view_modes_pressed(&mut self, (side_by_side, line_numbers): (bool, bool)) {
        self.raised.side_by_side &= self.settings.side_by_side == side_by_side;
        self.raised.line_numbers &= self.settings.line_numbers == line_numbers;
    }

    /// The choices a reset leads to: the default for everything that the Settings
    /// drawer shows.
    fn after_reset(&self) -> Settings {
        let now = self.persisted(self.settings.settings_open);
        let mut after = now.reset();
        if self.config_available {
            // Without a choice of features the gitconfig's own are used. Where some
            // are ticked they are written out, so that the same ones compare equal.
            after.features = now.features.is_some().then(|| self.gitconfig.active.clone());
        }
        after
    }

    /// What a reset would change now, by the names the window has for it.
    pub(super) fn changes_of_reset(&self) -> Vec<&'static str> {
        let (mut now, mut after) = (self.persisted(self.settings.settings_open), self.after_reset());
        // By what the window shows, and that is not only what was chosen here.
        for (settings, features) in [(&mut now, &self.features), (&mut after, &self.gitconfig.active)] {
            raise_inherited_view_modes(&self.gitconfig, features, settings, Raised::default());
        }
        now.differences(&after)
    }

    pub(super) fn reset(&mut self) {
        let before = self.persisted(self.settings.settings_open);
        self.replace(self.after_reset());
        self.reset = Some(Box::new((before, self.persisted(self.settings.settings_open))));
    }

    pub(super) fn can_undo_reset(&self) -> bool {
        self.reset.is_some()
    }

    /// Put back what the last reset changed. What was chosen since then stays.
    pub(super) fn undo_reset(&mut self) {
        let Some((before, after)) = self.reset.take().map(|reset| *reset) else { return };
        if let Ok(settings) = before.with_changes(&after, &self.persisted(after.settings_open)) {
            self.replace(settings);
        }
    }

    /// Keep the last reset for good.
    pub(super) fn forget_reset(&mut self) {
        self.reset = None;
    }

    fn replace(&mut self, settings: Settings) {
        self.ignore_draft.clone_from(&settings.ignore_matching);
        self.settings = settings;
        self.raised = Raised::default();
        if self.settings.inherit_gitconfig {
            let _ = self.resume_features();
            self.adopt_inherited_view_modes();
        } else {
            self.features.clear();
        }
    }

    pub(super) fn commit_ignore(&mut self) -> bool {
        if self.ignore_draft == self.settings.ignore_matching {
            return false;
        }
        self.settings.ignore_matching.clone_from(&self.ignore_draft);
        true
    }

    /// The choices made here, as this window would save them now.
    ///
    /// A view mode that only the gitconfig has switched on is none of them, and the
    /// next start may be in a repository that says nothing about it.
    pub(super) fn persisted(&self, settings_open: bool) -> Settings {
        Settings {
            side_by_side: self.settings.side_by_side && !self.raised.side_by_side,
            line_numbers: self.settings.line_numbers && !self.raised.line_numbers,
            features: if self.settings.inherit_gitconfig && self.config_available {
                Some(self.features.clone())
            } else {
                self.settings.features.clone()
            },
            settings_open,
            ..self.settings.clone()
        }
    }
}
