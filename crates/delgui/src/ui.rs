//! The handful of styled controls the app is built from.
//!
//! These exist so that "primary action", "quiet action" and "mode switch" are
//! decisions made once rather than re-derived at each call site -- which is how
//! the first version ended up drawing its one important button with the same
//! weight as a checkbox.

use egui::containers::menu::MenuButton;
use egui::style::Widgets;
use egui::{
    Align, Align2, Button, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke, TextStyle,
    Ui, Vec2,
};

use crate::theme::{CHORD, MICRO, STRONG, Tokens, radius};

/// The palette matching whatever theme egui resolved for this frame. Read from
/// the live visuals rather than stored, so an OS appearance change lands
/// immediately and without a copy of the theme state in the app.
pub fn tokens(ui: &Ui) -> Tokens {
    if ui.visuals().dark_mode {
        Tokens::dark()
    } else {
        Tokens::light()
    }
}

pub fn strong(text: impl Into<String>) -> RichText {
    RichText::new(text).text_style(TextStyle::Name(STRONG.into()))
}

/// Uppercase tags -- `BASELINE`, `PASTED`. egui has no small-caps, so the shape
/// comes from the string itself. Capitals are drawn to stand before small
/// letters and crowd each other at this size, so they are set a little apart.
pub fn micro(ui: &Ui, text: impl AsRef<str>) -> RichText {
    let style = TextStyle::Name(MICRO.into());
    let spacing = style.resolve(ui.style()).size * 0.05;
    RichText::new(text.as_ref().to_uppercase()).text_style(style).extra_letter_spacing(spacing)
}

/// The title of a dialog, a drawer or an empty region: larger than the text
/// below it, and never fainter.
pub fn heading(t: &Tokens, text: impl Into<String>) -> RichText {
    RichText::new(text).text_style(TextStyle::Heading).color(t.text_primary)
}

pub fn chord(text: impl Into<String>) -> RichText {
    RichText::new(text).text_style(TextStyle::Name(CHORD.into()))
}

pub fn small(text: impl Into<String>) -> RichText {
    RichText::new(text).text_style(TextStyle::Small)
}

/// A text on one line, however long that is, to be measured before it is drawn.
pub fn laid_out(ui: &Ui, text: impl Into<egui::WidgetText>) -> std::sync::Arc<egui::Galley> {
    text.into().into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, TextStyle::Body)
}

/// How wide a text is on one line.
pub fn text_width(ui: &Ui, text: impl Into<egui::WidgetText>) -> f32 {
    laid_out(ui, text).size().x
}

/// The room a button with this label takes.
pub fn button_width(ui: &Ui, label: &str) -> f32 {
    (text_width(ui, label) + 2.0 * ui.spacing().button_padding.x).max(26.0)
}

/// `text` in at most `width` points, in the look that `dress` gives it.
///
/// A longer one loses its middle: the start of a file's name says what it belongs
/// to, and the end which one it is and of what kind. If a folder follows the name,
/// as in "name — folder", it is the folder that is cut first, but not its end,
/// which tells two folders apart.
/// Group `text` into user-perceived grapheme clusters so middle truncation
/// never splits a decomposed accent (macOS NFD), regional-indicator flag or
/// ZWJ emoji sequence across `…`.
fn grapheme_clusters(text: &str) -> Vec<&str> {
    use unicode_width::UnicodeWidthChar as _;

    let is_flag = |c: char| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c);
    let mut clusters = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let mut end = first.len_utf8();
        let mut flag_waiting = is_flag(first);
        let mut after_zwj = first == '\u{200d}';
        while end < rest.len() {
            let Some(next) = rest[end..].chars().next() else { break };
            if flag_waiting && is_flag(next) {
                end += next.len_utf8();
                flag_waiting = false;
                continue;
            }
            if after_zwj {
                end += next.len_utf8();
                after_zwj = next == '\u{200d}';
                flag_waiting = false;
                continue;
            }
            if next == '\u{200d}' {
                end += next.len_utf8();
                after_zwj = true;
                flag_waiting = false;
                continue;
            }
            if next.width() == Some(0) || matches!(next, '\u{1F3FB}'..='\u{1F3FF}') {
                end += next.len_utf8();
                flag_waiting = false;
                continue;
            }
            break;
        }
        let (cluster, after) = rest.split_at(end);
        clusters.push(cluster);
        rest = after;
    }
    clusters
}

pub fn shortened(ui: &Ui, text: &str, width: f32, dress: impl Fn(String) -> RichText) -> String {
    const END_OF_FOLDER: usize = 8;
    let fits = |text: &str| text_width(ui, dress(text.to_owned())) <= width;
    if fits(text) {
        return text.to_owned();
    }
    let clusters = grapheme_clusters(text);
    // Split on the *last* `" — "` so a filename containing `" — "` is not cut as a folder.
    let name = text.rsplit_once(" — ").map_or(0, |(name, _)| grapheme_clusters(name).len() + 3);
    let cut = |kept: usize| {
        let start = kept.div_ceil(2).max(name.min(kept.saturating_sub(END_OF_FOLDER)));
        let (start, end) = (&clusters[..start], &clusters[clusters.len() - (kept - start)..]);
        let mut out = String::new();
        for cluster in start {
            out.push_str(cluster);
        }
        out.push('…');
        for cluster in end {
            out.push_str(cluster);
        }
        out
    };
    // One cluster more makes it wider, so the longest that fits can be searched for by halves.
    let (mut fitting, mut too_long) = (0, clusters.len());
    while fitting + 1 < too_long {
        let kept = usize::midpoint(fitting, too_long);
        if fits(&cut(kept)) { fitting = kept } else { too_long = kept }
    }
    cut(fitting)
}

/// The name of a file or a panel in at most `width` points, and `place`, the whole
/// path, as its tooltip. A screen reader gets both, and never the shortened name.
pub fn name(ui: &mut Ui, text: &str, place: &str, width: f32, dress: impl Fn(String) -> RichText) -> egui::Response {
    let shown = shortened(ui, text, width, &dress);
    let label = egui::Label::new(dress(shown.clone())).extend();
    // Half a name is no use to copy.
    let response = ui.add(if shown == text { label } else { label.selectable(false) });
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, ui.is_enabled(), text));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        if place != text {
            node.set_description(place);
        }
    });
    response.on_hover_text(place)
}

/// The least width at which what is left of a long name still tells two files apart,
/// about a dozen letters.
pub fn least_name_width(ui: &Ui) -> f32 {
    7.5 * ui.style().text_styles[&TextStyle::Body].size
}

/// How high a row of words and buttons across the window is.
pub fn strip_height(ui: &Ui) -> f32 {
    ui.spacing().interact_size.y.max(ui.text_style_height(&TextStyle::Body) + 12.0)
}

/// The place for a row that scrolls sideways when it is too long.
///
/// Its scrollbar hangs out below, in the gap that every row has there. A row that
/// grew by the bar would push everything under it, and in a small window out of it.
pub fn lane(ui: &mut Ui, size: Vec2) -> Ui {
    let place = ui.allocate_space(size).1;
    ui.new_child(egui::UiBuilder::new().max_rect(place).layout(egui::Layout::top_down(Align::Min)))
}

/// A raised surface with a border: panels, the diff, the settings sections.
pub fn card(t: &Tokens, fill: Color32, outlined: bool) -> Frame {
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(
            1.0,
            if outlined { t.accent } else { t.border_subtle },
        ))
        .corner_radius(radius::CARD)
}

/// Add a button that shows no frame until it is pointed at, or is switched `on`.
///
/// The frame is there, drawn in nothing. Leaving it out, which is what
/// `Button::frame_when_inactive(false)` does, also takes the width of the border
/// off the button's size: it then grows under the pointer and pushes its
/// neighbours, down to the diff.
pub fn quiet<R>(ui: &mut Ui, on: bool, add: impl FnOnce(&mut Ui) -> R) -> R {
    dressed(ui, |widgets| {
        if !on {
            widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            widgets.inactive.bg_stroke.color = Color32::TRANSPARENT;
        }
    }, add)
}

/// Add a control in other colours than the theme's.
///
/// The colours are swapped and put back rather than kept in a `ui.scope`, which
/// would give the control another id than the one its place in the row has.
fn dressed<R>(ui: &mut Ui, dress: impl FnOnce(&mut Widgets), add: impl FnOnce(&mut Ui) -> R) -> R {
    let themed = ui.visuals().widgets.clone();
    let widgets = &mut ui.visuals_mut().widgets;
    // The ring says where the keyboard is; an accent border inside it would be
    // a second line saying the same.
    widgets.active.bg_stroke.color = widgets.hovered.bg_stroke.color;
    dress(widgets);
    let added = add(ui);
    ui.visuals_mut().widgets = themed;
    added
}

/// Mark the control the keyboard is on with a ring around it. `corner` is the
/// control's own radius, so that the ring runs parallel to it.
///
/// The gap is for the blue button, whose fill is nearly the colour of the ring.
pub fn focus_ring(ui: &Ui, response: &egui::Response, corner: CornerRadius) {
    ring(ui, response, corner, 1);
}

fn ring(ui: &Ui, response: &egui::Response, corner: CornerRadius, gap: u8) {
    const WIDTH: u8 = 2;
    if response.has_focus() {
        let reach = f32::from(gap + WIDTH);
        // A panel or a scroll area cuts off whatever is outside it, and many a
        // control starts right at that edge.
        let mut painter = ui.painter().clone();
        painter.set_clip_rect(ui.clip_rect().expand(reach));
        painter.rect_stroke(
            response.rect.expand(reach),
            corner + (gap + WIDTH),
            Stroke::new(f32::from(WIDTH), tokens(ui).accent),
            egui::StrokeKind::Inside,
        );
    }
}

/// Add a button that keeps the theme's own frame, with the ring around it while the
/// keyboard is on it.
pub fn ringed(ui: &mut Ui, corner: CornerRadius, add: impl FnOnce(&mut Ui) -> egui::Response) -> egui::Response {
    let response = dressed(ui, |_| {}, add);
    focus_ring(ui, &response, corner);
    response
}

/// One line of a menu. Of the line the keyboard is on egui changes only the fill,
/// by a shade that is easily missed.
pub fn menu_item(ui: &mut Ui, label: impl Into<egui::WidgetText>) -> egui::Response {
    ringed(ui, radius::CONTROL, |ui| ui.button(label.into()))
}

/// Add a field to type in, with the ring around it while the keyboard is in it. The
/// line egui draws along its edge then would say the same a second time.
pub fn typed(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> egui::Response) -> egui::Response {
    let line = std::mem::take(&mut ui.visuals_mut().selection.stroke.width);
    let response = ringed(ui, radius::CONTROL, add);
    ui.visuals_mut().selection.stroke.width = line;
    response
}

/// Add a line to type in, as high as the controls beside it and with its text as far
/// from the edge. By itself egui makes it only as high as its text.
pub fn text_line(ui: &mut Ui, enabled: bool, line: egui::TextEdit<'_>) -> egui::Response {
    let height = ui.spacing().interact_size.y;
    let line = line.min_size(Vec2::new(0.0, height)).vertical_align(Align::Center)
        .margin(Vec2::new(ui.spacing().button_padding.x, 2.0));
    typed(ui, |ui| ui.add_enabled(enabled, line))
}

/// Draw the handle that resizes `panel`: a hairline along its edge with a short
/// grip, both in the accent colour while the handle is pointed at, dragged or has
/// the keyboard. `name` says what it does, for someone who cannot see it.
///
/// egui draws a line under the pointer and nothing before that, so a handle is
/// only found by someone who knows it is there. Call this after all the panels:
/// the handle lies half on the next one, which would cover it.
pub fn split_handle(
    ui: &Ui,
    panel: impl Into<egui::Id>,
    name: &str,
    value: Option<(f64, f64, f64)>,
) {
    // The id egui registers a panel's handle under.
    let Some(handle) = ui.ctx().read_response(panel.into().with("__resize")) else { return };
    ui.ctx().accesskit_node_builder(handle.id, |node| {
        node.set_role(egui::accesskit::Role::Splitter);
        node.set_label(name);
        if let Some((current, min, max)) = value {
            node.set_numeric_value(current);
            node.set_min_numeric_value(min);
            node.set_max_numeric_value(max);
        }
    });
    let t = tokens(ui);
    let (line, grip, width) = if handle.hovered() || handle.dragged() || handle.has_focus() {
        (t.accent, t.accent, 2.0)
    } else {
        (t.border_strong, t.text_muted, 1.0)
    };
    let (mut edge, mut hold) = (handle.rect.size(), Vec2::new(36.0, 4.0));
    if edge.x > edge.y {
        edge.y = width;
    } else {
        edge.x = width;
        hold = hold.yx();
    }
    let middle = handle.rect.center();
    ui.painter().rect_filled(egui::Rect::from_center_size(middle, edge), 0.0, line);
    ui.painter().rect_filled(egui::Rect::from_center_size(middle, hold), 2.0, grip);
}

/// The one action the app is for. Filled, so nothing else on screen competes.
/// `shortcut` may be empty.
pub fn primary(ui: &mut Ui, t: &Tokens, label: &str, shortcut: &str, enabled: bool) -> bool {
    primary_among(ui, t, label, &[], shortcut, enabled)
}

/// The same for a button that at other times says one of `others`. It is as wide as the
/// widest of them, so that nothing beside it moves when the label changes.
pub fn primary_among(ui: &mut Ui, t: &Tokens, label: &str, others: &[&str], shortcut: &str, enabled: bool) -> bool {
    let widest = others.iter().map(|other| button_width(ui, other)).fold(0.0, f32::max);
    // A button puts something that grows between its two texts, and a gap on either side of it.
    let hint = if shortcut.is_empty() { 0.0 } else { text_width(ui, shortcut) + 2.0 * ui.spacing().icon_spacing };
    // A fill given to a button holds in all its states, so this one is picked
    // from the state the button is about to be drawn in.
    let pointed_at = ui.read_response(ui.next_auto_id())
        .is_some_and(|button| button.hovered() || button.is_pointer_button_down_on());
    let mut button = Button::new(RichText::new(label).color(t.on_accent))
        .fill(if enabled && ui.is_enabled() && pointed_at { t.accent_solid_hover } else { t.accent_solid })
        .stroke(Stroke::NONE)
        .corner_radius(radius::CONTROL)
        .min_size(Vec2::new(if others.is_empty() { 0.0 } else { (widest + hint).ceil() }, 28.0));
    if !shortcut.is_empty() {
        button = button.shortcut_text(RichText::new(shortcut).color(t.on_accent));
    }
    let response = ui.add_enabled(enabled, button);
    focus_ring(ui, &response, radius::CONTROL);
    response.clicked()
}

/// A button for throwing work away. Red words, and quiet otherwise, because it
/// is never the one to recommend.
pub fn discard(ui: &mut Ui, t: &Tokens, label: &str) -> bool {
    let label = RichText::new(label).color(t.danger);
    dressed(ui, |widgets| {
        // Red on the grey a button usually turns under the pointer is too weak
        // to read.
        for state in [&mut widgets.hovered, &mut widgets.active] {
            state.weak_bg_fill = t.danger_quiet;
            state.bg_stroke.color = t.danger;
        }
    }, |ui| ghost(ui, label)).clicked()
}

/// A button with a frame at rest, for the way out of a dialog: it has to look
/// like something to press without looking recommended. `shortcut` may be empty.
pub fn framed(ui: &mut Ui, t: &Tokens, label: &str, shortcut: &str) -> egui::Response {
    let mut button = Button::new(label)
        .corner_radius(radius::CONTROL)
        .min_size(Vec2::new(0.0, 28.0));
    // An empty one still takes the gap before it.
    if !shortcut.is_empty() {
        button = button.shortcut_text(shortcut);
    }
    let response = dressed(ui, |widgets| {
        widgets.inactive.weak_bg_fill = t.hover_fill;
        widgets.inactive.bg_stroke.color = t.border_strong;
        widgets.hovered.weak_bg_fill = t.active_fill;
    }, |ui| ui.add(button));
    focus_ring(ui, &response, radius::CONTROL);
    response
}

/// A button that opens a drawer, with expanded state rather than a checkbox.
pub fn disclosure(ui: &mut Ui, label: &str, expanded: bool) -> egui::Response {
    let button = Button::selectable(expanded, label)
        .frame_when_inactive(true)
        .corner_radius(radius::CONTROL)
        .min_size(Vec2::new(0.0, 26.0));
    let response = quiet(ui, expanded, |ui| ui.add(button));
    focus_ring(ui, &response, radius::CONTROL);
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::Button);
        node.clear_toggled();
        node.set_expanded(expanded);
    });
    response
}

/// The mutually exclusive baseline choice, visually identified by its letter.
pub fn baseline_chip(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    let t = tokens(ui);
    let button = Button::selectable(selected, strong(label))
        .frame_when_inactive(true)
        .corner_radius(radius::CHIP)
        .min_size(Vec2::new(24.0, 22.0));
    let response = if selected {
        quiet(ui, true, |ui| ui.add(button))
    } else {
        // A quiet outline at rest tells an inactive chip from a static badge
        // without competing with the filled baseline.
        dressed(ui, |widgets| {
            widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            widgets.inactive.bg_stroke = Stroke::new(1.0, t.border_subtle);
        }, |ui| ui.add(button))
    };
    focus_ring(ui, &response, radius::CHIP);
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::RadioButton);
        node.set_label(format!("Use panel {label} as baseline"));
    });
    response
}

/// AccessKit's macOS adapter maps `ScrollView` to `AXUnknown`. A named Group keeps
/// these regions discoverable there without changing their scrolling or focus.
pub fn scroll_region_role() -> egui::accesskit::Role {
    if cfg!(target_os = "macos") {
        egui::accesskit::Role::Group
    } else {
        egui::accesskit::Role::ScrollView
    }
}

/// Quiet by default, outlined on hover. Everything that is not the primary
/// action and not a mode.
pub fn ghost(ui: &mut Ui, label: impl Into<RichText>) -> egui::Response {
    ghost_enabled(ui, label, true)
}

/// The same, but able to go grey. A ghost button carries no frame until it is
/// hovered, so "enabled" and "disabled" are told apart by the label colour
/// alone -- which is the whole signal, and reason enough not to leave a dead
/// control at full strength.
pub fn ghost_enabled(ui: &mut Ui, label: impl Into<RichText>, enabled: bool) -> egui::Response {
    let button = Button::new(label.into().text_style(TextStyle::Body))
        .corner_radius(radius::CONTROL)
        .min_size(Vec2::new(0.0, 26.0));
    let response = quiet(ui, false, |ui| ui.add_enabled(enabled, button));
    focus_ring(ui, &response, radius::CONTROL);
    response
}

/// Explain why a disabled control cannot be used, both on pointer hover and as
/// its AccessKit description so assistive technology can read it without hovering.
pub fn disabled_reason(response: egui::Response, reason: &str) -> egui::Response {
    if !response.enabled() {
        response.ctx.accesskit_node_builder(response.id, |node| {
            node.set_description(reason);
        });
    }
    response.on_disabled_hover_text(reason)
}

/// A square, label-less button for a single glyph.
///
/// Only glyphs the font chain actually has may be passed here -- `✕` (U+2715)
/// is in none of egui's bundled fonts and came out as a tofu box, which is why
/// the app uses `×` throughout.
pub fn icon(ui: &mut Ui, glyph: &str, name: &str, tint: Option<Color32>) -> egui::Response {
    let mut text = RichText::new(glyph).text_style(TextStyle::Body);
    if let Some(c) = tint {
        text = text.color(c);
    }
    let button = Button::new(text).corner_radius(radius::CHIP).min_size(Vec2::splat(26.0));
    let response = quiet(ui, false, |ui| ui.add(button));
    focus_ring(ui, &response, radius::CHIP);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), name)
    });
    response
}

/// A quiet button that opens a menu. `name` is what a screen reader calls it.
///
/// egui draws the menu in a style of its own, so the button's does not reach it.
pub fn menu<R>(
    ui: &mut Ui,
    button: MenuButton<'_>,
    name: &str,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::Response {
    let (response, _) = quiet(ui, false, |ui| button.ui(ui, add));
    focus_ring(ui, &response, radius::CHIP);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), name)
    });
    response
}

/// A checkbox whose box can be seen while it is empty.
pub fn check(ui: &mut Ui, on: &mut bool, label: &str) -> egui::Response {
    let label = RichText::new(label).color(tokens(ui).text_primary);
    marked(ui, *on, |ui| ui.checkbox(on, label))
}

/// The same for one of several choices.
pub fn radio(ui: &mut Ui, on: bool, label: &str) -> egui::Response {
    let label = RichText::new(label).color(tokens(ui).text_primary);
    marked(ui, on, |ui| ui.radio(on, label))
}

/// Add a control that is a mark and a label.
///
/// egui draws the mark with the frame of a button. In this theme that frame is
/// a shade away from the surface, because a button also has its label, and a
/// menu takes the outline away altogether. An empty mark has nothing else, so
/// it gets an outline as strong as text, and a filled one the solid accent. Under
/// the pointer that fill darkens, towards a dark surface, so its edge brightens.
fn marked(ui: &mut Ui, on: bool, add: impl FnOnce(&mut Ui) -> egui::Response) -> egui::Response {
    let t = tokens(ui);
    let response = dressed(ui, |widgets| {
        for (state, empty_edge, edge, fill) in [
            (&mut widgets.inactive, t.text_muted, t.accent_solid, t.accent_solid),
            (&mut widgets.hovered, t.text_primary, t.accent, t.accent_solid_hover),
            (&mut widgets.active, t.text_primary, t.accent, t.accent_solid_hover),
        ] {
            let (edge, fill, mark) = if on { (edge, fill, t.on_accent) } else { (empty_edge, t.surface_sunken, t.text_primary) };
            state.bg_stroke = Stroke::new(1.0, edge);
            state.bg_fill = fill;
            state.fg_stroke = Stroke::new(1.5, mark);
            // The theme's radius would round a box this small into a radio button.
            state.corner_radius = radius::CHIP;
        }
    }, add);
    focus_ring(ui, &response, radius::CHIP);
    response
}

/// Add a slider that can be seen, called `name`, with the ring around it while the
/// keyboard is on it.
///
/// A slider is the one control whose *fill* is the affordance -- a button has
/// its label and a checkbox its mark, but a track with no contrast is just an
/// empty box. egui paints the rail with `widgets.inactive.bg_fill`
/// (`Slider::allocate_slider_space`), which [`crate::theme::visuals`] sets to
/// `surface_overlay` for every widget; the settings drawer's own ground is
/// `surface_raised`. Using `text_muted` keeps the unfilled rail above 3.0:1
/// non-text contrast in both themes while the trailing fill stays accent blue.
pub fn slider(ui: &mut Ui, t: &Tokens, name: &str, slider: egui::Slider) -> egui::Response {
    let selected = std::mem::replace(&mut ui.visuals_mut().selection.bg_fill, t.accent);
    let slider = slider.show_value(false).trailing_fill(true);
    let response = dressed(ui, |widgets| widgets.inactive.bg_fill = t.text_muted, |ui| ui.add(slider));
    ui.visuals_mut().selection.bg_fill = selected;
    focus_ring(ui, &response, radius::CONTROL);
    ui.ctx().accesskit_node_builder(response.id, |node| node.set_label(name));
    response
}

/// Add a list to choose from, called `name`, as wide as a drawer's other controls and
/// with the ring around it while the keyboard is on it.
pub fn combo<R>(
    ui: &mut Ui,
    combo: egui::ComboBox,
    name: &str,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let combo = combo.width(control_width(ui));
    // egui keeps 16 pt for the arrow. With smaller text that makes the box taller
    // than its row, and its text no longer level with the label.
    let icon = ui.spacing().icon_width;
    ui.spacing_mut().icon_width = icon.min(ui.text_style_height(&TextStyle::Button));
    let list = dressed(ui, |_| {}, |ui| combo.show_ui(ui, add));
    ui.spacing_mut().icon_width = icon;
    focus_ring(ui, &list.response, radius::CONTROL);
    ui.ctx().accesskit_node_builder(list.response.id, |node| node.set_label(name));
    list
}

/// One button of a track. The ring of a focused one has no gap: it fills the two
/// points between it and the next, which would be drawn over anything wider.
fn segment(ui: &mut Ui, on: bool, enabled: bool, label: &str) -> egui::Response {
    let button = Button::selectable(on, label)
        .frame_when_inactive(true)
        .corner_radius(radius::SEGMENT)
        .min_size(Vec2::new(0.0, 24.0));
    let response = quiet(ui, on, |ui| ui.add_enabled(enabled, button));
    ring(ui, &response, radius::SEGMENT, 0);
    response
}

/// One switch in [`segmented`].
pub struct Mode<'a> {
    pub label: &'a str,
    /// A one-word label -- "Numbers" -- does not say what it changes or that a
    /// chord does the same, so this is the tooltip, and the accessible
    /// description for anyone who never hovers.
    pub hint: String,
    pub on: &'a mut bool,
    /// Why the mode has no effect right now. It is then disabled and drawn as
    /// off, says this instead of the hint, and keeps its value for later.
    pub unavailable: Option<&'a str>,
}

/// Mode switches, grouped in a sunken track.
///
/// These are not settings -- they are the view the user is looking through, and
/// they get toggled constantly. A row of stock checkboxes said "form"; this says
/// "mode", and it is one object instead of three loose ones.
pub fn segmented(ui: &mut Ui, t: &Tokens, modes: &mut [Mode]) -> bool {
    let mut changed = false;
    Frame::new()
        // Sunken, not `surface`. The toolbar these sit in is drawn on
        // `surface_raised`, against which `surface` is a shade away and the
        // track was invisible -- so three switched-on modes read as three loud
        // separate buttons rather than as one object, and on the empty screen
        // they were the brightest thing on it, next to a Compare button that is
        // correctly disabled because there is nothing to compare.
        .fill(t.surface_sunken)
        .stroke(Stroke::new(1.0, t.border_subtle))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            // Only the x is set: `ui.horizontal` never wraps, so this frame is
            // always one row and its `item_spacing.y` is unobservable. `choice`
            // does wrap, and there the y matters -- see the comment there.
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.horizontal(|ui| {
                for Mode { label, hint, on, unavailable } in modes.iter_mut() {
                    let response = segment(ui, **on && unavailable.is_none(), unavailable.is_none(), label);
                    let hint = unavailable.unwrap_or(hint);
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.set_description(hint);
                    });
                    let response = response.on_hover_text(hint).on_disabled_hover_text(hint);
                    if response.gained_focus() {
                        response.scroll_to_me(Some(Align::Center));
                    }
                    if response.clicked() {
                        **on = !**on;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// A three-way choice where exactly one is on.
///
/// `hint` gives an option its tooltip and accessible description. A function of
/// the value rather than a third tuple field, because some option lists are
/// shared consts that `docs.rs` also reads -- `settings::GRANULARITIES` -- and
/// their shape is not this control's to change. On a disabled choice it can say
/// why, since the tooltip is there all the same.
pub fn choice<T: PartialEq + Copy>(
    ui: &mut Ui,
    t: &Tokens,
    group: &str,
    current: &mut T,
    options: &[(T, &str)],
    hint: impl Fn(T) -> Option<&'static str>,
) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(t.surface)
        .stroke(Stroke::new(1.0, t.border_subtle))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            // Both axes. The frame's inner margin is 2 and the gap between
            // buttons is 2; the theme's 8px vertical rhythm (theme.rs
            // `spacing`) is the gap *between* stacked controls, not between the
            // rows of one of them. A wrapped row is placed at
            // `min_rect.bottom() + spacing.y` in egui's `Layout`,
            // so leaving y at 8 split the segmented control into two objects
            // the moment the drawer got narrow enough to wrap.
            ui.spacing_mut().item_spacing = Vec2::splat(2.0);
            ui.horizontal_wrapped(|ui| {
                for (value, label) in options {
                    let mut response = segment(ui, *current == *value, true, label);
                    let hint = hint(*value);
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.set_role(egui::accesskit::Role::RadioButton);
                        node.set_label(format!("{group}: {label}"));
                        if let Some(hint) = hint {
                            node.set_description(hint);
                        }
                    });
                    if let Some(hint) = hint {
                        response = response.on_hover_text(hint).on_disabled_hover_text(hint);
                    }
                    if response.clicked() && *current != *value {
                        *current = *value;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// How much a message matters. In order, so that messages can be sorted by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tone {
    Info,
    /// Something the user asked for did not happen. Never fatal, always
    /// dismissible, and never in place of the diff.
    Warning,
    Error,
}

impl Tone {
    /// What a message of this tone is drawn on, outlined with and written in.
    fn colours(self, t: &Tokens) -> (Color32, Color32, Color32) {
        match self {
            Self::Info => (t.surface_raised, t.border_strong, t.text_primary),
            Self::Warning => (t.surface_raised, t.warning, t.warning),
            Self::Error => (t.danger_quiet, t.danger, t.danger),
        }
    }
}

/// One message for [`banners`].
#[derive(Clone, Copy)]
pub struct Banner<'a> {
    pub tone: Tone,
    pub text: &'a str,
    /// The button beside it, when the window can do something about it.
    pub action: Option<&'a str>,
}

/// How a message was answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pressed {
    Action,
    Dismiss,
}

/// What there is to say about the content, above it and never in its place: a
/// watcher that could not start is no reason to hide a perfectly good diff.
///
/// Every strip takes its height from the diff, so there is one, for the first
/// message, of at most `rows` rows. A button in it opens the others, and also
/// the whole of a message that did not fit. Returns which message was answered.
pub fn banners(ui: &mut Ui, t: &Tokens, banners: &[Banner], rows: usize) -> Option<(usize, Pressed)> {
    let (first, rest) = banners.split_first()?;
    let (fill, edge, fg) = first.tone.colours(t);
    let mut pressed = None;
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, edge))
        .corner_radius(radius::CONTROL)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            // The buttons follow the text, on screen and for the Tab key, so what
            // they need is measured before either is placed.
            let gap = ui.spacing().item_spacing.x;
            let beside = |ui: &Ui, more: Option<&str>| -> f32 {
                first.action.into_iter().chain(more).chain(["×"]).map(|label| gap + button_width(ui, label)).sum()
            };
            let width = ui.available_width().max(0.0);
            let mut more = (!rest.is_empty()).then(|| format!("+{} more", rest.len()));
            let mut text_width = (width - beside(ui, more.as_deref())).max(0.0);
            let mut text = cut_to(ui, first.text, fg, text_width, rows);
            if text.elided && more.is_none() {
                more = Some("Read all".to_owned());
                text_width = (width - beside(ui, more.as_deref())).max(0.0);
                text = cut_to(ui, first.text, fg, text_width, rows);
            }
            let cut = text.elided;
            let height = text.size().y.max(ui.spacing().interact_size.y)
                .max(ui.text_style_height(&TextStyle::Body) + 2.0 * ui.spacing().button_padding.y);
            let row = Layout::left_to_right(Align::Center);
            ui.allocate_ui_with_layout(Vec2::new(width, height), row, |ui| {
                ui.set_min_width(width);
                ui.allocate_ui_with_layout(Vec2::new(text_width, height), row, |ui| {
                    ui.set_min_size(Vec2::new(text_width, height));
                    announce(&ui.label(text), first.text, first.tone);
                });
                // A button that is not there still counts, so that the next
                // message has its × under the same id and the keyboard stays on it.
                if let Some(action) = first.action {
                    let button = Button::new(action).stroke(Stroke::new(1.0, edge)).corner_radius(radius::CONTROL);
                    if ringed(ui, radius::CONTROL, |ui| ui.add(button)).clicked() {
                        pressed = Some((0, Pressed::Action));
                    }
                } else {
                    ui.skip_ahead_auto_ids(1);
                }
                if let Some(more) = &more {
                    let button = ghost(ui, more);
                    if !rest.is_empty() {
                        let name = format!("{more} message{}", if rest.len() == 1 { "" } else { "s" });
                        ui.ctx().accesskit_node_builder(button.id, |node| node.set_label(name));
                    }
                    pressed = pressed.or(message_list(&button, t, banners, usize::from(!cut)));
                } else {
                    ui.skip_ahead_auto_ids(1);
                }
                let dismiss = if first.tone == Tone::Error {
                    // Keep red dismiss icon above 4.5:1 on hover/active fill.
                    dressed(ui, |widgets| {
                        for state in [&mut widgets.hovered, &mut widgets.active] {
                            state.weak_bg_fill = t.danger_quiet;
                            state.bg_stroke.color = t.danger;
                        }
                    }, |ui| icon(ui, "×", "Dismiss message", Some(fg)))
                } else {
                    icon(ui, "×", "Dismiss message", Some(fg))
                };
                if dismiss.on_hover_text("Dismiss message").clicked() {
                    pressed = Some((0, Pressed::Dismiss));
                }
            });
        });
    pressed
}

/// The messages from number `from` on, each in full and with buttons of its own.
fn message_list(button: &egui::Response, t: &Tokens, banners: &[Banner], from: usize) -> Option<(usize, Pressed)> {
    let screen = button.ctx.content_rect();
    let width = (screen.width() - 64.0).min(520.0);
    let mut pressed = None;
    egui::Popup::from_toggle_button_response(button)
        .align(egui::RectAlign::BOTTOM_END)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        // Or the list itself is one more stop for the Tab key, without a name.
        .sense(egui::Sense::hover())
        .show(|ui| {
            ui.set_width(width);
            egui::ScrollArea::vertical().max_height(screen.height() * 0.5).show(ui, |ui| {
                let list = ui.unique_id();
                ui.ctx().accesskit_node_builder(list, |node| {
                    node.set_role(scroll_region_role());
                    node.set_label("Messages");
                });
                for (n, banner) in banners.iter().enumerate().skip(from) {
                    if n > from {
                        ui.separator();
                    }
                    ui.add(egui::Label::new(RichText::new(banner.text).color(banner.tone.colours(t).2)).wrap());
                    ui.horizontal(|ui| {
                        for (label, answer) in banner.action.map(|action| (action, Pressed::Action)).into_iter()
                            .chain([("Dismiss", Pressed::Dismiss)])
                        {
                            let button = ghost(ui, label);
                            // Several of these say the same, so each names its message.
                            ui.ctx().accesskit_node_builder(button.id, |node| {
                                node.set_label(format!("{label}: {}", banner.text));
                            });
                            if button.clicked() {
                                pressed = Some((n, answer));
                            }
                        }
                    });
                }
            });
            if matches!(pressed, Some((_, Pressed::Action))) {
                ui.close();
            }
        });
    pressed
}

/// `text` in at most `rows` rows, ending in "…" if it needs more. A line break
/// would take a row for itself, so it is left to the full text.
fn cut_to(ui: &Ui, text: &str, color: Color32, width: f32, rows: usize) -> std::sync::Arc<egui::Galley> {
    let font = TextStyle::Body.resolve(ui.style());
    let mut job = egui::text::LayoutJob::simple(text.replace('\n', " "), font, color, width.max(0.0));
    job.wrap.max_rows = rows;
    // A path is one long word. Put off to a row that is not there, it would
    // leave the only one half empty.
    job.wrap.break_anywhere = rows == 1;
    ui.fonts_mut(|fonts| fonts.layout_job(job))
}

/// Centred guidance for a region with nothing in it yet. A one-line hint in the
/// top-left corner reads as a status message; this reads as an invitation.
pub fn empty_state(ui: &mut Ui, t: &Tokens, title: &str, body: &str, rows: &[(&str, &str)]) {
    let _ = empty_state_scroll(ui, t, title, body, Guidance { rows, region_label: title, ..Default::default() });
}

/// `empty_state` for something that did not work, with a button for the one thing
/// to do about it and the button's shortcut. True on the frame it is clicked.
pub fn failed_state(ui: &mut Ui, t: &Tokens, title: &str, body: &str, action: (&str, &str)) -> bool {
    let guidance = Guidance { actions: &[action], failure: true, region_label: title, ..Default::default() };
    empty_state_scroll(ui, t, title, body, guidance).inner.2.is_some()
}

/// An empty state with buttons for what comes next, the first of them the likely
/// one. Returns which one was pressed.
pub fn next_step(ui: &mut Ui, t: &Tokens, title: &str, body: &str, actions: &[(&str, &str)]) -> Option<usize> {
    empty_state_scroll(ui, t, title, body, Guidance { actions, region_label: title, ..Default::default() }).inner.2
}

/// The first-run screen: `empty_state` with one more row whose description is a
/// link, and a muted tip under the list. True on the frame the link is clicked.
///
/// The link row is what the row list cannot say by itself: a chord is something
/// to remember, and the one row that leads to every other chord should not need
/// remembering before it can be used.
pub fn getting_started(
    ui: &mut Ui,
    t: &Tokens,
    title: &str,
    body: &str,
    rows: &[(&str, &str)],
    link: (&str, &str),
    tip: &str,
) -> bool {
    let guidance = Guidance { rows, link: Some(link), tip: Some(tip), region_label: "Getting started", ..Default::default() };
    empty_state_scroll(ui, t, title, body, guidance).inner.2.is_some()
}

/// What an empty region offers below its title and sentence.
#[derive(Default)]
struct Guidance<'a> {
    /// Buttons and their shortcuts, in a row.
    actions: &'a [(&'a str, &'a str)],
    /// This is about something that went wrong, and nothing else reports it.
    failure: bool,
    region_label: &'a str,
    rows: &'a [(&'a str, &'a str)],
    link: Option<(&'a str, &'a str)>,
    tip: Option<&'a str>,
}

const GUIDANCE_COMPACT_HEIGHT: f32 = 320.0;
const GUIDANCE_COMPACT_TOP: f32 = 12.0;

fn guidance_top_space(viewport_height: f32) -> f32 {
    if viewport_height < GUIDANCE_COMPACT_HEIGHT {
        let progress = ((viewport_height - 120.0) / (GUIDANCE_COMPACT_HEIGHT - 120.0))
            .clamp(0.0, 1.0);
        egui::lerp(
            GUIDANCE_COMPACT_TOP..=GUIDANCE_COMPACT_HEIGHT * 0.22,
            progress,
        )
    } else {
        viewport_height * 0.22
    }
}

/// Widgets in a row, in the middle of a centered column. egui gives a row all of
/// the width, so it is laid out again once it is known how much of it is needed.
fn centered_row(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    let id = ui.id().with("centered-row");
    let known = ui.data(|data| data.get_temp::<f32>(id));
    let size = Vec2::new(known.unwrap_or(ui.available_width()), ui.spacing().interact_size.y);
    let width = ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        contents(ui);
        ui.min_rect().width()
    }).inner;
    if known.is_none_or(|known| (known - width).abs() > 0.5) {
        ui.data_mut(|data| data.insert_temp(id, width));
        ui.ctx().request_discard("the width of a centered row is known now");
    }
}

fn empty_state_scroll(
    ui: &mut Ui,
    t: &Tokens,
    title: &str,
    body: &str,
    guidance: Guidance,
) -> egui::scroll_area::ScrollAreaOutput<(egui::Rect, egui::Rect, Option<usize>)> {
    let Guidance { actions, failure, region_label, rows, link, tip } = guidance;
    let failure = failure.then(|| format!("{title}. {body}"));
    let viewport_height = ui.available_height();
    // Where there is little room, a button is worth more than the space above it.
    let top_space = if !actions.is_empty() && viewport_height < GUIDANCE_COMPACT_HEIGHT {
        GUIDANCE_COMPACT_TOP
    } else {
        guidance_top_space(viewport_height)
    };
    egui::ScrollArea::vertical()
        .id_salt("empty-state-scroll")
        .min_scrolled_height(0.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let accessibility = ui.unique_id();
            ui.ctx().accesskit_node_builder(accessibility, |node| {
                node.set_role(scroll_region_role());
                node.set_label(if region_label.is_empty() { "Getting started" } else { region_label });
            });
            // A scroll area's content width follows its children. Hold it open
            // to the viewport so the existing centred hierarchy stays centred
            // rather than collapsing to the width of its longest label. Measured
            // in here, because outside the scrollbar's room is still in it, and
            // the card would grow by that.
            ui.set_min_width(ui.available_width());
            let contents = ui.vertical_centered(|ui| {
                ui.add_space(top_space);
                let title = ui.label(heading(t, title)).rect;
                ui.add_space(6.0);
                let reason = ui.label(RichText::new(body).color(t.text_secondary));
                if let Some(failure) = &failure {
                    announce(&reason, failure, Tone::Error);
                }
                let body = reason.rect;
                let mut clicked = None;
                if !actions.is_empty() {
                    ui.add_space(16.0);
                    centered_row(ui, |ui| {
                        for (i, (label, shortcut)) in actions.iter().enumerate() {
                            let pressed = if i == 0 {
                                primary(ui, t, label, shortcut, true)
                            } else {
                                framed(ui, t, label, shortcut).clicked()
                            };
                            clicked = clicked.or(pressed.then_some(i));
                        }
                    });
                }
                if !rows.is_empty() || link.is_some() {
                    ui.add_space(16.0);
                    let key_cell = |ui: &mut Ui, key: &str| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                chord(key)
                                    .color(t.text_secondary)
                                    .background_color(t.surface_raised),
                            );
                        });
                    };
                    // Bounded so `vertical_centered` has something narrower than the
                    // whole card to centre; a full-width grid would sit against the
                    // left edge under a centred heading.
                    ui.scope(|ui| {
                        ui.set_max_width(300.0);
                        egui::Grid::new("empty-rows")
                            .num_columns(2)
                            .spacing([14.0, 8.0])
                            .show(ui, |ui| {
                                for (key, what) in rows {
                                    key_cell(ui, key);
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        ui.label(RichText::new(*what).color(t.text_muted));
                                    });
                                    ui.end_row();
                                }
                                if let Some((key, what)) = link {
                                    key_cell(ui, key);
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        // A selectable link is published to
                                        // AccessKit as a Label once it is on
                                        // screen by egui's label text selection,
                                        // so a screen reader would not offer it as
                                        // something to press.
                                        ui.style_mut().interaction.selectable_labels = false;
                                        clicked = clicked.or(ui.link(what).clicked().then_some(actions.len()));
                                    });
                                    ui.end_row();
                                }
                            });
                    });
                }
                if let Some(tip) = tip {
                    ui.add_space(16.0);
                    ui.label(small(tip).color(t.text_muted));
                }
                (title, body, clicked)
            })
            .inner;
            let bounds = ui.clip_rect().intersect(ui.min_rect());
            ui.ctx().accesskit_node_builder(accessibility, |node| {
                node.set_bounds(egui::accesskit::Rect {
                    x0: f64::from(bounds.left()),
                    y0: f64::from(bounds.top()),
                    x1: f64::from(bounds.right()),
                    y1: f64::from(bounds.bottom()),
                });
            });
            contents
        })
}

/// The two inputs matched. Deliberately not styled as an error or as emptiness:
/// "these are the same" is a real answer and often the one being looked for.
pub fn identical(ui: &mut Ui, t: &Tokens, body: &str) {
    let _ = identical_scroll(ui, t, body);
}

fn identical_scroll(
    ui: &mut Ui,
    t: &Tokens,
    body: &str,
) -> egui::scroll_area::ScrollAreaOutput<(egui::Rect, egui::Rect)> {
    let top_space = guidance_top_space(ui.available_height());
    egui::ScrollArea::vertical()
        .id_salt("identical-scroll")
        .min_scrolled_height(0.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let accessibility = ui.unique_id();
            ui.ctx().accesskit_node_builder(accessibility, |node| {
                node.set_role(scroll_region_role());
                node.set_label("Comparison status");
            });
            // Keep the centred text within the viewport even when the body
            // contains long filenames or ignore-rule descriptions.
            ui.set_min_width(ui.available_width());
            let contents = ui.vertical_centered(|ui| {
                ui.add_space(top_space);
                let title = ui
                    .add(egui::Label::new(heading(t, "No differences").color(t.success)).wrap())
                    .rect;
                ui.add_space(6.0);
                let body_response = ui
                    .add(egui::Label::new(RichText::new(body).color(t.text_secondary)).wrap());
                announce(&body_response, &format!("No differences. {body}"), Tone::Info);
                (title, body_response.rect)
            })
            .inner;
            let bounds = ui.clip_rect().intersect(ui.min_rect());
            ui.ctx().accesskit_node_builder(accessibility, |node| {
                node.set_bounds(egui::accesskit::Rect {
                    x0: f64::from(bounds.left()),
                    y0: f64::from(bounds.top()),
                    x1: f64::from(bounds.right()),
                    y1: f64::from(bounds.bottom()),
                });
            });
            contents
        })
}

/// A floor, not the column: the column grows to the widest label it was given,
/// so short-labelled drawers still align on the familiar 112 and a drawer whose
/// labels outgrow it widens rather than stacking.
const FIELD_LABEL_MIN_WIDTH: f32 = 112.0;
/// What the widest control in the drawer needs. The two size fields have a
/// slider of 112 with a number such as `12.5 pt` beside it, which lands near
/// 175. Lowering this would let a drawer go inline in a state where those
/// sliders overflow it -- widen the drawer instead.
const FIELD_CONTROL_MIN_WIDTH: f32 = 180.0;

pub fn control_width(ui: &Ui) -> f32 {
    ui.available_width().min(ui.clip_rect().width()).min(240.0)
}

/// Where a drawer's labels go, decided once for the whole drawer.
///
/// The decision cannot be per label. A row that stacks on its own -- because
/// its label happens to be the long one -- puts its control at the row's left
/// edge while every neighbouring control sits in a column further right, which
/// reads as a broken layout rather than as a narrow one.
#[derive(Clone, Copy)]
pub struct FieldColumn {
    width: f32,
    stacked: bool,
    /// Carried so `field` can check its label was one the column was measured
    /// from: a label the measurement never saw could be wider than the box it
    /// is drawn in.
    labels: &'static [&'static str],
}

/// Measure a drawer's label column and decide, once, whether its fields align
/// or stack.
///
/// Call this from the `Ui` the fields are direct children of: `available_width`
/// is read here and has to be the width the rows themselves will see.
pub fn field_column(ui: &Ui, labels: &'static [&'static str]) -> FieldColumn {
    // Growing the column to the widest label is also what removes the wrap
    // question from the inline branch: no label can exceed its own box, so one
    // line is always enough in `field`.
    let width = widest_label(ui, labels).max(FIELD_LABEL_MIN_WIDTH).ceil();
    let available = ui.available_width().min(ui.clip_rect().width());
    FieldColumn {
        width,
        stacked: available < width + ui.spacing().item_spacing.x + FIELD_CONTROL_MIN_WIDTH,
        labels,
    }
}

/// What a measured column was measured against.
///
/// The `FontId` alone is not enough: `fonts::FontSet` binds the same
/// `Proportional` family name to whichever face the user picked. Distinct faces
/// can also share the row height and `M` advance below while differing on the
/// actual settings labels, so `font_revision` is bumped whenever definitions
/// are replaced. `pixels_per_point` is in here because glyph advances are
/// rounded to physical pixels while laying out.
#[derive(Clone, PartialEq)]
struct ColumnKey {
    font: egui::FontId,
    font_revision: u64,
    ppp: u32,
    row_height: u32,
    glyph_width: u32,
}

#[derive(Clone)]
struct ColumnMemo {
    key: ColumnKey,
    width: f32,
    /// How often the labels have actually been shaped. Nothing reads this but
    /// the test, and it is here so "measured once per font change" is pinned
    /// rather than asserted in prose.
    measurements: u32,
}

/// Keyed on the label set, so two drawers with different labels keep their own
/// entries instead of overwriting each other's every frame.
fn column_id(labels: &'static [&'static str]) -> egui::Id {
    egui::Id::new(("delgui-field-column", labels))
}

fn font_revision_id() -> egui::Id {
    egui::Id::new("delgui-font-definitions-revision")
}

/// Invalidate measurements whose family names may now resolve to another face.
/// Call immediately after replacing egui's font definitions.
pub fn font_definitions_replaced(ctx: &egui::Context) {
    ctx.data_mut(|data| {
        let id = font_revision_id();
        let revision = data.get_temp::<u64>(id).unwrap_or_default().wrapping_add(1);
        data.insert_temp(id, revision);
    });
}

/// The widest of `labels`, shaped once per font change rather than once per
/// label per frame.
///
/// epaint's galley cache absorbs the repeated calls, but not the `String` and
/// `LayoutJob` allocated per label per repaint, and not the re-shaping that
/// follows an eviction -- the cache drops anything unused in a frame, so every
/// reopening of the drawer paid for the whole set again.
fn widest_label(ui: &Ui, labels: &'static [&'static str]) -> f32 {
    let body = TextStyle::Body.resolve(ui.style());
    // `fonts_mut` and `data_mut` both take the context lock, so the calls are
    // ordered rather than nested.
    let (row_height, glyph_width) = ui
        .ctx()
        .fonts_mut(|f| (f.row_height(&body), f.glyph_width(&body, 'M')));
    let key = ColumnKey {
        font: body.clone(),
        font_revision: ui
            .ctx()
            .data(|data| data.get_temp::<u64>(font_revision_id()))
            .unwrap_or_default(),
        ppp: ui.ctx().pixels_per_point().to_bits(),
        row_height: row_height.to_bits(),
        glyph_width: glyph_width.to_bits(),
    };
    let id = column_id(labels);
    let previous = ui.ctx().data(|d| d.get_temp::<ColumnMemo>(id));
    if let Some(memo) = &previous && memo.key == key {
        return memo.width;
    }
    let width = ui.ctx().fonts_mut(|f| {
        labels
            .iter()
            .map(|l| {
                f.layout_no_wrap((*l).to_owned(), body.clone(), Color32::WHITE)
                    .size()
                    .x
            })
            .fold(0.0_f32, f32::max)
    });
    let measurements = previous.map_or(0, |m| m.measurements) + 1;
    let memo = ColumnMemo {
        key,
        width,
        measurements,
    };
    ui.ctx().data_mut(|d| d.insert_temp(id, memo));
    width
}

/// A labelled row in the settings drawer. Whether the label sits in a column to
/// the left of the control or above it is the *drawer's* decision, taken once
/// in `field_column`: comfortable drawers align every control in one column,
/// narrow ones stack every one of them, and neither happens to one row alone.
pub fn field<R>(
    ui: &mut Ui,
    t: &Tokens,
    column: FieldColumn,
    label: &str,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    // The column is exactly as wide as the widest label it was measured from,
    // so a label the measurement never saw could overflow the fixed box below.
    // `settings_drawer_stays_inside_its_supported_narrow_width` in `app.rs`
    // draws every call site in debug, which is where this fires if a new field
    // is added without being added to the drawer's label list.
    debug_assert!(
        column.labels.contains(&label),
        "field label {label:?} is not in the list its column was measured from",
    );
    if column.stacked {
        ui.vertical(|ui| {
            // `ui.vertical`'s cross align is `Min`, so this is already at the
            // row's left edge -- the same edge the inline branch puts it at.
            ui.label(RichText::new(label).color(t.text_secondary));
            add(ui)
        })
        .inner
    } else {
        // The tallest control here is a track, whose margin and border come on
        // top of its buttons. A row is centred on the height it starts with, so
        // it starts with that one; it also makes the drawer a list of even rows.
        let height = ui.spacing().interact_size.y + 6.0;
        ui.horizontal(|ui| {
            // An explicit box rather than `add_sized`, which cannot put the
            // text at the box's left edge however it is asked. `add_sized`
            // justifies the *response* to the column width -- which is what
            // holds the column open -- and then re-aligns the galley's own rect
            // inside it with the layout's `Center`
            // (in egui's `Ui::allocate_exact_size`), so the
            // glyphs land halfway across the column and `Label::halign` never
            // gets a say: it aligns the text within its rect, and the rect is
            // the thing that moved. `set_min_size` is what keeps the column
            // open here, because the cursor advances by the child's `min_rect`
            // (`scope_dyn`, `ui.rs:2212`) and not by the size asked for.
            ui.allocate_ui_with_layout(
                Vec2::new(column.width, height),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_size(Vec2::new(column.width, height));
                    ui.label(RichText::new(label).color(t.text_secondary));
                },
            );
            add(ui)
        })
        .inner
    }
}

pub fn section(ui: &mut Ui, t: &Tokens, title: &str) {
    ui.add_space(4.0);
    ui.label(micro(ui, title).color(t.text_muted));
    ui.add_space(6.0);
}

/// A short-lived confirmation that assistive technology should announce even
/// when focus stays on the button that caused it.
pub fn status(ui: &mut Ui, text: &str, color: Color32) -> egui::Response {
    let response = ui.label(small(text).color(color));
    announce(&response, text, Tone::Info);
    response
}

/// A short note over what `ui` has drawn, which moves nothing of it. `None` if there
/// is no room for one.
pub fn pill(ui: &mut Ui, t: &Tokens, salt: &str, place: Align2, text: &str) -> Option<egui::Response> {
    const MARGIN: Margin = Margin::symmetric(10, 5);
    const LINE: f32 = 1.0;
    let bounds = ui.min_rect().intersect(ui.clip_rect()).shrink(8.0);
    if bounds.height() < ui.text_style_height(&TextStyle::Small) + 12.0 || bounds.width() < 40.0 {
        return None;
    }
    let text = small(text).color(t.text_secondary);
    let line = egui::WidgetText::from(text.clone())
        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, TextStyle::Small);
    let wanted = line.size() + MARGIN.sum() + Vec2::splat(2.0 * LINE);
    let place = place.align_size_within_rect(wanted.min(bounds.size()), bounds);
    // This overlays the diff without advancing its layout. A foreground
    // Area escaped the diff's clip when a failure banner left little room,
    // drawing the stale state over the result editor below it.
    let mut overlay = ui.new_child(egui::UiBuilder::new().id_salt(salt).max_rect(place));
    overlay.set_clip_rect(bounds);
    let label = Frame::new()
        .fill(t.surface_overlay)
        .stroke(Stroke::new(LINE, t.border_strong))
        .corner_radius(radius::CHIP)
        .inner_margin(MARGIN)
        .show(&mut overlay, |ui| {
            // Not selectable: it is drawn after the diff, and the diff's
            // copy mount relies on nothing selectable coming after it --
            // see `render::PreparedLayout::mount_plan`.
            ui.add(egui::Label::new(text).truncate().selectable(false))
        });
    Some(label.inner)
}

/// Have assistive technology read this out as soon as the label is drawn,
/// wherever the focus is. macOS reads the value, the other platforms the name.
pub fn announce(label: &egui::Response, text: &str, tone: Tone) {
    let (role, live) = match tone {
        Tone::Error => (egui::accesskit::Role::Alert, egui::accesskit::Live::Assertive),
        Tone::Info | Tone::Warning => (egui::accesskit::Role::Status, egui::accesskit::Live::Polite),
    };
    label.ctx.accesskit_node_builder(label.id, |node| {
        node.set_role(role);
        node.set_label(text);
        node.set_value(text);
        node.set_live(live);
    });
}

/// Announce a status message to assistive technology without taking layout space,
/// used when a visual overlay pill cannot fit in the viewport.
pub fn announce_hidden(ui: &mut Ui, salt: &str, text: &str, tone: Tone) {
    let id = ui.make_persistent_id(salt);
    let response = ui.interact(
        egui::Rect::from_min_size(ui.clip_rect().min, Vec2::ZERO),
        id,
        egui::Sense::hover(),
    );
    announce(&response, text, tone);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stands in for a drawer's label list. The long one is what the per-label
    /// predicate used to stack on its own.
    const LABELS: &[&str] = &["Theme", "Diff", "Interface size", "Ignore lines matching"];

    /// A context with the app's own fonts and type scale, so the tests measure
    /// what the app measures rather than egui's defaults.
    fn test_ctx(ui_pt: f32) -> egui::Context {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, ui_pt, 12.5);
        ctx
    }

    #[test]
    fn a_name_too_long_for_its_place_keeps_its_end_and_loses_its_folder_first() {
        for ui_pt in [10.0, 13.0, 20.0] {
            let mut output = test_ctx(ui_pt).run_ui(Default::default(), |ui| {
                let short = |text: &str, width: f32| shortened(ui, text, width, RichText::new);
                let name = "application-production-größer-1-failover.config.generated.yaml";
                assert_eq!(short(name, text_width(ui, name)), name);
                assert_eq!(short(name, 0.0), "…");
                let mut letters = 0;
                for width in (6..30).map(|em| em as f32 * ui_pt) {
                    let cut = short(name, width);
                    assert!(text_width(ui, cut.as_str()) <= width, "{cut:?} is wider than {width}");
                    if cut != name {
                        assert!(cut.starts_with("app") && cut.contains('…') && cut.ends_with("yaml"), "{cut:?} at {width}");
                    }
                    assert!(cut.chars().count() >= letters, "{cut:?} says less than a narrower one");
                    letters = cut.chars().count();
                }
                // Two files of one name are told apart by where they are.
                let name = "CMakeLists.txt — ";
                let folder = short(&format!("{name}/home/me/projects/something/build/old"), text_width(ui, name) + 6.0 * ui_pt);
                assert!(folder.starts_with(name.trim_end()) && folder.contains('…') && folder.ends_with("ld/old"), "{folder:?}");
            });
            output.textures_delta.clear();
        }
    }

    /// The first text drawn that says exactly `label`.
    fn drawn_text<'a>(output: &'a egui::FullOutput, label: &str) -> &'a egui::epaint::TextShape {
        fn find<'a>(shape: &'a egui::Shape, label: &str) -> Option<&'a egui::epaint::TextShape> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == label => Some(text),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, label)),
                _ => None,
            }
        }
        output.shapes.iter().find_map(|clipped| find(&clipped.shape, label))
            .unwrap_or_else(|| panic!("{label:?} is not painted"))
    }

    #[test]
    fn primary_shortcut_keeps_the_labels_full_contrast() {
        for theme in [egui::Theme::Dark, egui::Theme::Light] {
            let ctx = test_ctx(13.0);
            ctx.set_theme(theme);
            let t = Tokens::of(theme);
            let mut output = ctx.run_ui(Default::default(), |ui| {
                primary(ui, &t, "Compare", "Ctrl+Enter", true);
            });
            for label in ["Compare", "Ctrl+Enter"] {
                let text = drawn_text(&output, label);
                assert_eq!(text.opacity_factor, 1.0);
                for section in &text.galley.job.sections {
                    assert_eq!(section.format.color, t.on_accent, "{label} in {theme:?}");
                }
            }
            output.textures_delta.clear();
        }
    }

    #[test]
    fn disclosure_and_baseline_controls_publish_their_actual_semantics() {
        for expanded in [false, true] {
            let ctx = test_ctx(13.0);
            ctx.enable_accesskit();
            let mut output = ctx.run_ui(Default::default(), |ui| {
                disclosure(ui, "Settings", expanded);
                baseline_chip(ui, "A", true);
                baseline_chip(ui, "B", false);
            });
            let update = output.platform_output.accesskit_update.as_ref().unwrap();
            let node = |label| &update.nodes.iter().find(|(_, node)| node.label() == Some(label))
                .expect("named control").1;
            let settings = node("Settings");
            assert_eq!(settings.role(), egui::accesskit::Role::Button);
            assert_eq!(settings.is_expanded(), Some(expanded));
            assert_eq!(settings.toggled(), None);
            for (label, state) in [
                ("Use panel A as baseline", egui::accesskit::Toggled::True),
                ("Use panel B as baseline", egui::accesskit::Toggled::False),
            ] {
                let baseline = node(label);
                assert_eq!(baseline.role(), egui::accesskit::Role::RadioButton);
                assert_eq!(baseline.toggled(), Some(state));
            }
            output.textures_delta.clear();
        }
    }

    /// A tooltip only exists for a pointer. The same hint is the accessible
    /// description, so the view toggles and the drawer's choices explain
    /// themselves to a keyboard or a screen reader too -- and an option given no
    /// hint gets no empty description.
    #[test]
    fn mode_and_choice_hints_are_published_as_descriptions() {
        let ctx = test_ctx(13.0);
        ctx.enable_accesskit();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let t = Tokens::dark();
            let (mut numbers, mut wrap) = (true, true);
            segmented(ui, &t, &mut [
                Mode { label: "Numbers", hint: "Show line numbers".into(), on: &mut numbers, unavailable: None },
                Mode { label: "Wrap", hint: "Wrap long lines".into(), on: &mut wrap, unavailable: Some("Not in one column") },
            ]);
            let mut current = 0usize;
            choice(ui, &t, "Show", &mut current, &[(0, "Hinted"), (1, "Bare")], |v| {
                (v == 0).then_some("An explanation")
            });
        });
        let update = output.platform_output.accesskit_update.as_ref().unwrap();
        let node = |label| &update.nodes.iter().find(|(_, node)| node.label() == Some(label))
            .expect("named control").1;
        assert_eq!(node("Numbers").description(), Some("Show line numbers"));
        assert_eq!(node("Numbers").toggled(), Some(egui::accesskit::Toggled::True));
        // A mode that cannot apply says why, and does not claim to be on.
        assert_eq!(node("Wrap").description(), Some("Not in one column"));
        assert_eq!(node("Wrap").toggled(), Some(egui::accesskit::Toggled::False));
        assert!(node("Wrap").is_disabled() && !node("Numbers").is_disabled());
        assert_eq!(node("Show: Hinted").description(), Some("An explanation"));
        assert_eq!(node("Show: Bare").description(), None);
        output.textures_delta.clear();
    }

    /// The strip takes its height from the diff, so it keeps to the rows it was
    /// given and offers the rest of the message behind a button.
    #[test]
    fn a_long_message_keeps_to_its_rows_and_its_buttons_stay_in_view() {
        let long = format!(
            "Could not read /tmp/{}notes.txt: No such file. The last version that could be read is still shown.",
            "long-directory-name/".repeat(24),
        );
        for (ui_pt, rows) in [(13.0, 1), (13.0, 3), (20.0, 1), (20.0, 2)] {
            let ctx = test_ctx(ui_pt);
            ctx.enable_accesskit();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(688.0, 120.0));
            let banner = Banner { tone: Tone::Error, text: &long, action: Some("Reload from disk") };
            let mut output = ctx.run_ui(egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            }, |ui| {
                let top = ui.cursor().top();
                assert_eq!(banners(ui, &Tokens::light(), &[banner], rows), None);
                let height = ui.cursor().top() - top - ui.spacing().item_spacing.y;
                let text = rows as f32 * ui.text_style_height(&TextStyle::Body);
                let button = ui.text_style_height(&TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
                assert!(height <= text.max(button) + 20.0, "{height} for {rows} rows at {ui_pt} pt");
                assert!(screen.contains_rect(ui.label("the diff").rect), "nothing is left for the diff");
            });
            let update = output.platform_output.accesskit_update.as_ref().unwrap();
            let bounds = |label: &str| update.nodes.iter().find(|(_, node)| node.label() == Some(label))
                .unwrap_or_else(|| panic!("no {label:?}")).1.bounds().unwrap();
            // Announced everywhere: macOS reads the value, the others the name.
            let (_, text) = update.nodes.iter().find(|(_, node)| node.live() == Some(egui::accesskit::Live::Assertive))
                .expect("an announcement");
            assert_eq!((text.label(), text.value()), (Some(&*long), Some(&*long)));
            let buttons = ["Reload from disk", "Read all", "Dismiss message"].map(bounds);
            assert!(buttons.is_sorted_by(|a, b| a.x1 <= b.x0), "{buttons:?}");
            assert!(buttons.iter().all(|b| b.x0 >= 0.0 && b.x1 <= 688.0 && b.y0 >= 0.0 && b.y1 <= 120.0), "{buttons:?}");
            let end = output.shapes.iter().find_map(|drawn| match &drawn.shape {
                egui::Shape::Text(text) if text.galley.elided => Some(text.visual_bounding_rect().right()),
                _ => None,
            }).expect("a text that was cut");
            assert!(rows > 1 || buttons[0].x0 as f32 - end < 30.0, "{ui_pt} pt: the row ends at {end}: {buttons:?}");
            output.textures_delta.clear();
        }
    }

    #[test]
    fn settings_fields_stack_at_the_supported_narrow_width() {
        egui::__run_test_ui(|ui| {
            // Below any possible column + gap + control, whatever the font.
            ui.set_max_width(208.0);
            let column = field_column(ui, LABELS);
            assert!(column.stacked);

            let left = ui.cursor().left();
            let response = field(ui, &Tokens::dark(), column, "Theme", |ui| {
                ui.add_sized([180.0, 24.0], Button::new("System"))
            });
            assert!(response.rect.left() >= left);
            assert!(response.rect.right() <= left + 208.0);
        });
    }

    #[test]
    fn short_empty_state_keeps_guidance_visible_and_exposes_vertical_scroll() {
        let ctx = test_ctx(13.0);
        ctx.enable_accesskit();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let t = Tokens::dark();
            let rows = [
                ("⌘O", "open a file"),
                ("⌘V", "paste text"),
                ("drop", "drop a file"),
                ("⌘N", "add a panel"),
            ];
            let output = ui
                .allocate_ui(Vec2::new(420.0, 120.0), |ui| {
                    let expected_id = ui.id().with(egui::IdSalt::new("empty-state-scroll"));
                    let output = empty_state_scroll(
                        ui,
                        &t,
                        "Nothing to compare yet",
                        "Load content into two panels to begin.",
                        Guidance {
                            rows: &rows,
                            link: Some(("⌘/", "show shortcuts")),
                            tip: Some("Click a panel's letter to make it the baseline."),
                            ..Default::default()
                        },
                    );
                    assert_eq!(output.id, expected_id);
                    output
                })
                .inner;

            assert!(
                output.content_size.y > output.inner_rect.height(),
                "short empty state did not create a vertical scroll path: content {}, viewport {}",
                output.content_size.y,
                output.inner_rect.height(),
            );
            let (title, body, _) = output.inner;
            assert!(
                output.inner_rect.contains_rect(title),
                "title {title:?} is outside initial viewport {:?}",
                output.inner_rect,
            );
            assert!(
                output.inner_rect.contains_rect(body),
                "body {body:?} is outside initial viewport {:?}",
                output.inner_rect,
            );
        });
        let update = output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit tree update");
        let scroll = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == scroll_region_role()
                    && node.label() == Some("Getting started")
            })
            .expect("named empty-state scroll view");
        let bounds = scroll.1.bounds().expect("empty-state scroll bounds");
        assert!(bounds.x1 > bounds.x0 && bounds.y1 > bounds.y0);
        assert!(bounds.x1 - bounds.x0 <= 420.0);
        assert!(bounds.y1 - bounds.y0 <= 120.0);
        // The shortcuts row is a control, not a caption: drawn as plain text it
        // named the overlay without being a way to open it.
        assert!(
            update.nodes.iter().any(|(_, node)| node.role() == egui::accesskit::Role::Link
                && node.label() == Some("show shortcuts")),
            "the link row is not published as a link"
        );
        output.textures_delta.clear();
    }

    #[test]
    fn identical_state_wraps_long_details_and_scrolls_in_compact_views() {
        for (ui_pt, width, height) in [(13.0, 420.0, 120.0), (20.0, 208.0, 120.0)] {
            let ctx = test_ctx(ui_pt);
            ctx.enable_accesskit();
            let body = format!(
                "{} and {} are identical — 1 line — ignoring lines matching {}.",
                "long-file-name/".repeat(8),
                "another-long-file-name/".repeat(8),
                "ignore-pattern".repeat(8),
            );
            let mut output = ctx.run_ui(Default::default(), |ui| {
                let scroll = ui
                    .allocate_ui(Vec2::new(width, height), |ui| {
                        identical_scroll(ui, &Tokens::dark(), &body)
                    })
                    .inner;
                assert!(
                    scroll.content_size.y > scroll.inner_rect.height(),
                    "long details need a scroll path at {width}x{height} and {ui_pt} pt",
                );
                let (title, details) = scroll.inner;
                assert!(
                    scroll.inner_rect.contains_rect(title),
                    "heading clipped: {title:?}"
                );
                assert!(
                    details.left() >= scroll.inner_rect.left()
                        && details.right() <= scroll.inner_rect.right(),
                    "details overflow the viewport: {details:?} vs {:?}",
                    scroll.inner_rect,
                );
            });
            let update = output.platform_output.accesskit_update.as_ref().unwrap();
            let scroll = update.nodes.iter().find(|(_, node)| {
                node.role() == scroll_region_role()
                    && node.label() == Some("Comparison status")
            });
            let bounds = scroll
                .expect("comparison scroll region is unnamed")
                .1
                .bounds()
                .expect("comparison scroll bounds");
            assert!(bounds.x1 > bounds.x0 && bounds.y1 > bounds.y0);
            assert!(bounds.x1 - bounds.x0 <= f64::from(width));
            assert!(bounds.y1 - bounds.y0 <= f64::from(height));
            output.textures_delta.clear();
        }

        let ctx = test_ctx(13.0);
        ctx.run_ui(Default::default(), |ui| {
            let scroll = ui
                .allocate_ui(Vec2::new(420.0, 400.0), |ui| {
                    identical_scroll(ui, &Tokens::dark(), "The files are identical.")
                })
                .inner;
            let (title, _) = scroll.inner;
            assert!(
                (title.top() - scroll.inner_rect.top() - 400.0 * 0.22).abs() <= 1.0,
                "normal-height spacing changed: {title:?} in {:?}",
                scroll.inner_rect,
            );
        })
        .textures_delta
        .clear();
    }

    #[test]
    fn settings_fields_align_when_both_columns_fit() {
        egui::__run_test_ui(|ui| {
            // Derived from the measurement rather than hardcoded, so the test
            // says nothing about which font the test context resolved -- and
            // pins the threshold exactly, in both directions.
            let column = field_column(ui, LABELS);
            let gap = ui.spacing().item_spacing.x;
            let fits = column.width + gap + FIELD_CONTROL_MIN_WIDTH;
            ui.scope(|ui| {
                ui.set_max_width(fits + 1.0);
                assert!(!field_column(ui, LABELS).stacked);
            });
            ui.scope(|ui| {
                ui.set_max_width(fits - 1.0);
                assert!(field_column(ui, LABELS).stacked);
            });
        });
    }

    #[test]
    fn a_long_label_does_not_stack_a_row_on_its_own() {
        egui::__run_test_ui(|ui| {
            let column = field_column(ui, LABELS);
            assert!(!column.stacked);
            let t = Tokens::dark();
            let short = field(ui, &t, column, "Theme", |ui| {
                ui.add_sized([180.0, 24.0], Button::new("System"))
            });
            let long = field(ui, &t, column, "Ignore lines matching", |ui| {
                ui.add_sized([180.0, 24.0], Button::new("System"))
            });
            // The regression: with the decision taken per label, the long one
            // stacked and its control started at the row's left edge instead.
            assert_eq!(short.rect.left(), long.rect.left());
        });
    }

    /// egui centres each item of a row on the height the row has so far, so a label
    /// is only level with a taller control if the row starts at that one's height.
    #[test]
    fn a_label_is_level_with_its_control_at_every_interface_size() {
        for ui_pt in [10.0, 13.0, 20.0] {
            let ctx = test_ctx(ui_pt);
            let t = Tokens::dark();
            let (mut theme, mut on) = (0, false);
            let mut output = egui::FullOutput::default();
            // The rows take the height of the font from the second pass on.
            for _ in 0..2 {
                output.textures_delta.clear();
                output = ctx.run_ui(Default::default(), |ui| {
                    crate::theme::fit_rows(&ctx);
                    ui.set_max_width(800.0);
                    let column = field_column(ui, LABELS);
                    field(ui, &t, column, "Theme", |ui| choice(ui, &t, "Theme", &mut theme, &[(0, "Light")], |_| None));
                    field(ui, &t, column, "Diff", |ui| check(ui, &mut on, "Wrap"));
                });
            }
            output.textures_delta.clear();
            let middle = |label| {
                let text = drawn_text(&output, label);
                text.pos.y + text.galley.rect.center().y
            };
            for (label, control) in [("Theme", "Light"), ("Diff", "Wrap")] {
                let apart = middle(label) - middle(control);
                assert!(apart.abs() <= 0.5, "at {ui_pt} pt {label:?} is {apart} points below {control:?}");
            }
        }
    }

    /// A fixed distance would crowd the letters at 20 points and scatter them at 10.
    #[test]
    fn a_tag_is_spaced_in_proportion_to_its_size() {
        let spacing = [10.0, 13.0, 20.0].map(|ui_pt| {
            let ctx = test_ctx(ui_pt);
            let mut output = ctx.run_ui(Default::default(), |ui| { ui.label(micro(ui, "baseline")); });
            output.textures_delta.clear();
            let format = &drawn_text(&output, "BASELINE").galley.job.sections[0].format;
            format.extra_letter_spacing / format.font_id.size
        });
        assert!(spacing.iter().all(|share| (share - spacing[0]).abs() < 0.001 && *share > 0.0), "{spacing:?}");
    }

    #[test]
    fn the_label_column_fits_every_label_it_was_measured_from() {
        egui::__run_test_ui(|ui| {
            let column = field_column(ui, LABELS);
            let body = TextStyle::Body.resolve(ui.style());
            for label in LABELS {
                let shaped = ui
                    .ctx()
                    .fonts_mut(|f| {
                        f.layout_no_wrap((*label).to_owned(), body.clone(), Color32::WHITE)
                    })
                    .size()
                    .x;
                // Nothing in the inline branch can clip or wrap, which is what
                // lets a row be as high as one line and its control.
                assert!(
                    shaped <= column.width,
                    "{label:?} shaped to {shaped} in a {} column",
                    column.width,
                );
            }
        });
    }

    #[test]
    fn the_label_column_is_measured_once_until_the_type_scale_changes() {
        let ctx = test_ctx(13.0);
        let mut narrow = 0.0;
        for _ in 0..2 {
            ctx.run_ui(Default::default(), |ui| {
                narrow = field_column(ui, LABELS).width;
            })
            .textures_delta
            .clear();
        }
        let memo = ctx
            .data(|d| d.get_temp::<ColumnMemo>(column_id(LABELS)))
            .expect("the column was memoized");
        assert_eq!(memo.measurements, 1, "the labels were re-shaped per frame");

        ctx.all_styles_mut(|s| crate::theme::type_scale(s, 20.0, 12.5));
        let mut wide = 0.0;
        ctx.run_ui(Default::default(), |ui| {
            wide = field_column(ui, LABELS).width;
        })
        .textures_delta
        .clear();
        let memo = ctx
            .data(|d| d.get_temp::<ColumnMemo>(column_id(LABELS)))
            .expect("the column was memoized");
        assert_eq!(
            memo.measurements, 2,
            "a bigger type scale kept a stale column"
        );
        assert!(wide > narrow, "{wide} is not wider than {narrow}");
    }

    #[test]
    fn replacing_font_definitions_invalidates_equal_metric_columns() {
        let ctx = test_ctx(13.0);
        ctx.run_ui(Default::default(), |ui| {
            field_column(ui, LABELS);
        })
        .textures_delta
        .clear();
        let before = ctx
            .data(|data| data.get_temp::<ColumnMemo>(column_id(LABELS)))
            .expect("the column was memoized");
        assert_eq!(before.measurements, 1);

        // Reinstalling the same definitions deliberately keeps all observable
        // metrics equal. The explicit revision is therefore the only reason
        // the real labels are measured again, just as required for two
        // different faces that happen to share those probe metrics.
        ctx.set_fonts(crate::fonts::test_definitions());
        font_definitions_replaced(&ctx);
        ctx.run_ui(Default::default(), |ui| {
            field_column(ui, LABELS);
        })
        .textures_delta
        .clear();
        let after = ctx
            .data(|data| data.get_temp::<ColumnMemo>(column_id(LABELS)))
            .expect("the column was re-memoized");
        assert_eq!(after.measurements, 2);
        assert_ne!(after.key.font_revision, before.key.font_revision);
    }

    #[test]
    fn a_field_label_starts_at_the_same_left_edge_whether_it_stacks_or_not() {
        let ctx = test_ctx(13.0);
        let mut left = 0.0;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.set_max_width(600.0);
            left = ui.cursor().left();
            let t = Tokens::dark();
            let inline = field_column(ui, LABELS);
            assert!(!inline.stacked);
            field(ui, &t, inline, "Theme", |ui| ui.label("inline"));
            let stacked = FieldColumn {
                stacked: true,
                ..inline
            };
            field(ui, &t, stacked, "Theme", |ui| ui.label("stacked"));
        });
        output.textures_delta.clear();
        // The painted position, not the allocated rect: `add_sized` justifies,
        // so the label's rect is the whole column box and its left edge is the
        // row's either way. Only the galley moves, and with the default
        // `Center` placement it lands ~40px right of where the stacked branch
        // puts the same text.
        let painted = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == "Theme" => {
                    Some(text.pos.x + text.galley.rect.left())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(painted.len(), 2, "expected both labels to be painted");
        for x in painted {
            assert!(
                (x - left).abs() < 0.5,
                "label painted at {x}, row starts at {left}",
            );
        }
    }

    #[test]
    fn a_wrapped_choice_keeps_its_rows_one_gap_apart() {
        egui::__run_test_ui(|ui| {
            let t = Tokens::dark();
            let mut current = 0usize;
            // The button's own size, measured rather than derived from the
            // frame: the padding around it is the 2px inner margin *and* the
            // 1px stroke, and an assertion about the gap between rows has no
            // business knowing either. Measured here, it cancels out below.
            let button = ui
                .scope(|ui| {
                    ui.add(
                        Button::selectable(true, "A")
                            .corner_radius(CornerRadius::same(5))
                            .min_size(Vec2::new(0.0, 24.0)),
                    )
                })
                .inner
                .rect
                .size();
            // One option, so one row -- and one row's worth of padding, which
            // the wrapped frame below has exactly as much of.
            let one = ui
                .scope(|ui| {
                    choice(ui, &t, "Choice", &mut current, &[(0usize, "A")], |_| None);
                })
                .response
                .rect;
            // Wide enough for two of those buttons and the 2px gap between
            // them, so the third wraps to a second row.
            let two_wide = (one.width() - button.x) + 2.0 * button.x + 2.0 + 1.0;
            let wrapped = ui
                .scope(|ui| {
                    ui.set_max_width(two_wide);
                    choice(ui, &t, "Choice", &mut current, &[(0usize, "A"), (1, "A"), (2, "A")], |_| None);
                })
                .response
                .rect;
            // Two rows two pixels apart -- one object. At the theme's 8px
            // vertical rhythm this came out 6px taller and read as two.
            assert!(
                (wrapped.height() - (one.height() + button.y + 2.0)).abs() < 0.01,
                "wrapped {} vs one row {} + button {} + 2",
                wrapped.height(),
                one.height(),
                button.y,
            );
        });
    }
}
