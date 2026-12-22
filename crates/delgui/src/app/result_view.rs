//! The band the result is built in.

use super::*;

impl App {
    pub(super) fn result_identity_view(&mut self, i: usize) -> ResultIdentityView {
        let name = self.panels[i]
            .saved_to
            .is_some()
            .then(|| self.panel_label(i));
        let (state, state_is_success) = if let Some(tool) = &self.mergetool {
            if self.panels[i].saved_at(&tool.merged) {
                ("saved".to_owned(), true)
            } else if self.panels[i].saved_to.is_none() && self.result.untouched() {
                ("Nothing taken yet · not saved".to_owned(), false)
            } else {
                ("not saved".to_owned(), false)
            }
        } else {
            match (
                &self.panels[i].saved_to,
                self.panels[i].dirty,
                self.result_last_save_is_current(i),
            ) {
                (None, _, _) => ("not saved".to_owned(), false),
                (Some(_), true, _) => ("unsaved changes".to_owned(), false),
                (Some(_), false, true) => ("saved".to_owned(), true),
                (Some(_), false, false) => ("saved file missing or changed".to_owned(), false),
            }
        };
        let destination = self
            .mergetool
            .as_ref()
            .map(|tool| ("Git target:", tool.merged.display().to_string()))
            .or_else(|| {
                self.panels[i]
                    .saved_to
                    .as_ref()
                    .map(|path| ("Saved to:", path.display().to_string()))
            });
        let flash = match self.flash.clone() {
            Some((text, at)) if at.elapsed() < FLASH => {
                Some(text)
            }
            Some(_) => {
                self.flash = None;
                None
            }
            None => None,
        };
        ResultIdentityView {
            name,
            state,
            state_is_success,
            destination,
            detail: self.panels[i].detail(),
            flash,
        }
    }

    /// What the result is called, how far it is from disk, and how big it is.
    ///
    /// The number of lines goes where there is no room for all of it, and then the name
    /// and the path lose their middle.
    pub(super) fn result_identity(ui: &mut egui::Ui, t: &Tokens, view: &ResultIdentityView) {
        let room = ui.available_width();
        let gap = ui.spacing().item_spacing.x;
        let tag = ui::micro(ui, "result").color(t.accent);
        let state = ui::small(&view.state).color(if view.state_is_success { t.success } else { t.warning });
        let name_look = |name: String| ui::strong(name).color(t.text_primary);
        let quiet = |text: String| ui::small(text).color(t.text_muted);
        let mut fixed = ui::text_width(ui, tag.clone()) + gap + ui::text_width(ui, state.clone());
        fixed += view.flash.iter().map(|text| gap + ui::text_width(ui, text)).sum::<f32>();
        let mut natural = Vec::new();
        if let Some(name) = &view.name {
            fixed += gap;
            natural.push(ui::text_width(ui, name_look(name.clone())));
        }
        if let Some((what, path)) = &view.destination {
            fixed += 2.0 * gap + ui::text_width(ui, quiet((*what).to_owned()));
            natural.push(ui::text_width(ui, quiet(path.clone())));
        }
        let detail = view.detail.as_ref().filter(|detail| {
            let detail = gap + ui::text_width(ui, quiet((*detail).clone()));
            fixed + detail + natural.iter().sum::<f32>() <= room
        });
        let share = fair_share(&natural, room - fixed).max(ui::least_name_width(ui));

        ui.label(tag);
        // The name only once it *is* one. Until the result is saved,
        // `Panel::name` has nothing to go on and answers "Result", so the band
        // read "RESULT Result not saved yet" -- the same fact three times, with
        // the tag and the status each saying it better than the middle one did.
        if let Some(name) = &view.name {
            let place = view.destination.as_ref().map_or(name, |(_, path)| path);
            ui::name(ui, name, place, share, name_look);
        }
        ui.label(state);
        if let Some((what, path)) = &view.destination {
            ui.label(quiet((*what).to_owned()));
            ui::name(ui, path, path, share, quiet);
        }
        if let Some(detail) = detail {
            ui.label(quiet(detail.clone()));
        }
        if let Some(text) = &view.flash {
            ui::status(ui, text, t.success);
            ui.ctx().request_repaint_after(FLASH);
        }
    }

    /// Save As is an export in mergetool mode, so name the effect rather than
    /// suggesting that it retargets Git's canonical MERGED file.
    pub(super) fn alternate_save_action(&self) -> SaveAction {
        if self.mergetool.is_some() { SaveAction::Export } else { SaveAction::SaveAs }
    }

    pub(super) fn alternate_result_save_label(&self) -> &'static str {
        if self.mergetool.is_some() {
            "Export copy…"
        } else {
            "Save as…"
        }
    }

    /// The ways out of the feature: the clipboard, a file, or somewhere else.
    pub(super) fn result_controls(&self, ui: &mut egui::Ui, t: &Tokens, i: usize, act: &mut BandActions) {
        let has_text = !self.panels[i].text.is_empty();
        let first_save = self.result_save_target(i).is_none();
        if ui::primary(
            ui,
            t,
            if first_save { "Save…" } else { "Save" },
            keys::save_label(),
            true,
        ) {
            act.save = Some(SaveAction::Save);
        }
        if ui::ghost_enabled(ui, "Copy", has_text)
            .on_hover_text("Copy the whole result to the clipboard")
            .clicked()
        {
            act.copy = true;
        }
        let menu = egui::Button::new(RichText::new("⋯").color(t.text_secondary))
            .corner_radius(radius::CHIP)
            .min_size(Vec2::splat(26.0));
        let menu = egui::containers::menu::MenuButton::from_button(menu);
        ui::menu(ui, menu, "Result options", |ui| {
            if !first_save && ui::menu_item(ui, self.alternate_result_save_label()).clicked() {
                act.save = Some(self.alternate_save_action());
                ui.close();
            }
            ui.label(ui::micro(ui, "place").color(t.text_muted));
            for placement in ResultPlacement::ALL {
                let on = self.preferences.settings.result_placement == placement;
                if ui::radio(ui, on, placement.label()).clicked() {
                    act.placement = Some(placement);
                    ui.close();
                }
            }
            ui.separator();
            // Re-seeding lives here because `Combine…` is gone from the strip
            // once a result exists, and starting over from a different panel is a
            // normal thing to want half way through.
            ui.label(ui::micro(ui, "start over from").color(t.text_muted));
            for j in 0..self.panels.len() {
                if self.panels[j].result || self.panels[j].text.is_empty() {
                    continue;
                }
                let label = format!("{} · {}", title(j), self.panel_label(j));
                if ui::menu_item(ui, label).clicked() {
                    act.seed = Some(Seed::Panel(j));
                    ui.close();
                }
            }
            if ui::menu_item(ui, "Start empty").clicked() {
                act.seed = Some(Seed::Empty);
                ui.close();
            }
            ui.separator();
            if self.result.building && ui::menu_item(ui, "Stop building").clicked() {
                act.stop = true;
                ui.close();
            }
            if self.panels.len() > 2 && ui::menu_item(ui, "Remove the result panel").clicked() {
                act.remove = true;
                ui.close();
            }
        });
    }

    /// The result, in a band of its own.
    ///
    /// This is the buffer being authored, so it gets a whole edge of the window:
    /// as a column in the panel row it would be one sixth of a 260 px strip. The
    /// band being there at all is also what says the app is building something,
    /// which is a stronger signal than any label.
    pub(super) fn result_band(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let t = ui::tokens(ui);
        let Some(i) = self.result_panel() else {
            return;
        };
        // egui makes a panel as high as what is in it. The editor shows whole lines only, and
        // what is left over would be a strip of bare window under the band.
        ui.set_min_height(ui.available_height());
        let identity = self.result_identity_view(i);
        let mut act = BandActions::default();
        // Controls keep their hit bounds; the potentially long destination and
        // status own the flexible lane and scroll without adding another row to
        // the compact result editor.
        let status = |ui: &mut egui::Ui| {
            let row = Vec2::new(ui.available_width(), ui::strip_height(ui));
            let identity_scroll = egui::ScrollArea::horizontal()
                .id_salt("result-identity")
                .auto_shrink([false, true])
                .show(&mut ui::lane(ui, row), |ui| {
                    let scroll_id = ui.unique_id();
                    Self::mark_scroll_view(
                        ctx,
                        scroll_id,
                        "Result status and destination",
                        None,
                    );
                    ui.horizontal(|ui| Self::result_identity(ui, &t, &identity));
                    scroll_id
                });
            Self::mark_scroll_view(
                ctx,
                identity_scroll.inner,
                "Result status and destination",
                Some(identity_scroll.inner_rect),
            );
        };
        // At a side the band is narrow, and beside the buttons there is no room for a word.
        // It is tall there as well, so they get a row of their own.
        if ui.available_height() > ui.available_width() {
            status(ui);
            ui.horizontal_wrapped(|ui| self.result_controls(ui, &t, i, &mut act));
        } else {
            egui::containers::Sides::new()
                .shrink_left()
                .height(ui::strip_height(ui))
                .show(ui, status, |ui| self.result_controls(ui, &t, i, &mut act));
        }
        ui.add_space(BEFORE_RESULT);
        let editor_name = format!("Result editor, {}", self.panel_label(i));
        let hint = "Result editor — take differences from the diff, or type here";
        let (_, changed) = self.editor(ui, i, editor_name, hint);
        if changed {
            self.result_edited(i);
        }
        if let Some(action) = act.save {
            self.save_result(action);
        }
        if act.copy {
            self.copy_result(ctx);
        }
        if let Some(placement) = act.placement {
            self.preferences.settings.result_placement = placement;
        }
        if let Some(seed) = act.seed {
            let from = match seed {
                Seed::Panel(i) => Some(i),
                Seed::Empty => None,
            };
            self.request_destructive(DestructiveAction::Reseed(from));
        }
        if act.stop {
            self.stop_building();
        }
        if act.remove {
            self.request_destructive(DestructiveAction::Remove(i));
        }
    }
}
