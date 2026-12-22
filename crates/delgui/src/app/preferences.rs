//! Derive effective comparison options and saved preferences from the same
//! choices. Only a successfully discovered catalog can invalidate a choice.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use delgui_core::config::{self, DeltaConfig};
use delgui_core::delta::{Appearance, Delta, DeltaError, Options};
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
        ignore_blank_lines, ignore_cr_at_eol, syntax_theme, inherit_gitconfig,
        // Decided per render, in `render_options` and `App::effective_options`.
        context: _, ignore_matching: _, features: _,
        // Nothing delta or git is told.
        theme: _, ui_font: _, ui_font_strong: _, mono_font: _, ui_pt: _, mono_pt: _,
        settings_open: _, result_placement: _,
    } = settings;
    Options {
        side_by_side: *side_by_side,
        line_numbers: *line_numbers,
        wrap: *wrap,
        hunk_headers: *hunk_headers,
        whitespace: *whitespace,
        granularity: *granularity,
        ignore_blank_lines: *ignore_blank_lines,
        ignore_cr_at_eol: *ignore_cr_at_eol,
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
        let pattern = settings.ignore_matching.trim();
        options.ignore_matching = (!pattern.is_empty()).then(|| pattern.to_owned());
    }
    options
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
                let _ = tx.send(delta.try_languages());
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

struct Catalogs {
    themes: Result<Vec<(String, bool)>, DeltaError>,
    config: Result<DeltaConfig, DeltaError>,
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
            Err(_) => {
                notices.push("Could not list delta themes. Your selection was kept. Retry in Settings.".into());
                Vec::new()
            }
        };
        let config_available = config.is_ok();
        let gitconfig = config.unwrap_or_else(|_| {
            notices.push("Could not read Git configuration. Your presets were kept. Check git config and retry in Settings.".into());
            DeltaConfig::default()
        });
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
            let _ = tx.send(Catalogs {
                themes: delta.try_syntax_themes(),
                config: config::try_discover(None),
            });
            ctx.request_repaint();
        });
        self.retry = Some(rx);
    }

    pub(super) fn poll_retry(&mut self) -> Option<String> {
        let catalogs = match self.retry.as_ref()?.try_recv() {
            Ok(catalogs) => catalogs,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                self.retry = None;
                return Some("Discovery stopped before finishing. Retry in Settings.".into());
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
        *self = updated;
        Some(if notices.is_empty() {
            "Updated delta themes and Git configuration.".into()
        } else {
            notices.join(" ")
        })
    }

    pub(super) fn pause_features(&mut self) {
        if self.config_available {
            self.settings.features = Some(std::mem::take(&mut self.features));
        } else {
            self.features.clear();
        }
    }

    pub(super) fn resume_features(&mut self) {
        if !self.config_available {
            self.features = self.settings.features.clone().unwrap_or_default();
            return;
        }
        self.features = self.settings.features.take().unwrap_or_else(|| self.gitconfig.active.clone());
        let selectable = self.gitconfig.selectable_features();
        self.features.retain(|name| selectable.contains(name));
    }

    pub(super) fn commit_ignore(&mut self) -> bool {
        if self.ignore_draft == self.settings.ignore_matching {
            return false;
        }
        self.settings.ignore_matching.clone_from(&self.ignore_draft);
        true
    }

    pub(super) fn persisted(&self, settings_open: bool) -> Settings {
        Settings {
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
