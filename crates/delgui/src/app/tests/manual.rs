//! What the manual says about the window, held against the window. What it says about
//! flags, defaults, limits and keys is checked in `crate::docs`.

use super::window::{Window, click, open, open_sized, paste_into, plain, text, texts};
use super::*;

/// The text a reader can see whole in the last frame, piece by piece.
fn painted(window: &Window) -> Vec<String> {
    texts(window).into_iter().filter(|text| text.seen.expand(0.5).contains_rect(text.row)).map(|text| text.says).collect()
}

/// What a side placement costs is a count the window shows, so the reference
/// quotes that count rather than an estimate.
#[test]
fn the_reference_states_the_columns_a_side_placement_costs() {
    let columns = |placement| {
        let launch = Launch { preload: Some("one\ntwo\n".into()), combine: true, ..Launch::default() };
        let mut window = open_sized(Vec2::new(1600.0, 900.0), Settings { result_placement: placement, ..plain() }, launch);
        click(&mut window, "Compare");
        let count = painted(&window).iter().find_map(|text| text.strip_suffix(" columns")?.parse::<usize>().ok());
        count.expect("a column count")
    };
    let [bottom, left, right] = ResultPlacement::ALL.map(columns);
    assert_eq!(left, right, "the two sides cost the same");
    let cost = format!("about {} of the {bottom} diff columns in a 1600 px window", bottom - right);
    assert!(crate::docs::reference().contains(&cost), "the reference does not say {cost:?}");
}

/// A newcomer follows the first page step by step, so the walk is taken here
/// as it is written: a label, a count or a button that the page names and
/// the window does not show fails, and so does a count it leaves out.
#[test]
fn the_first_comparison_page_describes_what_the_window_shows() {
    let page = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/guide.md")).unwrap();
    let on_the_page = |label: &'static str| {
        assert!(page.contains(&format!("**{label}**")), "docs/guide.md does not name {label:?}");
        label
    };
    let mut window = open(plain(), Launch::default());
    for (panel, input) in ["Panel A editor", "Panel B editor"].into_iter().zip(crate::docs::tutorial_inputs()) {
        paste_into(&mut window, panel, input);
    }
    for count in ["1 of 1", "2 differences in 1 block"].map(on_the_page) {
        assert!(painted(&window).iter().any(|text| text == count), "{count:?} is not among {:#?}", painted(&window));
    }

    click(&mut window, on_the_page("Combine…"));
    click(&mut window, on_the_page("A · Pasted text"));
    assert!(painted(&window).iter().any(|text| text == "2 changes from B"));
    let take = on_the_page("Use B's version");
    assert_eq!(painted(&window).iter().filter(|text| *text == take).count(), 2, "a button for each change");
    click(&mut window, take);
    assert!(painted(&window).iter().any(|text| text == "1 change from B"));
    let result = text(&window, window.state().result_panel().unwrap());
    for line in ["timeout_seconds=45", "retries=2"] {
        assert!(page.contains(&format!("`{line}`")) && result.lines().any(|l| l == line), "{line} in {result:?}");
    }
}
