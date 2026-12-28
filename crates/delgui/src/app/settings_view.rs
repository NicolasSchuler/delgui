//! The settings drawer: every control that writes a preference.
//!
//! Drawing only. `Preferences` owns the values and what is done with them.

use std::ops::RangeInclusive;

use delgui_core::config::is_builtin_feature;
use delgui_core::delta::Whitespace;
use egui::{Align, FontFamily, Frame, Layout, Margin, RichText, Stroke};

use super::App;
use super::dialogs::Dialog;
use super::font_list::{FontList, Left};
use super::preferences::ThemeFit;
use crate::fonts::Purpose;
use crate::settings::{Context, GRANULARITIES, MONO_PT, ThemeChoice, UI_PT, WHITESPACE};
use crate::theme::{Tokens, radius};
use crate::ui;

/// Every label the settings drawer draws through [`ui::field`]. [`ui::field_column`]
/// sizes the label column from these and [`ui::field`] asserts that the label it
/// was handed is one of them, so a new field that is not added here fails
/// `settings_drawer_stays_inside_its_supported_narrow_width`.
const SETTINGS_FIELDS: &[&str] = &[
    "App theme",
    "Interface font",
    "Interface size",
    "Diff font",
    "Diff size",
    "Syntax theme",
    "Show",
    "Highlight",
    "Whitespace",
    "Ignore lines matching",
];

/// Why what counts as a difference is not a choice while a result is built.
const TAKES_ARE_EXACT: &str = "These are off while you build a result: a take copies a difference's lines \
                               exactly, so nothing may be left out of one. Your choices come back afterwards.";
/// And why delta's headers are not.
const TAKES_REPLACE_HEADERS: &str = "Off while you build a result: each hunk header is replaced by the control \
                                     that takes it.";

impl App {
    pub(super) fn settings_drawer(&mut self, ui: &mut egui::Ui) {
        let t = ui::tokens(ui);
        let drawer_width = ui.available_width().min(ui.clip_rect().width());
        // What the scroll area reserves for its own bar, asked for rather than
        // guessed: the 8 that used to sit here was only safe because the theme
        // asks for a floating bar, whose allowance is 6.
        let content_width = (drawer_width - ui.spacing().scroll.allocated_width()).max(1.0);
        egui::ScrollArea::both()
            .id_salt("settings-drawer-scroll")
            .max_width(drawer_width)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Keep ordinary rows on the drawer width. At the maximum UI
                // font, indivisible native controls may still be wider; the
                // horizontal axis is enabled as a last-resort path to them.
                ui.set_width(content_width);
                // Measured here rather than at each row: every `ui::field`
                // below is a direct child of this `Ui`, so `available_width` is
                // the same at this point as it is at each of them -- which is
                // what makes one measurement legitimate for all of them.
                let fields = ui::field_column(ui, SETTINGS_FIELDS);
                ui.horizontal(|ui| {
                    ui.label(ui::heading(&t, "Settings"));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui::icon(ui, "×", "Close settings", None)
                            .on_hover_text("Close settings")
                            .clicked()
                        {
                            self.set_settings_open(false, ui.ctx());
                        }
                    });
                });
                ui.add_space(12.0);

                // Section names are lower case, like every other `ui::micro`
                // tag: it uppercases them for display either way.
                ui::section(ui, &t, "appearance");
                let mut theme = self.preferences.settings.theme;
                let options: Vec<(ThemeChoice, &str)> =
                    ThemeChoice::ALL.iter().map(|c| (*c, c.label())).collect();
                ui::field(ui, &t, fields, "App theme", |ui| {
                    ui::choice(ui, &t, "App theme", &mut theme, &options, |_| None);
                });
                self.preferences.settings.theme = theme;

                let catalog_ready = self.catalog_started && self.catalog_rx.is_none();
                ui::field(ui, &t, fields, "Interface font", |ui| {
                    self.font_combo(ui, Purpose::Interface, catalog_ready);
                });
                ui::field(ui, &t, fields, "Interface size", |ui| {
                    size(ui, &t, "Interface size", &mut self.preferences.settings.ui_pt, UI_PT);
                });
                ui.add_space(6.0);
                ui::field(ui, &t, fields, "Diff font", |ui| {
                    self.font_combo(ui, Purpose::Diff, catalog_ready);
                });
                ui::field(ui, &t, fields, "Diff size", |ui| {
                    size(ui, &t, "Diff size", &mut self.preferences.settings.mono_pt, MONO_PT);
                });
                if self.probe.is_some_and(|probe| !probe.fixed_pitch) {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "That font is not monospaced. delta lays its output out in \
                         columns, so the diff will not line up.",
                        )
                        .color(t.warning),
                    );
                }

                ui.add_space(16.0);
                let mut dirty = false;
                ui::section(ui, &t, "syntax");
                if !self.preferences.themes_available || !self.preferences.config_available {
                    if !self.preferences.themes_available {
                        ui.label("Could not list delta syntax themes.");
                    }
                    let retry = egui::Button::new("Retry theme and Git discovery");
                    let idle = !self.preferences.retrying();
                    if ui::ringed(ui, radius::CONTROL, |ui| ui.add_enabled(idle, retry)).clicked() {
                        self.preferences.retry_catalogs(&self.delta, ui.ctx());
                    }
                }
                ui::field(ui, &t, fields, "Syntax theme", |ui| {
                    let automatic = if self.preferences.settings.inherit_gitconfig {
                        "from your gitconfig"
                    } else {
                        "delta default"
                    };
                    let current = self.preferences
                        .settings
                        .syntax_theme
                        .clone()
                        .unwrap_or_else(|| automatic.into());
                    let combo = egui::ComboBox::from_id_salt("syntax-theme").selected_text(current);
                    ui::combo(ui, combo, "Syntax theme", |ui| {
                        let mut offer = |theme: Option<String>, label: &str| {
                            let chosen = &mut self.preferences.settings.syntax_theme;
                            dirty |= ui::ringed(ui, radius::CONTROL, |ui| ui.selectable_value(chosen, theme, label))
                                .changed();
                        };
                        offer(None, automatic);
                        for (name, dark) in &self.preferences.themes {
                            let label =
                                format!("{name}  ·  {}", if *dark { "dark" } else { "light" });
                            offer(Some(name.clone()), &label);
                        }
                    });
                });
                // A syntax theme built for the other appearance is legible only by
                // accident: it sets the code colours, while --light/--dark sets the
                // ground they land on.
                if let Some(name) = &self.preferences.settings.syntax_theme {
                    if self.preferences.theme_fit(name) == Some(ThemeFit::OtherBackground) {
                        let dark = !t.dark;
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{name} is a {} theme.",
                                    if dark { "dark" } else { "light" }
                                ))
                                .color(t.warning),
                            );
                            if ui::ghost(
                                ui,
                                if dark {
                                    "Switch to dark"
                                } else {
                                    "Switch to light"
                                },
                            )
                            .clicked()
                            {
                                self.preferences.settings.theme = if dark {
                                    ThemeChoice::Dark
                                } else {
                                    ThemeChoice::Light
                                };
                            }
                        });
                    }
                } else if let Some(note) = self.preferences.replaced_theme(&self.effective_options().inherited)
                    .and_then(|replaced| replaced.note())
                {
                    ui.add_space(6.0);
                    ui.label(ui::small(note).color(t.text_muted));
                }

                ui.add_space(16.0);
                ui::section(ui, &t, "differences");
                // What a result is built with, whatever is chosen here.
                let exact = self.merging().then_some(TAKES_ARE_EXACT);
                let settings = &mut self.preferences.settings;
                ui::field(ui, &t, fields, "Show", |ui| {
                    let options = Context::ALL.map(|c| (c, c.label()));
                    let forced = exact.map(|why| (Context::Tight, why));
                    dirty |= choice(ui, "Show context", &mut settings.context, &options, forced, |c| match c {
                        Context::Tight => {
                            "Only the lines that differ, so Previous and Next stop at every \
                             difference."
                        }
                        Context::Normal => {
                            "Three unchanged lines around each difference. Git's default."
                        }
                        Context::Whole => "The entire file, with the differences marked.",
                    });
                });
                ui::field(ui, &t, fields, "Whitespace", |ui| {
                    let forced = exact.map(|why| (Whitespace::Exact, why));
                    dirty |= choice(ui, "Whitespace", &mut settings.whitespace, &WHITESPACE, forced, |w| match w {
                        Whitespace::Exact => {
                            "Every difference in whitespace counts. Git's default."
                        }
                        Whitespace::Amount => {
                            "Passes -b. Changed indentation and trailing spaces are not \
                             differences, but space added where there was none still is."
                        }
                        Whitespace::All => {
                            "Passes -w. Whitespace is never a difference, indentation included."
                        }
                    });
                });
                dirty |= check(
                    ui, &mut settings.ignore_blank_lines, "Ignore blank lines",
                    "Passes --ignore-blank-lines. A difference made up of blank lines alone does \
                     not count.",
                    exact,
                );
                dirty |= check(
                    ui, &mut settings.ignore_cr_at_eol, "Ignore Windows line endings",
                    "A file saved with CRLF differs from the same file saved with LF on every \
                     single line.",
                    exact,
                );
                ui::field(ui, &t, fields, "Ignore lines matching", |ui| {
                    let hint = exact.unwrap_or(
                        "Passes --ignore-matching-lines. A difference whose lines all match this \
                         regular expression, such as a timestamp or a build number, does not \
                         count. Applied when you press Return or leave the field.",
                    );
                    let mut nothing = String::new();
                    let pattern =
                        if exact.is_some() { &mut nothing } else { &mut self.preferences.ignore_draft };
                    let field = egui::TextEdit::singleline(pattern)
                        .id(egui::Id::new("ignore-lines"))
                        .desired_width(ui::control_width(ui))
                        .hint_text("regular expression");
                    let response = ui::text_line(ui, exact.is_none(), field);
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.set_label("Ignore lines matching regular expression");
                        node.set_description(hint);
                    });
                    let response = response.on_hover_text(hint).on_disabled_hover_text(hint);
                    // On losing focus, not on every keystroke: a half-typed
                    // pattern is usually not a valid one, and git refuses the
                    // whole diff over it.
                    dirty |= response.lost_focus() && self.preferences.commit_ignore();
                });
                if let Some(why) = exact {
                    ui.add_space(6.0);
                    ui.label(ui::small(why).color(t.text_muted));
                }

                ui.add_space(16.0);
                ui::section(ui, &t, "delta");
                // Here rather than under "differences": this is a delta flag and
                // it colours part of a changed line, where everything in that
                // section decides which lines are changed at all. Which is also
                // why it needs no merge-mode exception -- it cannot make
                // `merge::verify` false.
                ui::field(ui, &t, fields, "Highlight", |ui| {
                    use delgui_core::delta::Granularity;
                    let granularity = &mut self.preferences.settings.granularity;
                    dirty |= choice(ui, "Highlight", granularity, &GRANULARITIES, None, |g| match g {
                        Granularity::Character => {
                            "Only the characters that differ are picked out, so a single one is \
                             hard to miss."
                        }
                        Granularity::Word => {
                            "A word that differs is marked whole. delta's default."
                        }
                        Granularity::Line => {
                            "Nothing is picked out within a line: removed and added lines are \
                             coloured whole."
                        }
                    });
                });
                let replaced = self.merging().then_some(TAKES_REPLACE_HEADERS);
                dirty |= check(
                    ui, &mut self.preferences.settings.hunk_headers, "Hunk headers",
                    "delta's boxed line number above each hunk. Worth having on a long diff, \
                     redundant on two pasted buffers.",
                    replaced,
                );
                if let Some(why) = replaced {
                    ui.label(ui::small(why).color(t.text_muted));
                }
                let inherit_changed = check(
                    ui, &mut self.preferences.settings.inherit_gitconfig, "Use my [delta] gitconfig",
                    "Off passes --no-gitconfig, which is the only way to get output that does not \
                     depend on your gitconfig or working directory.",
                    None,
                );
                if inherit_changed {
                    if self.preferences.settings.inherit_gitconfig {
                        self.resume_gitconfig();
                    } else {
                        self.set_aside_features();
                    }
                    dirty = true;
                }

                if !self.preferences.settings.inherit_gitconfig {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "Gitconfig inheritance is off. Config-defined feature presets are disabled.",
                        )
                        .color(t.text_muted),
                    );
                } else if !self.preferences.config_available {
                    ui.label("Git configuration is unavailable. Retry under Syntax.");
                } else if self.preferences.gitconfig.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "No [delta] section in your gitconfig, so delgui is using \
                         delta's defaults.",
                        )
                        .color(t.text_muted),
                    );
                } else {
                    let names = self.preferences.gitconfig.selectable_features();
                    if !names.is_empty() {
                        ui.add_space(8.0);
                        ui.label(ui::micro(ui, "features from your gitconfig").color(t.text_muted));
                        for name in names {
                            let mut on = self.preferences.features.contains(&name);
                            let hover = self.preferences
                                .gitconfig
                                .features
                                .get(&name)
                                .map(|s| {
                                    s.iter()
                                        .map(|(k, v)| format!("{k} = {v}"))
                                        .collect::<Vec<_>>()
                                        .join("\n")
                                })
                                .unwrap_or_else(|| if is_builtin_feature(&name) {
                                    "a preset built into delta".into()
                                } else {
                                    "Your gitconfig has no section for it, and delta has no preset of its own with this \
                                     name. delta ignores it.".into()
                                });
                            if check(ui, &mut on, &name, &hover, None) {
                                self.preferences.choose_feature(&name, on);
                                dirty = true;
                            }
                        }
                    }
                    if !self.preferences.gitconfig.sources.is_empty() {
                        ui.add_space(6.0);
                        for src in &self.preferences.gitconfig.sources {
                            ui.label(ui::small(src.display().to_string()).color(t.text_muted));
                        }
                    }
                }

                ui.add_space(16.0);
                self.diagnostics(ui, &t);
                ui.add_space(16.0);
                self.reset_row(ui);

                if dirty {
                    self.touch();
                }
            });
    }

    /// What helps to find out why a diff looks the way it does. It sets nothing, so
    /// it is folded away.
    fn diagnostics(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        let title = ui::micro(ui, "diagnostics").color(t.text_muted);
        let fold = egui::CollapsingHeader::new(title).id_salt("diagnostics").show_unindented(ui, |ui| {
            let argv = self.command_line();
            Frame::new()
                .fill(t.surface_sunken)
                .stroke(Stroke::new(1.0, t.border_subtle))
                .corner_radius(radius::CONTROL)
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.add(
                        // Told from `l` and `1` only in a fixed-width face.
                        egui::Label::new(ui::small(argv.clone()).family(FontFamily::Monospace).color(t.text_secondary))
                            .selectable(true)
                            .wrap(),
                    );
                });
            ui.add_space(6.0);
            if ui::ghost(ui, "Copy pipeline shape").clicked() {
                let _ = self.copy_to_clipboard(ui.ctx(), argv);
            }
            let width_note = format!(
                "{} columns — follows the width of the window and the size of the diff font.",
                self.columns,
            );
            for note in [
                width_note.as_str(),
                "/dev/fd/N marks private in-memory snapshots; this diagnostic shape is not a directly runnable command.",
                "Comparisons use private snapshots. Only an explicit Save writes a result to disk.",
                concat!("delgui ", env!("CARGO_PKG_VERSION")),
                &self.delta.version_string,
            ] {
                ui.label(ui::small(note).color(t.text_muted));
            }
        });
        ui::focus_ring(ui, &fold.header_response, radius::CHIP);
        ui.ctx().accesskit_node_builder(fold.header_response.id, |node| {
            node.set_label("Diagnostics");
            node.set_expanded(fold.openness > 0.0);
        });
    }

    /// The way back to the defaults, and back again.
    fn reset_row(&mut self, ui: &mut egui::Ui) {
        // A reset can change how many rows there are above this one. egui counts them
        // for the ids of what follows, and the keyboard is to stay in this row.
        let named = egui::UiBuilder::new().id(egui::Id::new("reset-row"));
        ui.scope_builder(named, |ui| ui.horizontal_wrapped(|ui| {
            // First in the row, and so under the id that the other button has without
            // it: when the question closes, the keyboard is here.
            if self.preferences.can_undo_reset() {
                let undo = ui::ghost(ui, "Undo reset").on_hover_text("Put back what the reset changed");
                if std::mem::take(&mut self.focus_undo_reset) {
                    undo.request_focus();
                }
                if undo.clicked() {
                    self.preferences.undo_reset();
                    self.touch();
                }
            }
            let changes = self.preferences.changes_of_reset();
            let reset = ui::disabled_reason(
                ui::ghost_enabled(ui, "Reset to defaults…", !changes.is_empty()),
                "Everything here is at its default",
            );
            if reset.clicked() {
                reset.request_focus();
                self.dialog = Some(Dialog::ResetSettings { changes });
            }
        }));
    }

    /// The shape of the owned Git-to-delta pipeline. Snapshot descriptors are
    /// deliberately placeholders: exposing a process-local descriptor as a
    /// supposedly runnable command would be less truthful than naming it.
    pub(super) fn command_line(&self) -> String {
        let mut options = self.effective_options();
        // Chosen from the patch, so only the diff on screen can tell.
        if self.is_fresh()
            && let Some(shown) = self.shown_diff()
        {
            options.limits = shown.fit.limits;
        }
        let git = options
            .git_diff_args()
            .into_iter()
            .chain(["/dev/fd/N".into(), "/dev/fd/N".into()])
            .map(|word| shell_quote(&word))
            .collect::<Vec<_>>()
            .join(" ");
        let delta = options
            .to_args()
            .into_iter()
            .map(|word| shell_quote(&word))
            .collect::<Vec<_>>()
            .join(" ");
        format!("git {git} | delta {delta}")
    }

    fn font_combo(&mut self, ui: &mut egui::Ui, purpose: Purpose, ready: bool) {
        let settings = &self.preferences.settings;
        let (salt, name, current) = match purpose {
            Purpose::Interface => ("font-ui", "Interface font", settings.ui_font.clone()),
            Purpose::Diff => ("font-mono", "Diff font", settings.mono_font.clone()),
        };
        let combo = egui::ComboBox::from_id_salt(salt)
            .selected_text(purpose.name_of(current.as_ref()))
            .truncate()
            // Only the fonts scroll. The search field above them stays.
            .height(f32::INFINITY)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let combo = ui::combo(ui, combo, name, |ui| {
            let list = self.font_list.take().filter(|list| list.purpose() == purpose)
                .unwrap_or_else(|| FontList::new(purpose, current.clone()));
            self.font_list.insert(list).show(ui, &self.catalog, ready, current.as_ref())
        });
        ui.ctx().accesskit_node_builder(combo.response.id, |node| {
            node.set_value(purpose.name_of(current.as_ref()));
        });
        let left = match combo.inner {
            Some(None) => return, // still open
            Some(Some(left)) => Some(left),
            None => None,
        };
        if self.font_list.as_ref().is_some_and(|list| list.purpose() == purpose) {
            self.font_list = None;
        }
        let Some(left) = left else { return };
        combo.response.request_focus();
        let Left::Chosen(family) = left else { return };
        let (regular, strong) = family.map(|family| (family.regular, family.strong)).unzip();
        let settings = &mut self.preferences.settings;
        match purpose {
            Purpose::Interface => (settings.ui_font, settings.ui_font_strong) = (regular, strong.flatten()),
            Purpose::Diff => settings.mono_font = regular,
        }
    }
}

/// Where the keyboard goes when the drawer closes: back to what had it before.
#[derive(Default)]
pub(super) struct DrawerFocus {
    /// What had it at the end of the last frame. Esc takes it away from there before
    /// this one is drawn.
    last: Option<egui::Id>,
    /// What had it when the drawer opened.
    before: Option<egui::Id>,
    /// The pass the drawer closed in, until the one after it has been drawn.
    closed_in: Option<u64>,
}

impl DrawerFocus {
    /// The drawer was opened or closed.
    pub(super) fn moved(&mut self, open: bool, ctx: &egui::Context) {
        if open {
            self.before = ctx.memory(|memory| memory.focused());
            self.closed_in = None;
        } else {
            self.closed_in = Some(ctx.cumulative_pass_nr());
        }
    }

    /// Whether the keyboard was in a text field, or in a number that is typed.
    pub(super) fn was_typing(&self, ctx: &egui::Context) -> bool {
        self.last.is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
    }

    /// Call at the end of every frame.
    pub(super) fn settle(&mut self, ctx: &egui::Context) {
        if let Some(pass) = self.closed_in {
            if ctx.cumulative_pass_nr() <= pass {
                return;
            }
            self.closed_in = None;
            // Something outside the drawer keeps the keyboard. A screen reader's
            // adapter panics on a focus that is not on screen, so only what this pass
            // has drawn gets it.
            let focused = ctx.memory(|memory| memory.focused());
            let back = ctx.viewport(|viewport| {
                [focused, self.last, self.before].into_iter().flatten()
                    .find(|id| viewport.this_pass.used_ids.contains_key(id))
            });
            if let Some(id) = back.filter(|id| focused != Some(*id)) {
                ctx.memory_mut(|memory| memory.request_focus(id));
            }
        }
        self.last = ctx.memory(|memory| memory.focused());
    }
}

/// A text size, on a rail and as a number to type. The keyboard stops at both, so
/// each has a name.
fn size(ui: &mut egui::Ui, t: &Tokens, name: &str, points: &mut f32, range: RangeInclusive<f32>) {
    // A row of its own, because a narrow drawer adds the controls one below the other.
    ui.horizontal(|ui| {
        ui.spacing_mut().slider_width = 112.0;
        ui::slider(ui, t, name, egui::Slider::new(points, range.clone()));
        let number = egui::DragValue::new(points).range(range).speed(0.1).suffix(" pt");
        let number = ui::typed(ui, |ui| ui.add(number));
        ui.ctx().accesskit_node_builder(number.id, |node| node.set_label(format!("{name} in points")));
    });
}

/// One of several values. `forced` is the one that applies whatever is chosen, and
/// why. It is shown then, and the choice is kept for later.
fn choice<T: PartialEq + Copy>(
    ui: &mut egui::Ui, group: &str, chosen: &mut T, options: &[(T, &str)],
    forced: Option<(T, &'static str)>, hint: impl Fn(T) -> &'static str,
) -> bool {
    let (mut shown, why) = forced.map_or((*chosen, None), |(value, why)| (value, Some(why)));
    let t = ui::tokens(ui);
    let changed = ui.add_enabled_ui(why.is_none(), |ui| {
        ui::choice(ui, &t, group, &mut shown, options, |value| why.or_else(|| Some(hint(value))))
    }).inner;
    if changed {
        *chosen = shown;
    }
    changed
}

/// Something that is on or off. While it is off whatever is chosen, `forced_off` says
/// why, and the choice is kept for later.
fn check(ui: &mut egui::Ui, chosen: &mut bool, label: &str, hint: &str, forced_off: Option<&str>) -> bool {
    let (hint, mut off) = (forced_off.unwrap_or(hint), false);
    let shown = if forced_off.is_some() { &mut off } else { chosen };
    let response = ui.add_enabled_ui(forced_off.is_none(), |ui| ui::check(ui, shown, label)).inner;
    ui.ctx().accesskit_node_builder(response.id, |node| node.set_description(hint));
    response.on_hover_text(hint).on_disabled_hover_text(hint).changed()
}

/// Quote one POSIX shell word. Single quotes suppress every metacharacter; an
/// embedded quote is represented by ending the quote, inserting an escaped
/// quote, and starting it again.
pub(super) fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}
