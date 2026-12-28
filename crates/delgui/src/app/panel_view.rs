//! The input panels, their headers and menus, and the strip that chooses a pair.

use super::*;

/// What sets the tabs apart from the words before them, besides the usual gap.
const BEFORE_TABS: f32 = 6.0;

/// The width of a language chip that says all of `label`.
fn language_width(ui: &egui::Ui, label: &str) -> f32 {
    (ui::text_width(ui, ui::small(label)) + 2.0 * ui.spacing().button_padding.x).ceil()
}

/// What the strip over the diff says about the version on screen while a result
/// is built.
struct Tally {
    changes: String,
    /// The rest of the sentence, for a strip that has the room.
    kept: String,
    /// The button that takes several changes at once, with what it does.
    take: Option<(String, String)>,
}

impl App {
    fn tally(&self) -> Tally {
        let plain = |changes: String| Tally { changes, kept: String::new(), take: None };
        if !self.compares() {
            return plain("Nothing to take yet".to_owned());
        }
        if !self.is_fresh() {
            let running = self.renders.in_flight().is_some();
            return plain(if running { "Comparing…" } else { "Count out of date" }.to_owned());
        }
        let cached = self.renders.cache.get(&self.shown);
        if cached.is_some_and(|cached| cached.problem.is_some()) {
            return plain("Take unavailable".to_owned());
        }
        let from = title(self.shown);
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let differences = cached.map_or(0, |cached| cached.hunks.len());
        // Compared with the text it was started from, every difference is a change of
        // the result.
        let effects = cached.and_then(|cached| cached.effects.as_ref())
            .filter(|_| differences > 0 && self.original_panel() != Some(self.shown));
        let Some(effects) = effects else {
            return plain(format!("{differences} difference{} from {from}", plural(differences)));
        };
        let (changes, included) = (effects.changes(), effects.included());
        let take = (included > 1).then(|| if included == changes {
            (format!("Take all {changes}"), format!("Take every change that {from} has and the result has not, in one step."))
        } else {
            (
                format!("Take {included} of {changes}"),
                format!("Take the changes from {from} that replace nothing in the result. The others are for you to decide."),
            )
        });
        Tally {
            changes: match changes {
                0 => format!("Nothing to take from {from}"),
                n => format!("{n} change{} from {from}", plural(n)),
            },
            kept: match differences - changes {
                0 => String::new(),
                kept => format!(" · {kept} where {from} kept {}", self.original_name()),
            },
            take,
        }
    }

    /// One card per panel: what it holds, where it came from, and everything you
    /// can do to it behind a single menu that does not move.
    pub(super) fn panel_row(&mut self, ui: &mut egui::Ui) {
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
                    // Less than one line is no editor, only a slit that takes the
                    // keyboard and shows nothing. The header has the card to itself then.
                    let below_header = ui.available_height() - CARD_HEADER_MARGIN.sum().y - ui.spacing().interact_size.y;
                    let has_editor = below_header >= one_line_editor(ui);
                    if !has_editor {
                        ui.add_space((below_header / 2.0).max(0.0));
                    }
                    let header = Frame::new()
                        .inner_margin(CARD_HEADER_MARGIN)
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
                            // remaining width.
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
                                let tags: Vec<_> = panel.tags(is_ref).collect();
                                let unreadable = panel.unreadable();
                                let detail = panel.detail();
                                let mut place = panel.header_tooltip(&panel_label);
                                // The name and the metadata get boxes as tall as the
                                // buttons beside them, or their text sits higher.
                                let row = ui.spacing().interact_size.y;

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if let Some(request) = self.panel_menu(ui, i, &t) {
                                        menu_request = Some((i, request));
                                    }
                                    let mut metadata: Vec<_> = tags.into_iter().map(|tag| {
                                        let (colour, hint) = match tag {
                                            Tag::Baseline | Tag::Following => (t.accent, tag.meaning()),
                                            Tag::Edited | Tag::FollowPaused | Tag::ChangedOnDisk | Tag::NotText => (t.warning, tag.meaning()),
                                            Tag::RemovedOnDisk => (t.danger, tag.meaning()),
                                            Tag::ReloadFailed => (t.danger, unreadable.as_deref().unwrap_or(tag.meaning())),
                                        };
                                        (ui::laid_out(ui, ui::micro(ui, tag.label()).color(colour)), hint)
                                    }).collect();
                                    let gap = ui.spacing().item_spacing.x;
                                    let widths = |row: &[(Arc<egui::Galley>, &str)]| {
                                        row.iter().map(|(text, _)| text.size().x + gap).sum::<f32>()
                                    };
                                    // Where a card is short of room the number of lines goes
                                    // first, then the middle of the name, then the tag of the
                                    // baseline, whose letter and outline say the same. The
                                    // language loses its middle last. It can be a whole file
                                    // name too.
                                    let room = ui.available_width();
                                    let name_width = ui::text_width(ui, &panel_label);
                                    let least_name = name_width.min(ui::least_name_width(ui));
                                    let chip_width = self.language_label(i).map_or(0.0, |label| language_width(ui, &label) + gap);
                                    if is_ref && widths(&metadata) + chip_width + least_name > room {
                                        metadata.remove(0);
                                    }
                                    if let Some(detail) = detail {
                                        let count = ui::laid_out(ui, ui::small(&detail).color(t.text_muted));
                                        if widths(&metadata) + count.size().x + gap + chip_width + name_width <= room {
                                            metadata.push((count, ""));
                                        } else {
                                            place = format!("{place}\n{detail}");
                                        }
                                    }
                                    let metadata_width = widths(&metadata);
                                    self.language_chip(ui, i, &t, room - metadata_width - gap - least_name);
                                    if !metadata.is_empty() {
                                        // A crowded status row may scroll, but the file name
                                        // must retain enough width to identify the panel.
                                        let width = (metadata_width - gap)
                                            .min((ui.available_width() - gap - least_name).max(1.0));
                                        // Keep the panel letter and menu fixed even when
                                        // failure/edited/follow states need more width.
                                        egui::ScrollArea::horizontal()
                                            .id_salt(("panel-metadata", i))
                                            // egui's 64 pt default minimum would reach
                                            // over the language beside a narrower lane.
                                            .min_scrolled_width(0.0)
                                            .auto_shrink([false, true])
                                            .show(&mut ui::lane(ui, Vec2::new(width, row)), |ui| {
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
                                    // shortened text at the card's left edge;
                                    // its width is whatever the metadata left.
                                    let name_width = ui.available_width().max(0.0);
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(name_width, row),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.set_min_size(Vec2::new(name_width, row));
                                            ui.set_max_width(name_width);
                                            ui::name(ui, &panel_label, &place, name_width, |name| {
                                                RichText::new(name).color(t.text_primary)
                                            });
                                        },
                                    );
                                });
                            });
                        })
                        .response;
                    if !has_editor {
                        if self.focus_panel == Some(i) {
                            self.focus_panel = None;
                        }
                        return;
                    }
                    ui.painter().hline(
                        header.rect.x_range(),
                        header.rect.bottom(),
                        Stroke::new(1.0, t.border_subtle),
                    );
                    let editor_name = format!("Panel {} editor, {}", title(i), self.panel_label(i));
                    // Not "Panel A editor — …": the card is already headed by an
                    // A chip, and the screen reader gets `editor_name`.
                    let hint = if desktop::takes_drops() { "Paste here, or drop a file" } else { "Paste here, or open a file" };
                    let (response, changed) = Frame::new()
                        .inner_margin(CARD_EDITOR_MARGIN)
                        .show(ui, |ui| self.editor(ui, i, editor_name, hint))
                        .inner;
                    editor_gained_focus |= response.gained_focus();
                    if changed {
                        self.panel_edited(i, ui.ctx());
                    }
                });
                let visible = card.response.rect.intersect(ui.clip_rect());
                self.panel_rects[i] = if visible.is_positive() { visible } else { egui::Rect::NOTHING };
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
    }

    /// Everything a panel can do, in one button that stays where it was. The
    /// old header grew and shrank as a panel changed state, so the control you
    /// were reaching for moved out from under the cursor.
    ///
    /// What needs the whole `App` back before it can run is returned; the rest
    /// borrows it here and is done.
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
            if ui::menu_item(ui, "Open…").clicked() {
                request = Some(PanelRequest::Open);
                ui.close();
            }
            if i != self.reference && ui::menu_item(ui, "Make baseline").clicked() {
                request = Some(PanelRequest::MakeReference);
                ui.close();
            }
            if has_file {
                if ui::menu_item(ui, "Reload from disk").clicked() {
                    request = Some(PanelRequest::Reload);
                    ui.close();
                }
                if self.panels[i].edited && ui::menu_item(ui, "Discard my edits").clicked() {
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
            if ui::menu_item(ui, "Clear panel").clicked() {
                request = Some(PanelRequest::Clear);
                ui.close();
            }
            if self.panels.len() > 2 && ui::menu_item(ui, "Remove panel").clicked() {
                request = Some(PanelRequest::Remove);
                ui.close();
            }
        });
        request
    }

    /// What the language chip of panel `i` says, unless the panel has none:
    /// "Plain text" is not a useful thing to say about nothing.
    fn language_label(&self, i: usize) -> Option<String> {
        let panel = &self.panels[i];
        (!panel.text.is_empty() || panel.path.is_some())
            .then(|| panel.language_hint(self.known_languages.known()).unwrap_or_else(|| "Plain text".to_owned()))
    }

    /// The syntax delta will use for this panel, shown rather than hidden in a
    /// tooltip -- "why is my paste not coloured?" is the question it answers.
    ///
    /// A label that does not fit into `room` is shortened, but keeps a few letters.
    pub(super) fn language_chip(&mut self, ui: &mut egui::Ui, i: usize, t: &Tokens, room: f32) {
        let Some(label) = self.language_label(i) else { return };
        let panel = &self.panels[i];
        let explicit = panel
            .language
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let known = self.known_languages.known();
        let from_file = !explicit && panel.language_of_file(known).is_some();
        let recognised = panel.language_hint(known).is_some();
        let colour = if recognised { t.text_secondary } else { t.text_muted };
        let accessible_name = format!("Panel {} language: {label}", title(i));
        let few_letters = 2.5 * ui.style().text_styles[&TextStyle::Small].size;
        let shown = ui::shortened(ui, &label, (room - 2.0 * ui.spacing().button_padding.x).max(few_letters), ui::small);
        let button = egui::Button::new(ui::small(shown).color(colour))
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
                // A sentence would make the menu as wide as itself.
                ui.set_max_width(17.0 * ui.style().text_styles[&TextStyle::Body].size);
                ui.label(ui::micro(ui, "language").color(t.text_muted));
                if from_file {
                    ui.label(
                        RichText::new("Taken from the file's name. Type another language to change it.")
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
                    let field = egui::TextEdit::singleline(&mut text)
                        // Its own id, not one counted from the widgets
                        // above it. The sentence above is drawn only until
                        // an override exists, so the first character typed
                        // removed it, the field's position-derived id
                        // changed, and focus -- which is held by id --
                        // stayed with a widget that was no longer there:
                        // "klingon" arrived as "k".
                        .id(self.panels[i].language_id())
                        .desired_width(140.0)
                        .hint_text("rs, py, json…");
                    ui::text_line(ui, true, field)
                }).inner;
                ui.ctx().accesskit_node_builder(language.id, |node| {
                    node.set_label(format!("Language of panel {}", title(i)));
                });
                if language.changed() {
                    self.panels[i].language = (!text.trim().is_empty()).then_some(text);
                    self.touch_edit(i);
                }
                // Keep the button above the asynchronous lookup result so a
                // warning arriving during a click cannot move its target.
                if ui::menu_item(ui, "Detect automatically").clicked() {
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
                        ui.label("Could not ask delta which languages it knows.");
                        if ui::menu_item(ui, "Try again").clicked() {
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
            format!("{label}, as you chose. Click to change it.")
        } else if from_file {
            format!("{label}, from the file's name. Click to change it.")
        } else if !recognised {
            "No language recognised in the text. Click to choose one.".to_owned()
        } else {
            format!("{label}, going by the text. Click to change it.")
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
            "delta does not know “{typed}”. Type a file extension such as rs, py or json."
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
        // Where each panel's text came from, for the tooltip of its name.
        let places = (0..self.panels.len())
            .map(|i| self.panels[i].header_tooltip(&panel_labels[i]))
            .collect::<Vec<_>>();
        let seeds = self
            .result_seed_indices()
            .map(|i| (i, format!("{} · {}", title(i), panel_labels[i])))
            .collect::<Vec<_>>();
        let result_panel = self.result_panel();
        let result_exists = result_panel.is_some();
        let can_undo = self.result.can_undo();
        let reveal_pair = self.reveal_pair;
        let tally = merging.then(|| self.tally());
        let mut seed = None;
        let mut stop = false;
        let mut undo = false;
        let mut take_undisputed = false;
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
        let strip_height = ui::strip_height(ui);

        let strip_width = ui.available_width();
        egui::containers::Sides::new()
            .shrink_left()
            .height(strip_height)
            .show(
                ui,
                |ui| {
                    let row_width = ui.available_width();
                    egui::ScrollArea::horizontal()
                        .id_salt("pair-selector")
                        .auto_shrink([false, true])
                        .show(&mut ui::lane(ui, Vec2::new(row_width, strip_height)), |ui| {
                            let mut tab_ids = Vec::new();
                            let mut focused_tab = None;
                            ui.horizontal(|ui| {
                                let pair_only = !has_candidate_tabs;
                                let gap = ui.spacing().item_spacing.x;
                                let padding = 2.0 * ui.spacing().button_padding.x;
                                let candidates = (0..panel_labels.len())
                                    .filter(|&i| i != reference && (has_candidate_tabs || i == shown))
                                    .map(|i| (i, format!("{} · {}", title(i), panel_labels[i])))
                                    .collect::<Vec<_>>();
                                let baseline = if pair_only {
                                    format!("{} · {}", title(reference), panel_labels[reference])
                                } else {
                                    panel_labels[reference].clone()
                                };
                                let baseline_look = |name: String| if merging {
                                    ui::strong(name).color(t.text_primary)
                                } else {
                                    RichText::new(name).color(t.text_secondary)
                                };
                                let shown_look = |name: String| ui::strong(name).color(t.text_primary);
                                let (lead, joint) = if merging {
                                    (ui::micro(ui, "building").color(t.accent), Some(ui::micro(ui, "from")))
                                } else if pair_only {
                                    (ui::micro(ui, "comparing").color(t.text_muted), Some(RichText::new("→")))
                                } else {
                                    (ui::micro(ui, "against").color(t.text_muted), None)
                                };
                                // Every name is as wide as it is while the row has the room.
                                // When it has not, the long ones share what the short ones
                                // and the words between them leave.
                                let words = [Some(&lead), joint.as_ref()].into_iter().flatten()
                                    .map(|word| ui::text_width(ui, word.clone()) + gap).sum::<f32>();
                                let gaps = gap * candidates.len() as f32 + if has_candidate_tabs { BEFORE_TABS } else { 0.0 };
                                // egui puts widgets on a grid, and a hair too much is a scrollbar.
                                const SPARE: f32 = 1.0;
                                let room = row_width - words - gaps - SPARE;
                                let share = |names: &[String]| {
                                    let mut natural = vec![ui::text_width(ui, baseline_look(baseline.clone()))];
                                    natural.extend(names.iter().map(|name| if pair_only {
                                        ui::text_width(ui, shown_look(name.clone()))
                                    } else {
                                        ui::text_width(ui, name) + padding
                                    }));
                                    fair_share(&natural, room)
                                };
                                let least = ui::least_name_width(ui);
                                let mut names = candidates.iter().map(|(_, name)| name.clone()).collect::<Vec<_>>();
                                // The letters are on the cards above, so where even short names
                                // do not fit, only the tab that is on keeps its own, and then none.
                                for named in [Some(shown), None] {
                                    if pair_only || share(&names) >= least {
                                        break;
                                    }
                                    for ((i, _), name) in candidates.iter().zip(&mut names).filter(|((i, _), _)| Some(*i) != named) {
                                        *name = title(*i).to_string();
                                    }
                                }
                                let share = share(&names).max(least);

                                ui.label(lead);
                                ui::name(ui, &baseline, &places[reference], share, baseline_look);
                                if let Some(joint) = joint {
                                    ui.label(joint.color(t.text_muted));
                                }
                                if pair_only && let Some((i, name)) = candidates.first() {
                                    ui::name(ui, name, &places[*i], share, shown_look);
                                }
                                if has_candidate_tabs {
                                    ui.add_space(BEFORE_TABS);
                                    ui.scope(|ui| {
                                        let tab_list_id = ui.unique_id();
                                        ui.ctx().accesskit_node_builder(tab_list_id, |node| {
                                            node.set_role(egui::accesskit::Role::TabList);
                                            node.set_label("Comparison candidates");
                                        });
                                        ui.horizontal(|ui| {
                                            for ((i, label), name) in candidates.into_iter().zip(names) {
                                                let text = ui::shortened(ui, &name, share - padding, RichText::new);
                                                let width = ui::text_width(ui, &text) + padding;
                                                let tab =
                                                    egui::Button::selectable(shown == i, text)
                                                        .frame_when_inactive(true)
                                                        .wrap_mode(egui::TextWrapMode::Extend)
                                                        .corner_radius(radius::CONTROL)
                                                        .min_size(Vec2::new(0.0, strip_height));
                                                let response = ui::quiet(ui, shown == i, |ui| {
                                                    ui.add_sized([width, strip_height], tab)
                                                });
                                                ui::focus_ring(ui, &response, radius::CONTROL);
                                                let response = response.on_hover_text(&places[i]);
                                                ui.ctx().accesskit_node_builder(
                                                    response.id,
                                                    |node| {
                                                        node.set_role(egui::accesskit::Role::Tab);
                                                        node.set_label(label.as_str());
                                                        if places[i] != label {
                                                            node.set_description(places[i].as_str());
                                                        }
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
                },
                |ui| {
                    if merging {
                        if ui::ghost(ui, "Stop building")
                            .on_hover_text("Keep the text, put the take controls away.")
                            .clicked()
                        {
                            stop = true;
                        }
                        if ui::disabled_reason(
                            ui::ghost_enabled(ui, "Undo", can_undo)
                                .on_hover_text("Put the result back as it was before the last take"),
                            self.result.undo_unavailable_reason(),
                        )
                            .clicked()
                        {
                            undo = true;
                        }
                        if let Some(tally) = &tally {
                            if let Some((label, details)) = &tally.take
                                && ui::ghost(ui, label).on_hover_text(details).clicked()
                            {
                                take_undisputed = true;
                            }
                            // The names of the versions keep half of the strip.
                            let whole = ui::small(format!("{}{}", tally.changes, tally.kept));
                            let fits = ui.available_width() - ui::text_width(ui, whole.clone()) >= strip_width / 2.0;
                            let count = ui.label((if fits { whole } else { ui::small(&tally.changes) }).color(t.text_muted));
                            ui.ctx().accesskit_node_builder(count.id, |node| node.set_label(format!("{}{}", tally.changes, tally.kept)));
                            if !fits && !tally.kept.is_empty() {
                                count.on_hover_text(format!("{}{}", tally.changes, tally.kept));
                            }
                        }
                    } else {
                        let button = egui::Button::new("Combine…")
                            .corner_radius(radius::CONTROL)
                            .min_size(Vec2::new(0.0, 26.0));
                        if let Some(reason) = self.combine_unavailable_reason() {
                            ui::disabled_reason(ui.add_enabled(false, button), reason);
                        } else {
                            let menu = egui::containers::menu::MenuButton::from_button(button);
                            let response = ui::ringed(ui, radius::CONTROL, |ui| menu.ui(ui, |ui| {
                                ui.label(ui::micro(ui, "start a result from").color(t.text_muted));
                                for (i, label) in &seeds {
                                    if ui::menu_item(ui, label).clicked() {
                                        seed = Some(Seed::Panel(*i));
                                        ui.close();
                                    }
                                }
                                if ui::menu_item(ui, "Start empty").clicked() {
                                    seed = Some(Seed::Empty);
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
        if let Some(seed) = seed {
            self.request_destructive(DestructiveAction::Reseed(seed));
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
        if take_undisputed {
            self.take_undisputed(ctx);
        }
    }
}
