//! The input panels, their headers and menus, and the strip that chooses a pair.

use super::*;

impl App {
    /// One card per panel: what it holds, where it came from, and everything you
    /// can do to it behind a single menu that does not move.
    pub(super) fn panel_row(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let t = ui::tokens(ui);
        let n = self.panels.len();
        // Cleared as well as resized: a panel that has since become the result
        // must not keep the rect it had, or a dropped file would still land on
        // it. It keeps a slot so the indices line up, holding `Rect::NOTHING`,
        // which no pointer is ever inside.
        self.panel_rects.clear();
        self.panel_rects.resize(n, egui::Rect::NOTHING);
        let mut menu_request: Option<(usize, PanelRequest)> = None;
        let mut new_reference = None;

        // The result has its own band under the diff: it is the buffer being
        // authored, and a sixth of a 260 px strip is not an editor.
        let inputs: Vec<usize> = (0..n).filter(|i| !self.panels[*i].result).collect();
        let reveal_target = self.reveal_panel.filter(|target| inputs.contains(target));
        let mut panel_revealed = self.reveal_panel.is_some() && reveal_target.is_none();
        let card_width = panel_card_width(ui.available_width(), inputs.len());
        egui::ScrollArea::horizontal()
            .id_salt("input-panels")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // The horizontal scrollbar reserves height, even while
                // floating. Measuring outside the scroll area made each card
                // six points too tall and grew the remembered source split
                // by another six points on every frame with many panels.
                let row_height = ui.available_height();
                ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                    node.set_role(ui::scroll_region_role());
                    node.set_label("Input panels");
                });
                ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                    for i in inputs {
                        let mut editor_gained_focus = false;
                        ui.allocate_ui_with_layout(
                            Vec2::new(card_width, row_height),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_min_width(card_width);
                let is_ref = i == self.reference;
                let is_shown = i == self.shown;
                let panel_label = self.panel_label(i);
                let frame = ui::card(&t, t.surface_raised, is_ref || is_shown)
                    .stroke(Stroke::new(
                        1.0,
                        if is_ref {
                            t.accent
                        } else if is_shown {
                            t.border_strong
                        } else {
                            t.border_subtle
                        },
                    ))
                    .inner_margin(Margin::ZERO);
                let card = frame.show(ui, |ui| {
                    ui.set_min_height(ui.available_height());
                    let header = Frame::new()
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            // One row, never wrapped, with fixed metadata and
                            // actions laid out before the flexible name.
                            //
                            // This used to be a `horizontal_wrapped` holding a
                            // second `horizontal_wrapped` for the actions. A
                            // nested wrapped layout wraps to *its own* left
                            // edge, which is halfway across the row, so as soon
                            // as a card got narrow the actions came off in a
                            // staircase: "Open…" on its own line at x≈340, "⋯"
                            // below that. It hit the reference panel first and
                            // hardest, because `baseline` is the tag that makes
                            // its header the widest. Reserve the right-hand
                            // widgets first, then give the name exactly the
                            // remaining width so it is the only flexible item.
                            ui.horizontal(|ui| {
                                let chip = ui::baseline_chip(ui, &title(i).to_string(), is_ref);
                                if chip
                                    .on_hover_text(if is_ref {
                                        "This panel is the baseline. Everything else is compared against it."
                                    } else {
                                        "Make this panel the baseline everything is compared against"
                                    })
                                    .clicked()
                                {
                                    new_reference = Some(i);
                                }

                                let panel = &self.panels[i];
                                let edited = panel.edited;
                                let unreadable = panel.unreadable();
                                let changed_on_disk = panel.changed_on_disk;
                                let not_text = panel.not_text.is_some();
                                let following = panel.watch;
                                let detail = panel.detail();
                                let tooltip = panel.header_tooltip(&panel_label);
                                // The name and the metadata get boxes as tall as the
                                // buttons beside them, or their text sits higher.
                                let row = ui.spacing().interact_size.y;

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if let Some(request) = self.panel_menu(ui, i, &t) {
                                        menu_request = Some((i, request));
                                    }
                                    self.language_chip(ui, i, &t);
                                    let mut metadata = Vec::new();
                                    if is_ref {
                                        metadata.push((ui::micro(ui, "baseline").color(t.accent), ""));
                                    }
                                    if edited {
                                        metadata.push((ui::micro(ui, "edited").color(t.warning),
                                            "The text here no longer matches the file. What you see is what gets compared."));
                                    }
                                    if following && edited {
                                        metadata.push((ui::micro(ui, "follow paused").color(t.warning),
                                            "Following is paused while this panel has edits, so a disk change cannot overwrite them."));
                                        if changed_on_disk {
                                            metadata.push((ui::micro(ui, "changed on disk").color(t.warning),
                                                "The file was written to after you edited this panel. Your text is what gets compared; Discard my edits loads the newer file."));
                                        }
                                    } else if following && unreadable.is_none() {
                                        metadata.push((ui::micro(ui, "following").color(t.accent),
                                            "Changes saved to this file on disk are reloaded automatically."));
                                    }
                                    if let Some(reason) = &unreadable {
                                        metadata.push((ui::micro(ui, "reload failed").color(t.danger), reason.as_str()));
                                    }
                                    if not_text {
                                        metadata.push((ui::micro(ui, "not text").color(t.warning),
                                            "Git handed over a file that is not text, so there is nothing to show on this side."));
                                    }
                                    if let Some(detail) = detail {
                                        metadata.push((ui::small(detail).color(t.text_muted), ""));
                                    }
                                    if !metadata.is_empty() {
                                        let metadata: Vec<_> = metadata.into_iter().map(|(text, hint)| {
                                            (egui::WidgetText::from(text).into_galley(
                                                ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, TextStyle::Body,
                                            ), hint)
                                        }).collect();
                                        let natural_width = metadata.iter().map(|(text, _)| text.size().x).sum::<f32>()
                                            + ui.spacing().item_spacing.x * (metadata.len() - 1) as f32;
                                        // A crowded status row may scroll, but the file name
                                        // must retain enough width to identify the panel.
                                        let available = ui.available_width();
                                        let name_reserve = available.min(96.0);
                                        let width = natural_width.min((available - name_reserve).max(1.0));
                                        // A box of its own size: the scrollbar hangs out of
                                        // it, where it would push the name down.
                                        let lane = ui.allocate_space(Vec2::new(width, row)).1;
                                        let mut lane = ui.new_child(egui::UiBuilder::new()
                                            .max_rect(lane).layout(Layout::left_to_right(Align::Center)));
                                        // Keep the panel letter and menu fixed even when
                                        // failure/edited/follow states need more width.
                                        egui::ScrollArea::horizontal()
                                            .id_salt(("panel-metadata", i))
                                            .max_width(width)
                                            .auto_shrink([true, true])
                                            .show(&mut lane, |ui| {
                                                ui.horizontal(|ui| {
                                                    for (text, hint) in metadata {
                                                        let response = ui.add(egui::Label::new(text).extend());
                                                        if !hint.is_empty() {
                                                            response.on_hover_text(hint);
                                                        }
                                                    }
                                                });
                                            });
                                    }

                                    // The nested left-to-right box keeps the
                                    // truncated text at the card's left edge;
                                    // its width is whatever the metadata left.
                                    let name_width = ui.available_width().max(0.0);
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(name_width, row),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.set_min_size(Vec2::new(name_width, row));
                                            ui.set_max_width(name_width);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&panel_label)
                                                        .color(t.text_primary),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(tooltip);
                                        },
                                    );
                                });
                            });
                        })
                        .response;
                    ui.painter().hline(
                        header.rect.x_range(),
                        header.rect.bottom(),
                        Stroke::new(1.0, t.border_subtle),
                    );
                    Frame::new().inner_margin(Margin::symmetric(4, 4)).show(ui, |ui| {
                        egui::ScrollArea::both()
                            .id_salt(self.panels[i].id())
                            .auto_shrink([false, false])
                            // egui's 64 pt default minimum otherwise overrules
                            // this compact viewport and pushes the card below its row.
                            .min_scrolled_height(0.0)
                            .max_height(whole_rows(ui, EDITOR_PAD))
                            .show(ui, |ui| {
                                let editor_name = format!(
                                    "Panel {} editor, {}",
                                    title(i),
                                    self.panel_label(i)
                                );
                                let (response, edit) = self.panels[i].edit(ui, |text, id| {
                                    egui::TextEdit::multiline(text)
                                        .id(id)
                                        .font(TextStyle::Monospace)
                                        .frame(Frame::new().inner_margin(Margin::symmetric(8, 6)))
                                        .background_color(t.surface_sunken)
                                        .desired_width(f32::INFINITY)
                                        .desired_rows(8)
                                        // Not "Panel A editor — …": the card is
                                        // already headed by an A chip, and the
                                        // screen reader gets `editor_name` below.
                                        .hint_text("Paste here, or drop a file")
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
                                if response.gained_focus() {
                                    editor_gained_focus = true;
                                }
                                match edit {
                                    Edit::Unchanged => {}
                                    Edit::Accepted => {
                                        self.panels[i].edited_by_hand();
                                        self.touch_edit(i);
                                    }
                                    Edit::TooLarge => self.messages.too_large(),
                                }
                            });
                    });
                });
                self.panel_rects[i] = card.response.rect;
                if reveal_target == Some(i) || editor_gained_focus {
                    card.response.scroll_to_me(Some(Align::Center));
                    panel_revealed |= reveal_target == Some(i);
                }
                            },
                        );
                    }
                });
            });

        if panel_revealed {
            self.reveal_panel = None;
        }

        if let Some(i) = new_reference {
            self.set_reference(i);
        }
        if let Some((i, request)) = menu_request {
            match request {
                PanelRequest::Open => self.choose_file_for_panel(i),
                PanelRequest::MakeReference => self.set_reference(i),
                PanelRequest::Reload => self.request_destructive(DestructiveAction::Reload(i)),
                PanelRequest::Clear => self.request_destructive(DestructiveAction::Clear(i)),
                PanelRequest::Remove => self.request_destructive(DestructiveAction::Remove(i)),
            }
        }
        let _ = ctx;
    }

    /// Everything a panel can do, in one button that stays where it was. The
    /// old header grew and shrank as a panel changed state, so the control you
    /// were reaching for moved out from under the cursor.
    ///
    /// The two items that need the whole `App` back before they can run say so
    /// by returning; the rest borrow it here and are done.
    pub(super) fn panel_menu(&mut self, ui: &mut egui::Ui, i: usize, t: &Tokens) -> Option<PanelRequest> {
        let mut request = None;
        let button = egui::Button::new(RichText::new("⋯").color(t.text_secondary))
            .corner_radius(radius::CHIP)
            .min_size(Vec2::splat(26.0));
        let button = egui::containers::menu::MenuButton::from_button(button);
        ui::menu(ui, button, &format!("Panel {} options", title(i)), |ui| {
            let has_file = self.panels[i].path.is_some();
            // Moved in from the header, where it was the item that made the row
            // too wide to fit and came off in a staircase. Everything else a
            // panel can do was already here; leaving one action outside was
            // what kept the header growing.
            if ui.button("Open…").clicked() {
                request = Some(PanelRequest::Open);
                ui.close();
            }
            if i != self.reference && ui.button("Make baseline").clicked() {
                request = Some(PanelRequest::MakeReference);
                ui.close();
            }
            if has_file {
                if ui.button("Reload from disk").clicked() {
                    request = Some(PanelRequest::Reload);
                    ui.close();
                }
                if self.panels[i].edited && ui.button("Discard my edits").clicked() {
                    request = Some(PanelRequest::Reload);
                    ui.close();
                }
                let mut follow = self.panels[i].watch;
                if ui::check(ui, &mut follow, "Follow changes on disk")
                    .on_hover_text(
                        "Re-read the file and re-compare whenever it is saved. \
                         Only file-backed panels have anything to follow.",
                    )
                    .changed()
                {
                    self.panels[i].watch = follow;
                    self.messages.settle(&About::Watching);
                    self.messages.reopen();
                }
            }
            ui.separator();
            if ui.button("Clear panel").clicked() {
                request = Some(PanelRequest::Clear);
                ui.close();
            }
            if self.panels.len() > 2 && ui.button("Remove panel").clicked() {
                request = Some(PanelRequest::Remove);
                ui.close();
            }
        });
        request
    }

    /// The syntax delta will use for this panel, shown rather than hidden in a
    /// tooltip -- "why is my paste not coloured?" is the question it answers.
    pub(super) fn language_chip(&mut self, ui: &mut egui::Ui, i: usize, t: &Tokens) {
        let panel = &self.panels[i];
        if panel.text.is_empty() && panel.path.is_none() {
            return; // "prose" is not a useful thing to say about nothing
        }
        let explicit = panel
            .language
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let known = self.known_languages.known();
        let from_file = !explicit && panel.language_of_file(known).is_some();
        let (label, colour) = match panel.language_hint(known) {
            Some(l) => (l, t.text_secondary),
            None => ("prose".to_string(), t.text_muted),
        };
        let accessible_name = format!("Panel {} language: {label}", title(i));
        let button = egui::Button::new(ui::small(label).color(colour))
            .corner_radius(radius::CHIP)
            .min_size(Vec2::new(0.0, 22.0));
        let button = egui::containers::menu::MenuButton::from_button(button)
            // A menu closes on any click by default, which is right for a list
            // of commands and wrong for one holding a text field: clicking
            // into the field to type dismissed it. The button below closes the
            // menu itself, and a click outside still does.
            .config(
                egui::containers::menu::MenuConfig::new()
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
            );
        let response = ui::menu(
            ui, button, &accessible_name,
            |ui| {
                ui.label(ui::micro(ui, "syntax").color(t.text_muted));
                if from_file {
                    ui.label(
                        RichText::new(
                            "The file name supplies this language hint. Rendering uses a \
                             buffer snapshot, so typing a language below overrides it.",
                        )
                        .color(t.text_muted),
                    );
                }
                let mut text = self.panels[i].language.clone().unwrap_or_default();
                // A menu draws no borders, and without one this is white on
                // white: a hint in the middle of nowhere.
                let language = ui.scope(|ui| {
                    let widgets = &mut ui.visuals_mut().widgets;
                    widgets.inactive.bg_stroke = Stroke::new(1.0, t.text_muted);
                    widgets.hovered.bg_stroke = Stroke::new(1.0, t.text_primary);
                    ui.add(
                        egui::TextEdit::singleline(&mut text)
                            // Its own id, not one counted from the widgets
                            // above it. The sentence above is drawn only until
                            // an override exists, so the first character typed
                            // removed it, the field's position-derived id
                            // changed, and focus -- which is held by id --
                            // stayed with a widget that was no longer there:
                            // "klingon" arrived as "k".
                            .id(self.panels[i].language_id())
                            .desired_width(140.0)
                            .hint_text("rs, py, json…"),
                    )
                }).inner;
                ui.ctx().accesskit_node_builder(language.id, |node| {
                    node.set_label(format!("Panel {} language override", title(i)));
                });
                if language.changed() {
                    self.panels[i].language = (!text.trim().is_empty()).then_some(text);
                    self.touch_panel(i);
                }
                // Keep the button above the asynchronous lookup result so a
                // warning arriving during a click cannot move its target.
                if ui.button("Detect automatically").clicked() {
                    self.panels[i].language = None;
                    self.touch_panel(i);
                    ui.close();
                }
                // Said, not refused: delta draws an unknown name without
                // syntax colours, which is also what a deliberate `txt` looks
                // like, so a slip -- `xtt` -- was invisible.
                if self.panels[i].language.is_some() {
                    self.look_up_languages(ui.ctx());
                    if matches!(self.known_languages, Languages::Failed) {
                        ui.label("Could not check delta language extensions.");
                        if ui.button("Retry language lookup").clicked() {
                            self.known_languages = Languages::Idle;
                            self.look_up_languages(ui.ctx());
                        }
                    }
                }
                if let Some(note) = self.unknown_language_note(i) {
                    ui.add(egui::Label::new(ui::small(note).color(t.warning)).wrap());
                }
            },
        );
        response.on_hover_text(if explicit {
            "Language override — click to change or clear"
        } else if from_file {
            "Derived from the file's name — click to override"
        } else {
            "Sniffed from the content — click to set it yourself"
        });
    }

    /// What to say under panel `i`'s language field when delta does not know
    /// the name typed there.
    ///
    /// The list is asked of delta once, for the first file or the first chip menu
    /// with an override in it, and kept: it is one subprocess. A delta that lists
    /// nothing marks nothing.
    pub(super) fn unknown_language_note(&self, i: usize) -> Option<String> {
        let typed = self.panels[i].language.as_deref()?.trim();
        if typed.is_empty() {
            return None;
        }
        let Languages::Ready(known) = &self.known_languages else { return None };
        if known.is_empty() || known.binary_search(&typed.to_lowercase()).is_ok() {
            return None;
        }
        Some(format!(
            "delta does not know “{typed}” as a syntax extension. Use a file extension such as rs, py or json."
        ))
    }

    /// Which pair is on screen -- and, while a result is being built, what is
    /// being taken from and how much of it is left.
    ///
    /// Kept visible at two panels as well, where it is a caption rather than a
    /// tab strip: with it hidden, nothing at all said which side was the
    /// baseline. It is also where a result is started, because this is the line
    /// that names the pair the user is looking at.
    pub(super) fn pair_strip(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let t = ui::tokens(ui);
        let (reference, shown) = self.pair();
        let merging = self.merging();
        let panel_labels = (0..self.panels.len())
            .map(|i| self.panel_label(i))
            .collect::<Vec<_>>();
        let seeds = self
            .result_seed_indices()
            .map(|i| (i, format!("{} · {}", title(i), panel_labels[i])))
            .collect::<Vec<_>>();
        let result_panel = self.result_panel();
        let result_exists = result_panel.is_some();
        let can_undo = self.result.can_undo();
        let reveal_pair = self.reveal_pair;
        let fresh = self.is_fresh();
        let merge_status = merging.then(|| {
            if !fresh {
                if self.renders.in_flight().is_some() {
                    "Comparing…".to_owned()
                } else {
                    "Count out of date".to_owned()
                }
            } else if self
                .renders.cache
                .get(&shown)
                .is_some_and(|cached| cached.problem.is_some())
            {
                "Take unavailable".to_owned()
            } else {
                let left = self.renders.cache.get(&shown).map_or(0, |c| c.hunks.len());
                format!(
                    "{left} difference{} from {}",
                    if left == 1 { "" } else { "s" },
                    title(shown)
                )
            }
        });
        let mut seed: Option<Option<usize>> = None;
        let mut stop = false;
        let mut undo = false;
        let mut go = None;
        let mut resume = None;
        let mut swap = false;
        let has_candidate_tabs = merging || panel_labels.len() > 2;
        // A two-panel comparison has no candidate tab strip to scroll. Treat a
        // reveal request as satisfied now, or it can survive until a later
        // panel is added and scroll an unrelated candidate into view.
        let mut pair_revealed = reveal_pair.is_some() && !has_candidate_tabs;
        // Swapping two empty panels is a no-op. Combine stays live because its
        // menu can always start empty and can seed from a non-active panel.
        let pair_has_text =
            !self.panels[reference].text.is_empty() || !self.panels[shown].text.is_empty();
        let strip_height = ui
            .spacing()
            .interact_size
            .y
            .max(ui.text_style_height(&TextStyle::Body) + 12.0);

        egui::containers::Sides::new()
            .shrink_left()
            .height(strip_height)
            .show(
                ui,
                |ui| {
                    let selector_width = ui.available_width();
                    let selector = egui::ScrollArea::horizontal()
                        .id_salt("pair-selector")
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let mut tab_ids = Vec::new();
                            let mut focused_tab = None;
                            ui.horizontal(|ui| {
                                if merging {
                                    ui.label(ui::micro(ui, "building").color(t.accent));
                                    let full = panel_labels[reference].clone();
                                    let name_width = (egui::WidgetText::from(ui::strong(&full))
                                        .into_galley(
                                            ui,
                                            Some(egui::TextWrapMode::Extend),
                                            f32::INFINITY,
                                            TextStyle::Body,
                                        )
                                        .size()
                                        .x
                                        + 2.0)
                                        .min(selector_width.min(220.0));
                                    ui.add_sized(
                                        [name_width, strip_height],
                                        egui::Label::new(
                                            ui::strong(&full).color(t.text_primary),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&full);
                                    ui.label(ui::micro(ui, "from").color(t.text_muted));
                                } else {
                                    let lead = if panel_labels.len() <= 2 {
                                        "comparing"
                                    } else {
                                        "against"
                                    };
                                    ui.label(ui::micro(ui, lead).color(t.text_muted));
                                    let reference_label = if panel_labels.len() <= 2 {
                                        format!(
                                            "{} · {}",
                                            title(reference), panel_labels[reference]
                                        )
                                    } else {
                                        panel_labels[reference].clone()
                                    };
                                    let name_width = if panel_labels.len() <= 2 {
                                        ((selector_width - 80.0) / 2.0).clamp(80.0, 240.0)
                                    } else {
                                        selector_width.min(220.0)
                                    };
                                    ui.add_sized(
                                        [name_width, strip_height],
                                        egui::Label::new(
                                            RichText::new(&reference_label)
                                                .color(t.text_secondary),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&reference_label);
                                    if panel_labels.len() <= 2 {
                                        ui.label(RichText::new("→").color(t.text_muted));
                                        let shown_label = format!(
                                            "{} · {}",
                                            title(shown), panel_labels[shown]
                                        );
                                        ui.add_sized(
                                            [name_width, strip_height],
                                            egui::Label::new(
                                                ui::strong(&shown_label).color(t.text_primary),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&shown_label);
                                    }
                                }
                                if has_candidate_tabs {
                                    ui.add_space(6.0);
                                    ui.scope(|ui| {
                                        let tab_list_id = ui.unique_id();
                                        ui.ctx().accesskit_node_builder(tab_list_id, |node| {
                                            node.set_role(egui::accesskit::Role::TabList);
                                            node.set_label("Comparison candidates");
                                        });
                                        ui.horizontal(|ui| {
                                            for (i, panel_label) in panel_labels.iter().enumerate() {
                                                if i == reference {
                                                    continue;
                                                }
                                                let label =
                                                    format!("{} · {panel_label}", title(i));
                                                let font = TextStyle::Body.resolve(ui.style());
                                                let text_width = ui.fonts_mut(|fonts| {
                                                    fonts
                                                        .layout_no_wrap(
                                                            label.clone(),
                                                            font,
                                                            t.text_primary,
                                                        )
                                                        .size()
                                                        .x
                                                });
                                                let width = (text_width
                                                    + 2.0 * ui.spacing().button_padding.x)
                                                    .clamp(48.0, 240.0);
                                                let tab =
                                                    egui::Button::selectable(shown == i, &label)
                                                        .frame_when_inactive(true)
                                                        .truncate()
                                                        .corner_radius(radius::CONTROL)
                                                        .min_size(Vec2::new(0.0, strip_height));
                                                let response = ui::quiet(ui, shown == i, |ui| {
                                                    ui.add_sized([width, strip_height], tab)
                                                });
                                                ui::focus_ring(ui, &response, radius::CONTROL);
                                                let response = response.on_hover_text(&label);
                                                ui.ctx().accesskit_node_builder(
                                                    response.id,
                                                    |node| {
                                                        node.set_role(egui::accesskit::Role::Tab);
                                                        node.set_label(label.as_str());
                                                        node.clear_toggled();
                                                        node.set_selected(shown == i);
                                                    },
                                                );
                                                if response.clicked() {
                                                    go = Some(i);
                                                }
                                                tab_ids.push((i, response.id));
                                                if response.has_focus() {
                                                    focused_tab = Some(tab_ids.len() - 1);
                                                    ui.memory_mut(|memory| {
                                                        memory.set_focus_lock_filter(
                                                            response.id,
                                                            egui::EventFilter {
                                                                horizontal_arrows: true,
                                                                ..Default::default()
                                                            },
                                                        );
                                                    });
                                                }
                                                if response.gained_focus()
                                                    || reveal_pair == Some(i)
                                                {
                                                    response.scroll_to_me(Some(Align::Center));
                                                    pair_revealed |= reveal_pair == Some(i);
                                                }
                                            }
                                        });
                                        let bounds = ui.clip_rect().intersect(ui.min_rect());
                                        ui.ctx().accesskit_node_builder(tab_list_id, |node| {
                                            node.set_bounds(egui::accesskit::Rect {
                                                x0: f64::from(bounds.left()),
                                                y0: f64::from(bounds.top()),
                                                x1: f64::from(bounds.right()),
                                                y1: f64::from(bounds.bottom()),
                                            });
                                        });
                                    });
                                }
                            });
                            if let Some(current) = focused_tab {
                                let direction = ui.input_mut(|input| {
                                    if input.consume_key(egui::Modifiers::NONE, Key::ArrowRight) {
                                        1
                                    } else if input
                                        .consume_key(egui::Modifiers::NONE, Key::ArrowLeft)
                                    {
                                        -1
                                    } else {
                                        0
                                    }
                                });
                                if direction != 0 && !tab_ids.is_empty() {
                                    let next = moved_cursor(current, tab_ids.len(), direction);
                                    let (panel, id) = tab_ids[next];
                                    go = Some(panel);
                                    ui.memory_mut(|memory| {
                                        // A tab that only just gained focus still had the
                                        // default event filter when egui processed this
                                        // frame's input. Cancel that pending cardinal move
                                        // before applying the tab list's explicit wrap.
                                        memory.move_focus(egui::FocusDirection::None);
                                        memory.request_focus(id);
                                    });
                                }
                            }
                        });
                    let _ = selector;
                },
                |ui| {
                    if merging {
                    if ui::ghost(ui, "Stop building")
                        .on_hover_text("Keep the text, put the take controls away.")
                        .clicked()
                    {
                        stop = true;
                    }
                    if ui::ghost_enabled(ui, "Undo", can_undo)
                        .on_hover_text("Put the result back as it was before the last take")
                        .on_disabled_hover_text(self.result.undo_unavailable_reason())
                        .clicked()
                    {
                        undo = true;
                    }
                    ui.label(
                            ui::small(merge_status.as_deref().unwrap_or("Comparing…"))
                                .color(t.text_muted),
                    );
                } else {
                    let button = egui::Button::new("Combine…")
                        .corner_radius(radius::CONTROL)
                        .min_size(Vec2::new(0.0, 26.0));
                    if let Some(reason) = self.combine_unavailable_reason() {
                        ui.add_enabled(false, button).on_disabled_hover_text(reason);
                    } else {
                        let menu = egui::containers::menu::MenuButton::from_button(button);
                        let response = ui::ringed(ui, radius::CONTROL, |ui| menu.ui(ui, |ui| {
                            ui.label(ui::micro(ui, "start a result from").color(t.text_muted));
                            for (i, label) in &seeds {
                                if ui.button(label).clicked() {
                                    seed = Some(Some(*i));
                                    ui.close();
                                }
                            }
                            if ui.button("Start empty").clicked() {
                                seed = Some(None);
                                ui.close();
                            }
                        }).0);
                        response.on_hover_text(
                            "Build a new panel out of these: take the differences you want \
                             from either side, edit it by hand, then save or copy it.",
                        );
                    }
                    if result_exists
                        && ui::ghost(ui, "Back to the result")
                            .on_hover_text("Make the result the baseline again")
                            .clicked()
                    {
                        resume = result_panel;
                    }
                    // An action, so it sits with the actions rather than beside
                    // the description on the left. Spelled out rather than
                    // drawn as `⇄`: `ui::icon` may only be handed glyphs the
                    // font chain is known to have.
                    if ui::ghost_enabled(ui, "Swap", pair_has_text)
                        .on_hover_text(format!(
                            "Compare these two the other way round, so what is removed \
                             here is added there.  {}",
                            keys::swap_label(),
                        ))
                        .on_disabled_hover_text("Both panels are empty")
                        .clicked()
                    {
                        swap = true;
                    }
                    }
                },
            );
        if let Some(i) = go {
            self.show_candidate(i);
        } else if pair_revealed {
            self.reveal_pair = None;
        }
        if let Some(from) = seed {
            self.request_destructive(DestructiveAction::Reseed(from));
        }
        if let Some(i) = resume {
            self.resume_result(i);
        }
        if swap {
            self.swap_sides();
        }
        if stop {
            self.stop_building();
        }
        if undo {
            self.undo_take(ctx);
        }
    }
}
