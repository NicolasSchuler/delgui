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
            .map(|tool| format!("Git target: {}", tool.merged.display()))
            .or_else(|| {
                self.panels[i]
                    .saved_to
                    .as_ref()
                    .map(|path| format!("Saved to: {}", path.display()))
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
    pub(super) fn result_identity(ui: &mut egui::Ui, t: &Tokens, view: &ResultIdentityView) {
        ui.label(ui::micro("result").color(t.accent));
        // The name only once it *is* one. Until the result is saved,
        // `Panel::name` has nothing to go on and answers "Result", so the band
        // read "RESULT Result not saved yet" -- the same fact three times, with
        // the tag and the status each saying it better than the middle one did.
        if let Some(name) = &view.name {
            ui.label(ui::strong(name).color(t.text_primary));
        }
        ui.label(ui::small(&view.state).color(if view.state_is_success {
            t.success
        } else {
            t.warning
        }));
        if let Some(full) = &view.destination {
            let response = ui
                .add_sized(
                    [ui.available_width().clamp(96.0, 320.0), 20.0],
                    egui::Label::new(ui::small(full).color(t.text_muted)).truncate(),
                )
                .on_hover_text(full);
            ui.ctx().accesskit_node_builder(response.id, |node| {
                node.set_description(full.as_str());
            });
        }
        if let Some(detail) = &view.detail {
            ui.label(ui::small(detail).color(t.text_muted));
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
            .frame_when_inactive(false)
            .corner_radius(radius::CHIP)
            .min_size(Vec2::splat(26.0));
        let (response, _) = egui::containers::menu::MenuButton::from_button(menu).ui(ui, |ui| {
            if !first_save && ui.button(self.alternate_result_save_label()).clicked() {
                act.save = Some(self.alternate_save_action());
                ui.close();
            }
            ui.label(ui::micro("place").color(t.text_muted));
            for placement in ResultPlacement::ALL {
                let on = self.preferences.settings.result_placement == placement;
                if ui.radio(on, placement.label()).clicked() {
                    act.placement = Some(placement);
                    ui.close();
                }
            }
            ui.separator();
            // Re-seeding lives here because `Combine…` is gone from the strip
            // once a result exists, and starting over from a different panel is a
            // normal thing to want half way through.
            ui.label(ui::micro("start over from").color(t.text_muted));
            for j in 0..self.panels.len() {
                if self.panels[j].result || self.panels[j].text.is_empty() {
                    continue;
                }
                let label = format!("{} · {}", title(j), self.panel_label(j));
                if ui.button(label).clicked() {
                    act.seed = Some(Seed::Panel(j));
                    ui.close();
                }
            }
            if ui.button("Start empty").clicked() {
                act.seed = Some(Seed::Empty);
                ui.close();
            }
            ui.separator();
            if self.result.building && ui.button("Stop building").clicked() {
                act.stop = true;
                ui.close();
            }
            if self.panels.len() > 2 && ui.button("Remove the result panel").clicked() {
                act.remove = true;
                ui.close();
            }
        });
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                response.enabled(),
                "Result options",
            )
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
        let identity = self.result_identity_view(i);
        let mut act = BandActions::default();
        let header_height = ui
            .spacing()
            .interact_size
            .y
            .max(ui.text_style_height(&TextStyle::Body) + 12.0);
        // Controls keep their hit bounds; the potentially long destination and
        // status own the flexible lane and scroll without adding another row to
        // the compact result editor.
        egui::containers::Sides::new()
            .shrink_left()
            .height(header_height)
            .show(
                ui,
                |ui| {
                    let identity_scroll = egui::ScrollArea::horizontal()
                        .id_salt("result-identity")
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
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
                },
                |ui| self.result_controls(ui, &t, i, &mut act),
            );
        ui.add_space(6.0);
        egui::ScrollArea::both()
            .id_salt(("result-band", self.panels[i].id()))
            .auto_shrink([false, false])
            .min_scrolled_height(0.0)
            .max_height(whole_rows(ui, EDITOR_PAD))
            .show(ui, |ui| {
                let editor_name = format!("Result editor, {}", self.panel_label(i));
                let (response, changed) = self.panels[i].edit(ui, &mut self.notice, |text, id| {
                    egui::TextEdit::multiline(text)
                        // Addressable, so a take can clear the field's own undo
                        // history rather than leave it describing a text that no
                        // longer exists.
                        .id(id)
                        .font(TextStyle::Monospace)
                        .frame(Frame::new().inner_margin(Margin::symmetric(8, 6)))
                        .background_color(t.surface_sunken)
                        .desired_width(f32::INFINITY)
                        .desired_rows(6)
                        .hint_text("Result editor — take differences from the diff, or type here")
                });
                ui.ctx().accesskit_node_builder(response.id, |node| {
                    node.set_label(editor_name);
                });
                if self.focus_panel == Some(i) {
                    response.request_focus();
                    self.focus_panel = None;
                }
                if response.has_focus() {
                    self.focused = i;
                    ui.painter().rect_stroke(
                        response.rect,
                        radius::CONTROL,
                        Stroke::new(2.0, t.accent),
                        egui::StrokeKind::Inside,
                    );
                }
                if changed {
                    self.result_edited(i);
                }
            });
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
