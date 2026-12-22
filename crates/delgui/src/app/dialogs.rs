//! The questions asked over the window: help, discarding, quitting and saving
//! an unchanged result. At most one is drawn, and it holds the keyboard.

use std::path::{Path, PathBuf};

use egui::{Align, Frame, Layout, Margin, RichText, Stroke, TextStyle, Vec2};

use super::document::Panel;
use super::files::paths_refer_to_same_file;
use super::merge_session::{MergeSession, SaveAction};
use super::{App, DestructiveAction, MAX_PANELS, tagged_file_name, title};
use crate::desktop;
use crate::keys::{self, Action};
use crate::theme::Tokens;
use crate::ui;

/// The one question on screen. While there is one it holds the keyboard, and
/// drops, captures and shortcuts wait.
pub(super) enum Dialog {
    Help,
    Discard {
        action: DestructiveAction,
        /// Stable editor to restore after the confirmation closes. Popup items
        /// disappear before it is drawn, so the currently focused id is not
        /// necessarily a valid restoration target.
        restore_focus: Option<egui::Id>,
    },
    /// A close request held back while work is unsaved.
    Quit {
        /// Another program changed Git's target, so a save there would be refused.
        target_changed: bool,
    },
    /// A save of the untouched Git seed needs an explicit decision first.
    SaveUnchanged { path: PathBuf, action: SaveAction, then: Then },
}

/// What the save was asked for in the middle of, and goes back to.
pub(super) enum Then {
    Stay,
    Discard(DestructiveAction),
    AskToQuit,
    Quit,
}

/// The card every dialog is drawn on: a heading, a body that scrolls, and a
/// footer whose buttons stay on screen at the supported 720×480 / 20 pt.
struct Card<'a> {
    id: egui::Id,
    role: egui::accesskit::Role,
    /// What a screen reader announces the dialog and its body as.
    name: &'a str,
    body_name: &'static str,
    heading: &'a str,
    /// Height kept back from the body for the heading, the footer and the gaps.
    /// Independent of the body, which is what keeps the footer in view.
    reserved: f32,
    /// Take the whole height rather than only what the body needs.
    tall: bool,
}

struct Shown<R> {
    footer: R,
    /// The control Return and Esc are safe on, which gets the focus.
    safe_control: Option<egui::Id>,
    /// Esc, or a press beside the card.
    dismissed: bool,
}

impl Card<'_> {
    fn show<R>(
        self,
        ctx: &egui::Context,
        body: impl FnOnce(&mut egui::Ui, &Tokens),
        footer: impl FnOnce(&mut egui::Ui, &Tokens, &mut Option<egui::Id>) -> R,
    ) -> Shown<R> {
        let t = Tokens::of(ctx.theme());
        let content = ctx.content_rect().size();
        let width = (content.x - 64.0).clamp(280.0, 420.0);
        // Leave room for the frame outside the inner Ui.
        let height = (content.y - 112.0).clamp(180.0, 620.0);
        let mut safe_control = None;
        let shown = egui::Modal::new(self.id)
            .frame(
                Frame::new()
                    .fill(t.surface_overlay)
                    .stroke(Stroke::new(1.0, t.border_strong))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(Margin::same(24)),
            )
            .backdrop_color(t.modal_backdrop)
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.set_max_height(height);
                ui.label(RichText::new(self.heading).text_style(TextStyle::Heading));
                ui.add_space(8.0);
                let details = egui::ScrollArea::vertical()
                    .id_salt("body")
                    .auto_shrink([false, !self.tall])
                    .max_height((height - self.reserved).max(72.0))
                    .show(ui, |ui| {
                        let id = ui.unique_id();
                        // Named before its contents, which AccessKit needs to
                        // nest them, and given its bounds once they are known.
                        App::mark_scroll_view(ctx, id, self.body_name, None);
                        body(ui, &t);
                        id
                    });
                App::mark_scroll_view(ctx, details.inner, self.body_name, Some(details.inner_rect));
                ui.add_space(16.0);
                footer(ui, &t, &mut safe_control)
            });
        ctx.accesskit_node_builder(shown.response.id, |node| {
            node.set_role(self.role);
            node.set_label(self.name);
            node.set_modal();
            node.set_bounds(egui::accesskit::Rect {
                x0: f64::from(shown.response.rect.left()),
                y0: f64::from(shown.response.rect.top()),
                x1: f64::from(shown.response.rect.right()),
                y1: f64::from(shown.response.rect.bottom()),
            });
        });
        Shown { dismissed: shown.should_close(), footer: shown.inner, safe_control }
    }
}

impl App {
    fn affected_panels(&self, action: &DestructiveAction) -> Vec<usize> {
        let mut affected = match action {
            DestructiveAction::LoadFiles(loads) => loads
                .iter()
                .filter_map(|(i, _)| (*i < self.panels.len()).then_some(*i))
                .collect(),
            DestructiveAction::Reload(i)
            | DestructiveAction::Clear(i)
            | DestructiveAction::Remove(i) => vec![*i],
            DestructiveAction::Reseed(_) => self.result_panel().into_iter().collect(),
        };
        affected.sort_unstable();
        affected.dedup();
        affected
    }

    pub(super) fn request_destructive(&mut self, action: DestructiveAction) {
        let affected = self.affected_panels(&action);
        let loses_work = affected
            .iter()
            .any(|&i| self.panel_has_unsaved_content(i));
        if loses_work {
            // A confirmation often originates in a popup. Its focused menu
            // item vanishes when the popup closes, so restoring that id after
            // Cancel would only let egui's dead-man switch clear focus on the
            // next pass. Editors remain mounted and are a predictable fallback.
            let restore_focus = match action {
                DestructiveAction::Remove(_) => Some(self.panels[0].editor_id()),
                _ => affected.first().map(|&i| self.panels[i].editor_id()),
            };
            self.dialog = Some(Dialog::Discard { action, restore_focus });
        } else {
            self.apply_destructive(action);
        }
    }

    pub(super) fn apply_destructive(&mut self, action: DestructiveAction) {
        match action {
            DestructiveAction::LoadFiles(loads) => {
                for (slot, file) in loads {
                    while slot >= self.panels.len() && self.panels.len() < MAX_PANELS {
                        self.panels.push(Panel::empty());
                    }
                    if slot < self.panels.len() {
                        self.open_into(slot, file);
                    }
                }
            }
            DestructiveAction::Reload(i) => self.reload_panel(i),
            DestructiveAction::Clear(i) => self.clear_panel(i),
            DestructiveAction::Remove(i) => self.remove_panel(i),
            DestructiveAction::Reseed(seed) => self.start_result(seed),
        }
    }

    pub(super) fn modal_active(&self) -> bool {
        self.dialog.is_some()
    }

    pub(super) fn toggle_help(&mut self) {
        self.dialog = match self.dialog.take() {
            None => Some(Dialog::Help),
            Some(Dialog::Help) => None,
            other => other,
        };
    }

    /// Ask before a save that would resolve Git's conflict with the text it
    /// started from, and remember the question this one interrupts.
    pub(super) fn confirm_unchanged_save(&mut self, path: PathBuf, action: SaveAction) {
        let then = match self.dialog.take() {
            Some(Dialog::Discard { action, .. }) => Then::Discard(action),
            Some(Dialog::Quit { .. }) => Then::AskToQuit,
            Some(Dialog::Help | Dialog::SaveUnchanged { .. }) | None => Then::Stay,
        };
        self.dialog = Some(Dialog::SaveUnchanged { path, action, then });
    }

    fn ask_to_quit(&mut self) {
        // Asked as the prompt opens rather than on every frame it is up:
        // answering reads Git's file.
        let merge_unresolved = self.merge_unresolved() && !self.mergetool_load_failed;
        let target_changed = merge_unresolved && self.merge_target_changed_outside();
        self.dialog = Some(Dialog::Quit { target_changed });
    }

    fn enter_modal_focus(
        &mut self,
        ctx: &egui::Context,
        modal: egui::Id,
        safe_control: Option<egui::Id>,
        restore_focus: Option<egui::Id>,
    ) {
        let Some(safe_control) = safe_control else { return };
        if self.modal_focus.as_ref().is_some_and(|state| state.0 == modal) {
            return;
        }
        let pending_previous = self
            .pending_modal_focus_restore
            .take()
            .map(|(target, _)| target);
        let previous = self
            .modal_focus
            .take()
            .and_then(|(_, previous, _)| previous)
            .or(restore_focus)
            .or(pending_previous)
            .or_else(|| ctx.memory(|memory| memory.focused()));
        ctx.memory_mut(|memory| memory.request_focus(safe_control));
        self.modal_focus = Some((modal, previous, safe_control));
    }

    fn leave_modal_focus(&mut self, ctx: &egui::Context, modal: egui::Id) {
        let Some((active, previous, safe_control)) = self.modal_focus else {
            return;
        };
        if active != modal {
            return;
        }
        self.modal_focus = None;
        ctx.memory_mut(|memory| memory.surrender_focus(safe_control));
        self.pending_modal_focus_restore =
            previous.map(|previous| (previous, ctx.cumulative_pass_nr()));
    }

    fn restore_pending_modal_focus(&mut self, ctx: &egui::Context) {
        if self.modal_active() {
            return;
        }
        if let Some((target, closed_at)) = self.pending_modal_focus_restore
            && ctx.cumulative_pass_nr() > closed_at
        {
            self.pending_modal_focus_restore = None;
            // Clear, Reload and Start over give the panel a new editor, and a
            // prompt that opened over Help remembers Help's own button. A screen
            // reader's adapter panics on a focus that is not on screen, so only
            // something this pass has drawn gets it.
            let candidates = std::iter::once(target).chain(self.panels.iter().map(Panel::editor_id));
            let drawn = ctx.viewport(|viewport| {
                candidates.into_iter().find(|id| viewport.this_pass.used_ids.contains_key(id))
            });
            if let Some(id) = drawn {
                ctx.memory_mut(|memory| memory.request_focus(id));
            }
        }
    }

    pub(super) fn mark_scroll_view(
        ctx: &egui::Context,
        id: egui::Id,
        label: &'static str,
        bounds: Option<egui::Rect>,
    ) {
        ctx.accesskit_node_builder(id, |node| {
            node.set_role(ui::scroll_region_role());
            node.set_label(label);
            if let Some(bounds) = bounds {
                node.set_bounds(egui::accesskit::Rect {
                    x0: f64::from(bounds.left()),
                    y0: f64::from(bounds.top()),
                    x1: f64::from(bounds.right()),
                    y1: f64::from(bounds.bottom()),
                });
            }
        });
    }

    /// Saving the starting text can be intentional, but must not silently
    /// resolve Git's conflict before the user has made that choice.
    pub(super) fn seed_save_modal(&mut self, ctx: &egui::Context) {
        let Some(Dialog::SaveUnchanged { path, action, .. }) = &self.dialog else { return };
        let (path, action) = (path.clone(), *action);
        // This modal takes the quit guard's drawing slot. Native window/menu
        // closes still need cancelling while the save decision is pending.
        if ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let modal_id = egui::Id::new("save-unchanged-result");
        let shown = Card {
            id: modal_id, role: egui::accesskit::Role::AlertDialog,
            name: "Save unchanged result?", heading: "Save unchanged result?",
            body_name: "Unchanged result details", reserved: 168.0, tall: false,
        }.show(ctx, |ui, _| {
            ui.label("Nothing has been taken yet, and the result still matches its starting text. Saving to Git's target replaces the conflict with this unchanged text and marks it resolved.");
        }, |ui, t, safe| ui.horizontal_wrapped(|ui| {
            let confirm = ui::ghost(ui, "Save unchanged result").clicked();
            *safe = Some(ui.next_auto_id());
            (confirm, ui::primary(ui, t, "Cancel", "Esc", true))
        }).inner);
        let (confirm, cancel) = shown.footer;
        self.enter_modal_focus(ctx, modal_id, shown.safe_control, None);
        if confirm || cancel || shown.dismissed {
            let Some(Dialog::SaveUnchanged { then, .. }) = self.dialog.take() else { return };
            self.leave_modal_focus(ctx, modal_id);
            let saved = confirm && self.result_panel().is_some_and(|i| self.write_result_to(i, path, action));
            match then {
                Then::Stay => {}
                Then::Discard(action) if saved => self.apply_destructive(action),
                Then::Discard(action) => self.dialog = Some(Dialog::Discard { action, restore_focus: None }),
                Then::Quit if saved => self.close(ctx),
                Then::Quit | Then::AskToQuit => self.ask_to_quit(),
            }
        }
    }

    pub(super) fn destructive_modal(&mut self, ctx: &egui::Context) {
        let Some(Dialog::Discard { action, restore_focus }) = &self.dialog else {
            self.restore_pending_modal_focus(ctx);
            return;
        };
        let restore_focus = *restore_focus;
        let affected = self.affected_panels(action);
        let names = affected
            .iter()
            .filter(|&&i| self.panel_has_unsaved_content(i))
            .map(|&i| format!("{} · {}", title(i), self.panel_label(i)))
            .collect::<Vec<_>>()
            .join(", ");
        let (heading, verb, explanation) = match action {
            DestructiveAction::LoadFiles(loads) => (
                "Replace unsaved panel contents?",
                if loads.len() == 1 {
                    "Replace panel"
                } else {
                    "Replace panels"
                },
                "Opening the selected file will replace text that exists only in delgui.",
            ),
            DestructiveAction::Reload(_) => (
                "Discard edits and reload?",
                "Discard and reload",
                "Reloading from disk will replace the edits currently in this panel.",
            ),
            DestructiveAction::Clear(_) => (
                "Clear unsaved panel contents?",
                "Clear panel",
                "Clearing removes text that has not been saved anywhere.",
            ),
            DestructiveAction::Remove(_) => (
                "Remove a panel with unsaved contents?",
                "Remove panel",
                "Removing this panel also removes text that has not been saved anywhere.",
            ),
            DestructiveAction::Reseed(_) => (
                "Start the result over?",
                "Start over",
                "Starting over replaces the current result and clears its take history.",
            ),
        };
        let result_affected = self
            .result_panel()
            .is_some_and(|i| self.panels[i].dirty && affected.contains(&i));
        let modal_id = egui::Id::new("destructive-confirmation");
        let shown = Card {
            id: modal_id, role: egui::accesskit::Role::AlertDialog, name: heading, heading,
            // A wrapped two-row footer at the maximum interface font.
            body_name: "Destructive action details", reserved: 168.0, tall: false,
        }.show(ctx, |ui, t| {
            ui.label(RichText::new(explanation).color(t.text_secondary));
            if !names.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new(names).color(t.warning));
            }
        }, |ui, t, safe| ui.horizontal_wrapped(|ui| {
            let save_first = result_affected && ui::ghost(ui, "Save result, then continue").clicked();
            let confirm = ui::ghost(ui, verb).clicked();
            *safe = Some(ui.next_auto_id());
            (save_first, confirm, ui::primary(ui, t, "Cancel", "Esc", true))
        }).inner);
        let (save_first, mut confirm, cancel) = shown.footer;
        self.enter_modal_focus(ctx, modal_id, shown.safe_control, restore_focus);
        if save_first && self.save_result(SaveAction::Save) {
            confirm = true;
        }
        if (confirm || cancel || shown.dismissed) && let Some(Dialog::Discard { action, .. }) = self.dialog.take() {
            self.leave_modal_focus(ctx, modal_id);
            if confirm {
                self.apply_destructive(action);
            }
        }
    }

    /// Decide a close request without drawing anything, and say whether it was
    /// held: it is while any panel holds work that exists only in this process,
    /// or Git's merge is not saved. `quit_guard` draws the prompt.
    ///
    /// Separate from drawing because eframe skips `ui` for a minimized or
    /// covered window and decides the request on what `logic` sent alone
    /// (`update_logic_only`), then drops it: the frame that draws the window
    /// again never sees it.
    pub(super) fn hold_close_request(&mut self, ctx: &egui::Context) -> bool {
        if !ctx.input(|i| i.viewport().close_requested()) {
            self.close_allowed = false;
            return false;
        }
        // `seed_save_modal` takes the quit prompt's place, and cancels for
        // itself only in a frame where it is drawn.
        if matches!(self.dialog, Some(Dialog::SaveUnchanged { .. })) {
            self.close_allowed = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            return true;
        }
        let unresolved = self.settle_merge_resolution();
        // A window whose Git inputs never loaded has no result and cannot make
        // one, so "Git merge is not saved" is a question with one answer. Git
        // is still told the conflict stands -- that was stored just above, and
        // is what the exit status is read from.
        let merge_unresolved = unresolved && !self.mergetool_load_failed;
        if self.closing || (self.unsaved_panels().is_empty() && !merge_unresolved) {
            self.close_allowed = true;
            return false;
        }
        self.close_allowed = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        self.ask_to_quit();
        true
    }

    fn close(&mut self, ctx: &egui::Context) {
        self.closing = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// The prompt for a close request `hold_close_request` held. Result
    /// contents can be saved; other panels still require an explicit discard
    /// decision.
    pub(super) fn quit_guard(&mut self, ctx: &egui::Context) {
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        // Re-check when `logic` did not already hold this frame's close, so an
        // edit drawn in this frame still holds it without duplicating the disk
        // check or `CancelClose`.
        if !std::mem::take(&mut self.close_held_in_logic) {
            self.hold_close_request(ctx);
        }
        let modal_id = egui::Id::new("quit-guard");
        let unsaved = self.unsaved_panels();
        // As `hold_close_request` decides it.
        let merge_unresolved = self.merge_unresolved() && !self.mergetool_load_failed;
        let Some(Dialog::Quit { target_changed }) = self.dialog else {
            self.restore_pending_modal_focus(ctx);
            return;
        };
        if unsaved.is_empty() && !merge_unresolved {
            self.dialog = None;
            self.leave_modal_focus(ctx, modal_id);
            return;
        }
        let result = self
            .result_panel()
            .filter(|i| unsaved.contains(i));
        let has_result = self.result_panel().is_some();
        let other_unsaved = unsaved.iter().any(|i| Some(*i) != result);
        // Saving to Git's target would be refused, so it is not offered: the
        // button used to be the highlighted choice and do nothing, with the
        // refusal in a banner behind this prompt.
        let target_changed = merge_unresolved && target_changed;
        let offer_disk_copy = merge_unresolved && (target_changed
            || self.mergetool.as_ref().is_some_and(MergeSession::has_written));
        let mut discard = false;
        let mut keep = false;
        let mut save_and_quit = false;
        let mut save_result = false;
        let mut preserve_disk = false;
        let save_shortcut = ctx.input(|input| keys::pressed(input).contains(&Action::SaveResult));
        let (name, heading) = if merge_unresolved {
            ("Unresolved Git merge", "Git merge is not saved")
        } else {
            ("Unsaved panel contents", "Unsaved panel contents")
        };
        let shown = Card {
            id: modal_id, role: egui::accesskit::Role::AlertDialog, name, heading,
            body_name: "Unsaved work details", reserved: 168.0, tall: false,
        }.show(ctx, |ui, t| {
            if merge_unresolved {
                let target = self
                    .mergetool
                    .as_ref()
                    .map(|tool| tool.merged.display().to_string())
                    .unwrap_or_default();
                ui.label(
                    RichText::new(if target_changed {
                        format!(
                            "Git's file {target} changed on disk. Quitting unresolved can restore Git's backup over the external edit. Save a disk copy first. To keep your result too, choose Keep working and use Export copy…"
                        )
                    } else {
                        format!(
                            "The current result is unsaved for {target}. Quitting unresolved lets Git restore its backup over earlier saves."
                        )
                    })
                    .color(t.text_secondary),
                );
                if other_unsaved {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!(
                            "{} other panel{} also contain unsaved text or edits.",
                            unsaved.len().saturating_sub(usize::from(result.is_some())),
                            if unsaved.len().saturating_sub(usize::from(result.is_some())) == 1 {
                                ""
                            } else {
                                "s"
                            },
                        ))
                        .color(t.warning),
                    );
                }
            } else {
                ui.label(
                    RichText::new(format!(
                        "{} panel{} contain{} text or edits that exist only in delgui.",
                        unsaved.len(),
                        if unsaved.len() == 1 { "" } else { "s" },
                        if unsaved.len() == 1 { "s" } else { "" },
                    ))
                    .color(t.text_secondary),
                );
            }
            ui.add_space(6.0);
            let names = unsaved.iter()
                .map(|&i| format!("{} · {}", title(i), self.panel_label(i)))
                .collect::<Vec<_>>().join(", ");
            if !names.is_empty() {
                ui.label(RichText::new(names).color(t.warning));
            }
        }, |ui, t, safe| {
            ui.horizontal_wrapped(|ui| {
            if offer_disk_copy {
                preserve_disk = ui::ghost(ui, "Save disk copy…").clicked();
            }
            if !target_changed && merge_unresolved && !other_unsaved && has_result {
                if ui::primary(
                    ui,
                    t,
                    "Save to Git target and quit",
                    keys::save_label(),
                    true,
                ) {
                    save_and_quit = true;
                }
            } else if !target_changed && merge_unresolved && has_result {
                if ui::primary(
                    ui,
                    t,
                    "Save to Git target",
                    keys::save_label(),
                    true,
                ) {
                    save_result = true;
                }
            } else if !merge_unresolved && result.is_some() && !other_unsaved {
                if ui::primary(ui, t, "Save and quit", keys::save_label(), true) {
                    save_and_quit = true;
                }
            } else if !merge_unresolved && result.is_some() && ui::ghost(ui, "Save result").clicked() {
                save_result = true;
            }
            if ui::ghost(
                ui,
                if merge_unresolved {
                    if other_unsaved {
                        "Discard and quit unresolved"
                    } else {
                        "Quit unresolved"
                    }
                } else {
                    "Discard and quit"
                },
            )
            .clicked()
            {
                discard = true;
            }
            *safe = Some(ui.next_auto_id());
            if ui::ghost(ui, "Keep working").clicked() {
                keep = true;
            }
            });
        });
        self.enter_modal_focus(ctx, modal_id, shown.safe_control, None);
        if preserve_disk && let Some(session) = &self.mergetool {
            let name = tagged_file_name(&session.merged, "on-disk");
            let folder = session
                .merged
                .parent()
                .filter(|dir| !dir.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .canonicalize();
            if let Some(path) = desktop::choose_destination(name, folder.ok()) {
                let input = self.panels.iter().filter_map(|panel| panel.path.as_ref())
                    .any(|source| paths_refer_to_same_file(source, &path));
                if input {
                    self.error = Some("Choose a disk copy destination outside the open inputs.".into());
                } else {
                    match session.preserve_disk_copy(&path) {
                        Ok(()) => self.notice = Some(format!("Saved the version on disk to {}", path.display())),
                        Err(error) => self.error = Some(format!("Could not preserve Git's file. {error}")),
                    }
                }
                // Show the outcome in the window and require another close
                // request before Git can restore its backup.
                keep = true;
            }
        }
        if save_shortcut && !target_changed {
            if has_result && !other_unsaved && (merge_unresolved || result.is_some())
            {
                save_and_quit = true;
            } else if has_result && (merge_unresolved || result.is_some()) {
                save_result = true;
            }
        }
        if (save_result || save_and_quit) && !self.save_result(SaveAction::Save) {
            match &mut self.dialog {
                Some(Dialog::SaveUnchanged { then, .. }) if save_and_quit => *then = Then::Quit,
                Some(Dialog::SaveUnchanged { .. }) => {}
                // The file can change while the prompt is up, too.
                _ => self.ask_to_quit(),
            }
        } else if save_and_quit || discard {
            self.dialog = None;
            self.close(ctx);
        }
        // A close request in the same frame as the answer to the last one is a
        // new request, not part of that answer. Which came first cannot be told
        // from inside a frame, and guessing "the answer" drops the request: the
        // prompt it reopened is closed again in the same pass, so the window
        // neither closes nor asks. Leaving the prompt up costs one more click.
        if (keep || shown.dismissed) && !close_requested && matches!(self.dialog, Some(Dialog::Quit { .. })) {
            self.dialog = None;
        }
        if self.dialog.is_none() {
            self.leave_modal_focus(ctx, modal_id);
        }
    }

    pub(super) fn help_modal(&mut self, ctx: &egui::Context) {
        let modal_id = egui::Id::new("help");
        if !matches!(self.dialog, Some(Dialog::Help)) {
            self.leave_modal_focus(ctx, modal_id);
            self.restore_pending_modal_focus(ctx);
            return;
        }
        let shown = Card {
            id: modal_id, role: egui::accesskit::Role::Dialog,
            name: "Keyboard and gestures", heading: "Keyboard & gestures",
            body_name: "Keyboard shortcuts", reserved: 92.0, tall: true,
        }.show(ctx, |ui, t| {
            // The body scrolls one way only, so its contents are as wide as the
            // overlay and a long description wraps inside it. This was a two-way
            // scroll area around a `Grid`, neither of which wraps: the baseline
            // row ended in "compared ag" at the overlay's right edge and the
            // capture notice under the list lost the end of its line.
            const GAP: f32 = 24.0;
            let rows = keys::help_rows();
            let chord = |label: &str| {
                ui::chord(label).color(t.text_primary).background_color(t.surface)
            };
            // The chord column is as wide as its widest chord,
            // measured so that what is left is known before any
            // description is laid out against it.
            let chord_width = rows
                .iter()
                .map(|row| {
                    egui::WidgetText::from(chord(row.label))
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            f32::INFINITY,
                            TextStyle::Body,
                        )
                        .size()
                        .x
                })
                .fold(0.0, f32::max)
                .ceil();
            ui.spacing_mut().item_spacing = Vec2::new(GAP, 8.0);
            let mut group = "";
            for row in rows {
                if row.group != group {
                    group = row.group;
                    ui.horizontal(|ui| {
                        ui.set_min_height(22.0);
                        ui.allocate_space(Vec2::new(chord_width, 0.0));
                        ui.label(ui::micro(row.group).color(t.text_muted));
                    });
                }
                ui.horizontal(|ui| {
                    ui.set_min_height(22.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(chord_width, 22.0),
                        Layout::right_to_left(Align::Center),
                        |ui| {
                            ui.set_min_width(chord_width);
                            ui.label(chord(row.label));
                        },
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(row.describe).color(t.text_secondary),
                        )
                        .wrap(),
                    );
                });
            }
            if let Some(registration) = &self.hotkey {
                ui.add_space(12.0);
                let message = match registration {
                    Ok(_) => format!("{} pastes into delgui from anywhere while it runs", crate::hotkey::LABEL),
                    Err(message) => message.clone(),
                };
                ui.add(egui::Label::new(ui::small(message).color(t.text_muted)).wrap());
            }
        }, |ui, t, safe| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                *safe = Some(ui.next_auto_id());
                ui::primary(ui, t, "Close", "Esc", true)
            }).inner
        });
        self.enter_modal_focus(ctx, modal_id, shown.safe_control, None);
        if shown.footer || shown.dismissed {
            self.dialog = None;
            self.leave_modal_focus(ctx, modal_id);
        }
    }
}
