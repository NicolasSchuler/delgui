//! Turning parsed delta output into something egui can draw.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use delgui_core::ansi::{self, Color, Line, Style};
use egui::text::{LayoutJob, TextFormat};
use egui::{
    epaint, Color32, Context, Event, EventFilter, FontId, Galley, Id, Key, Modifiers,
    Rect, Response, Sense, Stroke, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType,
};

use crate::grid::{self, Cells, Mark, MarkKind};
use crate::theme::Tokens;

/// Resolve delta's colours against a palette.
///
/// Indices 0-15 are the terminal's own theme colours, which delta uses for
/// structural elements (file headers, hunk rules, line numbers). A terminal
/// takes these from the user's colour scheme; we have to supply them, so they
/// come from the app's theme -- which is also why index 4 is the chrome accent:
/// it is the only one delta reaches for by default.
#[derive(Clone)]
pub struct Palette {
    pub ansi16: [Color32; 16],
    pub foreground: Color32,
    pub background: Color32,
}

impl Palette {
    /// The two are built together on purpose. `background` is not a colour of
    /// its own: it is *whatever the diff is drawn on*, and it is used to
    /// resolve reverse-video spans. Typing it independently is how it drifted
    /// one grey step away from the surface it was supposed to match.
    pub fn from_tokens(t: &Tokens) -> Self {
        Self {
            ansi16: t.ansi16,
            foreground: t.text_primary,
            background: t.surface_sunken,
        }
    }

    fn resolve(&self, c: Color) -> Color32 {
        match c {
            Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
            Color::Indexed(i) => xterm256(i, &self.ansi16),
        }
    }
}

/// The standard xterm 256-colour cube, with the first 16 deferred to the theme.
fn xterm256(i: u8, ansi16: &[Color32; 16]) -> Color32 {
    match i {
        0..=15 => ansi16[i as usize],
        16..=231 => {
            let n = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Color32::from_rgb(level(n / 36), level((n / 6) % 6), level(n % 6))
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            Color32::from_rgb(v, v, v)
        }
    }
}

/// Large enough to keep widget overhead low, small enough that scrolling only
/// submits a few hundred rows to egui's painter and accessibility tree.
///
/// While AccessKit is active, each chunk gets a `Role::Label` node even when
/// scrolled out of view. Its per-row `Role::TextRun` children are built only
/// while the chunk is drawn. [`RENDERED_DIFF_LABEL`] names the enclosing region.
/// A widget-info label on a `Role::Label` node becomes the node's *value*
/// (`response.rs:962-968`), so each chunk needs its own text there.
///
/// And it is the unit of shaping: a chunk is shaped whole or not at all, so
/// scrolling into one costs its 192 rows once (~4 ms at 160 columns) and
/// nothing after.
const PREPARED_CHUNK_ROWS: usize = 192;
/// How far past each edge of the viewport, in viewport heights, a chunk is
/// still drawn -- and so shaped before it is scrolled to. A distance rather
/// than a number of chunks, because merge mode's chunks are one hunk each and
/// a hunk can be a single row.
const OVERSCAN_VIEWPORTS: f32 = 1.0;
/// How far past each edge, in viewport heights, a shaped chunk survives before
/// its galley is dropped. Wider than the overscan, so a chunk on the boundary is
/// not shaped and dropped again on alternating frames of a small scroll. It is
/// what bounds memory: at most the rows within nine viewports of the screen,
/// plus a chunk at either end, are ever shaped at once -- however long the diff
/// -- along with the chunks a selection's ends are in.
const RETAIN_VIEWPORTS: f32 = 4.0;
const RENDERED_DIFF_LABEL: &str = "Rendered diff";
/// Deliberately not [`RENDERED_DIFF_LABEL`]: the region and the keyboard target
/// are two nodes, and a test that asserts the diff is named exactly once cannot
/// tell them apart if they share a string.
const DIFF_SCROLL_LABEL: &str = "Diff scroll region";

/// Distinguishes one retained layout from the next without hashing or copying
/// its text. AccessKit updates are incremental, so a new layout must seed every
/// off-screen node once even though later frames can leave unchanged nodes out.
static NEXT_ACCESSIBILITY_REVISION: AtomicU64 = AtomicU64::new(1);

/// Whether a chunk is handed to egui's selection machinery this frame.
///
/// `Anchored` is not "selected": it is "egui must re-encounter this galley or
/// it will drop the selection or truncate the copy". See [`SelectionEnds`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mount {
    Culled,
    Anchored,
}

#[derive(Clone, Copy)]
struct ChunkFrame {
    mount: Mount,
    publish_accessibility: bool,
}

/// Which chunks hold the ends of a label selection.
///
/// egui knows exactly this (`WidgetTextCursor::widget_id`) but keeps it private
/// -- `states`, `CurrentSelection` and `WidgetTextCursor` are all private
/// (`label_text_selection.rs:21,65,85`) -- and exposes only `has_selection()`,
/// which is true for a selection *anywhere in any viewport*, including the
/// collapsed one a single click on any ordinary label leaves behind (`on_label`
/// stores a `CCursorRange::one` on a plain press, `:590-628`). Gating culling on
/// that flag therefore turns culling off for the whole diff whenever the user
/// clicks the "ignoring" note or a flash pill.
///
/// So we mirror the one signal that actually assigns an end to a widget: a
/// pointer press or drag over it (`cursor_for`, `:369-376`). Only the two
/// endpoints have to be re-encountered each frame -- `on_end_pass` takes the
/// selection away unless both `has_reached_primary` and `has_reached_secondary`
/// were set (`:222-227`), and the `is_in_middle` test at `:502` is
/// `has_reached_primary != has_reached_secondary`, which works with gaps.
///
/// `None` is meaningful: that end lives in a widget outside the diff, which is
/// drawn unconditionally and so is always "reached" without help from us.
///
/// A control row counts as inside. Its location label is selectable, and a row
/// that is culled once it scrolls away would drop a selection that ends in it,
/// so a press there records the row's [`control_id`] the way a press on a
/// chunk records its [`chunk_id`].
///
/// Two paths could in principle disagree with egui, and both were read and do
/// not apply: keyboard selection stays inside the galley that already holds
/// primary (`:571-574`, `:688`), and the upward/downward drag-extension
/// branches (`:377-403`) only fire for widgets that are on screen and therefore
/// drawn anyway. Re-check both on an egui bump; the symptom of a disagreement
/// is a silently dropped selection, never a wrong render.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct SelectionEnds {
    anchor: Option<Id>,
    focus: Option<Id>,
}

impl SelectionEnds {
    fn holds(&self, id: Id) -> bool {
        self.anchor == Some(id) || self.focus == Some(id)
    }
}

/// What one frame decided to register, draw and hand to the selection.
struct MountPlan {
    /// Chunks within the overscan of the viewport.
    visible: Range<usize>,
    /// Sections whose control row is within it.
    controls: Range<usize>,
    ends: SelectionEnds,
    /// On a copy frame, the stretch between the selection's ends, inclusive:
    /// everything egui has to re-encounter to put all of it on the clipboard.
    copy: Option<(Place, Place)>,
}

/// What the previous AccessKit pass mounted for one retained layout.
///
/// `drawn` is kept so a chunk that has just left the viewport is submitted one
/// last time without its per-row text-run children. After that its complete
/// label node remains in AccessKit unchanged until it comes back into view.
#[derive(Clone, Default)]
struct AccessibilityMount {
    revision: u64,
    frame: u64,
    pass: u64,
    paused: u64,
    drawn: Vec<usize>,
}

/// Counts passes where `ReaderTree` deliberately paused AccessKit so resuming
/// does not mistake the gap for an adapter reset and re-seed the whole diff.
#[derive(Clone, Copy, Default)]
struct PausedAccessKit {
    passes: u64,
    last_pass: Option<u64>,
}

fn paused_accesskit_key() -> Id {
    Id::new("delgui-accesskit-paused-passes")
}

/// Record that this pass deliberately paused AccessKit updates so the next
/// active pass keeps incremental updates instead of re-seeding every chunk.
pub fn note_accesskit_paused(ctx: &Context) {
    if ctx.viewport(|viewport| viewport.this_pass.accesskit_state.is_some()) {
        return;
    }
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| {
        let state = data.get_temp_mut_or_default::<PausedAccessKit>(paused_accesskit_key());
        if state.last_pass != Some(pass) {
            state.passes = state.passes.saturating_add(1);
            state.last_pass = Some(pass);
        }
    });
}

fn paused_accesskit_passes(ctx: &Context) -> u64 {
    ctx.data(|data| {
        data.get_temp::<PausedAccessKit>(paused_accesskit_key())
            .map_or(0, |state| state.passes)
    })
}

impl MountPlan {
    fn copies(&self, place: Place) -> bool {
        self.copy
            .is_some_and(|(first, last)| first <= place && place <= last)
    }

    fn mount(&self, section: usize, index: usize, id: Id) -> Mount {
        if self.ends.holds(id)
            || self.copies(Place {
                section,
                rows: true,
                chunk: index,
            })
        {
            Mount::Anchored
        } else {
            Mount::Culled
        }
    }

    /// Drawn means the galley is shaped and painted and the chunk is handed to
    /// egui's selection. AccessKit also needs the undrawn chunks registered.
    fn drawn(&self, section: usize, index: usize, id: Id) -> bool {
        self.visible.contains(&index) || self.mount(section, index, id) == Mount::Anchored
    }

    /// Whether section `index`'s control row is drawn. A culled one is not
    /// there at all, so one that holds a selection end, or lies between the
    /// ends of a selection being copied, is drawn wherever it is.
    fn control_drawn(&self, index: usize, ui: &Ui) -> bool {
        self.controls.contains(&index)
            || self.ends.holds(control_id(ui, index))
            || self.copies(Place {
                section: index,
                rows: false,
                chunk: 0,
            })
    }
}

/// Deterministic per-chunk ids, rather than the auto-ids `push_id`/`place` used
/// to hand out. They let the mount decision be made *before* the chunk is
/// placed, keep an AccessKit node's identity across a scroll instead of churning
/// the subtree, and let [`SelectionEnds`] be keyed by `Id`: a stale id from a
/// previous, longer layout simply matches nothing.
fn chunk_id(ui: &Ui, index: usize) -> Id {
    ui.id().with(("prepared-diff-chunk", index))
}

/// The same, for the `Ui` a section's control row is drawn in.
fn control_id(ui: &Ui, section: usize) -> Id {
    ui.id().with(("prepared-diff-control", section))
}

fn selection_key(ui: &Ui) -> Id {
    ui.id().with("prepared-diff-selection")
}

fn accessibility_key(ui: &Ui) -> Id {
    ui.unique_id().with("prepared-diff-accessibility")
}

/// The keyboard target for scrolling the diff and the parent of its chunks.
///
/// Call this once per frame from *inside* the scroll viewport closure, before
/// the layout is drawn. Three things depend on that placement:
///
/// - The AccessKit node for the enclosing `Ui` must exist before the first chunk
///   registers. `Context::accesskit_node_builder` parents a new node by walking
///   up to the first ancestor that *already has a node* (`context.rs:599-627`),
///   so a chunk that registers first attaches to the root window and this group
///   comes out empty.
/// - `Ui::scroll_with_delta` writes the per-pass `PassState::scroll_delta`
///   (`ui.rs:1490-1500`), which whichever `ScrollArea` ends first `mem::take`s
///   (`scroll_area.rs:1094-1102`). Outside the closure the delta would go to the
///   wrong scroll area, and `ui.clip_rect()` would be the card, not the
///   viewport, so the page size would be wrong too.
/// - The control rows merge mode draws name it as their accessibility parent,
///   which only takes if its node already exists.
///
/// It allocates no space: `Ui::interact` builds a `WidgetRect` and calls
/// `create_widget` without advancing the cursor (`ui.rs:906-933`), so the
/// layout's origin and `show_viewport`'s `set_min_size` are untouched.
pub fn diff_region(ui: &mut Ui) -> Response {
    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
        node.set_role(egui::accesskit::Role::Group);
        node.set_label(RENDERED_DIFF_LABEL);
    });

    // `focusable_noninteractive` is `Sense::FOCUSABLE` (`sense.rs:52`), so
    // `interactive()` is false and this steals no click, drag or hover from the
    // chunks underneath it -- but `is_focusable()` is true, and that is the
    // crux: `create_widget` calls `check_for_id_clash` when the sense is
    // interactive *or* focusable (`context.rs:1276-1279`), and that is the only
    // writer of `PassState::used_ids` (`context.rs:1163`). `Memory::end_pass`
    // drops focus for any focused id missing from `used_ids`
    // (`memory/mod.rs:632-637`), so registering here unconditionally -- rather
    // than on a chunk, which culling unmounts -- is what makes keyboard focus
    // survive scrolling past the row it started on.
    let response = ui.interact(
        ui.clip_rect(),
        diff_region_id(),
        Sense::focusable_noninteractive(),
    );
    response
        .widget_info(|| WidgetInfo::labeled(WidgetType::Other, ui.is_enabled(), DIFF_SCROLL_LABEL));
    // `WidgetType::Other` is the right egui event metadata for this custom
    // focus target, but egui maps it to AccessKit's `Role::Unknown`. Keep the
    // metadata and explicitly publish the semantic role screen readers need.
    // `show_viewport` makes this the parent of the virtualized chunk nodes after
    // they have registered, while retaining the stable enclosing region above.
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(crate::ui::scroll_region_role());
        node.set_label(DIFF_SCROLL_LABEL);
        node.set_bounds(egui::accesskit::Rect {
            x0: f64::from(response.rect.left()),
            y0: f64::from(response.rect.top()),
            x1: f64::from(response.rect.right()),
            y1: f64::from(response.rect.bottom()),
        });
    });

    if response.has_focus() {
        // Without the lock a bare arrow key hands focus to a neighbouring
        // widget instead of scrolling vertically or horizontally.
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                EventFilter {
                    vertical_arrows: true,
                    horizontal_arrows: true,
                    ..Default::default()
                },
            );
        });
        let page = ui.clip_rect().height().max(48.0) * 0.9;
        let delta = ui.input_mut(|input| {
            if input.consume_key(Modifiers::NONE, Key::PageDown) {
                Vec2::new(0.0, -page)
            } else if input.consume_key(Modifiers::NONE, Key::PageUp) {
                Vec2::new(0.0, page)
            } else if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                Vec2::new(0.0, -32.0)
            } else if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                Vec2::new(0.0, 32.0)
            } else if input.consume_key(Modifiers::NONE, Key::ArrowRight) {
                Vec2::new(-48.0, 0.0)
            } else if input.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                Vec2::new(48.0, 0.0)
            } else if input.consume_key(Modifiers::NONE, Key::End) {
                Vec2::new(0.0, -1.0e9)
            } else if input.consume_key(Modifiers::NONE, Key::Home) {
                Vec2::new(0.0, 1.0e9)
            } else {
                Vec2::ZERO
            }
        });
        // No `is_rect_visible` guard: the keyboard target is the viewport, and
        // a viewport is by definition visible.
        if delta != Vec2::ZERO {
            ui.scroll_with_delta(delta);
        }
    }
    response
}

/// A constant, deliberately not derived from `ui.id()`: the enclosing
/// `ScrollArea` is salted per shown panel, so a derived id would drop keyboard
/// focus every time the candidate changes.
pub fn diff_region_id() -> Id {
    Id::new("delgui-diff-keyboard")
}

/// Draw the Take button at the start of a hunk control row.
pub fn take_button(ui: &mut Ui, button: egui::Button<'_>, live: bool) -> Response {
    // egui registers a tab stop before it clips a button. Test the button's
    // expected rect against the clip rect rather than its single leading point,
    // so scrolling 1 px sideways does not strip Tab stops from a visible button,
    // while clipped overscan rows stay out of the Tab order and surrender focus.
    let clip = ui.clip_rect();
    let pos = ui.next_widget_position();
    let size_key = ui.id().with("take-button-size");
    let expected_size = ui
        .data(|data| data.get_temp::<Vec2>(size_key))
        .unwrap_or(ui.spacing().interact_size);
    let expected = Rect::from_min_size(pos, expected_size.max(Vec2::splat(1.0)));
    let reachable = expected.bottom() > clip.top()
        && expected.top() < clip.bottom()
        && expected.right() > clip.left()
        && expected.left() < clip.right();
    let button = if reachable {
        button
    } else {
        button.sense(Sense::click() - Sense::FOCUSABLE)
    };
    let response = ui.add_enabled(live, button);
    ui.data_mut(|data| data.insert_temp(size_key, response.rect.size()));
    if !clip.contains_rect(response.rect) {
        if response.gained_focus() {
            response.scroll_to_me(None);
        }
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.add_action(egui::accesskit::Action::ScrollIntoView);
        });
    }
    response
}

/// Keep a selectable hunk location available while its control row is mounted.
pub fn hunk_location(ui: &mut Ui, text: egui::RichText) -> Response {
    // Label::ui skips selection on clipped rows. The mount plan keeps both
    // ends of a selection and the range being copied alive even off screen.
    let (pos, galley, response) = egui::Label::new(text).selectable(true).layout_in_ui(ui);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, ui.is_enabled(), galley.text()));
    egui::text_selection::LabelSelectionState::label_text_selection(
        ui, &response, pos, galley, ui.visuals().text_color(), Stroke::NONE,
    );
    response
}

/// One ring around the whole viewport, painted by the caller *after* the scroll
/// area's closure so it is not buried under the erase fills the chunks draw.
pub fn focus_ring(ui: &Ui, rect: Rect) {
    ui.painter().rect_stroke(
        rect,
        0.0,
        ui.visuals().widgets.active.bg_stroke,
        egui::StrokeKind::Inside,
    );
}

/// How wide the "there is more this way" fade at a scroll edge is.
const EDGE_FADE: f32 = 18.0;
/// How many bands it is drawn in. epaint has no gradient shape, and eight steps
/// is where the banding stops being visible at this width.
const EDGE_BANDS: u32 = 8;

/// Mark a horizontal scroll edge the diff runs past.
///
/// The scrollbar says that there is more, but it says so at the bottom of the
/// diff. What is seen beside the text is a line of code sliced through the
/// middle of a glyph at the card's inner edge -- which reads as corruption, not
/// as more text. A fade says "continues" without costing a column.
pub fn scroll_edges(ui: &Ui, t: &Tokens, rect: Rect, offset: f32, content: f32) {
    let ground = t.surface_sunken;
    let painter = ui.painter().with_clip_rect(rect);
    let band = |x: f32, sign: f32| {
        for i in 0..EDGE_BANDS {
            let step = EDGE_FADE / EDGE_BANDS as f32;
            let near = x + sign * step * i as f32;
            // Opaque at the edge itself, clear by `EDGE_FADE` inwards.
            let alpha = 1.0 - (i as f32 / EDGE_BANDS as f32);
            painter.rect_filled(
                Rect::from_x_y_ranges(
                    if sign < 0.0 {
                        near - step..=near
                    } else {
                        near..=near + step
                    },
                    rect.y_range(),
                ),
                0.0,
                ground.gamma_multiply(alpha),
            );
        }
    };
    // A half-pixel of slack: `content_size` and the viewport agree exactly at
    // the ends, and a fade drawn over nothing is a smudge on a diff.
    if offset > 0.5 {
        band(rect.left(), 1.0);
    }
    if offset + rect.width() + 0.5 < content {
        band(rect.right(), -1.0);
    }
}

/// Where one chunk sits and which rows it draws, known before any of it is
/// shaped. One rendered line is one laid-out row -- delta does the wrapping,
/// and an unbounded wrap width stops egui redoing it -- and every row is
/// exactly `line_height` tall, so where anything in the diff is drawn is
/// arithmetic.
struct ChunkSlot {
    /// Section this chunk belongs to.
    section: usize,
    /// Rows of the body, as indices into [`PreparedLayout::rows`].
    rows: Range<usize>,
    /// Where the chunk is placed, in pixels from the top of the layout.
    top: f32,
    height: f32,
}

impl ChunkSlot {
    fn bottom(&self) -> f32 {
        self.top + self.height
    }
}

/// A run of rows drawn together beneath a control row [`PreparedLayout::gap`]
/// pixels tall. A plain diff is one section with no gap; merge mode makes one
/// per hunk, so that its take control sits directly above the rows it acts on.
struct Section {
    /// Where the control row starts. The rows start one gap below it.
    top: f32,
    /// Rows of the body, as indices into [`PreparedLayout::rows`].
    rows: Range<usize>,
    chunks: Range<usize>,
}

/// How [`prepare_layout`] divides the rows it is given.
pub enum Sections<'a> {
    /// Every row, as one block.
    Whole,
    /// Only these spans of rows, each below a control row `control_height`
    /// pixels tall which [`PreparedLayout::show_viewport`] asks
    /// the caller to fill. Rows outside every span are not drawn. The spans
    /// must be in order and must not overlap -- they are a diff's hunks.
    Hunks {
        spans: &'a [Range<usize>],
        control_height: f32,
    },
}

/// A place in the diff's drawing order: a section's control row comes before
/// the chunks of its rows. Ordered by section first so even an empty section's
/// control row stays distinct from the next section's.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Place {
    section: usize,
    rows: bool,
    chunk: usize,
}

/// The symbols delta appends and prepends when wrapping a long line side by side.
#[derive(Clone, Copy, Debug)]
pub struct WrapMarks<'a> {
    /// Symbol at the end of a wrapped row continuing left-aligned (`--wrap-left-symbol`).
    pub left_end: &'a str,
    /// Symbol at the end of a wrapped row continuing right-aligned (`--wrap-right-symbol`).
    pub right_end: &'a str,
    /// Prefix before a right-aligned continuation (`--wrap-right-prefix-symbol`).
    pub right_prefix: &'a str,
}

impl Default for WrapMarks<'static> {
    fn default() -> Self {
        Self {
            left_end: "↵",
            right_end: "↴",
            right_prefix: "…",
        }
    }
}

/// A match located inside a [`PreparedLayout`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundMatch {
    /// Rendered body rows spanned by the match (1 normally, more when wrapped).
    pub rows: Range<usize>,
    /// Byte span of the match within `rows.start`, used for horizontal scrolling.
    pub bytes: Range<usize>,
}

/// A diff whose geometry is known up front and whose text is shaped only where
/// it is looked at.
///
/// Shaping is the expensive part. Done for the whole diff before its first
/// frame, it cost the UI thread 0.87 s at 41,200 rows and 3.5 s at 163,000
/// (`docs/research.md` §21), and left ~34 KB of galley resident for every row
/// of a 160-column side-by-side diff -- 1.4 GB for a pair of 1 MB files. So
/// [`prepare_layout`] does only arithmetic, and each frame shapes the chunks it
/// draws -- the viewport and one viewport height either side of it -- and keeps
/// them for as long as they stay within [`RETAIN_VIEWPORTS`] of it.
///
/// It keeps no text of its own. The parsed rows are shared with the render
/// cache. Find and the AccessKit value of an undrawn chunk read the rows
/// directly. That is exact: a chunk's galley text is its rows'
/// span text joined by `'\n'`, because an `ESC[K` fill is paint, not
/// characters.
///
/// Cache this alongside the render/style key and draw it with
/// [`Self::show_viewport`]. Selection crosses chunk boundaries and includes
/// the visible text of OSC 8 spans.
pub struct PreparedLayout {
    lines: Arc<[Line]>,
    body: Range<usize>,
    chunks: Vec<ChunkSlot>,
    sections: Vec<Section>,
    /// The height of every control row: zero for a plain diff.
    gap: f32,
    columns: usize,
    font: FontId,
    palette: Palette,
    line_height: f32,
    height: f32,
    /// One slot per chunk, `Some` while that chunk is shaped: from the first
    /// time it is drawn until it is far from view (see [`RETAIN_VIEWPORTS`]).
    /// Behind a `RefCell` because shaping happens while drawing, and the drawing is done
    /// from a shared borrow: merge mode's control rows borrow the app the
    /// layout lives in.
    shaped: RefCell<Vec<Option<Arc<Galley>>>>,
    /// The widest chunk shaped so far. Rows can run past `columns` -- delta
    /// does not truncate a unified diff -- and how far is not known until the
    /// row is shaped, so the horizontal extent grows as wider rows come into
    /// view. It never shrinks when they are dropped again.
    widest: Cell<f32>,
    /// How many times a chunk has been shaped, for the tests that pin how few.
    shapes: Cell<usize>,
    accessibility_revision: u64,
}

impl PreparedLayout {
    /// Keep every chunk reachable; draw and update the ones the viewport needs,
    /// calling `control` to fill each control row -- merge mode's take
    /// controls -- that is near enough the viewport to be seen. The rest are
    /// not drawn at all: where they are is arithmetic, and drawing every one of
    /// them every frame is what made merge mode's frame time grow with the
    /// number of differences. A plain diff has no control rows, and `control`
    /// is never called for one.
    ///
    /// When AccessKit is active every chunk gets a `Response` on every frame.
    /// Off-screen chunks use
    /// `Sense::hover()`, which is `Sense::empty()`, so `create_widget` skips
    /// `check_for_id_clash`, skips `interested_in_focus` and keeps the rect out
    /// of hit-testing while still consuming AccessKit action requests, which is
    /// unconditional (`context.rs:1300-1338`).
    /// `Ui::interact` clips only `interact_rect`, leaving `rect` whole
    /// (`ui.rs:926`), and `rect` is what `Action::ScrollIntoView` scrolls to --
    /// so an off-screen chunk carries its true bounds and scrolls itself
    /// correctly into view. A culled control row is the exception: it is absent
    /// until it is scrolled near, and ⌘⌥↓ is how the keyboard gets it there.
    ///
    /// AccessKit's `TreeUpdate` is incremental: unchanged nodes should be
    /// omitted, but their IDs must remain in their parent's child list. The
    /// first pass for a layout therefore seeds all chunk values once. Later
    /// passes publish only drawn chunks and chunks drawn on the previous pass;
    /// the latter clears text-run children that would otherwise linger after a
    /// row scrolls away. The region keeps every chunk ID in document order.
    pub fn show_viewport(
        &self,
        ui: &mut Ui,
        viewport: Rect,
        column_width: f32,
        mut control: impl FnMut(&mut Ui, usize),
    ) {
        let origin = ui.cursor().left_top();
        let column_width = column_width.max(1.0);

        let key = selection_key(ui);
        let selecting = label_selection_active(ui.ctx());
        let mut ends = if selecting {
            ui.data(|data| data.get_temp::<SelectionEnds>(key))
                .unwrap_or_default()
        } else {
            // Nothing to keep alive, and a stale end would pin a chunk forever.
            SelectionEnds::default()
        };
        // Replicates the private `got_copy_event`
        // (`label_text_selection.rs:679-686`), gated on a selection existing so
        // an unrelated Cmd-C does not force a mount. `copy_text` accumulates
        // only from galleys that actually ran `on_label` (`:288`, `:575-577`),
        // so a culled middle would truncate the clipboard silently: the copy
        // frame has to mount everything between the selection's ends.
        let copying = selecting
            && ui.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, Event::Copy | Event::Cut))
            });
        let plan = self.mount_plan(ui, viewport, ends, copying);

        // Shaped before anything is placed, so the width below counts them.
        for index in plan.visible.clone() {
            self.shaped(ui.ctx(), index);
        }
        let width = self.width(column_width);
        ui.set_min_size(Vec2::new(width, self.height));

        let accessibility_key = accessibility_key(ui);
        let frame = ui.ctx().cumulative_frame_nr();
        let pass = ui.ctx().cumulative_pass_nr();
        let previous_accessibility = ui
            .data(|data| data.get_temp::<AccessibilityMount>(accessibility_key))
            .unwrap_or_default();
        // The closure runs only while AccessKit is active. A gap means its
        // adapter may have discarded this subtree, so seed again even when the
        // retained layout itself did not change.
        let accesskit_active = ui
            .ctx()
            .accesskit_node_builder(ui.unique_id(), |_| {})
            .is_some();
        let paused = paused_accesskit_passes(ui.ctx());
        let expected_pass = previous_accessibility
            .pass
            .checked_add(1)
            .and_then(|next| next.checked_add(paused.saturating_sub(previous_accessibility.paused)));
        let seed_accessibility = accesskit_active
            && (previous_accessibility.revision != self.accessibility_revision
                || expected_pass != Some(pass)
                // `run_ui` discards every AccessKit update except its final
                // multipass output. If this generation was first seeded in an
                // earlier pass of the same frame, seed the final pass too.
                || previous_accessibility.frame == frame);

        // Touch screens have no hover, so a drag there has to stay available
        // for scrolling. `FOCUSABLE` comes off for the same reason egui's own
        // `Label` strips it (`widgets/label.rs:166`): one chunk per 192 rows
        // must not be one tab stop each. Only the scroll region and visible
        // Take buttons need keyboard focus.
        let selection_sense = if ui.input(|i| i.has_touch_screen()) {
            Sense::click()
        } else {
            Sense::click_and_drag()
        } - Sense::FOCUSABLE;

        let mut hit: Option<Id> = None;
        let mut drawn_chunks = Vec::new();
        let mut children = Vec::new();
        for (section_index, section) in self.sections.iter().enumerate() {
            if self.gap > 0.0 && plan.control_drawn(section_index, ui) {
                let rect = Rect::from_min_size(
                    origin + Vec2::new(0.0, section.top),
                    Vec2::new(width, self.gap),
                );
                let id = control_id(ui, section_index);
                // An explicit id, so the controls inside keep theirs however
                // many rows above were culled; parented to the diff region so
                // the explicit child list below can place it in document order.
                let mut row = ui.new_child(
                    UiBuilder::new()
                        .id(id)
                        .max_rect(rect)
                        .layout(egui::Layout::top_down(egui::Align::Min))
                        .accessibility_parent(diff_region_id()),
                );
                control(&mut row, section_index);
                if ui.rect_contains_pointer(rect) {
                    hit = Some(id);
                }
                if accesskit_active {
                    children.push(id.accesskit_id());
                }
            }
            for index in section.chunks.clone() {
                let slot = &self.chunks[index];
                let rect = Rect::from_min_size(
                    origin + Vec2::new(0.0, slot.top),
                    Vec2::new(width, slot.height),
                );
                let id = chunk_id(ui, index);
                let drawn = plan.drawn(section_index, index, id);
                // Selection ends and copies can need rows outside the clip.
                // Only AccessKit needs a response for the remaining rows.
                let needs_galley = drawn || ui.is_rect_visible(rect);
                if !accesskit_active && !needs_galley {
                    continue;
                }
                if drawn {
                    drawn_chunks.push(index);
                }
                let sense = if drawn {
                    selection_sense
                } else {
                    Sense::hover()
                };
                let response = ui.interact(rect, id, sense);
                if drawn && response.contains_pointer() {
                    hit = Some(id);
                }
                // Anything painted needs its galley. In the app that is never
                // more than `drawn`; a test that draws without a scroll area
                // can put more of the layout inside the clip rect than that.
                let galley = needs_galley.then(|| self.shaped(ui.ctx(), index));
                let was_drawn = previous_accessibility.drawn.binary_search(&index).is_ok();
                self.draw_chunk(
                    ui,
                    index,
                    response,
                    rect,
                    galley,
                    ChunkFrame {
                        mount: plan.mount(section_index, index, id),
                        publish_accessibility: seed_accessibility || drawn || was_drawn,
                    },
                );
                if accesskit_active {
                    children.push(id.accesskit_id());
                }
            }
        }
        // A selection end or a copy can shape a chunk the loop reached after
        // the width was taken. Growing it here only moves the edge the scroll
        // area stops at; nothing drawn this frame was placed against it.
        ui.set_min_size(Vec2::new(self.width(column_width), self.height));

        if accesskit_active {
            // Chunk builders created above initially attach to the enclosing Ui.
            // Re-parent them under the semantic scroll view, then leave that
            // scroll view as the region's only child. Explicit child lists also
            // retain unchanged off-screen nodes that were deliberately absent
            // from this incremental update.
            ui.ctx()
                .accesskit_node_builder(diff_region_id(), |node| node.set_children(children));
            ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                node.set_children(vec![diff_region_id().accesskit_id()]);
            });
            ui.data_mut(|data| {
                data.insert_temp(
                    accessibility_key,
                    AccessibilityMount {
                        revision: self.accessibility_revision,
                        frame,
                        pass,
                        paused,
                        drawn: drawn_chunks.clone(),
                    },
                );
            });
        }

        let (pressed, down, shift, pointer_pos) = ui.input(|i| {
            (
                i.pointer.any_pressed(),
                i.pointer.any_down(),
                i.modifiers.shift,
                i.pointer.interact_pos(),
            )
        });
        if pressed {
            match hit {
                // A plain press collapses the selection onto this chunk; a
                // shift-press moves only the focus end.
                Some(id) if shift => ends.focus = Some(id),
                Some(id) => {
                    ends = SelectionEnds {
                        anchor: Some(id),
                        focus: Some(id),
                    }
                }
                // A shift-press outside the diff moves the focus end outside
                // it; a plain press elsewhere gives both ends up, matching
                // egui's `any_pressed && !any_hovered` clear.
                None if shift => ends.focus = None,
                None => ends = SelectionEnds::default(),
            }
        } else if down {
            if let Some(id) = hit {
                // A drag that started elsewhere and entered the diff, mirroring
                // `cursor_for`'s own `contains_pointer` branch.
                ends.focus = Some(id);
            } else if ends.anchor.is_some()
                && pointer_pos.is_some_and(|pos| !ui.clip_rect().contains(pos))
            {
                // A drag that left the diff viewport puts the focus end outside
                // the diff so copying mounts through the boundary rather than
                // stopping at the last hit chunk.
                ends.focus = None;
            }
        }
        ui.data_mut(|data| data.insert_temp(key, ends));

        let margin = viewport.height() * RETAIN_VIEWPORTS;
        self.evict(
            self.chunk_range(viewport.top() - margin, viewport.bottom() + margin),
            &drawn_chunks,
        );
    }

    /// True when the body contains nothing to draw.
    pub fn is_empty(&self) -> bool {
        ansi::body(self.rows()).is_empty()
    }

    /// The rendered body as a single string, for checking chunked text against it.
    #[cfg(test)]
    fn to_text(&self) -> String {
        join_rows(self.rows())
    }

    /// The rows and starting-row byte spans that each match takes, in document order.
    ///
    /// Most matches are in one row. Side by side, delta also breaks a long line
    /// wherever its half ends, and a match at such a place goes on in the rows
    /// below. Those are reconstructed as unwrapped logical lines per half in
    /// `broken` only, in the columns that the text has there in each half, so
    /// overlapping or multi-row matches match unwrapped `str::match_indices`
    /// without counting twice or joining unrelated lines.
    ///
    /// A query has no newline in it: the find bar uses `TextEdit::singleline`,
    /// which replaces pasted newlines with spaces and skips bare newline input.
    pub fn matching_rows(
        &self,
        query: &str,
        broken: impl IntoIterator<Item = (Range<usize>, [Range<usize>; 2])>,
        marks: &WrapMarks<'_>,
    ) -> Vec<FoundMatch> {
        if query.is_empty() {
            return Vec::new();
        }
        struct Segment {
            row: usize,
            row_bytes: Range<usize>,
            logical_start: usize,
            logical_end: usize,
        }
        let mut matches = Vec::new();
        let mut covered: std::collections::HashMap<usize, Vec<Range<usize>>> =
            std::collections::HashMap::new();
        let mut scratch = String::new();
        let all_rows = self.rows();

        for (hunk, halves) in broken {
            // Restrict to rows that this layout actually draws (important in
            // merge mode where separator/header rows sit outside `sections`).
            let first_sec = self.sections.partition_point(|s| s.rows.end <= hunk.start);
            for section in &self.sections[first_sec..] {
                if section.rows.start >= hunk.end {
                    break;
                }
                let start = hunk.start.max(section.rows.start).min(all_rows.len());
                let end = hunk.end.min(section.rows.end).min(all_rows.len());
                let rows = &all_rows[start..end];
                for columns in &halves {
                    let mut i = 0;
                    while i < rows.len() {
                        let row = row_text(&rows[i], &mut scratch);
                        if i + 1 >= rows.len() || broken_off(&rows[i], row, columns, marks).is_none() {
                            i += 1;
                            continue;
                        }
                        let mut logical = String::new();
                        let mut segments = Vec::new();
                        let mut last_was_right = false;
                        while i + 1 < rows.len() {
                            let row = row_text(&rows[i], &mut scratch);
                            let Some((row_bytes, is_right)) = broken_off(&rows[i], row, columns, marks) else {
                                break;
                            };
                            let logical_start = logical.len();
                            logical.push_str(&row[row_bytes.clone()]);
                            let logical_end = logical.len();
                            segments.push(Segment {
                                row: start + i,
                                row_bytes,
                                logical_start,
                                logical_end,
                            });
                            last_was_right = is_right;
                            i += 1;
                        }
                        // Append the final continuation row of this wrapped logical line.
                        let last_row = row_text(&rows[i], &mut scratch);
                        let row_bytes = if let Some((bytes, _)) = broken_off(&rows[i], last_row, columns, marks) {
                            bytes
                        } else {
                            let (mut bytes, _) = in_columns_bytes(&rows[i], last_row, columns);
                            if last_was_right && !marks.right_prefix.is_empty() {
                                let text = &last_row[bytes.clone()];
                                if let Some(after_space) = text.strip_prefix(' ') {
                                    let trimmed = after_space.trim_start_matches(' ');
                                    if let Some(after_prefix) = trimmed.strip_prefix(marks.right_prefix) {
                                        bytes.start = bytes.end - after_prefix.len();
                                    }
                                }
                            }
                            bytes
                        };
                        let logical_start = logical.len();
                        logical.push_str(&last_row[row_bytes.clone()]);
                        let logical_end = logical.len();
                        segments.push(Segment {
                            row: start + i,
                            row_bytes,
                            logical_start,
                            logical_end,
                        });
                        i += 1;

                        for seg in &segments {
                            covered.entry(seg.row).or_default().push(seg.row_bytes.clone());
                        }
                        for (m_start, found) in logical.match_indices(query) {
                            let m_end = m_start + found.len();
                            let first_seg = segments.partition_point(|s| s.logical_end <= m_start);
                            let last_seg = segments
                                .partition_point(|s| s.logical_start < m_end)
                                .saturating_sub(1);
                            let s0 = &segments[first_seg];
                            let s1 = &segments[last_seg];
                            let b_start = s0.row_bytes.start + (m_start - s0.logical_start);
                            let b_end = s0.row_bytes.start + (m_end.min(s0.logical_end) - s0.logical_start);
                            matches.push(FoundMatch {
                                rows: s0.row..s1.row + 1,
                                bytes: b_start..b_end,
                            });
                        }
                    }
                }
            }
        }

        for section in &self.sections {
            for row in section.rows.clone() {
                let Some(line) = all_rows.get(row) else {
                    continue;
                };
                let text = row_text(line, &mut scratch);
                let skipped = covered.get(&row).map(Vec::as_slice).unwrap_or(&[]);
                for (at, found) in text.match_indices(query) {
                    let end = at + found.len();
                    if skipped.iter().any(|range| range.start <= at && end <= range.end) {
                        continue;
                    }
                    matches.push(FoundMatch {
                        rows: row..row + 1,
                        bytes: at..end,
                    });
                }
            }
        }
        matches.sort_by_key(|m| (m.rows.start, m.bytes.start));
        matches
    }

    /// Where `row` is drawn, in pixels from the top of the layout -- or `None`
    /// when it is outside every hunk merge mode draws.
    pub fn row_top(&self, row: usize) -> Option<f32> {
        let section = self.sections.partition_point(|s| s.rows.end <= row);
        let section = self.sections.get(section)?;
        if !section.rows.contains(&row) {
            return None;
        }
        let chunk = &self.chunks[section.chunks.start + (row - section.rows.start) / PREPARED_CHUNK_ROWS];
        Some(chunk.top + (row - chunk.rows.start) as f32 * self.line_height)
    }

    /// Visual horizontal span `[left, right]` in points of byte range `bytes` on
    /// `row`, measured from the shaped galley so proportional and wrapped matches
    /// scroll to their drawn position.
    pub fn match_x_range(&self, ctx: &Context, row: usize, bytes: Range<usize>) -> Option<[f32; 2]> {
        let section = self.sections.partition_point(|s| s.rows.end <= row);
        let section = self.sections.get(section)?;
        if !section.rows.contains(&row) {
            return None;
        }
        let chunk_index = section.chunks.start + (row - section.rows.start) / PREPARED_CHUNK_ROWS;
        let chunk = &self.chunks[chunk_index];
        let galley = self.shaped(ctx, chunk_index);
        let placed = galley.rows.get(row - chunk.rows.start)?;
        let mut scratch = String::new();
        let text = row_text(self.rows().get(row)?, &mut scratch);
        let start_char = text.get(..bytes.start)?.chars().count();
        let end_char = start_char + text.get(bytes.start..bytes.end)?.chars().count();
        let x = |c: usize| placed.pos.x + placed.row.glyphs.get(c).map_or(placed.row.size.x, |g| g.pos.x);
        let (a, b) = (x(start_char), x(end_char));
        Some([a.min(b), a.max(b)])
    }

    /// How tall the whole diff is drawn, control rows included.
    pub fn height(&self) -> f32 {
        self.height
    }

    /// Where section `n` is drawn -- in merge mode, hunk `n` -- as its top and
    /// its height, control row included.
    pub fn section_bounds(&self, n: usize) -> Option<(f32, f32)> {
        let section = self.sections.get(n)?;
        Some((
            section.top,
            self.gap + section.rows.len() as f32 * self.line_height,
        ))
    }

    fn rows(&self) -> &[Line] {
        &self.lines[self.body.clone()]
    }

    /// The text a chunk's galley holds, from the rows rather than the galley,
    /// which may not exist.
    fn chunk_text(&self, index: usize) -> String {
        join_rows(&self.rows()[self.chunks[index].rows.clone()])
    }

    fn width(&self, column_width: f32) -> f32 {
        self.widest.get().max(self.columns as f32 * column_width)
    }

    /// The chunk's galley, shaping it first if it is not resident.
    fn shaped(&self, ctx: &Context, index: usize) -> Arc<Galley> {
        let resident = self.shaped.borrow()[index].clone();
        if let Some(galley) = resident {
            return galley;
        }
        let rows = &self.rows()[self.chunks[index].rows.clone()];
        let galley = Arc::new(shape_chunk(
            ctx,
            rows,
            self.columns,
            self.font.clone(),
            &self.palette,
            self.line_height,
        ));
        debug_assert!(
            (galley.size().y - self.chunks[index].height).abs() < 1.0,
            "a chunk of {} rows shaped to {} px, not {} px: the row height is not \
             snapped to the pixel grid, and every position below it is off",
            rows.len(),
            galley.size().y,
            self.chunks[index].height,
        );
        self.widest
            .set(self.widest.get().max(galley.size().x));
        self.shapes.set(self.shapes.get() + 1);
        self.shaped.borrow_mut()[index] = Some(galley.clone());
        galley
    }

    /// Drop every galley outside `keep` that was not drawn this frame.
    ///
    /// Drawn chunks are spared even when far away: a selection end or a copy
    /// mounted them, and they will be asked for again next frame. A galley
    /// handed to the painter this frame is unaffected; its shape holds its own
    /// reference.
    fn evict(&self, keep: Range<usize>, drawn: &[usize]) {
        for (index, slot) in self.shaped.borrow_mut().iter_mut().enumerate() {
            if slot.is_some() && !keep.contains(&index) && drawn.binary_search(&index).is_err() {
                *slot = None;
            }
        }
    }

    fn mount_plan(
        &self,
        ui: &Ui,
        viewport: Rect,
        ends: SelectionEnds,
        copying: bool,
    ) -> MountPlan {
        let margin = viewport.height() * OVERSCAN_VIEWPORTS;
        let (top, bottom) = (viewport.top() - margin, viewport.bottom() + margin);
        let controls = if self.gap > 0.0 {
            let first = self
                .sections
                .partition_point(|s| s.top + self.gap < top);
            first..self.sections.partition_point(|s| s.top <= bottom).max(first)
        } else {
            0..0
        };
        let copy = if copying {
            let place = |id: Option<Id>| id.and_then(|id| self.place_of(ui, id));
            match (place(ends.anchor), place(ends.focus)) {
                (Some(a), Some(b)) => Some((a.min(b), a.max(b))),
                // One end is outside the diff, and which side of it egui drew
                // that end on is not known here: everything is between.
                (Some(_), None) | (None, Some(_)) => Some((
                    Place {
                        section: 0,
                        rows: false,
                        chunk: 0,
                    },
                    Place {
                        section: self.sections.len(),
                        rows: false,
                        chunk: 0,
                    },
                )),
                // Both ends outside it. The diff could only lie between them
                // with one end drawn before it and one after, and nothing drawn
                // after it in a frame is selectable -- the stale pill opts out
                // for exactly this reason. Mounting everything here would shape
                // the whole diff on every ⌘C after a click on any label.
                (None, None) => None,
            }
        } else {
            None
        };
        MountPlan {
            visible: self.chunk_range(top, bottom),
            controls,
            ends,
            copy,
        }
    }

    /// The chunks that intersect `top..=bottom`, in pixels.
    fn chunk_range(&self, top: f32, bottom: f32) -> Range<usize> {
        let first = self.chunks.partition_point(|chunk| chunk.bottom() < top);
        let end = self.chunks.partition_point(|chunk| chunk.top <= bottom);
        first..end.max(first)
    }

    /// Where a selection end is in drawing order, if it is anywhere in this
    /// layout. Hashes an id per chunk, so it runs only on a copy frame.
    fn place_of(&self, ui: &Ui, id: Id) -> Option<Place> {
        self.sections
            .iter()
            .enumerate()
            .find_map(|(index, _)| {
                (self.gap > 0.0 && control_id(ui, index) == id).then_some(Place {
                    section: index,
                    rows: false,
                    chunk: 0,
                })
            })
            .or_else(|| {
                (0..self.chunks.len())
                    .find(|&index| chunk_id(ui, index) == id)
                    .map(|chunk| Place {
                        section: self.chunks[chunk].section,
                        rows: true,
                        chunk,
                    })
            })
    }

    /// Everything a chunk does once it has a `Response`. The order of the
    /// steps below is load-bearing; each says why.
    fn draw_chunk(
        &self,
        ui: &Ui,
        index: usize,
        response: Response,
        rect: Rect,
        galley: Option<Arc<Galley>>,
        frame: ChunkFrame,
    ) {
        let galley_pos = rect.left_top();
        let visible = ui.is_rect_visible(rect);

        if frame.publish_accessibility {
            // `WidgetInfo::labeled` owns its value, so this copies the chunk's
            // text out of its rows. That is bounded to viewport-scale work after
            // the first pass by `show_viewport`; unchanged off-screen nodes
            // remain in AccessKit's incremental tree and are merely kept as
            // children of the diff region.
            response.widget_info(|| {
                WidgetInfo::labeled(WidgetType::Label, ui.is_enabled(), self.chunk_text(index))
            });

            // egui *implements* `ScrollIntoView` for every registered widget
            // (`context.rs:1305-1323`) but only ever *advertises* `Focus` and
            // `Click` (`response.rs:907-923`), and that path runs only for
            // focusable widgets. Without this, the macOS adapter never offers
            // AXScrollToVisible and an off-screen row cannot be navigated to.
            ui.ctx().accesskit_node_builder(response.id, |node| {
                node.add_action(egui::accesskit::Action::ScrollIntoView);
            });
        }

        // The chunks are not tab stops any more, so clicking one is what puts
        // the keyboard on the diff. It has to target `diff_region_id()`, not
        // this response: `create_widget` calls `surrender_focus` for every
        // non-focusable widget (`context.rs:1271-1273`), so a chunk could not
        // hold focus even for a frame. `diff_region` registered that id earlier
        // in this same pass.
        if response.clicked() || response.drag_started() {
            ui.memory_mut(|memory| memory.request_focus(diff_region_id()));
        }

        // Not shaped means not drawn: there is nothing to paint or hit-test.
        let Some(galley) = galley else {
            return;
        };

        // This is what paints the galley (`label_text_selection.rs:187`).
        if visible || frame.mount == Mount::Anchored {
            egui::text_selection::LabelSelectionState::label_text_selection(
                ui,
                &response,
                galley_pos,
                galley,
                ui.visuals().text_color(),
                Stroke::NONE,
            );
        }
    }

    #[cfg(test)]
    fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// How many rows are shaped right now.
    #[cfg(test)]
    pub fn shaped_rows(&self) -> usize {
        self.shaped
            .borrow()
            .iter()
            .zip(&self.chunks)
            .filter(|(shaped, _)| shaped.is_some())
            .map(|(_, slot)| slot.rows.len())
            .sum()
    }

    /// How many times any chunk has been shaped since the layout was prepared.
    #[cfg(test)]
    pub fn shapes(&self) -> usize {
        self.shapes.get()
    }

    /// The rows of every chunk that is shaped right now, in order.
    #[cfg(test)]
    pub fn shaped_chunks(&self) -> Vec<Range<usize>> {
        self.shaped
            .borrow()
            .iter()
            .zip(&self.chunks)
            .filter(|(shaped, _)| shaped.is_some())
            .map(|(_, slot)| slot.rows.clone())
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn shaped_chunk(&self, ctx: &Context, index: usize) -> Arc<Galley> {
        self.shaped(ctx, index)
    }
}

/// One row's characters: borrowed when the row is a single span, which most
/// are, and assembled in `scratch` otherwise.
fn row_text<'a>(line: &'a Line, scratch: &'a mut String) -> &'a str {
    match line.spans.as_slice() {
        [] => "",
        [only] => &only.text,
        spans => {
            scratch.clear();
            for span in spans {
                scratch.push_str(&span.text);
            }
            scratch
        }
    }
}

/// Rows' characters joined by `'\n'`, between rows and at neither end: what a
/// galley shaped from them holds.
fn join_rows(rows: &[Line]) -> String {
    let len = rows
        .iter()
        .map(|line| line.spans.iter().map(|span| span.text.len()).sum::<usize>() + 1)
        .sum();
    let mut out = String::with_capacity(len);
    for (index, line) in rows.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        for span in &line.spans {
            out.push_str(&span.text);
        }
    }
    out
}

/// The texts of a row's spans. delta has measured each of them by itself.
fn texts(line: &Line) -> impl Iterator<Item = &str> {
    line.spans.iter().map(|span| span.text.as_str())
}

/// The byte range a row has in these columns, and whether it fills them.
fn in_columns_bytes(line: &Line, row: &str, columns: &Range<usize>) -> (Range<usize>, bool) {
    let [(start, first), (end, last)] = [columns.start, columns.end]
        .map(|column| grid::character_at(row, texts(line), column));
    (start..end, (first..last) == *columns)
}

/// The byte range in `row` of the wrapped content in `columns` (excluding the
/// wrap mark), plus whether the mark indicates a right-aligned continuation.
fn broken_off(
    line: &Line,
    row: &str,
    columns: &Range<usize>,
    marks: &WrapMarks<'_>,
) -> Option<(Range<usize>, bool)> {
    let (bytes, is_full) = in_columns_bytes(line, row, columns);
    if !is_full {
        return None;
    }
    let text = &row[bytes.clone()];
    // A wide character that had no room left a space behind the mark.
    let marked = text.strip_suffix(' ').unwrap_or(text);
    for (mark, is_right) in [(marks.right_end, true), (marks.left_end, false)] {
        if !mark.is_empty()
            && let Some(piece) = marked.strip_suffix(mark)
            && !piece.is_empty()
        {
            return Some((bytes.start..bytes.start + piece.len(), is_right));
        }
    }
    None
}

/// The line each match starts on, counting from the start of `text`: what
/// [`PreparedLayout::matching_rows`] must agree with, scanning the joined text
/// instead of row by row.
#[cfg(test)]
fn line_offsets(text: &str, query: &str) -> Vec<usize> {
    if query.is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    let mut last_byte = 0;
    let mut line = 0;
    for (byte, _) in text.match_indices(query) {
        line += text.as_bytes()[last_byte..byte]
            .iter()
            .filter(|byte| **byte == b'\n')
            .count();
        matches.push(line);
        last_byte = byte;
    }
    matches
}

/// The height of one rendered row: `line_height` on the physical pixel grid.
///
/// epaint rounds every laid-out row to whole physical pixels
/// (`text_layout.rs:971`), so a row asked to be 17 pt tall at 2× is 17, but
/// one asked to be 16.32 -- a 12 pt font's -- is 16.5. The layout places
/// chunks, finds and hunk controls by multiplying rows by the height, and at
/// 16.32 that drifts 0.18 px a row from what was drawn: 900 px by row 5,000.
/// Handing epaint a height already on the grid makes its rounding a no-op, so
/// the two agree exactly.
pub fn row_height(line_height: f32, pixels_per_point: f32) -> f32 {
    (line_height * pixels_per_point).round().max(1.0) / pixels_per_point
}

/// Prepare a diff to be drawn: its geometry, but none of its shaping.
///
/// `lines[body]` are the rows. They are used exactly as given: trimming
/// belongs to `ansi::body`, which has to be the only place that decides where
/// the body starts, or the row indices the hunks were located against
/// silently shift. `line_height` must come from [`row_height`]. Rebuild when
/// the rendered rows, column count, font, palette, line height,
/// pixels-per-point or control height change; otherwise retain the value --
/// it is what keeps shaped chunks alive between frames.
pub fn prepare_layout(
    lines: Arc<[Line]>,
    body: Range<usize>,
    sections: Sections<'_>,
    columns: usize,
    font: FontId,
    palette: &Palette,
    line_height: f32,
) -> PreparedLayout {
    let row_count = body.len();
    let (spans, gap) = match sections {
        Sections::Whole => (std::iter::once(0..row_count).collect(), 0.0),
        Sections::Hunks {
            spans,
            control_height,
        } => (
            spans
                .iter()
                .map(|span| span.start.min(row_count)..span.end.min(row_count))
                .collect::<Vec<_>>(),
            control_height,
        ),
    };
    debug_assert!(
        spans.windows(2).all(|pair| pair[0].end <= pair[1].start),
        "sections must be in order and must not overlap",
    );

    // Positions are multiplied out from counts rather than accumulated, so
    // they carry one rounding each however far down the diff they are.
    let at = |rows: usize, gaps: usize| rows as f32 * line_height + gaps as f32 * gap;
    let mut chunks = Vec::with_capacity(row_count.div_ceil(PREPARED_CHUNK_ROWS) + spans.len());
    let mut sections = Vec::with_capacity(spans.len());
    let mut drawn_rows = 0;
    for (index, span) in spans.into_iter().enumerate() {
        let first_chunk = chunks.len();
        let top = at(drawn_rows, index);
        let mut start = span.start;
        while start < span.end {
            let end = (start + PREPARED_CHUNK_ROWS).min(span.end);
            chunks.push(ChunkSlot {
                section: index,
                rows: start..end,
                top: at(drawn_rows, index + 1),
                height: (end - start) as f32 * line_height,
            });
            drawn_rows += end - start;
            start = end;
        }
        sections.push(Section {
            top,
            rows: span,
            chunks: first_chunk..chunks.len(),
        });
    }
    let height = at(drawn_rows, sections.len());

    PreparedLayout {
        lines,
        body,
        shaped: RefCell::new(vec![None; chunks.len()]),
        chunks,
        sections,
        gap,
        columns,
        font,
        palette: palette.clone(),
        line_height,
        height,
        widest: Cell::new(0.0),
        shapes: Cell::new(0),
        accessibility_revision: NEXT_ACCESSIBILITY_REVISION.fetch_add(1, Ordering::Relaxed),
    }
}

/// Shape one chunk's rows and put them on the grid. Has to run on the UI thread,
/// because font shaping belongs to egui's [`Context`].
///
/// The galley holds the rows' own characters and nothing else. The tail that
/// `ESC[K` paints up to the right edge is not file content, and must not turn
/// into trailing whitespace when the user copies a selection.
fn shape_chunk(
    ctx: &Context,
    rows: &[Line],
    columns: usize,
    font: FontId,
    palette: &Palette,
    line_height: f32,
) -> Galley {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    job.keep_trailing_whitespace = true;
    job.first_row_min_height = line_height;
    let plain = TextFormat {
        font_id: font.clone(),
        line_height: Some(line_height),
        ..Default::default()
    };
    let mut marks: Vec<Mark> = Vec::new();
    let mut cuts = Vec::with_capacity(rows.len());

    for (row, line) in rows.iter().enumerate() {
        if row > 0 {
            job.append("\n", 0.0, plain.clone());
        }
        let mut spans = Vec::with_capacity(line.spans.len());
        let mut from = 0;
        let mut last_for: [Option<usize>; 3] = [None; 3];
        let mut mark = |kind, from, to, color| {
            let slot = match kind {
                MarkKind::Background => 0,
                MarkKind::Underline => 1,
                MarkKind::Strikethrough => 2,
            };
            if color == Color32::TRANSPARENT {
                last_for[slot] = None;
                return;
            }
            if let Some(i) = last_for[slot]
                && marks[i].row == row
                && marks[i].kind == kind
                && marks[i].color == color
                && marks[i].to == Some(from)
            {
                // One colour behind the many spans of a highlighted line,
                // coalesced independently of interleaved underline/strike marks.
                marks[i].to = to;
            } else {
                last_for[slot] = Some(marks.len());
                marks.push(Mark { row, kind, from, to, color });
            }
        };
        // Keep OSC 8 text selectable. This build has no URL opener, and even
        // a file link can name the /dev/fd pipe used to feed Git a snapshot.
        for span in &line.spans {
            let mut format = format_for(&span.style, font.clone(), palette, line_height);
            let to = from + span.text.chars().count();
            // epaint would start and end these at the characters' pictures.
            mark(MarkKind::Background, from, Some(to), std::mem::take(&mut format.background));
            mark(MarkKind::Underline, from, Some(to), std::mem::take(&mut format.underline).color);
            mark(MarkKind::Strikethrough, from, Some(to), std::mem::take(&mut format.strikethrough).color);
            spans.push((span.text.as_str(), format));
            from = to;
        }
        if let Some(bg) = line.fill_to_eol {
            mark(MarkKind::Background, from, None, palette.resolve(bg));
        }
        cuts.push(grid::append(&mut job, &spans, line_height));
    }

    let pixels_per_point = ctx.pixels_per_point();
    ctx.fonts_mut(|fonts| {
        let cells = Cells::new(fonts, &font, columns, pixels_per_point);
        // Around the galley cache: it would hand out rows that it keeps as well,
        // so that every one of them had to be copied before it is changed.
        let mut galley = epaint::text::layout(fonts.fonts, pixels_per_point, Arc::new(job));
        let mut marks = marks.as_slice();
        for (index, (placed, cut)) in galley.rows.iter_mut().zip(&cuts).enumerate() {
            let row = Arc::make_mut(&mut placed.row);
            let places = cut.as_ref().map(|cut| cells.place(row, &galley.job, cut)).unwrap_or_default();
            let own = marks.iter().take_while(|mark| mark.row == index).count();
            cells.paint(row, &marks[..own], &places);
            marks = &marks[own..];
        }
        grid::remeasure(&mut galley);
        galley
    })
}

/// True when *any* label selection exists, in any viewport -- including the
/// collapsed one a single click on any ordinary label leaves behind
/// (`label_text_selection.rs:284-286`, `:590-628`).
///
/// That makes it useless as a culling decision on its own, which is what
/// [`SelectionEnds`] exists to replace. It is still the right gate for whether
/// a copy event can concern the diff at all.
fn label_selection_active(ctx: &Context) -> bool {
    ctx.plugin::<egui::text_selection::LabelSelectionState>()
        .lock()
        .has_selection()
}

fn format_for(style: &Style, font: FontId, palette: &Palette, line_height: f32) -> TextFormat {
    let (mut fg, mut bg) = (
        style
            .fg
            .map(|c| palette.resolve(c))
            .unwrap_or(palette.foreground),
        style
            .bg
            .map(|c| palette.resolve(c))
            .unwrap_or(Color32::TRANSPARENT),
    );
    if style.reverse {
        let bg_solid = if bg == Color32::TRANSPARENT {
            palette.background
        } else {
            bg
        };
        (fg, bg) = (bg_solid, fg);
    }
    if style.dim {
        fg = fg.gamma_multiply(0.6);
    }
    TextFormat {
        font_id: font,
        color: fg,
        background: bg,
        italics: style.italic,
        underline: if style.underline {
            egui::Stroke::new(1.0, fg)
        } else {
            egui::Stroke::NONE
        },
        strikethrough: if style.strike {
            egui::Stroke::new(1.0, fg)
        } else {
            egui::Stroke::NONE
        },
        line_height: Some(line_height),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use delgui_core::ansi::Span;
    use egui::{Modifiers, PointerButton, RawInput, accesskit, pos2};

    fn palette() -> Palette {
        Palette {
            ansi16: [Color32::BLACK; 16],
            foreground: Color32::WHITE,
            background: Color32::BLACK,
        }
    }

    fn span(text: &str, link: Option<&str>) -> Span {
        Span {
            text: text.into(),
            style: Style::default(),
            link: link.map(str::to_owned),
        }
    }

    fn numbered_rows(count: usize) -> Vec<Line> {
        (0..count)
            .map(|row| Line {
                spans: vec![span(&format!("row {row}"), None)],
                fill_to_eol: None,
            })
            .collect()
    }

    fn layout(rows: &[Line]) -> PreparedLayout {
        layout_with(rows, Sections::Whole, 16)
    }

    fn layout_with(rows: &[Line], sections: Sections<'_>, columns: usize) -> PreparedLayout {
        prepare_layout(
            Arc::from(rows),
            0..rows.len(),
            sections,
            columns,
            FontId::monospace(12.0),
            &palette(),
            16.0,
        )
    }

    /// A plain diff's draw: no control rows to fill.
    fn show(prepared: &PreparedLayout, ui: &mut Ui, viewport: Rect, column_width: f32) {
        prepared.show_viewport(ui, viewport, column_width, |_, _| {});
    }

    /// Hunk-shaped spans: `count` of them, `len` rows each, one row apart.
    fn spaced_spans(count: usize, len: usize) -> Vec<Range<usize>> {
        (0..count)
            .map(|n| n * (len + 1)..n * (len + 1) + len)
            .collect()
    }

    /// A window small enough that only the first chunk of a many-chunk layout
    /// intersects the clip rect, so "registered" and "painted" are separable.
    fn small_screen() -> RawInput {
        RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(800.0, 400.0))),
            ..Default::default()
        }
    }

    fn key_press(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn press(pos: egui::Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn with_events(events: Vec<Event>) -> RawInput {
        RawInput {
            events,
            ..small_screen()
        }
    }

    #[test]
    fn prepared_layout_keeps_erase_padding_out_of_selectable_text() {
        egui::__run_test_ui(|ui| {
            let rows = [Line {
                spans: vec![span("abc", None)],
                fill_to_eol: Some(Color::Indexed(1)),
            }];
            let prepared = layout_with(&rows, Sections::Whole, 8);
            assert_eq!(prepared.to_text(), "abc");
            assert_eq!(prepared.shaped_chunk(ui.ctx(), 0).text(), "abc");
            let before = ui.min_rect();
            show(&prepared, ui, ui.max_rect(), 7.0);
            assert!(ui.min_rect().union(before).width() >= 56.0);
        });
    }

    #[test]
    fn link_metadata_cannot_change_selectable_text() {
        egui::__run_test_ui(|ui| {
            let rows = [Line {
                spans: vec![
                    span("α", None),
                    span("β", Some("https://example.test/a")),
                    span("γ", Some("https://example.test/a")),
                    span("!", None),
                ],
                fill_to_eol: None,
            }];
            let prepared = layout_with(&rows, Sections::Whole, 8);
            assert_eq!(prepared.to_text(), "αβγ!");
            assert_eq!(prepared.shaped_chunk(ui.ctx(), 0).text(), "αβγ!");
        });
    }

    #[test]
    fn prepared_layout_preserves_text_across_chunk_boundaries() {
        let rows = numbered_rows(PREPARED_CHUNK_ROWS + 1);
        let prepared = layout(&rows);
        let expected = (0..rows.len())
            .map(|row| format!("row {row}"))
            .collect::<Vec<_>>()
            .join("\n");

        assert_eq!(prepared.chunk_count(), 2);
        assert_eq!(prepared.to_text(), expected);
    }

    #[test]
    fn offscreen_chunks_register_when_accessibility_is_enabled() {
        let ctx = Context::default();
        let rows = numbered_rows(PREPARED_CHUNK_ROWS * 4);
        let prepared = layout(&rows);
        for accessible in [false, true] {
            if accessible {
                ctx.enable_accesskit();
            }
            let mut out = ctx.run_ui(small_screen(), |ui| {
                diff_region(ui);
                let viewport = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(800.0, 400.0));
                show(&prepared, ui, viewport, 7.0);
                assert!(ctx.read_response(chunk_id(ui, 0)).is_some());
                assert_eq!(ctx.read_response(chunk_id(ui, 3)).is_some(), accessible);
            });
            out.textures_delta.clear();
        }
    }

    #[test]
    fn viewport_work_is_bounded_to_nearby_chunks() {
        egui::__run_test_ui(|ui| {
            let rows = numbered_rows(PREPARED_CHUNK_ROWS * 8);
            let prepared = layout(&rows);
            let top = prepared.chunks[3].top + 8.0;
            let viewport = Rect::from_min_size(pos2(0.0, top), Vec2::new(800.0, 40.0));
            let plan = prepared.mount_plan(ui, viewport, SelectionEnds::default(), false);

            assert_eq!(prepared.chunk_count(), 8);
            // One viewport height above reaches 32 px into chunk 2; one below
            // stays inside chunk 3.
            assert_eq!(plan.visible, 2..4);
            assert_eq!(plan.controls, 0..0, "a plain diff has no control rows");
        });
    }

    /// Merge mode's chunks are a hunk each, so the overscan has to be a
    /// distance: one chunk either side of a short viewport would be a row or
    /// two, and the controls would pop in at the very edge.
    #[test]
    fn merge_mode_overscan_is_a_distance_not_a_chunk_count() {
        egui::__run_test_ui(|ui| {
            let spans = spaced_spans(200, 2);
            let rows = numbered_rows(spans.last().unwrap().end);
            let prepared = layout_with(
                &rows,
                Sections::Hunks {
                    spans: &spans,
                    control_height: 32.0,
                },
                16,
            );
            // Each section is 32 + 2 x 16 = 64 px, so a 128 px viewport just
            // inside section 100 overscans by 128 px -- two sections -- either
            // way, plus whatever the edges touch.
            let (top, _) = prepared.section_bounds(100).unwrap();
            assert_eq!(top, 6400.0);
            let viewport = Rect::from_min_size(pos2(0.0, top + 8.0), Vec2::new(800.0, 128.0));
            let plan = prepared.mount_plan(ui, viewport, SelectionEnds::default(), false);

            assert_eq!(plan.controls, 98..105);
            assert_eq!(plan.visible, 98..104);
        });
    }

    #[test]
    fn rows_and_hunks_are_placed_by_arithmetic() {
        let spans = spaced_spans(3, PREPARED_CHUNK_ROWS + 5);
        let rows = numbered_rows(spans.last().unwrap().end + 4);
        let plain = layout(&rows);
        assert_eq!(plain.row_top(0), Some(0.0));
        assert_eq!(plain.row_top(300), Some(300.0 * 16.0));
        assert_eq!(plain.row_top(rows.len()), None);
        assert_eq!(plain.height, rows.len() as f32 * 16.0);

        let merge = layout_with(
            &rows,
            Sections::Hunks {
                spans: &spans,
                control_height: 30.0,
            },
            16,
        );
        let section = 30.0 + (PREPARED_CHUNK_ROWS + 5) as f32 * 16.0;
        assert_eq!(merge.section_bounds(1), Some((section, section)));
        // The first row of the second hunk sits one control row below its top,
        // and its last row is in that hunk's second chunk.
        assert_eq!(merge.row_top(spans[1].start), Some(section + 30.0));
        assert_eq!(
            merge.row_top(spans[1].end - 1),
            Some(section + 30.0 + (PREPARED_CHUNK_ROWS + 4) as f32 * 16.0)
        );
        // Between hunks is not drawn in merge mode, and the find bar must not
        // scroll to it.
        assert_eq!(merge.row_top(spans[0].end), None);
        assert_eq!(merge.height, 3.0 * section);
        assert_eq!(merge.chunk_count(), 6, "no chunk spans two hunks");
    }

    #[test]
    fn an_empty_layout_reports_itself_empty() {
        let nothing = layout(&[]);
        assert!(nothing.is_empty());
        assert_eq!(nothing.to_text(), "");

        let blank = layout(&[Line {
            spans: Vec::new(),
            fill_to_eol: None,
        }]);
        assert_eq!(blank.is_empty(), blank.to_text().is_empty());
        assert!(blank.is_empty());

        let many = layout(&numbered_rows(PREPARED_CHUNK_ROWS * 2 + 3));
        assert_eq!(many.is_empty(), many.to_text().is_empty());
        assert!(!many.is_empty());
    }

    #[test]
    fn a_blank_change_with_only_a_background_still_has_a_body() {
        let rows = ansi::parse(b"\x1b[48;2;0;40;0m\x1b[0K\x1b[0m\n");
        let prepared = layout(&rows);
        assert_eq!(prepared.to_text(), "", "an erase fill contributes no selectable padding");
        assert!(!prepared.is_empty(), "keep the navigation, Find and Copy controls");
    }

    #[test]
    fn every_chunk_reports_the_diff_row_it_starts_at() {
        egui::__run_test_ui(|ui| {
            // Deliberately not a multiple, so the last chunk is short and the
            // arithmetic cannot be `index * PREPARED_CHUNK_ROWS` by luck.
            let rows = numbered_rows(PREPARED_CHUNK_ROWS * 2 + 7);
            let prepared = layout(&rows);
            let text = prepared.to_text();
            let lines = text.lines().collect::<Vec<_>>();

            assert_eq!(prepared.chunk_count(), 3);
            let mut counted = 0;
            for (index, chunk) in prepared.chunks.iter().enumerate() {
                // What AccessKit is told and what is painted are one text.
                let shaped = prepared.shaped_chunk(ui.ctx(), index);
                assert_eq!(shaped.text(), prepared.chunk_text(index));
                let first = shaped.text().lines().next().unwrap();
                assert_eq!(lines[chunk.rows.start], first);
                counted += shaped.text().lines().count();
                assert_eq!(shaped.size().y, chunk.height);
            }
            assert_eq!(counted, rows.len());
        });
    }

    #[test]
    fn a_row_is_a_whole_number_of_physical_pixels() {
        assert_eq!(row_height(17.0, 2.0), 17.0);
        assert_eq!(row_height(32.64, 2.0), 32.5);
        assert_eq!(row_height(16.32, 2.0), 16.5);
        assert_eq!(row_height(16.32, 1.0), 16.0);
        // And epaint agrees, which is the point: a chunk of rows at that height
        // is exactly as tall as the arithmetic placing the next one says.
        let ctx = Context::default();
        ctx.set_pixels_per_point(2.0);
        let rows = numbered_rows(PREPARED_CHUNK_ROWS);
        let height = row_height(16.32, 2.0);
        let prepared = prepare_layout(
            Arc::from(rows.as_slice()),
            0..rows.len(),
            Sections::Whole,
            16,
            FontId::monospace(12.0),
            &palette(),
            height,
        );
        let mut output = ctx.run_ui(Default::default(), |ui| {
            assert_eq!(
                prepared.shaped_chunk(ui.ctx(), 0).size().y,
                PREPARED_CHUNK_ROWS as f32 * height
            );
        });
        output.textures_delta.clear();
    }

    #[test]
    fn find_reports_the_rendered_line_of_each_match() {
        assert_eq!(
            line_offsets("zero\nneedle\ntwo needle\n", "needle"),
            vec![1, 2]
        );
        assert!(line_offsets("needle", "").is_empty());
    }

    #[test]
    fn find_reports_the_same_rows_across_a_chunk_boundary() {
        let n = PREPARED_CHUNK_ROWS;
        let wanted = [0, n - 1, n, n + 3];
        let mut rows = (0..n + 5)
            .map(|row| Line {
                spans: vec![span(
                    if wanted.contains(&row) {
                        "needle"
                    } else {
                        "plain"
                    },
                    None,
                )],
                fill_to_eol: None,
            })
            .collect::<Vec<_>>();
        // A match split across two styled spans, and two matches in one row:
        // found row by row, both have to come out as they do from the text.
        rows[5].spans = vec![span("nee", None), span("dle needle", None)];
        let prepared = layout(&rows);
        let starts = |prepared: &PreparedLayout, query| {
            prepared
                .matching_rows(query, [], &WrapMarks::default())
                .into_iter()
                .map(|m| m.rows.start)
                .collect::<Vec<_>>()
        };

        assert_eq!(prepared.chunk_count(), 2);
        assert_eq!(
            starts(&prepared, "needle"),
            vec![0, 5, 5, n - 1, n, n + 3]
        );
        // A dropped or doubled seam break would move every index past the
        // seam by one, and this is what would catch it.
        assert_eq!(
            starts(&prepared, "needle"),
            line_offsets(&prepared.to_text(), "needle")
        );
    }

    #[test]
    fn a_selection_outside_the_diff_does_not_stop_culling() {
        egui::__run_test_ui(|ui| {
            let prepared = layout(&numbered_rows(PREPARED_CHUNK_ROWS * 8));
            let ids = (0..8).map(|i| chunk_id(ui, i)).collect::<Vec<_>>();
            let top = prepared.chunks[3].top + 8.0;
            let viewport = Rect::from_min_size(pos2(0.0, top), Vec2::new(800.0, 40.0));
            let plan = prepared.mount_plan(ui, viewport, SelectionEnds::default(), false);

            let drawn = (0..8)
                .filter(|&i| plan.drawn(prepared.chunks[i].section, i, ids[i]))
                .collect::<Vec<_>>();
            assert_eq!(drawn, vec![2, 3]);
        });
    }

    #[test]
    fn an_offscreen_selection_end_stays_mounted() {
        egui::__run_test_ui(|ui| {
            let prepared = layout(&numbered_rows(PREPARED_CHUNK_ROWS * 8));
            let ids = (0..8).map(|i| chunk_id(ui, i)).collect::<Vec<_>>();
            let top = prepared.chunks[3].top + 8.0;
            let viewport = Rect::from_min_size(pos2(0.0, top), Vec2::new(800.0, 40.0));

            let straddling = SelectionEnds {
                anchor: Some(ids[0]),
                focus: Some(ids[7]),
            };
            let plan = prepared.mount_plan(ui, viewport, straddling, false);
            assert_eq!(
                (0..8)
                    .filter(|&i| plan.drawn(prepared.chunks[i].section, i, ids[i]))
                    .collect::<Vec<_>>(),
                vec![0, 2, 3, 7],
                "both ends, and nothing between them"
            );

            // Both ends above the viewport: the nearer one is not enough, egui
            // needs to re-encounter each of them.
            let above = SelectionEnds {
                anchor: Some(ids[0]),
                focus: Some(ids[1]),
            };
            let top = prepared.chunks[5].top + 8.0;
            let viewport = Rect::from_min_size(pos2(0.0, top), Vec2::new(800.0, 40.0));
            let plan = prepared.mount_plan(ui, viewport, above, false);
            assert_eq!(
                (0..8)
                    .filter(|&i| plan.drawn(prepared.chunks[i].section, i, ids[i]))
                    .collect::<Vec<_>>(),
                vec![0, 1, 4, 5]
            );
        });
    }

    #[test]
    fn copying_mounts_the_whole_selection() {
        egui::__run_test_ui(|ui| {
            let prepared = layout(&numbered_rows(PREPARED_CHUNK_ROWS * 8));
            let ids = (0..8).map(|i| chunk_id(ui, i)).collect::<Vec<_>>();
            let top = prepared.chunks[3].top + 8.0;
            let viewport = Rect::from_min_size(pos2(0.0, top), Vec2::new(800.0, 40.0));
            let drawn = |ends: SelectionEnds| {
                let plan = prepared.mount_plan(ui, viewport, ends, true);
                (0..8)
                    .filter(|&i| plan.drawn(prepared.chunks[i].section, i, ids[i]))
                    .collect::<Vec<_>>()
            };

            assert_eq!(
                drawn(SelectionEnds {
                    anchor: Some(ids[6]),
                    focus: Some(ids[1]),
                }),
                vec![1, 2, 3, 4, 5, 6],
                "a culled middle would truncate the clipboard silently"
            );
            assert_eq!(
                drawn(SelectionEnds {
                    anchor: None,
                    focus: Some(ids[5]),
                }),
                (0..8).collect::<Vec<_>>(),
                "an end outside the diff could be on either side of it"
            );
            assert_eq!(
                drawn(SelectionEnds::default()),
                vec![2, 3],
                "a selection wholly outside the diff does not shape all of it"
            );
        });
    }

    /// The same for merge mode's control rows: a culled one is not drawn at
    /// all, so one holding an end, or lying between the ends of a selection
    /// being copied, has to be drawn wherever it is.
    #[test]
    fn a_control_row_holding_a_selection_end_stays_drawn() {
        egui::__run_test_ui(|ui| {
            let spans = spaced_spans(50, 2);
            let rows = numbered_rows(spans.last().unwrap().end);
            let prepared = layout_with(
                &rows,
                Sections::Hunks {
                    spans: &spans,
                    control_height: 32.0,
                },
                16,
            );
            let viewport = Rect::from_min_size(pos2(0.0, 8.0), Vec2::new(800.0, 64.0));
            let drawn = |ends: SelectionEnds, copying: bool| {
                let plan = prepared.mount_plan(ui, viewport, ends, copying);
                let controls = (0..50)
                    .filter(|&s| plan.control_drawn(s, ui))
                    .collect::<Vec<_>>();
                let chunks = (0..50)
                    .filter(|&i| plan.drawn(prepared.chunks[i].section, i, chunk_id(ui, i)))
                    .collect::<Vec<_>>();
                (controls, chunks)
            };

            let (controls, _) = drawn(SelectionEnds::default(), false);
            assert_eq!(controls, vec![0, 1, 2], "the viewport and its overscan");
            let far = SelectionEnds {
                anchor: Some(control_id(ui, 40)),
                focus: Some(control_id(ui, 40)),
            };
            assert_eq!(drawn(far, false).0, vec![0, 1, 2, 40]);

            let spanning = SelectionEnds {
                anchor: Some(control_id(ui, 20)),
                focus: Some(chunk_id(ui, 23)),
            };
            let (controls, chunks) = drawn(spanning, true);
            assert_eq!(controls, vec![0, 1, 2, 20, 21, 22, 23]);
            assert_eq!(chunks, vec![0, 1, 20, 21, 22, 23]);
        });
    }

    #[test]
    fn a_hunk_location_can_still_be_copied_after_scrolling_it_out_of_view() {
        let ctx = Context::default();
        let prepared = layout_with(
            &numbered_rows(300),
            Sections::Hunks { spans: &spaced_spans(100, 2), control_height: 32.0 },
            80,
        );
        let pass = |offset, events| {
            let mut first = Rect::NOTHING;
            let mut output = ctx.run_ui(with_events(events), |ui| {
                egui::ScrollArea::vertical().vertical_scroll_offset(offset).show_viewport(ui, |ui, viewport| {
                    diff_region(ui);
                    prepared.show_viewport(ui, viewport, 7.0, |ui, n| {
                        let label = hunk_location(ui, format!("location {n}").into());
                        if n == 0 {
                            first = label.rect;
                        }
                    });
                });
            });
            output.textures_delta.clear();
            let copied = output.platform_output.commands.into_iter().find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text),
                _ => None,
            });
            (first, copied)
        };
        let (first, _) = pass(0.0, vec![]);
        let start = first.left_center() + Vec2::X;
        let end = first.right_center() - Vec2::X;
        pass(0.0, vec![Event::PointerMoved(start), press(start, true)]);
        pass(0.0, vec![Event::PointerMoved(end)]);
        pass(0.0, vec![press(end, false)]);
        let (_, selected) = pass(0.0, vec![Event::Copy]);
        assert_eq!(selected.as_deref(), Some("location 0"));
        let (hidden, _) = pass(3200.0, vec![]);
        assert!(hidden.is_positive() && hidden.bottom() < 0.0);
        assert_eq!(pass(3200.0, vec![Event::Copy]).1, selected);
    }

    #[test]
    fn the_diff_is_one_tab_stop_however_many_chunks_it_has() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let rows = numbered_rows(PREPARED_CHUNK_ROWS * 8);
        let mut sentinel = None;
        let pass = |input: RawInput, sentinel: &mut Option<Id>| {
            let mut output = ctx.run_ui(input, |ui| {
                let prepared = layout(&rows);
                diff_region(ui);
                let viewport = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(800.0, 400.0));
                show(&prepared, ui, viewport, 7.0);
                *sentinel = Some(ui.button("after").id);
            });
            output.textures_delta.clear();
            output.platform_output.accesskit_update
        };

        let initial = pass(small_screen(), &mut sentinel).expect("AccessKit tree update");
        let scroll_target = initial
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(DIFF_SCROLL_LABEL))
            .expect("named diff scroll target");
        assert_eq!(scroll_target.1.role(), crate::ui::scroll_region_role());

        let _ = pass(with_events(vec![key_press(Key::Tab)]), &mut sentinel);
        assert_eq!(ctx.memory(|m| m.focused()), Some(diff_region_id()));
        // The sentinel is what pins *exactly one* tab stop: were the chunks
        // still focusable, this Tab would land on chunk 0 instead.
        let _ = pass(with_events(vec![key_press(Key::Tab)]), &mut sentinel);
        assert_eq!(ctx.memory(|m| m.focused()), sentinel);
    }

    #[test]
    fn tab_and_activation_reach_only_visible_take_buttons() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let prepared = layout_with(
            &numbered_rows(900),
            Sections::Hunks { spans: &spaced_spans(300, 2), control_height: 32.0 },
            200,
        );
        let pass = |offset, events| {
            let mut focused = None;
            let mut clicked = None;
            let mut output = ctx.run_ui(with_events(events), |ui| {
                egui::ScrollArea::both().scroll_offset(offset).show_viewport(ui, |ui, viewport| {
                    diff_region(ui);
                    prepared.show_viewport(ui, viewport, 7.0, |ui, n| {
                        ui.horizontal(|ui| {
                            let response = take_button(ui, egui::Button::new(format!("take {n}")), true);
                            if response.has_focus() {
                                assert!(ui.is_rect_visible(response.rect), "focus reached hidden hunk {n}");
                                focused = Some(n);
                            }
                            if response.clicked() {
                                clicked = Some(n);
                            }
                        });
                    });
                });
            });
            output.textures_delta.clear();
            (focused, clicked, output.platform_output.accesskit_update.unwrap())
        };
        // Each section is 32 + 2 x 16 points. The controls before 150 are
        // mounted for overscan but clipped by the real scroll area.
        let middle = Vec2::new(0.0, 150.0 * 64.0);
        let (_, _, tree) = pass(middle, vec![]);
        ctx.memory_mut(|m| m.request_focus(diff_region_id()));
        assert_eq!(pass(middle, vec![key_press(Key::Tab)]).0, Some(150));
        assert_eq!(pass(middle, vec![key_press(Key::Space)]).1, Some(150));
        assert_eq!(pass(middle, vec![key_press(Key::Tab)]).0, Some(151));
        assert_eq!(pass(middle, vec![key_press(Key::Enter)]).1, Some(151));

        // Moving focus out of view must also revoke an existing tab stop
        // before egui converts another key event into a click.
        let (focused, clicked, _) = pass(middle + Vec2::new(0.0, 128.0), vec![key_press(Key::Space)]);
        assert_eq!((focused, clicked), (None, None));
        ctx.memory_mut(|m| m.request_focus(diff_region_id()));
        let right = middle + Vec2::new(300.0, 0.0);
        assert_eq!(pass(right, vec![key_press(Key::Tab)]).0, None);

        let button = |label| tree.nodes.iter().find(|(_, node)| node.label() == Some(label)).unwrap();
        assert!(button("take 150").1.supports_action(accesskit::Action::Click));
        assert!(button("take 149").1.supports_action(accesskit::Action::ScrollIntoView));
        assert!(!button("take 149").1.supports_action(accesskit::Action::Focus));
    }

    #[test]
    fn merge_controls_and_chunks_reach_accesskit_in_document_order() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let spans = (0..4).map(|n| n * 10..n * 10 + 6 + n).collect::<Vec<_>>();
        let rows = numbered_rows(40);
        let prepared = layout_with(
            &rows,
            Sections::Hunks { spans: &spans, control_height: 24.0 },
            16,
        );
        let mut output = ctx.run_ui(small_screen(), |ui| {
            diff_region(ui);
            let viewport = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(800.0, 400.0));
            prepared.show_viewport(ui, viewport, 7.0, |ui, _| {
                take_button(ui, egui::Button::new("take"), true);
            });
        });
        output.textures_delta.clear();

        let initial = output.platform_output.accesskit_update.expect("AccessKit tree update");
        let scroll = initial
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(DIFF_SCROLL_LABEL))
            .expect("the merge diff scroll view");
        let node = |id: &accesskit::NodeId| {
            initial
                .nodes
                .iter()
                .find(|(node_id, _)| node_id == id)
                .map(|(_, node)| node)
        };
        let owned = scroll.1.children().to_vec();
        let row_chunks = initial
            .nodes
            .iter()
            .filter(|(_, node)| {
                node.role() == accesskit::Role::Label
                    && node.value().is_some_and(|value| value.starts_with("row "))
            })
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        assert_eq!(row_chunks.len(), spans.len());
        assert!(
            row_chunks.iter().all(|id| owned.contains(id)),
            "merge-mode chunk labels are outside the diff scroll view",
        );
        // In document order: each control row, then the rows it acts on.
        let takes = owned
            .iter()
            .map(|id| {
                node(id).is_some_and(|row| {
                    row.children()
                        .iter()
                        .filter_map(node)
                        .any(|child| child.label() == Some("take") || child.value() == Some("take"))
                })
            })
            .collect::<Vec<_>>();
        assert_eq!(
            takes,
            [true, false].repeat(spans.len()),
            "control rows are missing from the scroll view or out of order",
        );
    }

    #[test]
    fn keyboard_focus_outlives_the_chunk_it_scrolled_past() {
        let ctx = Context::default();
        let rows = numbered_rows(PREPARED_CHUNK_ROWS * 8);
        ctx.memory_mut(|m| m.request_focus(diff_region_id()));

        // Two passes: `recently_gained_focus` shields the first from the
        // dead-man's-switch (memory/mod.rs:632-634), so only the second proves
        // the id was re-registered rather than merely not yet reaped.
        for _ in 0..2 {
            let mut output = ctx.run_ui(small_screen(), |ui| {
                let prepared = layout(&rows);
                diff_region(ui);
                // Parked at the bottom, so chunk 0 -- and every chunk but the
                // last -- is culled.
                let top = prepared.chunks[7].top;
                show(
                    &prepared,
                    ui,
                    Rect::from_min_size(pos2(0.0, top), Vec2::new(800.0, 40.0)),
                    7.0,
                );
            });
            output.textures_delta.clear();
            assert_eq!(ctx.memory(|m| m.focused()), Some(diff_region_id()));
        }
    }

    #[test]
    fn page_keys_scroll_the_diff_while_the_focused_row_is_off_screen() {
        let ctx = Context::default();
        ctx.all_styles_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
        let rows = numbered_rows(PREPARED_CHUNK_ROWS * 8);
        ctx.memory_mut(|m| m.request_focus(diff_region_id()));
        let mut offset = 0.0;

        // Three passes: one to lay the diff out, one to press the key, and one
        // for the scroll to land. `ScrollArea` is animated by default and a
        // zero-length `ScrollAnimation` still finishes on the *following*
        // frame, not the one that asked (`scroll_area.rs:1141-1161`), so the
        // offset a two-pass test reads is always the one from before the key.
        for pass in 0..3 {
            let input = if pass == 1 {
                with_events(vec![key_press(Key::PageDown)])
            } else {
                small_screen()
            };
            let mut output = ctx.run_ui(input, |ui| {
                let prepared = layout(&rows);
                let out = egui::ScrollArea::vertical().show_viewport(ui, |ui, viewport| {
                    diff_region(ui);
                    show(&prepared, ui, viewport, 7.0);
                });
                offset = out.state.offset.y;
            });
            output.textures_delta.clear();
        }
        assert!(offset > 0.0, "PageDown scrolled the enclosing ScrollArea");
    }

    #[test]
    fn clicking_the_diff_focuses_the_scroll_region() {
        let ctx = Context::default();
        let rows = numbered_rows(PREPARED_CHUNK_ROWS * 2);
        let at = pos2(40.0, 40.0);
        let passes = [
            with_events(vec![Event::PointerMoved(at)]),
            with_events(vec![Event::PointerMoved(at), press(at, true)]),
            with_events(vec![press(at, false)]),
        ];
        for input in passes {
            let mut output = ctx.run_ui(input, |ui| {
                let prepared = layout(&rows);
                diff_region(ui);
                show(
                    &prepared,
                    ui,
                    Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(800.0, 400.0)),
                    7.0,
                );
            });
            output.textures_delta.clear();
        }
        assert_eq!(ctx.memory(|m| m.focused()), Some(diff_region_id()));
    }

    #[test]
    fn pressing_outside_the_diff_releases_its_selection_ends() {
        let ctx = Context::default();
        // Short on purpose. A chunk is up to 192 rows tall, so a full-size one
        // reaches past the bottom of any test window and there is no "outside"
        // left to press: the label below would be drawn over the diff rather
        // than beside it, and the press would still land on chunk 0.
        let rows = numbered_rows(4);
        let inside = pos2(40.0, 8.0);
        let outside = pos2(40.0, 380.0);
        let mut key = None;
        let mut chunk = None;
        let pass = |input: RawInput, key: &mut Option<Id>, chunk: &mut Option<Id>| {
            let mut output = ctx.run_ui(input, |ui| {
                let prepared = layout(&rows);
                diff_region(ui);
                show(
                    &prepared,
                    ui,
                    Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(800.0, 400.0)),
                    7.0,
                );
                *key = Some(selection_key(ui));
                *chunk = Some(chunk_id(ui, 0));
                // Something else selectable, at the bottom of the window.
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(Rect::from_min_size(
                        pos2(0.0, 370.0),
                        Vec2::new(200.0, 20.0),
                    )),
                    |ui| {
                        ui.label("elsewhere");
                    },
                );
            });
            output.textures_delta.clear();
        };

        pass(
            with_events(vec![Event::PointerMoved(inside)]),
            &mut key,
            &mut chunk,
        );
        pass(
            with_events(vec![Event::PointerMoved(inside), press(inside, true)]),
            &mut key,
            &mut chunk,
        );
        let ends = |key: Option<Id>| ctx.data(|d| d.get_temp::<SelectionEnds>(key.unwrap()));
        assert_eq!(
            ends(key),
            Some(SelectionEnds {
                anchor: chunk,
                focus: chunk,
            })
        );

        pass(
            with_events(vec![press(inside, false)]),
            &mut key,
            &mut chunk,
        );
        pass(
            with_events(vec![Event::PointerMoved(outside), press(outside, true)]),
            &mut key,
            &mut chunk,
        );
        assert_eq!(
            ends(key),
            Some(SelectionEnds::default()),
            "a press outside the diff hands its ends back"
        );
    }

    #[test]
    fn osc8_targets_are_plain_text_without_an_opener_and_document_provenance() {
        for target in ["file:///repo/dev/fd/13", "file:///repo/main.rs", "https://example.test/a"] {
            let ctx = Context::default();
            let data = format!("\x1b]8;;{target}\x1b\\line 13\x1b]8;;\x1b\\");
            let rows = ansi::parse(data.as_bytes());
            assert_eq!(rows[0].spans[0].link.as_deref(), Some(target));
            let prepared = layout(&rows);
            let pass = |events| {
                let mut output = ctx.run_ui(with_events(events), |ui| {
                    show(&prepared, ui, ui.max_rect(), 7.0);
                });
                output.textures_delta.clear();
                assert!(!output.platform_output.commands.iter().any(|command| {
                    matches!(command, egui::OutputCommand::OpenUrl(_))
                }));
                output.platform_output.cursor_icon
            };
            // egui resolves hover against the preceding pass's widgets.
            let at = pos2(6.0, 6.0);
            pass(vec![]);
            assert_eq!(pass(vec![Event::PointerMoved(at)]), egui::CursorIcon::Text);
            pass(vec![press(at, true)]);
            pass(vec![press(at, false)]);
        }
    }

    /// One pass of the production shape: the region, then every chunk, with a
    /// window small enough that only the first chunk is painted.
    fn accesskit_pass(
        ctx: &Context,
        prepared: &PreparedLayout,
        input: RawInput,
    ) -> accesskit::TreeUpdate {
        accesskit_pass_at(ctx, prepared, input, 0.0)
    }

    fn accesskit_pass_at(
        ctx: &Context,
        prepared: &PreparedLayout,
        input: RawInput,
        viewport_top: f32,
    ) -> accesskit::TreeUpdate {
        let mut output = ctx.run_ui(input, |ui| {
            diff_region(ui);
            show(
                prepared,
                ui,
                Rect::from_min_size(pos2(0.0, viewport_top), Vec2::new(800.0, 400.0)),
                7.0,
            );
        });
        output.textures_delta.clear();
        output
            .platform_output
            .accesskit_update
            .expect("AccessKit tree update")
    }

    #[test]
    fn the_whole_diff_reaches_accesskit_while_only_the_viewport_is_drawn() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let rows = numbered_rows(PREPARED_CHUNK_ROWS * 8);
        let prepared = layout(&rows);
        let update = accesskit_pass(&ctx, &prepared, small_screen());

        let labels = update
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == accesskit::Role::Label)
            .count();
        assert_eq!(
            labels, 8,
            "every chunk is reachable, not just the drawn ones"
        );

        let region = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(RENDERED_DIFF_LABEL))
            .expect("the region node");
        let scroll = region
            .1
            .children()
            .iter()
            .find_map(|id| update.nodes.iter().find(|(node_id, _)| node_id == id))
            .filter(|(_, node)| node.role() == crate::ui::scroll_region_role())
            .expect("the region's scroll view");
        let text = scroll
            .1
            .children()
            .iter()
            .filter_map(|id| update.nodes.iter().find(|(node_id, _)| node_id == id))
            .filter(|(_, node)| node.role() == accesskit::Role::Label)
            .filter_map(|(_, node)| node.value())
            .collect::<Vec<_>>()
            .join("\n");
        let expected = (0..rows.len())
            .map(|row| format!("row {row}"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            text, expected,
            "no row is unreachable because it is off screen"
        );
    }

    #[test]
    fn a_new_layout_seeds_accesskit_in_the_final_multipass_output() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let rows = numbered_rows(PREPARED_CHUNK_ROWS * 8);
        let prepared = layout(&rows);
        let mut output = ctx.run_ui(small_screen(), |ui| {
            diff_region(ui);
            show(
                &prepared,
                ui,
                Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(800.0, 400.0)),
                7.0,
            );
            if ui.ctx().current_pass_index() == 0 {
                ui.ctx()
                    .request_discard("exercise the final AccessKit pass");
            }
        });
        assert_eq!(output.platform_output.num_completed_passes, 2);
        let update = output
            .platform_output
            .accesskit_update
            .take()
            .expect("AccessKit tree update");
        output.textures_delta.clear();
        let labels = update
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == accesskit::Role::Label)
            .count();
        assert_eq!(
            labels, 8,
            "the discarded seed pass was not repeated in the delivered update"
        );
    }

    #[test]
    fn only_the_drawn_chunks_build_text_runs() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let rows = numbered_rows(PREPARED_CHUNK_ROWS * 8);
        let prepared = layout(&rows);
        let update = accesskit_pass(&ctx, &prepared, small_screen());

        let runs = update
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == accesskit::Role::TextRun)
            .count();
        // Only chunk 0 intersects a 400px window, and one rendered line is one
        // galley row -- delta does the wrapping, not egui.
        assert_eq!(runs, PREPARED_CHUNK_ROWS);
        assert!(
            runs < rows.len(),
            "the whole diff is not laid into the tree"
        );
    }

    #[test]
    fn every_chunk_advertises_scroll_into_view() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let rows = numbered_rows(PREPARED_CHUNK_ROWS * 8);
        let prepared = layout(&rows);
        let update = accesskit_pass(&ctx, &prepared, small_screen());

        let chunks = update
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == accesskit::Role::Label)
            .collect::<Vec<_>>();
        assert_eq!(chunks.len(), 8);
        assert!(
            chunks
                .iter()
                .all(|(_, node)| node.supports_action(accesskit::Action::ScrollIntoView)),
            "without this the macOS adapter never offers AXScrollToVisible"
        );
    }

    #[test]
    fn scrolling_a_chunk_into_view_moves_the_viewport() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        ctx.all_styles_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
        let rows = numbered_rows(PREPARED_CHUNK_ROWS * 8);
        let mut last = None;
        let mut offset = 0.0;
        // Both outputs travel out through parameters: a closure that captured
        // either of them mutably could not be read between the two passes.
        let pass = |input: RawInput, last: &mut Option<Id>, offset: &mut f32| {
            let mut output = ctx.run_ui(input, |ui| {
                let prepared = layout(&rows);
                let out = egui::ScrollArea::vertical().show_viewport(ui, |ui, viewport| {
                    diff_region(ui);
                    *last = Some(chunk_id(ui, 7));
                    show(&prepared, ui, viewport, 7.0);
                });
                *offset = out.state.offset.y;
            });
            output.textures_delta.clear();
        };

        pass(small_screen(), &mut last, &mut offset);
        assert_eq!(offset, 0.0);
        let target = last.unwrap().accesskit_id();
        pass(
            with_events(vec![Event::AccessKitActionRequest(
                accesskit::ActionRequest {
                    action: accesskit::Action::ScrollIntoView,
                    target_tree: accesskit::TreeId::ROOT,
                    target_node: target,
                    data: None,
                },
            )]),
            &mut last,
            &mut offset,
        );
        // One more, for the same reason as in
        // `page_keys_scroll_the_diff_while_the_focused_row_is_off_screen`: an
        // animated `ScrollArea` moves on the frame after the one that asked.
        pass(small_screen(), &mut last, &mut offset);
        assert!(
            offset > 0.0,
            "an off-screen chunk can scroll itself into view"
        );
    }

    #[test]
    fn the_diff_region_is_named_once_and_the_chunks_carry_their_text() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let secret = "the complete diff must not become the accessibility name";
        let rows = [Line {
            spans: vec![span(secret, None)],
            fill_to_eol: None,
        }];
        let prepared = layout(&rows);
        let update = accesskit_pass(&ctx, &prepared, small_screen());

        let named = |what: &str| {
            update
                .nodes
                .iter()
                .filter(|(_, node)| node.label() == Some(what))
                .collect::<Vec<_>>()
        };
        let region = named(RENDERED_DIFF_LABEL);
        assert_eq!(region.len(), 1, "the region is named exactly once");
        let scroll = named(DIFF_SCROLL_LABEL);
        assert_eq!(scroll.len(), 1);
        assert_eq!(scroll[0].1.role(), crate::ui::scroll_region_role());
        let bounds = scroll[0].1.bounds().expect("scroll view bounds");
        assert_eq!((bounds.x0, bounds.y0), (0.0, 0.0));
        assert_eq!((bounds.x1, bounds.y1), (800.0, 400.0));
        assert!(
            update
                .nodes
                .iter()
                .all(|(_, node)| node.label() != Some(secret)),
            "the diff is the content of the chunks, never anyone's name"
        );

        let chunks = update
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == accesskit::Role::Label)
            .collect::<Vec<_>>();
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].1.value(), Some(secret));
        assert_eq!(region[0].1.children(), &[scroll[0].0]);
        assert!(
            scroll[0].1.children().contains(&chunks[0].0),
            "the semantic scroll view does not own its rendered chunks"
        );
    }

    /// A scroll-only AccessKit pass must stay proportional to the viewport,
    /// not to a diff that can be tens of megabytes long.
    #[test]
    fn large_diff_accesskit_scroll_updates_only_viewport_scale_text() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let rows = numbered_rows(PREPARED_CHUNK_ROWS * 128);
        let prepared = layout(&rows);

        let initial = accesskit_pass(&ctx, &prepared, small_screen());
        let initial_bytes = initial
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == accesskit::Role::Label)
            .filter_map(|(_, node)| node.value())
            .map(str::len)
            .sum::<usize>();
        assert!(
            initial_bytes > 100_000,
            "the workload fixture is too small: {initial_bytes} bytes"
        );

        // The retained layout is the important part: rebuilding it would make
        // this a new accessibility generation and correctly seed every node.
        let update = accesskit_pass_at(&ctx, &prepared, small_screen(), prepared.height / 2.0);
        let submitted_chunks = update
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == accesskit::Role::Label)
            .collect::<Vec<_>>();
        let submitted_bytes = submitted_chunks
            .iter()
            .filter_map(|(_, node)| node.value())
            .map(str::len)
            .sum::<usize>();

        // A 400 px viewport and its overscan span 1,200 px, which touches at
        // most two 3,072 px chunks; the previous pass's set can add two more.
        // This bound is independent of the 128-chunk input.
        assert!(
            submitted_chunks.len() <= 4,
            "submitted {} of {} chunks again",
            submitted_chunks.len(),
            prepared.chunk_count(),
        );
        assert!(
            submitted_bytes * 16 < initial_bytes,
            "scroll update copied {submitted_bytes} of {initial_bytes} bytes"
        );

        let region = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(RENDERED_DIFF_LABEL))
            .expect("the retained diff region");
        let scroll = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(DIFF_SCROLL_LABEL))
            .expect("the retained diff scroll view");
        assert_eq!(region.1.children(), &[scroll.0]);
        assert_eq!(
            scroll.1.children().len(),
            prepared.chunk_count(),
            "off-screen chunks stopped being children of the diff scroll view",
        );
    }

    #[test]
    fn accesskit_pause_does_not_reseed_large_diff_on_resume() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let rows = numbered_rows(PREPARED_CHUNK_ROWS * 128);
        let prepared = layout(&rows);

        let initial = accesskit_pass(&ctx, &prepared, small_screen());
        let initial_chunks = initial
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == accesskit::Role::Label)
            .count();
        assert_eq!(initial_chunks, prepared.chunk_count());

        // Simulate ReaderTree pausing AccessKit for one frame (as happens
        // during pointer hover or rapid scroll).
        note_accesskit_paused(&ctx);
        let mut paused_pass = ctx.run_ui(small_screen(), |_ui| {});
        paused_pass.textures_delta.clear();

        // Resuming on the same retained layout must not re-seed every chunk.
        let resumed = accesskit_pass(&ctx, &prepared, small_screen());
        let resumed_chunks = resumed
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == accesskit::Role::Label)
            .count();
        assert!(
            resumed_chunks <= 4,
            "resuming after an AccessKit pause re-seeded {resumed_chunks} of {} chunks",
            prepared.chunk_count()
        );
    }

    #[test]
    fn matching_rows_respects_wrap_marks_sections_and_non_overlapping_parity() {
        let marks = WrapMarks::default();
        // Punctuation alone (e.g. a trailing "!" without the wrap symbol) must
        // not falsely join two adjacent rows, while an actual wrap symbol does.
        let rows = [
            Line { spans: vec![span(" 1 │ foo!  ", None)], fill_to_eol: None },
            Line { spans: vec![span(" 2 │ bar   ", None)], fill_to_eol: None },
            Line { spans: vec![span(" 3 │ alpha↴", None)], fill_to_eol: None },
            Line { spans: vec![span("   │  …beta", None)], fill_to_eol: None },
            Line { spans: vec![span(" 4 │ ===   ", None)], fill_to_eol: None },
            Line { spans: vec![span(" 5 │ hidden-match", None)], fill_to_eol: None },
        ];
        // Build a layout that only includes rows 0..5 (excluding row 5 as in
        // merge mode where rows outside hunks are not drawn).
        let ctx = Context::default();
        let palette = Palette::from_tokens(&Tokens::dark());
        let prepared = prepare_layout(
            Arc::from(rows),
            0..6,
            Sections::Hunks {
                spans: std::slice::from_ref(&(0..5)),
                control_height: 0.0,
            },
            40,
            FontId::monospace(12.5),
            &palette,
            row_height(17.0, 1.0),
        );
        let cols = || [(0..6, [5..11, 11..11])];
        assert!(
            prepared.matching_rows("foobar", cols(), &marks).is_empty(),
            "punctuation '!' must not be treated as a wrap mark"
        );
        let wrapped = prepared.matching_rows("alphabeta", cols(), &marks);
        assert_eq!(wrapped.len(), 1);
        assert_eq!(wrapped[0].rows, 2..4);
        assert!(
            prepared.matching_rows("hidden-match", cols(), &marks).is_empty(),
            "rows outside drawn sections must not produce Find matches"
        );
        // Non-overlapping match parity: "===" has exactly one "==" match.
        assert_eq!(prepared.matching_rows("==", cols(), &marks).len(), 1);

        // match_x_range returns an ordered pixel span for a drawn row.
        ctx.set_fonts(crate::fonts::test_definitions());
        ctx.begin_pass(small_screen());
        let x = prepared
            .match_x_range(&ctx, 0, " 1 │ ".len().." 1 │ foo".len())
            .expect("drawn row has a visual x range");
        ctx.end_pass().textures_delta.clear();
        assert!(x[1] > x[0], "match span must have positive width: {x:?}");
    }

    #[test]
    fn horizontal_arrows_scroll_wide_diff() {
        let ctx = Context::default();
        let rows = [Line {
            spans: vec![span(&"x".repeat(300), None)],
            fill_to_eol: None,
        }];
        let prepared = layout(&rows);
        let mut offset_x = 0.0;
        let run = |input: egui::RawInput, offset_x: &mut f32| {
            let mut output = ctx.run_ui(input, |ui| {
                let out = egui::ScrollArea::both().show_viewport(ui, |ui, viewport| {
                    diff_region(ui);
                    show(&prepared, ui, viewport, 7.0);
                });
                *offset_x = out.state.offset.x;
            });
            output.textures_delta.clear();
        };
        run(small_screen(), &mut offset_x);
        ctx.memory_mut(|m| m.request_focus(diff_region_id()));
        run(small_screen(), &mut offset_x);
        run(
            with_events(vec![Event::Key {
                key: Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]),
            &mut offset_x,
        );
        run(small_screen(), &mut offset_x);
        assert!(offset_x > 0.0, "ArrowRight should scroll wide diff horizontally, got {offset_x}");
    }
}
