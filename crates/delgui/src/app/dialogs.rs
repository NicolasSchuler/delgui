//! The questions asked over the window: help, discarding, quitting and saving
//! an unfinished merge. At most one is drawn, and it holds the keyboard.

use std::ops::Range;
use std::path::{Path, PathBuf};

use delgui_core::merge::Outstanding;
use egui::scroll_area::ScrollBarVisibility;
use egui::{Align, Frame, Layout, Margin, RichText, Stroke, TextStyle, Vec2};

use super::document::Panel;
use super::files::paths_refer_to_same_file;
use super::merge_session::{MergeSession, SaveAction, SaveOutcome, Unfinished};
use super::messages::About;
use super::versions::Branch;
use super::{App, DestructiveAction, MAX_PANELS, Seed, tagged_file_name, title};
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
        /// Why the save it offered did not happen.
        refused: Option<String>,
    },
    /// A close request held back while work is unsaved.
    Quit {
        /// Another program changed Git's target, so a save there would be refused.
        target_changed: bool,
        refused: Option<String>,
    },
    /// A save to Git's file that would leave something out without a word.
    SaveUnfinished { path: PathBuf, action: SaveAction, then: Then, unfinished: Unfinished },
    /// Resetting the settings throws choices away. These are the names of those that
    /// would change.
    ResetSettings { changes: Vec<&'static str> },
}

/// What the save was asked for in the middle of, and goes back to.
pub(super) enum Then {
    Stay,
    Discard(DestructiveAction),
    AskToQuit,
    Quit,
    /// Close the window, which asks first if another panel would lose something.
    ReturnToGit,
}

/// What a dialog's button does to the work the dialog asks about, which is all
/// that decides how `Card` draws it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    /// Puts it somewhere safe. This is the blue button, and no other is.
    Constructive,
    /// Neither: nothing speaks for it or against it.
    Neutral,
    /// Throws it away.
    Destructive,
}

struct Answer<'a, T> {
    tone: Tone,
    label: &'a str,
    /// The chord that does the same, or nothing.
    shortcut: &'a str,
    choice: T,
}

/// The card every dialog is drawn on: a heading, a body that scrolls, and a
/// footer whose buttons stay on screen at the supported 720×480 / 20 pt.
///
/// The footer is the same everywhere: the answers in the order given, then the
/// way out, which has a frame and, as the dialog opens, the keyboard. Return and
/// Esc are both that button, so neither can lose anything.
struct Card<'a> {
    id: egui::Id,
    role: egui::accesskit::Role,
    /// What a screen reader announces the dialog and its body as.
    name: &'a str,
    body_name: &'static str,
    heading: &'a str,
    /// Take the whole height rather than only what the body needs.
    tall: bool,
    /// What the button that changes nothing is called.
    way_out: &'a str,
}

struct Shown<T> {
    choice: Option<T>,
    /// The way out, which gets the focus.
    way_out: egui::Id,
    /// The way out was pressed, or Esc, or the mouse beside the card.
    dismissed: bool,
}

impl Card<'_> {
    fn show<T: Copy>(
        self,
        ctx: &egui::Context,
        body: impl FnOnce(&mut egui::Ui, &Tokens),
        answers: &[Answer<'_, T>],
    ) -> Shown<T> {
        let t = Tokens::of(ctx.theme());
        let content = ctx.content_rect().size();
        let most = (content.x - 64.0).max(280.0);
        // Leave room for the frame outside the inner Ui.
        let height = (content.y - 112.0).clamp(180.0, 620.0);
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
                ui.set_width(self.answers_width(ui, answers).max(420.0).min(most));
                ui.set_max_height(height);
                let end = ui.cursor().top() + height;
                ui.label(ui::heading(&t, self.heading));
                ui.add_space(8.0);
                // The body gets what the footer leaves, so that the buttons stay in
                // view. What they take depends on the font and on how they wrap,
                // and is known once they are drawn. Until then the body is short,
                // without the scrollbar that would narrow its text the next time.
                let footer_height = self.id.with("footer height");
                let known = ctx.data(|data| data.get_temp::<f32>(footer_height));
                let (room, bar) = match known {
                    Some(footer) => (end - ui.cursor().top() - footer, ScrollBarVisibility::VisibleWhenNeeded),
                    None => (0.0, ScrollBarVisibility::AlwaysHidden),
                };
                let details = egui::ScrollArea::vertical()
                    .id_salt("body")
                    .auto_shrink([false, !self.tall])
                    .scroll_bar_visibility(bar)
                    .max_height(room.max(72.0))
                    .show(ui, |ui| {
                        let id = ui.unique_id();
                        // Named before its contents, which AccessKit needs to
                        // nest them, and given its bounds once they are known.
                        App::mark_scroll_view(ctx, id, self.body_name, None);
                        body(ui, &t);
                        id
                    });
                App::mark_scroll_view(ctx, details.inner, self.body_name, Some(details.inner_rect));
                let body_end = ui.min_rect().bottom();
                ui.add_space(16.0);
                let answered = self.footer(ui, &t, answers);
                let footer = ui.min_rect().bottom() - body_end;
                if known.is_none_or(|known| (known - footer).abs() > 0.5) {
                    ctx.data_mut(|data| data.insert_temp(footer_height, footer));
                    // Drawn again before anyone sees it. egui centres it by the
                    // size it has now, so it takes its final size already.
                    let hidden = (details.content_size.y - details.inner_rect.height()).max(0.0);
                    let mut whole = ui.min_rect();
                    whole.set_height((whole.height() + hidden).min(height));
                    ui.expand_to_include_rect(whole);
                    ctx.request_discard("the footer of a dialog was measured");
                }
                answered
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
        let dismissed = shown.should_close();
        let (choice, way_out) = shown.inner;
        Shown { choice, dismissed: dismissed || way_out.clicked(), way_out: way_out.id }
    }

    /// What the buttons take in one row.
    fn answers_width<T>(&self, ui: &egui::Ui, answers: &[Answer<'_, T>]) -> f32 {
        let gap = ui.spacing().item_spacing.x;
        let button = |label: &str, shortcut: &str| {
            let shortcut = if shortcut.is_empty() { 0.0 } else { 2.0 * gap + ui::text_width(ui, shortcut) };
            ui::button_width(ui, label) + shortcut + gap
        };
        answers.iter().map(|answer| button(answer.label, answer.shortcut)).sum::<f32>() + button(self.way_out, "Esc")
    }

    fn footer<T: Copy>(&self, ui: &mut egui::Ui, t: &Tokens, answers: &[Answer<'_, T>]) -> (Option<T>, egui::Response) {
        debug_assert!(answers.iter().filter(|answer| answer.tone == Tone::Constructive).count() < 2, "one recommendation");
        // A dialog that asks nothing has only the way out, in the corner.
        let row = if answers.is_empty() {
            Layout::right_to_left(Align::Center)
        } else {
            Layout::left_to_right(Align::Center).with_main_wrap(true)
        };
        ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), ui.spacing().interact_size.y), row, |ui| {
            let mut choice = None;
            for answer in answers {
                let pressed = match answer.tone {
                    Tone::Constructive => ui::primary(ui, t, answer.label, answer.shortcut, true),
                    Tone::Neutral => ui::ghost(ui, answer.label).clicked(),
                    Tone::Destructive => ui::discard(ui, t, answer.label),
                };
                if pressed {
                    choice = Some(answer.choice);
                }
            }
            (choice, ui::framed(ui, t, self.way_out, "Esc"))
        }).inner
    }
}

/// How many places the question about an unfinished merge names. It counts the rest.
const PLACES_NAMED: usize = 4;

/// Where a result lacks something, from top to bottom, and whose change it is:
/// nobody's in particular in a conflict.
fn places(lacks: &Outstanding) -> Vec<(Range<usize>, Option<Branch>)> {
    let kinds = [(&lacks.conflicts, None), (&lacks.ours, Some(Branch::Ours)), (&lacks.theirs, Some(Branch::Theirs))];
    let mut places: Vec<_> = kinds.into_iter()
        .flat_map(|(ranges, gone)| ranges.iter().map(move |range| (range.clone(), gone)))
        .collect();
    places.sort_by_key(|(at, _)| at.start);
    places
}

/// Why the save a question offered did not happen, above the question: it covers
/// the messages, and a button without a visible effect looks broken.
fn refusal(ui: &mut egui::Ui, t: &Tokens, reason: Option<&str>) {
    let Some(reason) = reason else { return };
    ui::announce(&ui.label(RichText::new(reason).color(t.danger)), reason, ui::Tone::Error);
    ui.add_space(8.0);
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
        let loses_work = match &action {
            // Reloading an unedited panel whose file changed on disk is how the
            // user gets the newer file; only local edits need confirmation.
            DestructiveAction::Reload(_) => affected.iter().any(|&i| self.panel_has_unsaved_content(i)),
            _ => affected.iter().any(|&i| self.panel_would_lose_content(i)),
        };
        if loses_work {
            // A confirmation often originates in a popup. Its focused menu
            // item vanishes when the popup closes, so restoring that id after
            // Cancel would only let egui's dead-man switch clear focus on the
            // next pass. Editors remain mounted and are a predictable fallback.
            let restore_focus = match action {
                DestructiveAction::Remove(_) => Some(self.panels[0].editor_id()),
                _ => affected.first().map(|&i| self.panels[i].editor_id()),
            };
            self.dialog = Some(Dialog::Discard { action, restore_focus, refused: None });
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
            DestructiveAction::Reseed(Seed::Empty) => self.start_result(None),
            DestructiveAction::Reseed(Seed::Panel(i)) => self.start_result(Some(i)),
            DestructiveAction::Reseed(Seed::Merge) => self.start_merge(),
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

    /// Ask before Git gets a result that leaves something out, and remember the
    /// question this one interrupts.
    pub(super) fn ask_about_unfinished(&mut self, path: PathBuf, action: SaveAction, unfinished: Unfinished) {
        let then = match self.dialog.take() {
            Some(Dialog::Discard { action, .. }) => Then::Discard(action),
            Some(Dialog::Quit { .. }) => Then::AskToQuit,
            Some(Dialog::Help | Dialog::SaveUnfinished { .. } | Dialog::ResetSettings { .. }) | None => Then::Stay,
        };
        self.dialog = Some(Dialog::SaveUnfinished { path, action, then, unfinished });
    }

    /// Open the quit prompt. `refused` is why a save it offered did not happen,
    /// and stays when the window is asked to close once more.
    fn ask_to_quit(&mut self, refused: Option<String>) {
        // Asked as the prompt opens rather than on every frame it is up:
        // answering reads Git's file.
        let merge_unresolved = self.merge_unresolved() && !self.mergetool_load_failed;
        let target_changed = merge_unresolved && self.merge_target_changed_outside();
        let before = match self.dialog.take() {
            Some(Dialog::Quit { refused, .. }) => refused,
            _ => None,
        };
        self.dialog = Some(Dialog::Quit { target_changed, refused: refused.or(before) });
    }

    fn enter_modal_focus(
        &mut self,
        ctx: &egui::Context,
        modal: egui::Id,
        safe_control: egui::Id,
        restore_focus: Option<egui::Id>,
    ) {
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
        if self.pending_modal_focus_restore.is_some() {
            ctx.request_repaint();
        }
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

    /// What the result has in a place that lacks a change, and who made the change.
    fn lack(&self, at: &Range<usize>, gone: Option<Branch>) -> String {
        let letter = |branch| self.side_panel(branch).map(title);
        let who = match gone {
            Some(branch) => letter(branch).map_or("One side".into(), String::from),
            None => match (letter(Branch::Ours), letter(Branch::Theirs)) {
                (Some(ours), Some(theirs)) => format!("{ours} and {theirs} both"),
                _ => "Both sides".into(),
            },
        };
        if at.is_empty() {
            let place = if at.start == 0 { "at the start".into() } else { format!("after line {}", at.start) };
            let missing = if gone.is_some() { "It is missing." } else { "The result has neither." };
            return format!("{who} added something {place}. {missing}");
        }
        let (lines, them) = if at.len() == 1 {
            (format!("Line {} is", at.end), "it")
        } else {
            (format!("Lines {}–{} are", at.start + 1, at.end), "them")
        };
        let state = if gone.is_some() { "the original text again" } else { "still the original text" };
        format!("{lines} {state}. {who} changed {them}.")
    }

    /// Git commits what a save gives it, so what is missing in a result has to be
    /// said before that. Nothing says it afterwards.
    pub(super) fn unfinished_save_modal(&mut self, ctx: &egui::Context) {
        let Some(Dialog::SaveUnfinished { path, action, unfinished, .. }) = &self.dialog else { return };
        let (path, action) = (path.clone(), *action);
        // This modal takes the quit guard's drawing slot. Native window/menu
        // closes still need cancelling while the save decision is pending.
        if ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let mut first = None;
        let (heading, sentences) = match unfinished {
            Unfinished::Lacks(lacks) => {
                let places = places(lacks);
                let mut sentences: Vec<_> = places.iter().take(PLACES_NAMED).map(|(at, gone)| self.lack(at, *gone)).collect();
                match places.len().saturating_sub(PLACES_NAMED) {
                    0 => {}
                    1 => sentences.push("1 more place like these.".into()),
                    more => sentences.push(format!("{more} more places like these.")),
                }
                first = places.into_iter().next();
                ("Save an unfinished merge?", sentences)
            }
            Unfinished::Empty => ("Save an empty file?", vec!["The result has no text.".to_owned()]),
            Unfinished::Unknown(reason) => {
                let text = "Git could not compare the result with both sides. Something may be missing in it.";
                ("Save without a check?", vec![text.to_owned(), reason.clone()])
            }
        };
        // Not the blue one: the question is here because this save is more often
        // a slip than a decision.
        let save = Answer { tone: Tone::Neutral, label: "Save anyway", shortcut: "", choice: () };
        let modal_id = egui::Id::new("save-unfinished-merge");
        let shown = Card {
            id: modal_id, role: egui::accesskit::Role::AlertDialog, name: heading, heading,
            body_name: "What the result lacks", tall: false, way_out: "Go back",
        }.show(ctx, |ui, t| {
            for sentence in &sentences {
                ui.label(sentence);
            }
            ui.add_space(6.0);
            ui.label(RichText::new("If you save it now, Git takes the merge as finished.").color(t.text_secondary));
        }, &[save]);
        let confirm = shown.choice.is_some();
        self.enter_modal_focus(ctx, modal_id, shown.way_out, None);
        if !confirm && !shown.dismissed {
            return;
        }
        let Some(Dialog::SaveUnfinished { then, .. }) = self.dialog.take() else { return };
        self.leave_modal_focus(ctx, modal_id);
        if !confirm {
            // Back to the merge, not to a question that waited for the save.
            if let Some((at, gone)) = first {
                self.show_place(at, gone);
            }
            return;
        }
        let outcome = match self.result_panel() {
            Some(i) => {
                let text = self.panels[i].text.clone();
                let outcome = self.write_result_to(i, path, action);
                if outcome == SaveOutcome::Saved
                    && let Some(session) = &mut self.mergetool
                {
                    session.accept(&text);
                }
                outcome
            }
            None => SaveOutcome::Cancelled,
        };
        let saved = outcome == SaveOutcome::Saved;
        let refused = if let SaveOutcome::Refused(reason) = outcome { Some(reason) } else { None };
        match then {
            Then::Stay => {}
            Then::Discard(action) if saved => self.apply_destructive(action),
            Then::Discard(action) => {
                self.dialog = Some(Dialog::Discard { action, restore_focus: None, refused });
            }
            Then::Quit if saved => self.close(ctx),
            Then::Quit | Then::AskToQuit => self.ask_to_quit(refused),
            Then::ReturnToGit if saved => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            // The message over the diff says why it was not saved.
            Then::ReturnToGit => {}
        }
    }

    pub(super) fn reset_settings_modal(&mut self, ctx: &egui::Context) {
        let Some(Dialog::ResetSettings { changes }) = &self.dialog else { return };
        let changes = changes.join(", ");
        let modal_id = egui::Id::new("reset-settings");
        let shown = Card {
            id: modal_id, role: egui::accesskit::Role::AlertDialog,
            name: "Reset settings?", heading: "Reset settings?",
            body_name: "Settings that would change", tall: false, way_out: "Cancel",
        }.show(ctx, |ui, t| {
            let rule = "Everything in Settings goes back to its default. Only these change:";
            ui.label(RichText::new(rule).color(t.text_secondary));
            ui.add_space(6.0);
            ui.label(RichText::new(changes).color(t.warning));
            ui.add_space(6.0);
            ui.label(RichText::new("You can undo this until you close Settings.").color(t.text_secondary));
        }, &[Answer { tone: Tone::Destructive, label: "Reset settings", shortcut: "", choice: () }]);
        self.enter_modal_focus(ctx, modal_id, shown.way_out, None);
        let confirm = shown.choice.is_some();
        if confirm || shown.dismissed {
            self.dialog = None;
            self.leave_modal_focus(ctx, modal_id);
            if confirm {
                self.preferences.reset();
                self.touch();
                self.pending_modal_focus_restore = None;
                self.focus_undo_reset = true;
                ctx.request_repaint();
            }
        }
    }

    pub(super) fn destructive_modal(&mut self, ctx: &egui::Context) {
        let Some(Dialog::Discard { action, restore_focus, refused }) = &self.dialog else {
            self.restore_pending_modal_focus(ctx);
            return;
        };
        let restore_focus = *restore_focus;
        let affected = self.affected_panels(action);
        let names = affected
            .iter()
            .filter(|&&i| match action {
                DestructiveAction::Reload(_) => self.panel_has_unsaved_content(i),
                _ => self.panel_would_lose_content(i),
            })
            .map(|&i| format!("{} · {}", title(i), self.panel_label(i)))
            .collect::<Vec<_>>()
            .join(", ");
        let clear = match action {
            DestructiveAction::Clear(i) if self.panels[*i].result => "Clear the result?".to_owned(),
            DestructiveAction::Clear(i) => format!("Clear panel {}?", title(*i)),
            _ => String::new(),
        };
        let (heading, verb, explanation) = match action {
            DestructiveAction::LoadFiles(loads) => (
                "Replace unsaved panel contents?",
                if loads.len() == 1 {
                    "Replace panel"
                } else {
                    "Replace panels"
                },
                if loads.len() == 1 {
                    "Opening the selected file will replace text that exists only in delgui."
                } else {
                    "Opening the selected files will replace text that exists only in delgui."
                },
            ),
            DestructiveAction::Reload(_) => (
                "Discard edits and reload?",
                "Discard and reload",
                "Reloading from disk will replace the edits currently in this panel.",
            ),
            DestructiveAction::Clear(_) => (
                clear.as_str(),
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
            .is_some_and(|i| self.panel_has_unsaved_content(i) && affected.contains(&i));
        #[derive(Clone, Copy)]
        enum Choice { SaveFirst, Discard }
        let mut answers = vec![Answer { tone: Tone::Destructive, label: verb, shortcut: "", choice: Choice::Discard }];
        if result_affected {
            let label = "Save result, then continue";
            answers.insert(0, Answer { tone: Tone::Constructive, label, shortcut: "", choice: Choice::SaveFirst });
        }
        let modal_id = egui::Id::new("destructive-confirmation");
        let shown = Card {
            id: modal_id, role: egui::accesskit::Role::AlertDialog, name: heading, heading,
            body_name: "Destructive action details", tall: false, way_out: "Cancel",
        }.show(ctx, |ui, t| {
            refusal(ui, t, refused.as_deref());
            ui.label(RichText::new(explanation).color(t.text_secondary));
            if !names.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new(names).color(t.warning));
            }
        }, &answers);
        self.enter_modal_focus(ctx, modal_id, shown.way_out, restore_focus);
        let confirm = match shown.choice {
            Some(Choice::SaveFirst) => match self.save_result(SaveAction::Save) {
                SaveOutcome::Saved => true,
                SaveOutcome::Cancelled | SaveOutcome::NeedsConfirmation => false,
                SaveOutcome::Refused(reason) => {
                    if let Some(Dialog::Discard { refused, .. }) = &mut self.dialog {
                        *refused = Some(reason);
                    }
                    false
                }
            },
            Some(Choice::Discard) => true,
            None => false,
        };
        let dismiss = shown.choice.is_none() && shown.dismissed;
        if (confirm || dismiss) && matches!(self.dialog, Some(Dialog::Discard { .. })) {
            let Some(Dialog::Discard { action, .. }) = self.dialog.take() else { unreachable!() };
            self.leave_modal_focus(ctx, modal_id);
            if confirm {
                let is_reseed = matches!(action, DestructiveAction::Reseed(_));
                self.apply_destructive(action);
                // `apply_destructive` mints a fresh `DocumentId` on the affected
                // panel, invalidating the pre-modal `restore_focus` id. Retarget
                // focus restoration to the panel's new editor (or let `focus_diff`
                // claim focus on Reseed) so focus does not fall back to Panel A.
                if let Some(target) = self
                    .focus_panel
                    .and_then(|i| self.panels.get(i))
                    .map(Panel::editor_id)
                {
                    self.pending_modal_focus_restore = Some((target, ctx.cumulative_pass_nr()));
                    ctx.request_repaint();
                } else if is_reseed {
                    self.pending_modal_focus_restore = None;
                }
            }
        }
    }

    /// Decide a close request without drawing anything, and say whether it was
    /// held: it is while closing would lose work made in this window (see
    /// `unsaved_panels`), or Git's merge is not saved. `quit_guard` draws the prompt.
    ///
    /// Separate from drawing because eframe skips `ui` for a minimized or
    /// covered window and decides the request on what `logic` sent alone
    /// (`update_logic_only`), then drops it: the frame that draws the window
    /// again never sees it.
    pub(super) fn hold_close_request(&mut self, ctx: &egui::Context) -> bool {
        if !ctx.input(|i| i.viewport().close_requested()) {
            if ctx.current_pass_index() == 0 {
                self.close_allowed = false;
            }
            return false;
        }
        // `unfinished_save_modal` takes the quit prompt's place, and cancels for
        // itself only in a frame where it is drawn.
        if matches!(self.dialog, Some(Dialog::SaveUnfinished { .. })) {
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
            self.preferences.commit_ignore();
            self.close_allowed = true;
            return false;
        }
        self.close_allowed = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        self.ask_to_quit(None);
        true
    }

    /// Save for Git, and if that worked, close the window the way its own button does.
    pub(super) fn save_and_return_to_git(&mut self, ctx: &egui::Context) {
        match self.save_result(SaveAction::Save) {
            SaveOutcome::Saved => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            SaveOutcome::NeedsConfirmation => {
                if let Some(Dialog::SaveUnfinished { then, .. }) = &mut self.dialog {
                    *then = Then::ReturnToGit;
                }
            }
            SaveOutcome::Cancelled | SaveOutcome::Refused(_) => {}
        }
    }

    fn close(&mut self, ctx: &egui::Context) {
        self.preferences.commit_ignore();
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
        if !self.close_held_in_logic {
            self.hold_close_request(ctx);
        }
        let modal_id = egui::Id::new("quit-guard");
        let Some(Dialog::Quit { target_changed, refused }) = &self.dialog else {
            self.restore_pending_modal_focus(ctx);
            return;
        };
        let unsaved = self.unsaved_panels();
        // As `hold_close_request` decides it.
        let merge_unresolved = self.merge_unresolved() && !self.mergetool_load_failed;
        if unsaved.is_empty() && !merge_unresolved {
            self.dialog = None;
            self.leave_modal_focus(ctx, modal_id);
            return;
        }
        let result = self
            .result_panel()
            .filter(|i| unsaved.contains(i));
        let has_result = self.result_panel().is_some();
        let others = unsaved.iter().filter(|&&i| Some(i) != result).count();
        let other_unsaved = others > 0;
        // Saving to Git's target would be refused, so it is not offered: the
        // button used to be the highlighted choice and do nothing, with the
        // refusal in a banner behind this prompt.
        let target_changed = merge_unresolved && *target_changed;
        let offer_disk_copy = merge_unresolved && (target_changed
            || self.mergetool.as_ref().is_some_and(MergeSession::has_written));
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Choice { DiskCopy, SaveAndQuit, Save, Discard }
        let mut answers = Vec::new();
        if offer_disk_copy {
            // With Git's file changed under the prompt, this copy is what keeps
            // that change, and saving the result is not on offer.
            let tone = if target_changed { Tone::Constructive } else { Tone::Neutral };
            answers.push(Answer { tone, label: "Save disk copy…", shortcut: "", choice: Choice::DiskCopy });
        }
        let save = if target_changed {
            None
        } else if merge_unresolved {
            has_result.then_some(if other_unsaved {
                ("Save to Git target", Choice::Save)
            } else {
                ("Save and return to Git", Choice::SaveAndQuit)
            })
        } else {
            result.is_some().then_some(if other_unsaved {
                ("Save result", Choice::Save)
            } else {
                ("Save and quit", Choice::SaveAndQuit)
            })
        };
        if let Some((label, choice)) = save {
            answers.push(Answer { tone: Tone::Constructive, label, shortcut: keys::save_label(), choice });
        }
        let discard = match (merge_unresolved, other_unsaved) {
            (true, true) => "Discard and quit unresolved",
            (true, false) => "Quit unresolved",
            (false, _) => "Discard and quit",
        };
        answers.push(Answer { tone: Tone::Destructive, label: discard, shortcut: "", choice: Choice::Discard });
        let save_shortcut = ctx.input(|input| keys::pressed(input).contains(&Action::SaveResult));
        let (name, heading) = if merge_unresolved {
            ("Unresolved Git merge", "Git merge is not saved")
        } else {
            ("Unsaved panel contents", "Unsaved panel contents")
        };
        let shown = Card {
            id: modal_id, role: egui::accesskit::Role::AlertDialog, name, heading,
            body_name: "Unsaved work details", tall: false, way_out: "Keep working",
        }.show(ctx, |ui, t| {
            refusal(ui, t, refused.as_deref());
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
                        RichText::new(if others == 1 {
                            "1 other panel also contains unsaved text or edits.".to_owned()
                        } else {
                            format!("{others} other panels also contain unsaved text or edits.")
                        })
                        .color(t.warning),
                    );
                }
            } else {
                ui.label(
                    RichText::new(if self.mergetool.is_some() {
                        "Closing the window loses text or edits that exist only in delgui:"
                    } else {
                        "Closing the window loses what you typed or changed:"
                    })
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
        }, &answers);
        let choice = match save {
            Some((_, choice)) if save_shortcut => Some(choice),
            _ => shown.choice,
        };
        let mut keep = shown.dismissed;
        self.enter_modal_focus(ctx, modal_id, shown.way_out, None);
        if choice == Some(Choice::DiskCopy) && let Some(session) = &self.mergetool {
            let name = tagged_file_name(&session.merged, "on-disk");
            let folder = session
                .merged
                .parent()
                .filter(|dir| !dir.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .canonicalize();
            if let Some(path) = desktop::choose_destination(name, folder.ok()) {
                let resolved = super::files::save_destination(&path, Some(&session.merged));
                let failed = match resolved {
                    Err(error) => Some(format!("Could not preserve Git's file. {error}")),
                    Ok(target) => {
                        let input = self.panels.iter().filter_map(Panel::input_path).any(|source| {
                            [&path, &target].iter().any(|to| paths_refer_to_same_file(source, to))
                        });
                        if input {
                            Some("Choose a disk copy destination outside the open inputs.".to_owned())
                        } else {
                            session.preserve_disk_copy(&path).err().map(|error| format!("Could not preserve Git's file. {error}"))
                        }
                    }
                };
                if let Some(reason) = failed {
                    self.messages.report(About::DiskCopy, ui::Tone::Error, reason.clone(), None);
                    self.ask_to_quit(Some(reason));
                } else {
                    let text = format!("Saved the version on disk to {}", path.display());
                    self.messages.report(About::DiskCopy, ui::Tone::Info, text, None);
                    // Show the outcome in the window and require another close
                    // request before Git can restore its backup.
                    keep = true;
                }
            }
        }
        let save_and_quit = choice == Some(Choice::SaveAndQuit);
        let mut leave = save_and_quit || choice == Some(Choice::Discard);
        if save_and_quit || choice == Some(Choice::Save) {
            match self.save_result(SaveAction::Save) {
                SaveOutcome::Saved => {
                    if let Some(Dialog::Quit { refused, .. }) = &mut self.dialog {
                        *refused = None;
                    }
                }
                SaveOutcome::Cancelled => leave = false,
                SaveOutcome::NeedsConfirmation => {
                    if save_and_quit && let Some(Dialog::SaveUnfinished { then, .. }) = &mut self.dialog {
                        *then = Then::Quit;
                    }
                    leave = false;
                }
                SaveOutcome::Refused(reason) => {
                    // The file can change while the prompt is up, too.
                    self.ask_to_quit(Some(reason));
                    leave = false;
                }
            }
        }
        if leave {
            self.dialog = None;
            self.close(ctx);
        }
        // A close request in the same frame as the answer to the last one is a
        // new request, not part of that answer. Which came first cannot be told
        // from inside a frame, and guessing "the answer" drops the request: the
        // prompt it reopened is closed again in the same pass, so the window
        // neither closes nor asks. Leaving the prompt up costs one more click.
        if keep && !close_requested && matches!(self.dialog, Some(Dialog::Quit { .. })) {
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
            body_name: "Keyboard shortcuts", tall: true, way_out: "Close",
        }.show::<()>(ctx, |ui, t| {
            // The body scrolls one way only, so its contents are as wide as the
            // overlay and a long description wraps inside it. This was a two-way
            // scroll area around a `Grid`, neither of which wraps: the baseline
            // row ended in "compared ag" at the overlay's right edge and the
            // capture notice under the list lost the end of its line.
            const GAP: f32 = 24.0;
            let mut rows = keys::help_rows();
            rows.retain(|row| row.label != "drop" || desktop::takes_drops());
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
            ui.add(
                egui::Label::new(
                    ui::small(
                        "Click a panel's letter (or use ⋯ → Make baseline) to compare other panels against it. \
                         Choose Combine… to build a merged result by taking differences from any panel.",
                    )
                    .color(t.text_muted),
                )
                .wrap(),
            );
            ui.add_space(10.0);
            let mut group = "";
            for row in rows {
                if row.group != group {
                    group = row.group;
                    ui.horizontal(|ui| {
                        ui.set_min_height(22.0);
                        ui.allocate_space(Vec2::new(chord_width, 0.0));
                        ui.label(ui::micro(ui, row.group).color(t.text_muted));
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
        }, &[]);
        self.enter_modal_focus(ctx, modal_id, shown.way_out, None);
        if shown.dismissed {
            self.dialog = None;
            self.leave_modal_focus(ctx, modal_id);
        }
    }
}
