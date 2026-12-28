//! The diff, its navigation row and find bar, and what stands in when there is no diff.

use std::borrow::Cow;

use delgui_core::{comparison, merge};

use super::*;

/// What stands beside the counter when changed lines end before their text does,
/// and what to do about it. A change behind the cut is nowhere else on screen.
fn cut_lines_note(count: usize, side_by_side: bool, wrap: bool) -> (String, &'static str) {
    let note = if count == 1 {
        "1 changed line is cut off".into()
    } else {
        format!("{count} changed lines are cut off")
    };
    let advice = match (side_by_side, wrap) {
        (true, true) => {
            "Two columns have no room for all of a line this long. One column shows more of it, \
             and Copy diff has all of it."
        }
        (true, false) => {
            "With Wrap off, a line ends at the edge of its column. Turn Wrap on, or use one \
             column. Copy diff always has whole lines."
        }
        (false, _) => "A line this long is not drawn to its end. Copy diff has all of it.",
    };
    (note, advice)
}

/// Where the text in the find bar is, in the prepared diff.
pub(super) struct Matches {
    pub(super) query: String,
    /// Where Previous and Next stop, in document order.
    pub(super) places: Vec<Match>,
    /// Starting-row byte spans for each match in `places` (None for cut-off matches).
    bytes: Vec<Option<Range<usize>>>,
    /// Which text of the result was searched too, and whether it has the query.
    pub(super) in_result: Option<((DocumentId, u64), bool)>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Match {
    /// The rows that the text takes.
    pub(super) rows: Range<usize>,
    /// The text is in a line that is cut off before it, so `rows` can only be where the
    /// difference with that line starts.
    pub(super) cut_off: bool,
}

fn wrap_marks(options: &Options) -> render::WrapMarks<'_> {
    let default = render::WrapMarks::default();
    let get = |key: &str, flag: &str, fallback: &'static str| -> &str {
        let mut iter = options.extra_args.iter();
        while let Some(arg) = iter.next() {
            if let Some(val) = arg.strip_prefix(flag).and_then(|s| s.strip_prefix('=')) {
                return val;
            }
            if arg == flag && let Some(val) = iter.next() {
                return val.as_str();
            }
        }
        if options.inherit_gitconfig && let Some(val) = options.inherited.get(key) {
            return val.as_str();
        }
        fallback
    };
    render::WrapMarks {
        left_end: get("wrap-left-symbol", "--wrap-left-symbol", default.left_end),
        right_end: get("wrap-right-symbol", "--wrap-right-symbol", default.right_end),
        right_prefix: get("wrap-right-prefix-symbol", "--wrap-right-prefix-symbol", default.right_prefix),
    }
}

impl Matches {
    /// Look for `query` in what is drawn, and in the patch for what is not. `options` are
    /// what the diff is drawn with, except for the width, which `diff` knows.
    pub(super) fn of(query: &str, prepared: &PreparedDiff, diff: &Cached, options: &Options) -> Self {
        // delta draws this for a tab. With a width of 1 it may have left the tabs in.
        let tab = if options.tab_width() > 1 { " ".repeat(options.tab_width()) } else { "\t".into() };
        let text = query.replace('\t', &tab);
        let patch = if text.contains(' ') && diff.patch.contains(&b'\t') {
            Cow::from(diff.patch.split(|byte| *byte == b'\t').collect::<Vec<_>>().join(tab.as_bytes()))
        } else {
            Cow::from(&*diff.patch)
        };
        let hunks: Vec<_> = merge::hunks_containing(&patch, &text).into_iter().filter_map(|n| diff.hunks.get(n)).collect();
        // Only side by side does delta break a line and go on with it in the next row. A large
        // pair keeps the width it was drawn with when the window gets another one.
        let drawn = Options { width: diff.columns as u16, ..options.clone() };
        let broken = hunks.iter().filter_map(|(hunk, rows)| Some((rows.clone(), comparison::text_columns(&drawn, hunk)?)));
        let marks = wrap_marks(&drawn);
        let mut combined: Vec<(Match, Option<Range<usize>>)> = prepared
            .layout
            .matching_rows(&text, broken, &marks)
            .into_iter()
            .map(|found| (Match { rows: found.rows, cut_off: false }, Some(found.bytes)))
            .collect();
        let cut_off: Vec<_> = hunks.iter().filter(|(_, rows)| {
            let next = combined.partition_point(|(place, _)| place.rows.start < rows.start);
            combined.get(next).is_none_or(|(place, _)| place.rows.start >= rows.end)
        }).map(|(_, rows)| (Match { rows: rows.start..rows.start + 1, cut_off: true }, None)).collect();
        combined.extend(cut_off);
        combined.sort_by_key(|(place, bytes)| {
            (place.rows.start, bytes.as_ref().map_or(usize::MAX, |b| b.start))
        });
        let (places, bytes) = combined.into_iter().unzip();
        Self { query: query.to_owned(), places, bytes, in_result: None }
    }

    /// Whether the result has the query anywhere. Asked in every frame, and a long text
    /// takes too long for that, so each version of it is searched once.
    fn are_in(&mut self, result: &Panel) -> bool {
        let version = result.version();
        let known = self.in_result.filter(|(searched, _)| *searched == version);
        let (_, found) = *self.in_result.insert(known.unwrap_or_else(|| (version, result.text.contains(&self.query))));
        found
    }

    /// Visual horizontal span `[left, right]` in points of match `n` on its
    /// starting row, measured from the shaped galley.
    fn x_range(&self, ctx: &egui::Context, n: usize, layout: &render::PreparedLayout) -> Option<[f32; 2]> {
        let place = self.places.get(n).filter(|place| !place.cut_off)?;
        let bytes = self.bytes.get(n)?.as_ref()?;
        layout.match_x_range(ctx, place.rows.start, bytes.clone())
    }

    #[cfg(test)]
    pub(super) fn empty(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            places: Vec::new(),
            bytes: Vec::new(),
            in_result: None,
        }
    }
}

/// How far to the side to scroll for a match between `start` and `end`, of a diff that is scrolled
/// by `now` and shows as much as `view`. The `margin` is for the shade at the edges.
fn sideways([start, end]: [f32; 2], now: f32, view: f32, margin: f32) -> f32 {
    if now + margin <= start && end + margin <= now + view {
        now
    } else if end + margin <= view {
        0.0
    } else {
        // With some of what comes before it.
        (start - view / 3.0).max(0.0)
    }
}

/// What the diff needs at least: the row with Previous and Next, a take button, one `row`
/// of the difference it takes, and the scrollbar under a line too long for the view.
pub(super) fn least_height(ui: &egui::Ui, row: f32) -> f32 {
    ui::strip_height(ui) + ui.spacing().item_spacing.y + BEFORE_DIFF
        + 2.0 * CARD_BORDER + DIFF_PAD.sum().y
        + estimated_hunk_control_height(ui) + row + ui.spacing().scroll.allocated_width()
}

/// What was clicked in the row over a difference.
#[derive(Clone, Copy)]
pub(super) enum HunkClick {
    Take,
    Location,
}

/// What a take button says.
struct Offer {
    label: String,
    /// All it does is to remove something from the result.
    restores: bool,
    /// What else is lost, beside the button.
    note: Option<String>,
    /// The whole of it, for the tooltip and for a screen reader.
    details: String,
}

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

    /// What there is to say, above the diff and at its expense: at most
    /// `MESSAGE_ROWS` rows of it, and fewer if that leaves fewer than
    /// `ROWS_UNDER_A_MESSAGE` rows of the diff in view.
    fn message_strip(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens, line_height: f32) {
        const MESSAGE_ROWS: usize = 3;
        const ROWS_UNDER_A_MESSAGE: f32 = 3.0;
        // Both of the strip's margins and the gap below it, then the navigation
        // row with its gaps, then both margins of the card.
        let chrome = 16.0 + 8.0 + ui::strip_height(ui) + 12.0 + 20.0;
        let spare = ui.available_height() - chrome - ROWS_UNDER_A_MESSAGE * line_height;
        let row = ui.text_style_height(&TextStyle::Body);
        let mut messages = self.current_messages();
        messages.retain(|message| match message.about {
            // Without rows there is nothing to put it above: the card says it.
            About::Comparison => self.shown_diff().is_some_and(|cached| !cached.is_blank()),
            // The result band says where the result goes and what is left to do. Only what
            // comes after a save is news here.
            About::Merge => message.tone != Tone::Info || message.remedy.is_some(),
            _ => true,
        });
        let banners: Vec<_> = messages.iter().map(|message| ui::Banner {
            tone: message.tone,
            text: &message.text,
            action: message.remedy.map(|remedy| self.remedy_label(remedy)),
        }).collect();
        let rows = ((spare / row) as usize).clamp(1, MESSAGE_ROWS);
        let pressed = ui::banners(ui, t, &banners, rows);
        if !banners.is_empty() {
            ui.add_space(8.0);
        }
        if let Some((n, pressed)) = pressed {
            let message = &messages[n];
            match (pressed, message.remedy) {
                (ui::Pressed::Action, Some(remedy)) => self.apply_remedy(remedy, ctx),
                (ui::Pressed::Action, None) | (ui::Pressed::Dismiss, _) => self.messages.close(message),
            }
        }
    }

    /// Tab on the diff goes to the take button of the current difference, and brings it into
    /// view. egui would go to the first button in view, and past all of them while the next
    /// comparison is on its way.
    fn tab_into_diff(&mut self, ui: &egui::Ui, fresh: bool, gap: f32) {
        let on_diff = ui.memory(|memory| memory.has_focus(render::diff_region_id()));
        if !on_diff || !self.merging() || self.modal_active() {
            self.navigation.enters = false;
            return;
        }
        // If Tab waited for a fresh comparison that arrived with zero hunks,
        // release the hold and move focus past the diff instead of trapping it.
        if self.hunk_boxes.is_empty() {
            if self.navigation.enters && fresh {
                self.navigation.enters = false;
                ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::Next));
            } else {
                self.navigation.enters = false;
            }
            return;
        }
        let tab = |event: &egui::Event| matches!(
            event, egui::Event::Key { key: Key::Tab, pressed: true, modifiers, .. } if modifiers.is_none()
        );
        // Without a comparison on its way, the buttons of an outdated diff stay disabled.
        let comparing = self.renders.in_flight().is_some() || self.pending_edit.is_some();
        if !(fresh || comparing) {
            self.navigation.enters = false;
            return;
        }
        if ui.input(|input| input.events.iter().any(tab)) {
            ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
            self.navigation.enters = true;
        }
        if self.navigation.enters && fresh && !self.navigation.shows_button(&self.hunk_boxes, gap) {
            self.navigation.reveal_hunk = true;
        }
    }

    pub(super) fn diff_area(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, glyph: f32) {
        let t = ui::tokens(ui);
        let card = ui::card(&t, t.surface_sunken, false).inner_margin(DIFF_PAD);
        // What delta lays out to has to be what is in view. So the card's margins and its
        // border come off, and the scrollbar whether there is one or not: egui makes room
        // for it only once the diff is too long, and the number of columns would change then.
        let taken = card.total_margin().sum().x + ui.spacing().scroll.allocated_width();
        let cols = (((ui.available_width() - taken) / glyph).floor() as usize).clamp(20, 1000);
        let opening = !std::mem::replace(&mut self.measured, true);
        if cols != self.columns {
            self.columns = cols;
            // Nothing has been compared at another width yet when a window opens.
            self.pending_resize = (!opening).then_some(self.now);
        }

        // Where the other parts of the window have nothing left to give, a message or the row
        // for Find takes the place of Previous and Next. Without a take button and a row of
        // its difference there would be nothing to walk through.
        let has_room_for_navigation = ui.available_height() >= self.above_diff + least_height(ui, self.diff_row(ctx));
        let top = ui.cursor().top();

        let font = self.mono_font();
        let palette = Palette::from_tokens(&t);
        let line_height = self.diff_row(ctx);
        self.message_strip(ui, ctx, &t, line_height);
        let mut above_diff = ui.cursor().top() - top;
        let control_height = self
            .hunk_control_height
            .unwrap_or_else(|| estimated_hunk_control_height(ui));
        self.sync_navigation();
        self.prepare_shown_diff(ctx, &font, &palette, line_height, control_height);
        // Snapshot one-shot navigation requests before consuming them so a
        // multipass discard triggered by an `above_diff` height change replays
        // them cleanly on the real pass instead of losing them.
        let nav_snapshot = (
            self.navigation.wanted.clone(),
            self.navigation.moving_on,
            self.navigation.pending_find_move,
            self.navigation.find_jump,
            self.navigation.reveal_hunk,
            self.navigation.restore_offset,
            self.navigation.hunk_cursor,
            self.navigation.find_cursor,
        );
        let fresh = self.is_fresh();
        if fresh && let Some(Wanted { lines, or_near }) = self.navigation.wanted.take() {
            let away = |hunk: &Hunk| {
                lines.start.saturating_sub(hunk.old.end).max(hunk.old.start.saturating_sub(lines.end))
            };
            let hunks = self.shown_diff().map_or(&[][..], |cached| &cached.hunks).iter().map(|(hunk, _)| away(hunk));
            if let Some((nearest, away)) = hunks.enumerate().min_by_key(|(_, away)| *away) && (or_near || away == 0) {
                self.go_to_difference(nearest);
            }
        }
        if fresh && std::mem::take(&mut self.navigation.moving_on) {
            // Both texts stay at what was just taken.
            let current = self.navigation.hunk_cursor;
            if let Some(next) = self.next_change(current).filter(|next| *next != current) {
                self.navigation.hunk_cursor = next;
                self.navigation.reveal_hunk = true;
            }
        }
        let claim_keyboard = self.claims_keyboard(ctx);
        // The row with the take button above the rows of a difference.
        let gap = self.prepared.as_ref().and_then(|prepared| prepared.style.control_height).unwrap_or(0.0);
        self.tab_into_diff(ui, fresh, gap);
        let copied_remaining = match self.diff_flash {
            Some(at) if at.elapsed() < FLASH => Some(FLASH.saturating_sub(at.elapsed())),
            Some(_) => {
                self.diff_flash = None;
                None
            }
            None => None,
        };
        let mut move_hunk = 0;
        let mut one_column = false;
        let mut copy_from_nav = false;
        let mut move_find = std::mem::take(&mut self.navigation.pending_find_move);
        let mut find_rows = None;
        // Visual horizontal span [left, right] of what Find goes to.
        let mut found: Option<[f32; 2]> = None;
        // What to scroll to: where it starts, and how much of it has to be in view.
        let mut reveal = None;
        let mut click = None;
        // The difference whose take button has the keyboard.
        let mut on_button = None;
        // The rectangle that the diff is drawn in, and the part of the diff that is in it.
        let mut drawn = None;
        let mut drawn_control_height = None;
        // Whether the diff owns the keyboard, learned inside the scroll area --
        // which is the only place that knows -- and painted after it.
        let mut focused = false;
        let mut offset = self.navigation.diff_offset;
        let mut scrolled_sideways = self.navigation.diff_sideways;
        // The difference that the counter names.
        let mut hunk_cursor = self.navigation.hunk_cursor;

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
            // one, so "1 of 1" stood alone over a diff with 900 differences in it.
            let changes = self.shown_diff().map_or(0, |c| c.changes);
            let joined = (changes > hunk_count).then(|| joined_changes_note(changes, hunk_count));
            let unwalkable = match &joined {
                Some(_) => format!(
                    "With this much text around them, these {changes} differences are one block. \
                     To step through them, choose {} under Show in Settings.",
                    Context::Tight.label(),
                ),
                None => "Only one difference".to_owned(),
            };
            let mut close_find = false;
            let mut copy = false;
            let mut show_differences_only = false;
            let context = prepared.render_key.context;
            hunk_cursor = self.navigation.hunk_cursor;
            let options = self.effective_options();
            let ignoring = options.ignore.describe();
            let side_by_side = self.preferences.settings.side_by_side;
            let cut = self.shown_diff().map_or(0, |c| c.fit.cut);
            let cut = (cut > 0).then(|| cut_lines_note(cut, side_by_side, self.preferences.settings.wrap));
            let (previous_label, next_label, unit) = if joined.is_some() {
                ("Previous block", "Next block", "Block")
            } else {
                ("Previous difference", "Next difference", "Difference")
            };
            const COPY: &str = "Copy diff";
            const ONE_COLUMN: &str = "Show in one column";
            const SHOW_DIFFERENCES_ONLY: &str = "Show differences only";
            let small_width = |text: &str| ui::text_width(ui, ui::small(text));
            let digits = hunk_count.to_string().len();
            let count_width = ('0'..='9')
                .map(|digit| digit.to_string().repeat(digits))
                .map(|count| small_width(&format!("{count} of {count}")))
                .fold(0.0, f32::max);
            if has_room_for_navigation {
                egui::containers::Sides::new().shrink_left().height(ui::strip_height(ui)).show(
                    ui,
                    |ui| {
                        let row = Vec2::new(ui.available_width(), ui::strip_height(ui));
                        egui::ScrollArea::horizontal()
                            .id_salt("diff-navigation")
                            .auto_shrink([false, true])
                            .show(&mut ui::lane(ui, row), |ui| {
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
                                        let previous = ui::disabled_reason(
                                            ui::ghost_enabled(ui, previous_label, walkable),
                                            &unwalkable,
                                        );
                                        if previous.gained_focus() {
                                            previous.scroll_to_me(Some(Align::Center));
                                        }
                                        if previous.clicked() {
                                            move_hunk = -1;
                                        }
                                        // As wide as its widest text, or Next would
                                        // move away under the pointer that walks along.
                                        let count = ui.add_sized(
                                            [count_width, ui.spacing().interact_size.y],
                                            egui::Label::new(
                                                ui::small(format!(
                                                    "{} of {}",
                                                    hunk_cursor.min(hunk_count - 1) + 1,
                                                    hunk_count
                                                ))
                                                .color(t.text_muted),
                                            )
                                            .extend(),
                                        );
                                        let current = hunk_cursor.min(hunk_count - 1);
                                        let position = self.renders.cache.get(&self.shown)
                                            .and_then(|cached| cached.hunks.get(current))
                                            .map(|(hunk, _)| location(hunk))
                                            .unwrap_or_default();
                                        ui.ctx().accesskit_node_builder(count.id, |node| {
                                            node.set_role(egui::accesskit::Role::Status);
                                            node.set_live(egui::accesskit::Live::Polite);
                                            node.set_label(format!("{unit} {} of {}: {}", current + 1, hunk_count, position));
                                        });
                                        let next = ui::disabled_reason(
                                            ui::ghost_enabled(ui, next_label, walkable),
                                            &unwalkable,
                                        );
                                        if next.gained_focus() {
                                            next.scroll_to_me(Some(Align::Center));
                                        }
                                        if next.clicked() {
                                            move_hunk = 1;
                                        }
                                        if let Some(note) = &joined {
                                            ui.label(ui::small(note).color(t.text_muted)).on_hover_text(
                                                "Previous and Next step through the blocks. Differences \
                                                 close to each other share one.",
                                            );
                                            if !self.merging() {
                                                let tight = ui::ghost(ui, SHOW_DIFFERENCES_ONLY)
                                                    .on_hover_text(
                                                        "Switch Show to Differences only so Previous and Next \
                                                         stop at every difference.",
                                                    );
                                                if tight.gained_focus() {
                                                    tight.scroll_to_me(Some(Align::Center));
                                                }
                                                show_differences_only = tight.clicked();
                                            }
                                        }
                                    }
                                    if let Some((note, advice)) = &cut {
                                        ui.label(ui::small(note).color(t.warning)).on_hover_text(*advice);
                                        if side_by_side {
                                            let button = ui::ghost(ui, ONE_COLUMN).on_hover_text(*advice);
                                            if button.gained_focus() {
                                                button.scroll_to_me(Some(Align::Center));
                                            }
                                            one_column = button.clicked();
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
                    if ui::disabled_reason(
                        ui::ghost_enabled(ui, COPY, fresh)
                            .on_hover_text("Copy the unified diff with panel names and signed lines."),
                        "The diff is out of date. Choose Compare first.",
                    )
                        .clicked()
                    {
                        copy = true;
                    }
                    if let Some(remaining) = copied_remaining {
                        ui::status(ui, "Diff copied", t.success);
                        ctx.request_repaint_after(remaining);
                    }
                    },
                );
            }
            if copy {
                copy_from_nav = true;
            }
            let top = ui.cursor().top();
            if self.show_find {
                let can_expand = !self.merging() && self.preferences.settings.context != Context::Whole;
                let building = self.merging().then_some(self.reference);
                let mut search_whole = false;
                let mut search_result = false;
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
                    let field = egui::TextEdit::singleline(&mut self.find_query)
                        .id(find_id)
                        .desired_width(180.0)
                        .hint_text("Search rendered text");
                    let response = ui::text_line(ui, true, field);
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
                    if self.find_matches.as_ref().is_none_or(|matches| matches.query != self.find_query)
                        && let Some(diff) = self.renders.cache.get(&self.shown)
                    {
                        self.find_matches = Some(Matches::of(&self.find_query, prepared, diff, &diff.options));
                    }
                    let places = self.find_matches.as_ref().map_or(&[][..], |matches| &matches.places);
                    let walkable_matches = places.len() > 1;
                    let unwalkable_match = if self.find_query.is_empty() {
                        "Type to search first"
                    } else if places.is_empty() {
                        "No matches"
                    } else {
                        "Only one match"
                    };
                    if ui::disabled_reason(ui::ghost_enabled(ui, "Previous", walkable_matches), unwalkable_match).clicked() {
                        move_find = -1;
                    }
                    if ui::disabled_reason(ui::ghost_enabled(ui, "Next", walkable_matches), unwalkable_match).clicked() {
                        move_find = 1;
                    }
                    self.navigation.find_cursor = self.navigation.find_cursor.min(places.len().saturating_sub(1));
                    if self.navigation.find_jump {
                        if !places.is_empty() {
                            self.navigation.find_cursor = 0;
                            find_rows = Some(places[0].rows.clone());
                            self.navigation.find_jump = false;
                        } else if fresh {
                            self.navigation.find_jump = false;
                        }
                    } else if move_find != 0 && !places.is_empty() {
                        self.navigation.find_cursor = moved_cursor(self.navigation.find_cursor, places.len(), move_find);
                        find_rows = Some(places[self.navigation.find_cursor].rows.clone());
                    }
                    let place = places.get(self.navigation.find_cursor);
                    let cut_off = place.is_some_and(|place| place.cut_off);
                    let scope = match context {
                        Context::Tight => "differences only",
                        Context::Normal => "shown context",
                        Context::Whole => "whole file",
                    };
                    let status_text = if self.find_query.is_empty() {
                        format!("Type to search · {scope}")
                    } else if places.is_empty() {
                        format!("No matches in {scope}")
                    } else {
                        let note = if cut_off { ", in a cut-off line" } else { "" };
                        format!("{} of {}{note} · {scope}", self.navigation.find_cursor + 1, places.len())
                    };
                    let status = ui::status(ui, &status_text, t.text_muted);
                    if cut_off {
                        status.on_hover_text(
                            "A long line of this difference is not drawn to its end, and the text is in the rest \
                             of it. Copy diff has all of it.",
                        );
                    }
                    if !self.find_query.is_empty() && places.is_empty()
                        && context != Context::Whole && can_expand
                    {
                        search_whole = ui::ghost(ui, "Search whole file").clicked();
                    }
                    // The diff of a result has changed lines only, and the rest is in the result.
                    if let Some(result) = building && !self.find_query.is_empty() && places.is_empty()
                        && self.find_matches.as_mut().is_some_and(|matches| matches.are_in(&self.panels[result]))
                    {
                        search_result = ui::ghost(ui, "Find in the result")
                            .on_hover_text("Go to the next place in the result that has this text.").clicked();
                    }
                    if ui::icon(ui, "×", "Close find", None)
                        .on_hover_text("Close find")
                        .clicked()
                    {
                        close_find = true;
                    }
                });
                if search_result {
                    self.find_in_result(ctx);
                }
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
            if one_column {
                self.flip_view(|settings| &mut settings.side_by_side);
            }
            if show_differences_only {
                self.preferences.settings.context = Context::Tight;
                self.touch();
                self.renders.requested = true;
            }
            if std::mem::take(&mut self.navigation.reveal_hunk)
                && let Some(&(top, _)) = self.hunk_boxes.get(self.navigation.hunk_cursor)
            {
                if context == Context::Tight {
                    reveal = Some((top, gap + line_height));
                } else {
                    // It starts with the unchanged lines around it.
                    self.navigation.restore_offset = Some(top);
                }
            }
            // Arithmetic, like every other position in the diff: a find lands on a
            // row whether or not it has ever been shaped. A match outside every
            // hunk merge mode draws has nowhere to scroll to.
            if let Some(rows) = find_rows
                && let Some(top) = self.prepared.as_ref().and_then(|prepared| prepared.layout.row_top(rows.start))
            {
                reveal = Some((top, rows.len() as f32 * line_height));
                found = self.find_matches.as_ref().zip(self.prepared.as_ref())
                    .and_then(|(matches, prepared)| matches.x_range(ctx, self.navigation.find_cursor, &prepared.layout));
                // What the keyboard takes is what was found.
                if let Some(n) = self.shown_diff().and_then(|diff| diff.hunks.iter().position(|(_, hunk)| hunk.contains(&rows.start))) {
                    self.navigation.hunk_cursor = n;
                }
            }
            if close_find {
                self.show_find = false;
                ctx.memory_mut(|memory| memory.request_focus(render::diff_region_id()));
                ctx.request_repaint();
            }
            above_diff += ui.cursor().top() - top;
            ui.add_space(BEFORE_DIFF);
        }
        if copy_from_nav && let Some(text) = self.clipboard_diff() {
            match self.copy_to_clipboard(ctx, text) {
                Ok(()) => {
                    self.diff_flash = Some(Instant::now());
                    ctx.request_repaint();
                }
                Err(error) => {
                    self.messages.report(
                        About::Paste,
                        Tone::Error,
                        format!("Could not copy the diff to the clipboard: {error}"),
                        None,
                    );
                }
            }
        }
        // The other parts were given their height for what stood here the last time. If it is
        // something else now, restore any one-shot navigation state and draw the frame again
        // with the updated height so nothing is consumed on the discarded pass.
        if (above_diff - self.above_diff).abs() >= 1.0 && ctx.current_pass_index() == 0 {
            self.above_diff = above_diff;
            (
                self.navigation.wanted,
                self.navigation.moving_on,
                self.navigation.pending_find_move,
                self.navigation.find_jump,
                self.navigation.reveal_hunk,
                self.navigation.restore_offset,
                self.navigation.hunk_cursor,
                self.navigation.find_cursor,
            ) = nav_snapshot;
            ctx.request_discard("what stands above the diff has changed");
            ctx.request_repaint();
            return;
        }
        self.above_diff = above_diff;

        // How much of the diff is in view, with a scrollbar below it.
        let view = ui.available_height() - card.total_margin().sum().y - ui.spacing().scroll.allocated_width();
        let mut restore = self.navigation.restore_offset.take();
        if let Some((top, needed)) = reveal {
            // With some rows above it. The first row in view is dimmed, and what comes before
            // helps to see where this is.
            restore = Some(top - ((view - needed) / 2.0).clamp(0.0, 3.0 * line_height));
        }
        // egui goes past the end first, and back only when something else is drawn.
        let end = self.prepared.as_ref().map_or(0.0, |prepared| prepared.layout.height() - view);
        let restore = restore.map(|offset| offset.min(end).max(0.0));
        let match_rows = self.find_matches.as_ref().filter(|_| self.show_find)
            .and_then(|matches| matches.places.get(self.navigation.find_cursor))
            .filter(|place| !place.cut_off).map(|place| place.rows.clone());
        let failure = self.renders.failure(&self.current_key()).map(str::to_owned);
        let mut copy_empty = false;
        card
            .show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                match self.shown_diff() {
                    Some(c) if !c.is_blank() => {
                        let stale = !self.is_fresh();
                        let Some(prepared) = self.prepared.as_ref() else {
                            return;
                        };
                        let mut area = egui::ScrollArea::both()
                            // Salted per panel: one shared offset means switching
                            // candidate keeps a pixel position into a different
                            // document.
                            .id_salt((self.panels[self.reference].id(), self.panels[self.shown].id()))
                            // As low as the card is. By default it takes 64 points, and in a
                            // small window its scrollbar would be out of sight.
                            .min_scrolled_height(0.0)
                            .auto_shrink([false, false]);
                        if let Some(y) = restore {
                            area = area.vertical_scroll_offset(y);
                        }
                        if let Some(place) = found {
                            let view = ui.available_width() - ui.spacing().scroll.allocated_width();
                            area = area.horizontal_scroll_offset(sideways(place, self.navigation.diff_sideways, view, 3.0 * glyph));
                        }
                        let mut shown = egui::Rangef::NOTHING;
                        let out = area.show_viewport(ui, |ui, viewport| {
                            shown = viewport.y_range();
                            // delta's colours are reproduced exactly; the only
                            // thing that may be tinted is the selection over
                            // them, whose default washes out on a diff ground.
                            // Keep selected text legible against `diff_selection`.
                            ui.visuals_mut().selection.bg_fill = t.diff_selection;
                            ui.visuals_mut().selection.stroke.color = t.text_primary;
                            // ScrollArea salts its scroll state, but its child Ui also needs
                            // a document-specific scope for selection and Take button IDs.
                            ui.push_id((c.key.baseline, c.key.candidate), |ui| {
                                // Establish the accessible parent before the chunks and
                                // visible Take buttons. Page keys target this scroll area.
                                let region = render::diff_region(ui);
                                if claim_keyboard {
                                    region.request_focus();
                                }
                                focused = region.has_focus();
                                // A plain diff has no control rows, so this is
                                // never called for one.
                                prepared.layout.show_viewport(ui, viewport, glyph, |ui, n| {
                                    let Some((hunk, _)) = c.hunks.get(n) else {
                                        return;
                                    };
                                    let taking = c.effects.as_ref().and_then(|effects| effects.takes.get(n));
                                    let (control, button, clicked) = self.hunk_control(
                                        ui,
                                        &t,
                                        hunk,
                                        taking,
                                        !stale,
                                        n == self.navigation.hunk_cursor,
                                    );
                                    if let Some(clicked) = clicked {
                                        click = Some((n, clicked));
                                    }
                                    // The button goes with its difference, and then Tab would
                                    // start again at the top of the window.
                                    if button.clicked() && button.has_focus() {
                                        ui.memory_mut(|memory| memory.request_focus(render::diff_region_id()));
                                    }
                                    if self.navigation.enters && !stale && n == self.navigation.hunk_cursor {
                                        button.request_focus();
                                    }
                                    if button.has_focus() {
                                        on_button = Some(n);
                                    }
                                    drawn_control_height = Some(control.height());
                                });
                            });
                        });
                        offset = out.state.offset.y;
                        scrolled_sideways = out.state.offset.x;
                        if restore.is_some_and(|wanted| wanted != offset) {
                            // Without a scrollbar below it the diff ends a little earlier.
                            ctx.request_repaint();
                        }
                        drawn = Some((out.inner_rect, shown));
                        render::scroll_edges(
                            ui,
                            &t,
                            out.inner_rect,
                            out.state.offset.x,
                            out.content_size.x,
                        );
                        // After the closure, so the ring is not buried under the
                        // erase fills the chunks paint.
                        if let Some(rows) = match_rows
                            && let Some(top) = prepared.layout.row_top(rows.start)
                        {
                            let top = out.inner_rect.top() + top - shown.min;
                            let rows = egui::Rangef::new(top, top + rows.len() as f32 * line_height);
                            ui.painter().with_clip_rect(out.inner_rect).rect_stroke(
                                egui::Rect::from_x_y_ranges(out.inner_rect.x_range(), rows),
                                0.0,
                                Stroke::new(1.0, t.accent),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if focused {
                            render::focus_ring(ui, out.inner_rect);
                        }
                        if stale {
                            self.stale_pill(ui, &t);
                        }
                    }
                    _ if failure.is_some() && self.pair_not_text().is_none() => {
                        self.failed_comparison(ui, ctx, &t, failure.as_deref().unwrap_or_default());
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
                            if let Some(remaining) = copied_remaining {
                                ui::status(ui, "Diff copied", t.success);
                                ctx.request_repaint_after(remaining);
                            }
                        });
                    }
                    Some(_) => {
                        self.stale_empty_diff(ui, &t);
                        self.stale_pill(ui, &t);
                    }
                    None => self.nothing_yet(ui, ctx, &t),
                }
                self.note_pill(ui, ctx, &t);
            });
        if copy_empty && let Some(patch) = self.clipboard_diff() {
            match self.copy_to_clipboard(ctx, patch) {
                Ok(()) => {
                    self.diff_flash = Some(Instant::now());
                    ctx.request_repaint();
                }
                Err(error) => {
                    self.messages.report(
                        About::Paste,
                        Tone::Error,
                        format!("Could not copy the diff to the clipboard: {error}"),
                        None,
                    );
                }
            }
        }

        self.navigation.diff_offset = offset;
        self.navigation.diff_sideways = scrolled_sideways;
        if let Some((rect, shown)) = drawn {
            self.navigation.drawn(
                shown.min..shown.max,
                &self.hunk_boxes,
                gap,
                line_height,
                restore.is_some(),
            );
            self.navigation.keyboard_is_on(on_button);
            self.mark_current_difference(ui, &t, rect, shown);
            if self.navigation.hunk_cursor != hunk_cursor || self.navigation.reveal_hunk {
                ctx.request_repaint();
            }
        } else {
            self.navigation.not_drawn();
        }
        // Measured, not predicted: the control row is a button and a label in
        // whatever font and spacing the theme has, and every hunk below is
        // placed by multiplying it. Snap to physical pixels and re-prepare on
        // any drift above 0.01 pt so cumulative drift across hundreds of hunks
        // never builds up.
        if let Some(height) = drawn_control_height {
            let height = render::row_height(height, ctx.pixels_per_point());
            if self
                .hunk_control_height
                .is_none_or(|known| (known - height).abs() > 0.01)
            {
                self.hunk_control_height = Some(height);
                if (height - control_height).abs() > 0.01 {
                    ctx.request_repaint();
                }
            }
        }
        match click {
            Some((n, HunkClick::Take)) => self.take_hunk(n, ctx),
            Some((n, HunkClick::Location)) => {
                self.go_to_difference(n);
                // It is where the pointer is already, unless its lines are below the view.
                self.navigation.reveal_hunk = !self.navigation.in_view.contains(&n);
            }
            None => {}
        }
    }

    /// Whether the diff takes the keyboard in this frame, after a result was started.
    fn claims_keyboard(&mut self, ctx: &egui::Context) -> bool {
        let drawn = self.shown_diff().is_some_and(|cached| !cached.is_blank());
        match (self.focus_diff, ctx.memory(|memory| memory.focused())) {
            (FocusDiff::No, _) => return false,
            (FocusDiff::Requested, Some(left)) => ctx.memory_mut(|memory| memory.surrender_focus(left)),
            (FocusDiff::Waiting, Some(_)) => {
                self.focus_diff = FocusDiff::No;
                return false;
            }
            (FocusDiff::Requested | FocusDiff::Waiting, None) => {}
        }
        self.focus_diff = if drawn || self.is_fresh() { FocusDiff::No } else { FocusDiff::Waiting };
        drawn
    }

    /// A bar beside the current difference, in the margin of the card, where it covers none
    /// of delta's colours. `rect` is where the diff is drawn, and `shown` the part of it there.
    fn mark_current_difference(&self, ui: &egui::Ui, t: &Tokens, rect: egui::Rect, shown: egui::Rangef) {
        const BAR: egui::Rangef = egui::Rangef { min: -8.0, max: -5.0 };
        // The only difference needs no mark, unless there is a button to take it.
        if self.hunk_boxes.len() < 2 && !self.merging() {
            return;
        }
        let Some(&(top, height)) = self.hunk_boxes.get(self.navigation.hunk_cursor) else { return };
        let rows = egui::Rangef::new(top, top + height).intersection(shown);
        if rows.span() > 0.0 {
            let place = |rows: egui::Rangef, by: f32| egui::Rangef::new(rows.min + by, rows.max + by);
            let bar = egui::Rect::from_x_y_ranges(place(BAR, rect.left()), place(rows, rect.top() - shown.min));
            ui.painter().rect_filled(bar, 1.5, t.accent);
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
        taking: Option<&Taking>,
        live: bool,
        is_current: bool,
    ) -> (egui::Rect, egui::Response, Option<HunkClick>) {
        let mut clicked = None;
        let offer = self.offer(taking);
        // The shortcut only takes own changes (never Restore, Contested, or Mixed).
        let shortcut_applies = taking.is_none_or(|t| t.effect == Effect::OwnChange);
        let rule_width = ui.available_width();
        let control = Frame::new()
            .inner_margin(Margin::symmetric(0, 4))
            .show(ui, |ui| {
                ui.set_min_width(rule_width);
                ui.horizontal(|ui| {
                    let label = ui::small(&offer.label);
                    let mut button = egui::Button::new(if offer.restores { label.color(t.text_secondary) } else { label })
                        .corner_radius(radius::CHIP)
                        .min_size(Vec2::new(0.0, 22.0));
                    if is_current && shortcut_applies && live {
                        button = button.shortcut_text(ui::small(keys::take_label()).color(t.text_muted));
                    }
                    let add = |ui: &mut egui::Ui| render::take_button(ui, button, live);
                    let response = if offer.restores {
                        // Nothing is gained by it, so it does not look like the next thing to do.
                        let response = ui::quiet(ui, false, add);
                        ui::focus_ring(ui, &response, radius::CHIP);
                        response
                    } else {
                        ui::ringed(ui, radius::CHIP, add)
                    };
                    let shortcut = if shortcut_applies {
                        format!("  {}", keys::take_label())
                    } else {
                        String::new()
                    };
                    let (reference, shown) = self.pair();
                    let disabled_reason = if self.panels[reference].disk_stale.is_some()
                        || self.panels[shown].disk_stale.is_some()
                    {
                        "A file could not be read again — reload or compare first."
                    } else if self.renders.failure(&self.current_key()).is_some() {
                        "Comparison failed — choose Compare to retry."
                    } else if self.renders.in_flight().is_some() || self.auto_renders() {
                        "Re-reading the panels — this list is a moment out of date."
                    } else {
                        "The diff is out of date. Choose Compare first."
                    };
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.set_label(format!("{} at {} — {}", offer.label, location(hunk), self.panel_label(self.shown)));
                        node.set_description(if live { offer.details.as_str() } else { disabled_reason });
                    });
                    let response = response
                        .on_hover_text(offer.details.clone() + &shortcut)
                        .on_disabled_hover_text(disabled_reason);
                    if response.clicked() {
                        clicked = Some(HunkClick::Take);
                    }
                    if let Some(note) = &offer.note {
                        // Not selectable, or it would be copied with the lines around it.
                        ui.add(egui::Label::new(ui::small(note).color(t.warning)).selectable(false));
                    }
                    let place = render::hunk_location(ui, ui::small(location(hunk)).color(t.text_muted))
                        .on_hover_text(format!("Click to go there in both texts.  {}", header_text(hunk)));
                    if place.clicked() {
                        clicked = Some(HunkClick::Location);
                    }
                    response
                }).inner
            });
        let rect = control.response.rect;
        ui.painter().hline(
            rect.x_range(),
            rect.top(),
            Stroke::new(1.0, t.border_subtle),
        );
        (rect, control.inner, clicked)
    }

    /// What a take button says. Without knowing what a take does, only whose lines
    /// it brings.
    fn offer(&self, taking: Option<&Taking>) -> Offer {
        let (shown, result) = (title(self.shown), self.panel_label(self.reference));
        let version = format!("Use {shown}'s version");
        let replace = format!("Replace these lines of {result} with {}'s.", self.panel_label(self.shown));
        let Some(taking) = taking else {
            return Offer { label: version, restores: false, note: None, details: replace };
        };
        let side = |branch: Branch| self.side_panel(branch).map(title);
        let (label, note, mut details) = match taking.effect {
            Effect::OwnChange => (version, None, replace),
            Effect::Contested => match taking.replaces.and_then(side).filter(|other| *other != shown) {
                Some(other) => (
                    version,
                    Some(format!("replaces the change from {other}")),
                    format!("{replace} The change from {other} is there now, and will be gone."),
                ),
                None => (
                    version,
                    Some("replaces what the result has".to_owned()),
                    format!("{replace} The result has another change there, which will be gone."),
                ),
            },
            Effect::Mixed => (
                version,
                Some("also restores original text".to_owned()),
                format!("{replace} {shown} changed only a part of them. For the rest it has the original text, so \
                         what the result has there now will be gone."),
            ),
            Effect::RestoresOriginal => (
                format!("Restore {}", self.original_name()),
                None,
                format!("{shown} did not change these lines. Taking them removes the change that the result has there."),
            ),
        };
        let others: Vec<String> = [Branch::Ours, Branch::Theirs].into_iter().filter(|_| taking.disputed)
            .filter_map(side).filter(|other| *other != shown).map(String::from).collect();
        if !others.is_empty() {
            details += &format!(" {} changed these lines too.", others.join(" and "));
        }
        Offer { label, restores: taking.effect == Effect::RestoresOriginal, note, details }
    }

    /// The text that a result is measured against, in the words of a button.
    pub(super) fn original_name(&self) -> String {
        self.original_panel().map_or("the original text".to_owned(), |i| format!("{}'s text", title(i)))
    }

    pub(super) fn stale_pill(&self, ui: &mut egui::Ui, t: &Tokens) {
        let (reference, shown) = self.pair();
        let unreadable = self.panels[reference].disk_stale.is_some() || self.panels[shown].disk_stale.is_some();
        let failed = self.renders.failure(&self.current_key()).is_some();
        // Unless it was closed, a message above the diff says why and has a
        // button. Then this only marks the diff, and hides less of it.
        let explained = self.messages.listed().iter()
            .any(|message| matches!(message.about, About::File(_) | About::Comparison));
        let text = if (unreadable || failed) && explained {
            "Out of date".to_string()
        } else if unreadable {
            format!("Reload failed — {} to retry", keys::compare_label())
        } else if failed {
            format!("Render failed — {} to retry", keys::compare_label())
        } else if self.renders.in_flight().is_some() {
            "Re-rendering…".to_string()
        } else if self.auto_renders() {
            "Out of date".to_string()
        } else {
            format!("Out of date — {} to re-render", keys::compare_label())
        };
        ui::pill(ui, t, "stale", egui::Align2::RIGHT_TOP, &text);
    }

    /// A line at the lower end of the diff: where dragged files will go if the
    /// pointer cannot tell, or why the last shortcut did nothing.
    fn note_pill(&self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens) {
        let note = if let Some(Drag { caption, .. }) = self.drag(ctx) {
            caption
        } else if let Some((why, since)) = &self.key_note
            && let rest = FLASH.as_secs_f64() - (self.now - since)
            && rest > 0.0
        {
            ctx.request_repaint_after(Duration::from_secs_f64(rest));
            Some(why.clone())
        } else {
            None
        };
        let Some(note) = note else { return };
        // At the bottom, because the top right corner says when the diff is out of date.
        if let Some(label) = ui::pill(ui, t, "note", egui::Align2::CENTER_BOTTOM, &note) {
            ui::announce(&label, &note, Tone::Info);
        } else {
            ui::announce_hidden(ui, "note-fallback", &note, Tone::Info);
        }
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
        let qualifier = match self.effective_options().ignore.describe() {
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
        // Unlike a changed panel, a file that cannot be read again leaves the
        // comparison true of everything that is on screen.
        let body = if self.renders.current(&self.current_key()).is_some() {
            "The panels hold the same text, but a file could not be read again and may have changed."
        } else {
            "The panels changed after the last comparison."
        };
        ui::empty_state(ui, t, "Comparison out of date", body, &[]);
    }

    fn failed_comparison(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens, reason: &str) {
        let retry = ("Try again", keys::compare_label());
        if ui::failed_state(ui, t, "Could not draw this comparison", reason, retry) {
            self.apply_remedy(Remedy::TryAgain, ctx);
        }
    }

    /// One panel of the pair is filled, and `other` is the one to fill now.
    fn ask_for_the_other_version(&mut self, ui: &mut egui::Ui, t: &Tokens, other: usize) {
        // The shortcut only where it would fill the same panel.
        let next = self.panels.iter().position(Panel::is_empty);
        let shortcut = if next == Some(other) { keys::paste_panel_label() } else { "" };
        let body = format!("Panel {} is still empty.", title(other));
        match ui::next_step(ui, t, "Add the other version", &body, &[("Paste", shortcut), ("Open…", "")]) {
            Some(0) => {
                if let Some(text) = self.text_to_paste(desktop::clipboard_text()) {
                    self.fill_panel(other, text);
                }
            }
            Some(_) => self.choose_file_for_panel(other),
            None => {}
        }
    }

    pub(super) fn nothing_yet(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, t: &Tokens) {
        if self.mergetool_load_failed {
            let close = ("Close window", keys::close_label());
            if ui::failed_state(ui, t, "Git merge unavailable", messages::MERGE_UNAVAILABLE, close) {
                self.apply_remedy(Remedy::CloseWindow, ctx);
            }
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
        if self.compares() {
            if self.renders.in_flight().is_some() || self.auto_renders() {
                ui::empty_state(ui, t, "Comparing…", "Preparing the differences between these panels.", &[]);
            } else {
                let body = "Automatic comparison is paused for large inputs. Choose Compare to see the differences.";
                ui::empty_state(ui, t, "Ready to compare", body, &[(keys::compare_label(), "compare")]);
            }
            return;
        }
        let (a, b) = self.pair();
        if let Some(other) = match (self.panels[a].is_empty(), self.panels[b].is_empty()) {
            (true, false) => Some(a),
            (false, true) => Some(b),
            _ => None,
        } {
            self.ask_for_the_other_version(ui, t, other);
            return;
        }
        let open_help = ui::getting_started(
            ui,
            t,
            "Nothing to compare yet",
            // Where "drop a file onto a panel" now lives. It was a row in the
            // list below, keyed on the word `paste` -- set in the chord style,
            // so a verb was drawn as a key you could press.
            if desktop::takes_drops() {
                "Put text in two panels, or drop a file onto one, and delgui will diff \
                 them with the real delta binary."
            } else {
                "Put text in two panels, or open a file from a panel's ⋯ menu, and delgui \
                 will diff them with the real delta binary."
            },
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
