//! Derive effective comparison options and saved preferences from the same
//! choices. Only a successfully discovered catalog can invalidate a choice.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use delgui_core::config::{self, DeltaConfig};
use delgui_core::delta::{Delta, DeltaError, Options};
use crate::settings::{Context, Settings};
use super::{comparison_mode, features_gone_notice};

/// The options a set of saved preferences asks for, before anything a single
/// render decides.
///
/// `App::new` seeds the toolbar's live state from this, and `docs::reference`
/// prints the pipeline it leads to. The reference used to start from
/// `Options::default()` instead -- core's default, with side-by-side off and
/// hunk headers on -- and so documented a pipeline the app never ran.
pub(crate) fn preferred_options(settings: &Settings) -> Options {
    Options {
        side_by_side: settings.side_by_side,
        line_numbers: settings.line_numbers,
        wrap: settings.wrap,
        hunk_headers: settings.hunk_headers,
        whitespace: settings.whitespace,
        granularity: settings.granularity,
        ignore_blank_lines: settings.ignore_blank_lines,
        ignore_cr_at_eol: settings.ignore_cr_at_eol,
        syntax_theme: settings.syntax_theme.clone(),
        inherit_gitconfig: settings.inherit_gitconfig,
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

/// What one render passes: `opts` as the toolbar has it, plus the settings that
/// live outside it and everything building a result forces.
///
/// Forced here rather than on `opts`, which `App::save` persists verbatim:
/// building a result once would otherwise rewrite the user's own toolbar
/// defaults for good. What only a running window knows -- the column count,
/// the language hint, the ticked presets -- is the caller's to fill in.
pub(crate) fn render_options(opts: &Options, settings: &Settings, merging: bool) -> Options {
    let mut options = comparison_mode(merging).options(opts);
    if !merging {
        options.context = settings.context.lines();
        let pattern = settings.ignore_matching.trim();
        options.ignore_matching = (!pattern.is_empty()).then(|| pattern.to_owned());
    }
    options
}

/// Only ask delta for the extension list once the user types a language.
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
    pub(super) opts: Options,
    pub(super) settings: Settings,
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
            opts: preferred_options(&settings),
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
        updated.opts.appearance = self.opts.appearance;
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
            side_by_side: self.opts.side_by_side,
            line_numbers: self.opts.line_numbers,
            wrap: self.opts.wrap,
            hunk_headers: self.opts.hunk_headers,
            whitespace: self.opts.whitespace,
            granularity: self.opts.granularity,
            ignore_blank_lines: self.opts.ignore_blank_lines,
            ignore_cr_at_eol: self.opts.ignore_cr_at_eol,
            syntax_theme: self.opts.syntax_theme.clone(),
            inherit_gitconfig: self.opts.inherit_gitconfig,
            features: if self.opts.inherit_gitconfig && self.config_available {
                Some(self.features.clone())
            } else {
                self.settings.features.clone()
            },
            settings_open,
            ..self.settings.clone()
        }
    }
}
