//! How the controls look, read off what is drawn: whether they can be seen in both
//! themes, stay where they are under the pointer, and share a line of text.

use egui::accesskit::Role;
use egui::{Color32, Pos2, Rect, pos2, vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};

use super::painter::draw_only;
use super::window::{
    Window, click, file, handle, open, open_sized, place_of, places, plain, press, rectangles, settle, texts,
};
use super::*;
use crate::settings::UI_PT;
use crate::theme::contrast;

const THEMES: [(ThemeChoice, Tokens); 2] = [(ThemeChoice::Dark, Tokens::dark()), (ThemeChoice::Light, Tokens::light())];
const WIDE: Vec2 = vec2(1240.0, 860.0);
const SMALL: Vec2 = vec2(720.0, 480.0);

/// Two texts that need scrolling and have four differences, two of them close enough
/// to share a block.
fn pair() -> (tempfile::TempDir, Vec<PathBuf>) {
    let dir = tempfile::tempdir().unwrap();
    let text = |side: &str| {
        (0..150).map(|i| if i % 50 == 25 || i == 28 { format!("row {i}, {side}\n") } else { format!("row {i}\n") }).collect::<String>()
    };
    let files = vec![file(dir.path(), "before.py", &text("old")), file(dir.path(), "after.py", &text("new"))];
    (dir, files)
}

/// The same with two pixels to the point, which is what a line of one point needs
/// to be drawn whole wherever it lies.
fn open_sharp(size: Vec2, settings: Settings, launch: Launch) -> Window {
    let mut window = open_sized(size, settings, launch);
    window.set_pixels_per_point(2.0);
    window.step();
    window.set_size(size);
    settle(&mut window);
    window
}

/// A part of a window as it is drawn, to be asked for the colour at a place.
struct Picture(image::RgbaImage);

impl Picture {
    fn of(window: &mut Window, part: Rect) -> Self {
        draw_only(&window.ctx, part);
        // The harness draws a frame once, and answers with that picture from then on.
        window.step();
        Self(window.render().unwrap())
    }

    fn at(&self, place: Pos2) -> Color32 {
        let [r, g, b, _] = self.0.get_pixel((place.x * 2.0) as u32, (place.y * 2.0) as u32).0;
        Color32::from_rgb(r, g, b)
    }

    /// The strongest contrast with `ground` between `near` and `far` points from `start`.
    fn strongest(&self, ground: Color32, start: Pos2, towards: Vec2, near: f32, far: f32) -> f64 {
        let steps = (near * 2.0) as u32..=(far * 2.0) as u32;
        steps.map(|step| contrast(self.at(start + towards * (step as f32 / 2.0)), ground)).fold(1.0, f64::max)
    }
}

const SIDES: [Vec2; 4] = [Vec2::LEFT, Vec2::RIGHT, Vec2::UP, Vec2::DOWN];

/// The middle of an edge.
fn edge(rect: Rect, side: Vec2) -> Pos2 {
    rect.center() + side * rect.size() / 2.0
}

/// A box without its tick is nothing but an outline, and it is drawn on another
/// ground in each of these places.
#[test]
fn boxes_and_circles_can_be_seen_ticked_or_not_and_in_every_state() {
    let (_dir, files) = pair();
    for (theme, _) in THEMES {
        for (menu, controls) in [
            ("Panel B options", &["Follow changes on disk"][..]),
            ("Result options", &["Bottom", "Left"]),
            ("Settings", &["Use my [delta] gitconfig"]),
        ] {
            let launch = Launch { files: files.clone(), combine: true, ..Launch::default() };
            let mut window = open_sharp(SMALL, Settings { theme, ..plain() }, launch);
            click(&mut window, menu);
            for name in controls {
                window.get_by_label(name).scroll_to_me();
                settle(&mut window);
                let control = place_of(&window, name);
                for state in ["at rest", "pointed at", "focused"] {
                    match state {
                        "pointed at" => window.hover_at(control.center()),
                        "focused" => {
                            window.hover_at(control.left_top() - vec2(0.0, 40.0));
                            window.get_by_label(name).focus();
                        }
                        _ => window.hover_at(control.left_top() - vec2(0.0, 40.0)),
                    }
                    settle(&mut window);
                    let picture = Picture::of(&mut window, control.expand(8.0));
                    let ground = picture.at(control.left_center() - vec2(4.5, 0.0));
                    let mark = control.left_center() + vec2(8.0, 0.0);
                    for side in SIDES {
                        let seen = picture.strongest(ground, mark, side, 6.0, 9.0);
                        assert!(seen >= 3.0, "{theme:?}: {name:?} {state} is {seen:.2}:1 towards {side:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn the_blue_button_shows_the_pointer_and_the_keyboard() {
    let (_dir, files) = pair();
    for (theme, t) in THEMES {
        let mut window = open_sharp(SMALL, Settings { theme, ..plain() }, Launch { files: files.clone(), ..Launch::default() });
        let button = place_of(&window, "Compare");
        let fill = |window: &mut Window| Picture::of(window, button.expand(8.0)).at(button.left_center() + vec2(5.0, 0.0));
        assert_eq!(fill(&mut window), t.accent_solid, "{theme:?} at rest");
        window.hover_at(button.center());
        window.step();
        assert_eq!(fill(&mut window), t.accent_solid_hover, "{theme:?} pointed at");
        window.remove_cursor();
        window.key_press(Key::Tab);
        window.step();
        let picture = Picture::of(&mut window, button.expand(8.0));
        for side in SIDES {
            let at = |distance: f32| picture.at(edge(button, side) + side * distance);
            assert_eq!(at(2.0), t.accent, "{theme:?}: no ring towards {side:?}");
            // Without the gap the ring is only a slightly larger button.
            assert_eq!((at(0.5), at(4.0)), (t.surface_raised, t.surface_raised), "{theme:?}: no gap towards {side:?}");
        }
    }
}

/// Fails unless the control called `name` has a whole ring around it. The ring lies
/// outside its control, where the edge of a panel or a scrolling row would cut it off.
fn check_ring(window: &Window, name: &str, control: Rect) {
    let ring = rectangles(window).into_iter().find(|(_, shape)| {
        shape.stroke.color == Tokens::dark().accent && shape.stroke.width == 2.0
            && shape.rect.contains_rect(control) && control.expand(3.5).contains_rect(shape.rect)
    });
    let Some((clip, ring)) = ring else { panic!("no ring around {name:?} at {control:?}") };
    let reach = |rect: Rect| [-rect.left(), -rect.top(), rect.right(), rect.bottom()];
    for ((control, ring), clip) in reach(control).into_iter().zip(reach(ring.rect)).zip(reach(clip)) {
        // A button wider than the row it scrolls in is cut off itself, and a row
        // that has scrolled to one may stop a fraction of a point short of it.
        assert!(control > clip || ring <= clip + 0.5, "the ring around {name:?} ends at {ring}, cut off at {clip}");
    }
}

/// Everything the keyboard can be on, except for the editors, the lists that scroll
/// and the handles that resize: those have marks of their own.
fn is_control(role: Role) -> bool {
    matches!(
        role,
        Role::Button | Role::RadioButton | Role::Tab | Role::CheckBox | Role::ComboBox | Role::Slider | Role::SpinButton | Role::TextInput
    )
}

#[test]
fn a_whole_ring_surrounds_every_control_the_keyboard_reaches() {
    walk_with_tab(&[(WIDE, false, 13.0), (WIDE, true, 13.0), (SMALL, false, 20.0)], false);
}

#[test]
fn a_whole_ring_surrounds_every_control_the_keyboard_reaches_in_settings() {
    walk_with_tab(&[(WIDE, false, 13.0), (WIDE, true, 10.0), (SMALL, false, 20.0)], true);
}

fn walk_with_tab(windows: &[(egui::Vec2, bool, f32)], settings_open: bool) {
    let (_dir, files) = pair();
    for &(size, combine, ui_pt) in windows {
        let launch = Launch { files: files.clone(), combine, ..Launch::default() };
        let mut window = open_sized(size, Settings { ui_pt, settings_open, ..plain() }, launch);
        // Brings the button to try again into Settings.
        window.state_mut().preferences.themes_available = false;
        settle(&mut window);
        let mut reached = Vec::new();
        let mut roles = Vec::new();
        loop {
            window.key_press(Key::Tab);
            // egui moves the keyboard in one frame, and scrolls to it and draws the ring in the next ones.
            window.run_steps(3);
            let focused = window.get_by(|node| node.is_focused());
            let (role, control) = (focused.accesskit_node().role(), focused.rect());
            let name = focused.accesskit_node().label().unwrap_or_default();
            if reached.contains(&name) {
                break;
            }
            if is_control(role) {
                check_ring(&window, &name, control);
            }
            reached.push(name);
            roles.push(role);
        }
        assert!(reached.len() >= 20, "the keyboard only reached {reached:?}");
        if settings_open {
            let met = |role| roles.contains(&role);
            assert!(met(Role::CheckBox) && met(Role::ComboBox) && met(Role::Slider), "{reached:?}");
            for name in ["Interface size in points", "Retry theme and Git discovery", "Diagnostics"] {
                assert!(reached.iter().any(|reached| reached == name), "{name} is not among {reached:?}");
            }
            assert_eq!(reached.iter().any(|name| name.starts_with("Ignore lines matching")), !combine, "{reached:?}");
        }
    }
}

/// Of the line that has the keyboard egui changes only the fill, at 1.24:1.
#[test]
fn a_ring_marks_the_line_of_a_menu_that_has_the_keyboard() {
    let (_dir, files) = pair();
    for (combine, menu, least) in [
        (false, "Panel B options", 5), (false, "Panel B language: ", 2), (false, "Combine…", 3), (true, "Result options", 8),
        (false, "Syntax theme", 3),
    ] {
        let launch = Launch { files: files.clone(), combine, ..Launch::default() };
        let mut window = open(Settings { settings_open: menu == "Syntax theme", ..plain() }, launch);
        window.state_mut().preferences.themes = vec![("Nord".into(), true), ("GitHub".into(), false)];
        settle(&mut window);
        let controls = |window: &Window| {
            window.get_all_by(|node| is_control(node.role()))
                .map(|node| {
                    let ak = node.accesskit_node();
                    (ak.id(), ak.label().unwrap_or_default(), node.rect())
                })
                .collect::<Vec<_>>()
        };
        let before = controls(&window);
        click(&mut window, menu);
        let lines: Vec<_> = controls(&window).into_iter().filter(|control| !before.contains(control)).collect();
        assert!(lines.len() >= least, "{menu} has only {lines:?}");
        for (id, line, place) in lines {
            let control = window.query_by(|node| node.id() == id)
                .unwrap_or_else(|| panic!("{line:?} has gone"));
            if control.accesskit_node().is_disabled() {
                continue;
            }
            control.focus();
            settle(&mut window);
            let control = window.get_by(|node| node.is_focused());
            assert_eq!(control.accesskit_node().id(), id, "{menu}: the keyboard is not on {line:?}");
            check_ring(&window, &line, place);
        }
    }
}

/// egui makes a line to type in only as high as its text.
#[test]
fn a_line_to_type_in_is_as_high_as_the_controls_beside_it() {
    let (_dir, files) = pair();
    for ui_pt in [10.0, 13.0, 20.0] {
        let settings = Settings { ui_pt, settings_open: true, ..plain() };
        let mut window = open(settings, Launch { files: files.clone(), ..Launch::default() });
        let same = |window: &Window, line: &str, beside: &str| {
            let [line_height, control] = [line, beside].map(|name| place_of(window, name).height());
            assert!((line_height - control).abs() < 0.6, "{ui_pt} pt: {line:?} is {line_height} high, and {beside:?} {control}");
        };
        same(&window, "Ignore lines matching", "App theme");
        press(&mut window, egui::Modifiers::COMMAND, Key::F);
        same(&window, "Find in rendered diff", "Next difference");
        click(&mut window, "Panel B language: ");
        same(&window, "Language of panel B", "Detect automatically");
    }
}

/// A number starts out selected when the keyboard comes to it. Its text has to stand
/// out from the colour of a selection.
#[test]
fn a_number_can_be_read_while_it_is_typed() {
    for (theme, _) in THEMES {
        let mut window = open_sharp(WIDE, Settings { theme, settings_open: true, ..plain() }, Launch::default());
        window.get_by_label("Interface size in points").focus();
        settle(&mut window);
        let number = place_of(&window, "Interface size in points");
        let picture = Picture::of(&mut window, number.expand(8.0));
        let row = texts(&window).into_iter().find(|text| number.contains(text.row.center())).expect("the number").row;
        // Left of the first digit there is only the selection.
        let ground = picture.at(row.left_center());
        let digits = picture.strongest(ground, row.left_center(), Vec2::RIGHT, 0.0, row.width());
        assert!(digits >= 4.5, "{theme:?}: {digits:.2}:1");
    }
}

/// Both show the same size. Where the labels are above their controls, nothing else
/// says that the two belong together.
#[test]
fn the_number_of_a_slider_is_beside_it_whatever_the_size() {
    for (size, ui_pt) in [(WIDE, *UI_PT.start()), (WIDE, *UI_PT.end()), (SMALL, *UI_PT.end())] {
        let window = open_sized(size, Settings { ui_pt, settings_open: true, ..plain() }, Launch::default());
        for name in ["Interface size", "Diff size"] {
            let rail = places(&window).into_iter().find(|(role, label, _)| *role == Role::Slider && label == name).expect("a slider").2;
            let number = place_of(&window, &format!("{name} in points"));
            let apart = (number.center().y - rail.center().y).abs();
            assert!(number.left() > rail.right() && apart <= 0.5, "{name} at {ui_pt} pt: {rail:?}, and its number {number:?}");
        }
    }
}

/// The box of a list is as high as the arrow in it, which has a size of its own.
#[test]
fn the_labels_in_settings_are_level_with_their_controls() {
    for ui_pt in [*UI_PT.start(), 13.0] {
        let window = open(Settings { ui_pt, settings_open: true, ..plain() }, Launch::default());
        let texts = texts(&window);
        for label in ["App theme", "Interface font", "Interface size", "Diff font", "Diff size", "Syntax theme"] {
            let label = texts.iter().find(|text| text.says == label).unwrap_or_else(|| panic!("no {label:?}"));
            let level: Vec<_> = texts.iter()
                .filter(|text| text.row.left() > label.row.right() && text.row.y_range().contains(label.row.center().y)).collect();
            assert!(!level.is_empty(), "{ui_pt} pt: nothing is beside {:?}", label.says);
            for text in level {
                let apart = text.row.center().y - label.row.center().y;
                assert!(apart.abs() <= 0.5, "{ui_pt} pt: {:?} is {apart} lower than {:?}", text.says, label.says);
            }
        }
    }
}

/// The handle has to be found without knowing where it is, and must not look like a
/// lighter track with a darker handle in it.
#[test]
fn a_scrollbar_handle_can_be_seen_and_its_track_cannot() {
    let (_dir, files) = pair();
    for (theme, _) in THEMES {
        let mut window = open_sharp(SMALL, Settings { theme, ..plain() }, Launch { files: files.clone(), ..Launch::default() });
        window.remove_cursor();
        settle(&mut window);
        let bars: Vec<_> = places(&window).into_iter()
            .filter(|(role, _, bar)| *role == Role::ScrollBar && bar.height() > bar.width())
            .map(|(_, _, bar)| bar).collect();
        assert_eq!(bars.len(), 3, "both editors and the diff scroll");
        for bar in bars {
            let picture = Picture::of(&mut window, bar.expand(8.0));
            let across = |y: f32| {
                let start = pos2(bar.left(), y);
                picture.strongest(picture.at(start - vec2(2.0, 0.0)), start, Vec2::RIGHT, 0.0, bar.width() - 0.5)
            };
            // Nothing is scrolled yet: the handle is at the top, the bottom is track.
            for y in [bar.top() + 4.0, bar.top() + 20.0] {
                assert!(across(y) >= 3.0, "{theme:?}: the handle in {bar:?} is {:.2}:1 at {y}", across(y));
            }
            let track = across(bar.bottom() - 4.0);
            assert!(track <= 1.05, "{theme:?}: the track in {bar:?} is {track:.2}:1");
        }
    }
}

#[test]
fn a_split_handle_can_be_seen_before_it_is_pointed_at() {
    let (_dir, files) = pair();
    for (theme, _) in THEMES {
        for (size, placement, settings_open, handles) in [
            (SMALL, ResultPlacement::Bottom, false, &["panels-building", "result-bottom"][..]),
            (WIDE, ResultPlacement::Right, true, &["panels-building", "result-right", "settings"]),
        ] {
            let settings = Settings { theme, result_placement: placement, ..plain() };
            let mut window = open_sharp(size, settings, Launch { files: files.clone(), combine: true, ..Launch::default() });
            if settings_open {
                click(&mut window, "Settings");
            }
            window.remove_cursor();
            settle(&mut window);
            for panel in handles {
                let handle = handle(&window, panel);
                let picture = Picture::of(&mut window, handle.expand(8.0));
                let (along, across) = if handle.width() > handle.height() { (Vec2::X, Vec2::Y) } else { (Vec2::Y, Vec2::X) };
                let middle = handle.center();
                for ground in [middle - across * 5.0, middle + across * 5.0].map(|place| picture.at(place)) {
                    for reach in [-16.0, 0.0, 16.0] {
                        let grip = contrast(picture.at(middle + along * reach), ground);
                        assert!(grip >= 3.0, "{theme:?}: the grip on {panel} is {grip:.2}:1 at {reach}");
                    }
                    let line = picture.strongest(ground, middle + along * 60.0, across, 0.0, 0.5);
                    assert!(line >= 1.3, "{theme:?}: the line on {panel} is {line:.2}:1");
                }
            }
        }
    }
}

#[test]
fn a_split_handle_turns_blue_while_it_is_pointed_at_dragged_or_has_the_keyboard() {
    let (_dir, files) = pair();
    let t = Tokens::dark();
    for (placement, panels) in [
        (ResultPlacement::Bottom, &["panels-building", "result-bottom", "settings"][..]),
        (ResultPlacement::Left, &["result-left"]),
        (ResultPlacement::Right, &["result-right"]),
    ] {
        let settings = Settings { result_placement: placement, ..plain() };
        let mut window = open(settings, Launch { files: files.clone(), combine: true, ..Launch::default() });
        click(&mut window, "Settings");
        for panel in panels {
            // The last two rectangles over the middle of the edge are its line and its grip.
            let colours = |window: &Window| {
                let middle = handle(window, panel).center();
                let mut over: Vec<_> = rectangles(window).into_iter()
                    .filter(|(clip, shape)| clip.contains(middle) && shape.rect.contains(middle) && shape.rect.size().min_elem() <= 4.0)
                    .map(|(_, shape)| shape.fill).collect();
                assert!(over.len() >= 2, "{panel} has no line with a grip");
                over.split_off(over.len() - 2)
            };
            window.remove_cursor();
            settle(&mut window);
            assert_eq!(colours(&window), [t.border_strong, t.text_muted], "{panel} at rest");
            let start = handle(&window, panel).center();
            window.hover_at(start);
            settle(&mut window);
            assert_eq!(colours(&window), [t.accent; 2], "{panel} pointed at");
            window.drag_at(start);
            window.step();
            window.hover_at(start + vec2(9.0, 9.0));
            window.step();
            window.step();
            assert_ne!(handle(&window, panel).center(), start, "{panel} was not dragged");
            assert_eq!(colours(&window), [t.accent; 2], "{panel} dragged");
            window.drop_at(start + vec2(9.0, 9.0));
            window.remove_cursor();
            settle(&mut window);
            assert_eq!(colours(&window), [t.border_strong, t.text_muted], "{panel} let go");
            window.ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(*panel).with("__resize")));
            settle(&mut window);
            assert_eq!(colours(&window), [t.accent; 2], "{panel} focused");
        }
    }
}

/// egui leaves the border out of the size of a button that has no frame at rest. Such
/// a button grows under the pointer, and with it the row, and everything below that.
#[test]
fn nothing_moves_when_a_button_is_pointed_at() {
    let (_dir, files) = pair();
    for (size, ui_pt, combine, settings_open) in [
        (WIDE, 13.0, false, true), (WIDE, 13.0, true, false), (SMALL, 20.0, true, false),
    ] {
        let launch = Launch { files: files.clone(), combine, ..Launch::default() };
        let mut window = open_sized(size, Settings { ui_pt, ..plain() }, launch);
        if settings_open {
            click(&mut window, "Settings");
        }
        window.remove_cursor();
        settle(&mut window);
        let rest = places(&window);
        assert!(rest.iter().any(|(_, name, _)| name == "Diff scroll region"), "the diff is among them");
        let buttons: Vec<_> = rest.iter()
            .filter(|(role, _, _)| matches!(role, Role::Button | Role::RadioButton | Role::CheckBox | Role::Tab | Role::ComboBox))
            .collect();
        assert!(buttons.len() >= 20, "only {} buttons", buttons.len());
        for (_, name, button) in buttons {
            window.hover_at(button.center());
            for _ in 0..3 {
                window.step();
            }
            let now = places(&window);
            let moved: Vec<_> = rest.iter().filter(|place| !now.contains(place)).collect();
            assert!(moved.is_empty(), "at {ui_pt} pt pointing at {name:?} moved {moved:#?}");
        }
    }
}

/// `rows` has one text of each row, and how many the row has at least.
fn assert_level(window: &Window, rows: &[(&str, usize)], window_is: &str) {
    let texts = texts(window);
    for (one, least) in rows {
        let middle = texts.iter().find(|text| text.says == *one).unwrap_or_else(|| panic!("no {one:?}")).row.center().y;
        let row: Vec<_> = texts.iter().filter(|text| text.row.y_range().contains(middle)).collect();
        let said: Vec<_> = row.iter().map(|text| (&text.says, text.row.center().y, text.baseline)).collect();
        assert!(row.len() >= *least, "{window_is}: only {said:?} beside {one:?}");
        assert!(row.iter().all(|text| (text.row.center().y - middle).abs() <= 0.5), "{window_is}: {said:#?}");
        // Texts of two sizes that share a middle have baselines this close.
        let (low, high) = row.iter().fold((f32::MAX, f32::MIN), |(low, high), text| (low.min(text.baseline), high.max(text.baseline)));
        assert!(high - low <= 2.0, "{window_is}: baselines {low} to {high} in {said:#?}");
    }
}

#[test]
fn the_texts_of_a_row_share_a_line() {
    let (_dir, files) = pair();
    for ui_pt in [*UI_PT.start(), 13.0, *UI_PT.end()] {
        for size in [WIDE, SMALL] {
            let window = |files: &[PathBuf], combine| {
                open_sized(size, Settings { ui_pt, ..plain() }, Launch { files: files.to_vec(), combine, ..Launch::default() })
            };
            let window_is = format!("{ui_pt} pt, {size:?}");
            assert_level(&window(&files, false), &[("Compare", 5), ("A", 6), ("Swap", 5), ("Copy diff", 4)], &window_is);
            let building = [("Compare", 5), ("A", 6), ("Stop building", 5), ("Copy diff", 4), ("Copy", 4)];
            assert_level(&window(&files, true), &building, &window_is);
            // In a small window these rows can be out of view.
            if size == WIDE {
                assert_level(&window(&[], false), &[("paste into a new panel", 2), ("compare", 2)], &window_is);
            }
        }
    }
}

#[test]
fn no_text_is_smaller_than_nine_points() {
    let (_dir, files) = pair();
    let smallest = Settings { ui_pt: *UI_PT.start(), mono_pt: *crate::settings::MONO_PT.start(), ..plain() };
    for (combine, open) in [(false, None), (true, None), (false, Some("Settings")), (false, Some("Help")), (true, Some("Result options"))] {
        let launch = Launch { files: files.clone(), combine, ..Launch::default() };
        let mut window = open_sized(vec2(1240.0, 1800.0), smallest.clone(), launch);
        if let Some(open) = open {
            click(&mut window, open);
        }
        for text in texts(&window) {
            assert!(text.points >= 9.0, "{:?} is drawn at {} points", text.says, text.points);
        }
    }
}

/// Two texts have differences. A change is something that somebody made, like what
/// B did to the text a result was started from.
#[test]
fn no_label_calls_a_difference_a_change() {
    let (_dir, files) = pair();
    for (combine, open) in [(false, None), (false, Some("Settings")), (false, Some("Help")), (true, None), (true, Some("Panel B options"))] {
        let launch = Launch { files: files.clone(), combine, ..Launch::default() };
        let mut window = open_sized(vec2(1240.0, 1800.0), plain(), launch);
        if let Some(open) = open {
            click(&mut window, open);
        }
        let says: Vec<_> = window.get_all_by(|_| true).flat_map(|node| {
            let node = node.accesskit_node();
            [node.label(), node.value(), node.description()].into_iter().flatten()
        }).collect();
        assert!(says.iter().any(|text| text.contains("difference")));
        for text in says {
            let mut words = text.split(|c: char| !c.is_alphabetic()).map(str::to_lowercase);
            let made = text == "Follow changes on disk" || text.ends_with(" changes from B");
            assert!(!words.any(|word| word == "change" || word == "changes") || made, "{text:?}");
            assert!(!text.contains("git's"), "{text:?} writes Git's name in another way than the rest");
        }
    }
}

#[test]
fn titles_are_larger_than_the_text_below_them_and_no_fainter() {
    for ((theme, t), ui_pt) in [(THEMES[0], *UI_PT.start()), (THEMES[1], 13.0), (THEMES[0], *UI_PT.end())] {
        for (open, title) in [(None, "Nothing to compare yet"), (Some("Settings"), "Settings"), (Some("Help"), "Keyboard & gestures")] {
            let mut window = open_sized(WIDE, Settings { theme, ui_pt, ..plain() }, Launch::default());
            if let Some(open) = open {
                click(&mut window, open);
            }
            let largest = texts(&window).into_iter().filter(|text| text.says == title)
                .max_by(|a, b| a.points.total_cmp(&b.points)).unwrap_or_else(|| panic!("no {title:?}"));
            assert!(largest.points >= 1.25 * ui_pt, "{title:?} at {ui_pt} pt is {}", largest.points);
            assert_eq!(largest.colour, t.text_primary, "{title:?} in {theme:?}");
        }
    }
}
