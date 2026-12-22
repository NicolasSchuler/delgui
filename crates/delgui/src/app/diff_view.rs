//! The diff, its navigation row and find bar, and what stands in when there is no diff.

use super::*;

impl App {
    /// Make sure `prepared` describes the comparison on screen, and refresh
    /// where every hunk is drawn.
    ///
    /// Cheap at any size: preparing is arithmetic over row counts, and shaping
    /// is left to the frames that draw the rows (see `render::PreparedLayout`).
    /// Which is also why a change of control height can afford to re-prepare.
    pub(super) fn prepare_shown_diff(
        &mut self,
        ctx: &egui::Context,
        font: &egui::FontId,
        palette: &Palette,
        line_height: f32,
        control_height: f32,
    ) {
        let Some(cached) = self.shown_diff() else {
            // `diff_area` calls this first and is called unconditionally from
            // the central panel, so dropping the slot here is what stops a
            // layout outliving the comparison it was built for by even a frame.
            self.prepared = None;
            self.find_matches = None;
            self.hunk_boxes.clear();
            return;
        };
        // Only merge mode cuts the diff at its hunks, to put a take control
        // above each. Everything else is one block with nothing between rows.
        let cut = self.merging() && !cached.hunks.is_empty();
        let style = LayoutStyleKey {
            font: font.clone(),
            ansi16: palette.ansi16,
            foreground: palette.foreground,
            background: palette.background,
            line_height,
            pixels_per_point: ctx.pixels_per_point(),
            control_height: cut.then_some(control_height),
        };
        // `RenderKey` carries `shown`, so a matching key already implies a
        // matching panel; the slot needs no index of its own.
        if self
            .prepared
            .as_ref()
            .is_some_and(|prepared| prepared.render_key == cached.key && prepared.style == style)
        {
            return;
        }
        let render_key = cached.key.clone();
        let spans = cached
            .hunks
            .iter()
            .map(|(_, span)| span.clone())
            .collect::<Vec<_>>();
        let layout = render::prepare_layout(
            cached.lines.clone(),
            ansi::body_range(&cached.lines),
            if cut {
                render::Sections::Hunks {
                    spans: &spans,
                    control_height,
                }
            } else {
                render::Sections::Whole
            },
            cached.columns,
            font.clone(),
            palette,
            line_height,
        );
        // In merge mode a hunk's box starts at its control row. Otherwise it is
        // just the rows -- whether delta drew a header above them or not, the
        // header is one of them.
        self.hunk_boxes = spans
            .iter()
            .enumerate()
            .map(|(n, span)| {
                if cut {
                    layout.section_bounds(n)
                } else {
                    layout
                        .row_top(span.start)
                        .map(|top| (top, span.len() as f32 * line_height))
                }
                .unwrap_or_default()
            })
            .collect();
        self.prepared = Some(PreparedDiff {
            render_key,
            style,
            layout,
        });
        self.find_matches = None;
    }

    pub(super) fn diff_area(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, glyph: f32) {
        let t = ui::tokens(ui);
        // The scrollbar floats, so the only width the diff loses is this pad --
        // which has to be counted, since the column count is what delta laid out
        // against and a mismatch shows up as a ragged right edge.
        const PAD: f32 = 12.0;
        let cols = (((ui.available_width() - 2.0 * PAD) / glyph).floor() as usize).clamp(20, 1000);
        if cols != self.columns {
            self.columns = cols;
            self.pending_resize = Some(Instant::now());
        }

        if let Some(text) = self.startup_error.clone() {
            let dismissed = ui.push_id("startup-error", |ui| {
                ui::banner(ui, &t, ui::Tone::Error, &text)
            }).inner;
            if dismissed {
                self.startup_error = None;
            }
            ui.add_space(8.0);
        }
        if let Some(text) = self.merge_status()
            && self.dismissed_merge_status.as_ref() != Some(&text)
        {
            let dismissed = ui.push_id("git-merge-status", |ui| {
                ui::banner(ui, &t, ui::Tone::Info, &text)
            }).inner;
            self.dismissed_merge_status = dismissed.then_some(text);
            ui.add_space(8.0);
        }
        if let Some(text) = self.notice.clone() {
            let dismissed = ui.push_id("notice", |ui| {
                ui::banner(ui, &t, ui::Tone::Warning, &text)
            }).inner;
            if dismissed {
                self.notice = None;
            }
            ui.add_space(8.0);
        }
        if let Some(text) = self.renders.failure.clone() {
            let dismissed = ui.push_id("render-failure", |ui| {
                ui::banner(ui, &t, ui::Tone::Error, &text)
            }).inner;
            if dismissed {
                self.renders.failure = None;
            }
            ui.add_space(8.0);
        }
        if let Some(text) = self.error.clone() {
            let dismissed = ui.push_id("error", |ui| {
                ui::banner(ui, &t, ui::Tone::Error, &text)
            }).inner;
            if dismissed {
                self.error = None;
            }
            ui.add_space(8.0);
        }

        let font = self.mono_font();
        let palette = Palette::from_tokens(&t);
        // On the pixel grid, because every position in the diff is a multiple
        // of it -- see `render::row_height`.
        let line_height = render::row_height(self.preferences.settings.mono_pt * 1.36, ctx.pixels_per_point());
        let control_height = self
            .hunk_control_height
            .unwrap_or_else(|| estimated_hunk_control_height(ui));
        self.sync_navigation();
        self.prepare_shown_diff(ctx, &font, &palette, line_height, control_height);
        let fresh = self.is_fresh();
        let copied_status = match self.diff_flash {
            Some(at) if at.elapsed() < FLASH => true,
            Some(_) => {
                self.diff_flash = None;
                false
            }
            None => false,
        };
        let mut move_hunk = 0;
        let mut move_find = std::mem::take(&mut self.navigation.pending_find_move);
        let mut find_row = None;
        let mut take = None;
        let mut drawn_control_height = None;
        // Whether the diff owns the keyboard, learned inside the scroll area --
        // which is the only place that knows -- and painted after it.
        let mut focused = false;
        let mut offset = self.navigation.diff_offset;

        if let Some(prepared) = self.prepared.as_ref()
            && !prepared.layout.is_empty()
        {
            // Every difference, drawn or not: the counter and the walk are over
            // the whole diff, and merge mode culls only what is off screen.
            let hunk_count = self.shown_diff().map_or(0, |c| c.hunks.len());
            self.navigation.hunk_cursor = self.navigation.hunk_cursor.min(hunk_count.saturating_sub(1));
            // Said beside the counter whenever the two differ. The counter and
            // Previous/Next walk git's hunks, because a hunk is the only thing
            // whose drawn position is known -- and in Whole file view there is
            // one, so "1 of 1" stood alone over a diff with 900 changes in it.
            let changes = self.shown_diff().map_or(0, |c| c.changes);
            let joined = (changes > hunk_count).then(|| joined_changes_note(changes, hunk_count));
            let unwalkable = match &joined {
                Some(_) => format!(
                    "Git reports these {changes} changes as one block at this context width. \
                     Choose {} or {} under Show in Settings to step through them.",
                    Context::Normal.label(), Context::Tight.label(),
                ),
                None => "Only one difference".to_owned(),
            };
            let mut close_find = false;
            let mut copy = false;
            let hunk_cursor = self.navigation.hunk_cursor;
            let ignoring = self.effective_options().ignoring();
            let control_height = ui
                .spacing()
                .interact_size
                .y
                .max(ui.text_style_height(&TextStyle::Body) + 12.0);
            egui::containers::Sides::new()
                .shrink_left()
                .height(control_height)
                .show(
                    ui,
                    |ui| {
                        egui::ScrollArea::horizontal()
                            .id_salt("diff-navigation")
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                                    node.set_role(ui::scroll_region_role());
                                    node.set_label("Difference navigation");
                                });
                                ui.horizontal(|ui| {
                                    if hunk_count > 0 {
                                        // Live only when there is somewhere to go. With one
                                        // difference these wrapped to the same one, so they were
                                        // full-strength controls that visibly did nothing.
                                        let walkable = hunk_count > 1;
                                        let previous = ui::ghost_enabled(
                                            ui,
                                            "Previous change",
                                            walkable,
                                        )
                                        .on_disabled_hover_text(&unwalkable);
                                        if previous.gained_focus() {
                                            previous.scroll_to_me(Some(Align::Center));
                                        }
                                        if previous.clicked() {
                                            move_hunk = -1;
                                        }
                                        let count = ui.label(
                                            ui::small(format!(
                                                "{} of {}",
                                                hunk_cursor.min(hunk_count - 1) + 1,
                                                hunk_count
                                            ))
                                            .color(t.text_muted),
                                        );
                                        let current = hunk_cursor.min(hunk_count - 1);
                                        let position = self.renders.cache.get(&self.shown)
                                            .and_then(|cached| cached.hunks.get(current))
                                            .map(|(hunk, _)| location(hunk))
                                            .unwrap_or_default();
                                        ui.ctx().accesskit_node_builder(count.id, |node| {
                                            node.set_role(egui::accesskit::Role::Status);
                                            node.set_live(egui::accesskit::Live::Polite);
                                            node.set_label(format!("Difference {} of {}: {}", current + 1, hunk_count, position));
                                        });
                                        let next = ui::ghost_enabled(ui, "Next change", walkable)
                                            .on_disabled_hover_text(&unwalkable);
                                        if next.gained_focus() {
                                            next.scroll_to_me(Some(Align::Center));
                                        }
                                        if next.clicked() {
                                            move_hunk = 1;
                                        }
                                        if let Some(note) = &joined {
                                            ui.label(ui::small(note).color(t.text_muted)).on_hover_text(
                                                "Previous and Next step through the blocks Git reports. \
                                                 With more context around each change, neighbouring \
                                                 changes share a block.",
                                            );
                                        }
                                    }
                                    if let Some(what) = &ignoring {
                                        ui.label(ui::small(what).color(t.text_muted)).on_hover_text(
                                            "Some differences are being left out of this diff, from Settings.",
                                        );
                                    }
                                });
                            });
                    },
                    |ui| {
                    // Beside the diff, which is the only thing it describes --
                    // it used to sit in the toolbar between the view modes and
                    // the actions, where it was shown even with both panels
                    // empty and nothing laid out to any width at all.
                    ui.label(ui::micro(format!("{} cols", self.columns)).color(t.text_muted))
                        .on_hover_text(
                            "delta lays out against a column count, so the window's width is \
                             translated back into columns and the diff re-rendered on resize.",
                        );
                    if ui::ghost_enabled(ui, "Copy diff", fresh)
                        .on_hover_text("Copy the unified diff with panel names and signed lines.")
                        .on_disabled_hover_text(
                            "Re-render the current panels before copying this diff.",
                        )
                        .clicked()
                    {
                        copy = true;
                    }
                    if copied_status || copy {
                        ui::status(ui, "Diff copied", t.success);
                        ctx.request_repaint_after(FLASH);
                    }
                    },
                );
            if copy && let Some(text) = self.clipboard_diff() {
                ctx.copy_text(text);
                self.diff_flash = Some(Instant::now());
            }
            if self.show_find {
                let scope = prepared.render_key.context;
                let can_expand = !self.merging() && self.preferences.settings.context != Context::Whole;
                let mut search_whole = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Find in diff");
                    let find_id = egui::Id::new("find-in-diff");
                    // A single-line editor normally surrenders focus on Return.
                    // Claim the key first so successive matches remain reachable.
                    if ui.memory(|memory| memory.has_focus(find_id)) {
                        ui.input_mut(|input| {
                            if input.consume_key(egui::Modifiers::SHIFT, Key::Enter) {
                                move_find = -1;
                            } else if input.consume_key(egui::Modifiers::NONE, Key::Enter) {
                                move_find = 1;
                            }
                        });
                    }
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.find_query)
                            .id(find_id)
                            .desired_width(180.0)
                            .hint_text("Search rendered text"),
                    );
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.set_label("Find in rendered diff");
                    });
                    if self.focus_find {
                        response.request_focus();
                        // Selected, as every find bar does it: the next thing
                        // typed is usually a new query, and with the caret left
                        // at the end it was appended to the old one --
                        // "ap-southstatus=retry", no matches.
                        let mut state = egui::TextEdit::load_state(ui.ctx(), response.id)
                            .unwrap_or_default();
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(self.find_query.chars().count()),
                        )));
                        state.store(ui.ctx(), response.id);
                        self.focus_find = false;
                    }
                    if response.changed() {
                        self.navigation.query_changed();
                    }
                    // TextEdit has now applied this frame's input. Searching
                    // earlier jumped to the previous query's first match and
                    // consumed the request before the new matches existed.
                    if self
                        .find_matches
                        .as_ref()
                        .is_none_or(|(query, _)| query != &self.find_query)
                    {
                        self.find_matches = Some((
                            self.find_query.clone(),
                            prepared.layout.matching_rows(&self.find_query),
                        ));
                    }
                    let find_lines = &self.find_matches.as_ref().expect("matches computed above").1;
                    if ui::ghost(ui, "Previous").clicked() {
                        move_find = -1;
                    }
                    if ui::ghost(ui, "Next").clicked() {
                        move_find = 1;
                    }
                    self.navigation.find_cursor = self.navigation.find_cursor.min(find_lines.len().saturating_sub(1));
                    if self.navigation.find_jump && !find_lines.is_empty() {
                        self.navigation.find_cursor = 0;
                        find_row = Some(find_lines[0]);
                        self.navigation.find_jump = false;
                    } else if move_find != 0 && !find_lines.is_empty() {
                        self.navigation.find_cursor = moved_cursor(self.navigation.find_cursor, find_lines.len(), move_find);
                        find_row = Some(find_lines[self.navigation.find_cursor]);
                    }
                    let feedback = if self.find_query.is_empty() {
                        "Type to search".to_string()
                    } else if find_lines.is_empty() {
                        "No matches".to_string()
                    } else {
                        format!("{} of {}", self.navigation.find_cursor.min(find_lines.len() - 1) + 1, find_lines.len())
                    };
                    ui::status(ui, &format!("{feedback} · {}", scope.label()), t.text_muted);
                    if !self.find_query.is_empty() && find_lines.is_empty()
                        && scope != Context::Whole && can_expand
                    {
                        search_whole = ui::ghost(ui, "Search whole file").clicked();
                    }
                    if ui::icon(ui, "×", "Close find", None)
                        .on_hover_text("Close find")
                        .clicked()
                    {
                        close_find = true;
                    }
                });
                if search_whole {
                    self.preferences.settings.context = Context::Whole;
                    self.touch();
                    self.navigation.find_jump = true;
                    // An explicit request, including for a pair above the auto-render ceiling.
                    self.renders.requested = true;
                }
            }
            if move_hunk != 0 {
                self.move_change(move_hunk);
            }
            if std::mem::take(&mut self.navigation.reveal_hunk)
                && let Some((top, _)) = self.hunk_boxes.get(self.navigation.hunk_cursor)
            {
                self.navigation.restore_offset = Some(*top);
            }
            // Arithmetic, like every other position in the diff: a find lands on a
            // row whether or not it has ever been shaped. A match outside every
            // hunk merge mode draws has nowhere to scroll to.
            if let Some(top) = find_row.and_then(|row| self.prepared.as_ref()?.layout.row_top(row)) {
                self.navigation.restore_offset = Some(top);
            }
            if close_find {
                self.show_find = false;
            }
            ui.add_space(4.0);
        }

        let restore = self.navigation.restore_offset.take();
        let mut copy_empty = false;
        ui::card(&t, t.surface_sunken, false)
            .inner_margin(Margin::symmetric(PAD as i8, 10))
            .show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                match self.shown_diff() {
                    Some(c) if !render::is_empty(&c.lines) => {
                        let stale = !self.is_fresh();
                        let Some(prepared) = self.prepared.as_ref() else {
                            return;
                        };
                        let mut area = egui::ScrollArea::both()
                            // Salted per panel: one shared offset means switching
                            // candidate keeps a pixel position into a different
                            // document.
                            .id_salt((self.panels[self.reference].id(), self.panels[self.shown].id()))
                            .auto_shrink([false, false]);
                        if let Some(y) = restore {
                            area = area.vertical_scroll_offset(y);
                        }
                        let out = area.show_viewport(ui, |ui, viewport| {
                            // delta's colours are reproduced exactly; the only
                            // thing that may be tinted is the selection over
                            // them, whose default washes out on a diff ground.
                            ui.visuals_mut().selection.bg_fill = t.diff_selection;
                            // ScrollArea salts its scroll state, but its child Ui also needs
                            // a document-specific scope for selection and Take button IDs.
                            ui.push_id((c.key.baseline, c.key.candidate), |ui| {
                                // Establish the accessible parent before the chunks and
                                // visible Take buttons. Page keys target this scroll area.
                                focused = render::diff_region(ui).has_focus();
                                // A plain diff has no control rows, so this is
                                // never called for one.
                                prepared.layout.show_viewport(ui, viewport, glyph, |ui, n| {
                                    let Some((hunk, _)) = c.hunks.get(n) else {
                                        return;
                                    };
                                    let (control, clicked) = self.hunk_control(ui, &t, hunk, !stale);
                                    if clicked {
                                        take = Some(n);
                                    }
                                    drawn_control_height = Some(control.height());
                                });
                            });
                        });
                        offset = out.state.offset.y;
                        render::scroll_edges(
                            ui,
                            &t,
                            out.inner_rect,
                            out.state.offset.x,
                            out.content_size.x,
                        );
                        // After the closure, so the ring is not buried under the
                        // erase fills the chunks paint.
                        if focused {
                            render::focus_ring(ui, out.inner_rect);
                        }
                        if stale {
                            self.stale_pill(ui, &t);
                        }
                    }
                    Some(_) if self.reports_no_differences() => self.no_difference(ui, &t),
                    Some(c) if fresh => {
                        ui.label(c.problem.as_deref().unwrap_or("Git found differences that delta could not display."));
                        ui.horizontal(|ui| {
                            if ui::ghost(ui, "Copy diff")
                                .on_hover_text("Copy the unified diff with panel names and signed lines.")
                                .clicked()
                            {
                                copy_empty = true;
                            }
                            if copied_status || copy_empty {
                                ui::status(ui, "Diff copied", t.success);
                                ctx.request_repaint_after(FLASH);
                            }
                        });
                    }
                    Some(_) => {
                        self.stale_empty_diff(ui, &t);
                        self.stale_pill(ui, &t);
                    }
                    None => self.nothing_yet(ui, &t),
                }
            });
        if copy_empty && let Some(patch) = self.clipboard_diff() {
            ctx.copy_text(patch);
            self.diff_flash = Some(Instant::now());
        }

        self.navigation.diff_offset = offset;
        // Measured, not predicted: the control row is a button and a label in
        // whatever font and spacing the theme has, and every hunk below is
        // placed by multiplying it. Off by even a pixel, each one would drift
        // further from where its control was drawn, so a mismatch re-prepares
        // the layout -- arithmetic, plus shaping what is on screen once more.
        // Recorded once and then only on a real change, so a measurement that
        // wobbled in the last bit could not re-prepare on every frame.
        if let Some(height) = drawn_control_height
            && self
                .hunk_control_height
                .is_none_or(|known| (known - height).abs() > 0.5)
        {
            self.hunk_control_height = Some(height);
            if (height - control_height).abs() > 0.5 {
                ctx.request_repaint();
            }
        }
        if let Some(n) = take {
            self.take_hunk(n, ctx);
        }
    }

    /// The row that replaces delta's hunk header: where this difference is, and
    /// the one control that takes it.
    ///
    /// Left-aligned and immediately above the rows it acts on, so which lines a
    /// click affects is a matter of looking rather than of remembering. Drawn
    /// only while it is near the viewport; the layout keeps its place either
    /// way, at the height the last one drawn measured.
    pub(super) fn hunk_control(
        &self,
        ui: &mut egui::Ui,
        t: &Tokens,
        hunk: &Hunk,
        live: bool,
    ) -> (egui::Rect, bool) {
        let mut clicked = false;
        let rule_width = ui.available_width();
        let rect = Frame::new()
            .inner_margin(Margin::symmetric(0, 4))
            .show(ui, |ui| {
                ui.set_min_width(rule_width);
                ui.horizontal(|ui| {
                    let button = egui::Button::new(ui::small(format!(
                        "Use {}'s version",
                        title(self.shown)
                    )))
                    .corner_radius(radius::CHIP)
                    .min_size(Vec2::new(0.0, 22.0));
                    let response = render::take_button(ui, button, live)
                        .on_hover_text(format!(
                            "Replace these lines of {} with {}'s.  {}",
                            self.panel_label(self.reference),
                            self.panel_label(self.shown),
                            keys::take_label(),
                        ))
                        .on_disabled_hover_text(
                            "Re-reading the panels — this list is a moment out of date.",
                        );
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.set_label(format!("Use {}'s version at {} — {}", title(self.shown), location(hunk), self.panel_label(self.shown)));
                    });
                    clicked = response.clicked();
                    render::hunk_location(ui, ui::small(location(hunk)).color(t.text_muted))
                        .on_hover_text(header_text(hunk));
                });
            })
            .response
            .rect;
        ui.painter().hline(
            rect.x_range(),
            rect.top(),
            Stroke::new(1.0, t.border_subtle),
        );
        (rect, clicked)
    }

    pub(super) fn stale_pill(&self, ui: &mut egui::Ui, t: &Tokens) {
        let (reference, shown) = self.pair();
        let text = if self.panels[reference].disk_stale || self.panels[shown].disk_stale {
            format!("Reload failed — {} to retry", keys::compare_label())
        } else if self.renders.failed.as_ref() == Some(&self.current_key()) {
            format!("Render failed — {} to retry", keys::compare_label())
        } else if self.renders.in_flight().is_some() {
            "Re-rendering…".to_string()
        } else if self.auto_renders() {
            "Out of date".to_string()
        } else {
            format!("Out of date — {} to re-render", keys::compare_label())
        };
        let bounds = ui.min_rect().intersect(ui.clip_rect()).shrink(8.0);
        if bounds.height() < ui.text_style_height(&TextStyle::Small) + 12.0
            || bounds.width() < 40.0
        {
            return;
        }
        // This overlays the diff without advancing its layout. A foreground
        // Area escaped the diff's clip when a failure banner left little room,
        // drawing the stale state over the result editor below it.
        let mut overlay = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("stale")
                .max_rect(bounds)
                .layout(Layout::right_to_left(Align::Min)),
        );
        overlay.set_clip_rect(bounds);
        Frame::new()
            .fill(t.surface_overlay)
            .stroke(Stroke::new(1.0, t.border_strong))
            .corner_radius(radius::CHIP)
            .inner_margin(Margin::symmetric(10, 5))
            .show(&mut overlay, |ui| {
                // Not selectable: it is drawn after the diff, and the diff's
                // copy mount relies on nothing selectable coming after it --
                // see `render::PreparedLayout::mount_plan`.
                ui.add(
                    egui::Label::new(ui::small(text).color(t.text_secondary))
                        .truncate()
                        .selectable(false),
                );
            });
    }

    pub(super) fn no_difference(&self, ui: &mut egui::Ui, t: &Tokens) {
        let (a, b) = self.pair();
        let lines = self.panels[b].line_count;
        if self.panels[a].is_empty() && self.panels[b].is_empty() {
            ui::empty_state(
                ui,
                t,
                "Nothing to compare yet",
                "Both panels are empty.",
                &[],
            );
            return;
        }
        if self.merging() {
            ui::identical(
                ui,
                t,
                &format!(
                    "Your result already matches {} — {lines} line{}. Take from another \
                     panel, or save it.",
                    self.panel_label(b),
                    if lines == 1 { "" } else { "s" }
                ),
            );
            return;
        }
        // An ignore that turns a difference into "no differences" has to say so
        // here above all: this is the screen someone reads as "these are the
        // same file".
        let qualifier = match self.effective_options().ignoring() {
            Some(what) => format!(" — {what}"),
            None => String::new(),
        };
        let (a_lines, b_lines) = (self.panels[a].line_count, self.panels[b].line_count);
        let count = if a_lines == b_lines {
            format!("{b_lines} line{}", if b_lines == 1 { "" } else { "s" })
        } else {
            format!("{a_lines} and {b_lines} lines")
        };
        ui::identical(
            ui,
            t,
            &format!(
                "{} and {} are identical — {count}{qualifier}.",
                self.panel_label(a),
                self.panel_label(b),
            ),
        );
    }

    pub(super) fn stale_empty_diff(&self, ui: &mut egui::Ui, t: &Tokens) {
        ui::empty_state(
            ui,
            t,
            "Comparison out of date",
            "The panels changed after the last comparison.",
            &[],
        );
    }

    pub(super) fn nothing_yet(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        if self.mergetool_load_failed {
            ui::empty_state(
                ui,
                t,
                "Git merge unavailable",
                "A Git input could not be read. Close this window and retry the merge; the conflict remains unresolved.",
                &[],
            );
            return;
        }
        // Before "Ready to compare": there is no comparison to be ready for, and
        // the first-run text below would read as "this file is empty".
        if let Some(name) = self.pair_not_text() {
            ui::empty_state(
                ui,
                t,
                "Not a text file",
                &format!(
                    "{name} is not text. Git reports it as changed; delgui compares text and \
                     cannot show it."
                ),
                &[],
            );
            return;
        }
        let (a, b) = self.pair();
        if !self.panels[a].is_empty() || !self.panels[b].is_empty() {
            if self.renders.in_flight().is_some() {
                ui::empty_state(ui, t, "Comparing…", "Preparing the differences between these panels.", &[]);
            } else {
                let body = if self.auto_renders() {
                    "Choose Compare to see the differences between these panels."
                } else {
                    "Automatic comparison is paused for large inputs. Choose Compare to see the differences."
                };
                ui::empty_state(ui, t, "Ready to compare", body, &[(keys::compare_label(), "compare")]);
            }
            return;
        }
        let open_help = ui::getting_started(
            ui,
            t,
            "Nothing to compare yet",
            // Where "drop a file onto a panel" now lives. It was a row in the
            // list below, keyed on the word `paste` -- set in the chord style,
            // so a verb was drawn as a key you could press.
            "Put text in two panels, or drop a file onto one, and delgui will diff \
             them with the real delta binary.",
            &[
                (keys::paste_panel_label(), "paste into a new panel"),
                (keys::compare_label(), "compare"),
            ],
            // A link, so the screen that names the overlay also opens it: the
            // `?` in the toolbar is the only other way in without the chord.
            (keys::help_label(), "keyboard shortcuts"),
            // The baseline is the app's one idea a newcomer cannot guess, and the
            // letter chip that sets it looks like a label until it is clicked.
            "Click a panel's letter to make it the baseline the others are compared against.",
        );
        if open_help {
            self.dialog = Some(Dialog::Help);
        }
    }
}
