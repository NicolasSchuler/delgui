//! How much of a long line is drawn, and whether what is missing is counted.
//!
//! The count is worked out from the patch, so it is held here against the marks
//! the installed delta leaves where it cuts a line.

mod common;

use std::sync::OnceLock;

use common::under_gitconfig;
use delgui_core::ansi::{Color, Line};
use delgui_core::comparison::{Comparison, Mode, compare, text_columns};
use delgui_core::config;
use delgui_core::delta::{Cancel, Delta, Granularity, Input, Options};
use delgui_core::fit::{Fit, LineLimits, MAX_LINE_LENGTH, MAX_WRAP_LINES, MIN_WRAP_LINES};

fn delta() -> &'static Delta {
    static DELTA: OnceLock<Delta> = OnceLock::new();
    DELTA.get_or_init(|| {
        Delta::discover().expect("these tests require `delta` on PATH (brew install git-delta)")
    })
}

fn read(base: &str, candidate: &str, opts: &Options) -> Comparison {
    let input = |text: &str| Input::new(text);
    compare(delta(), &input(base), &input(candidate), opts, Mode::Read, &Cancel::default()).unwrap()
}

/// Without a gitconfig, and without anything but the changed lines: an unchanged
/// one that is cut has a mark in both halves and is not what is counted.
fn options() -> Options {
    Options { inherit_gitconfig: false, context: 0, hunk_headers: false, ..Options::default() }
}

/// The options a frontend passes when it inherits the gitconfig of this process.
fn inheriting() -> Options {
    let mut opts = Options { inherit_gitconfig: true, ..options() };
    opts.inherited = config::discover(None).unwrap().inherited_by(&opts);
    opts
}

/// Lines that delta marked as cut. Side by side the mark is in reverse video;
/// in one column it looks like the text, so the texts here never contain it.
fn marks(diff: &Comparison, side_by_side: bool) -> usize {
    diff.lines.iter().flat_map(|row| &row.spans)
        .filter(|span| if side_by_side { span.style.reverse && span.text == "→" } else { span.text.ends_with('→') })
        .count()
}

/// Whether the installed delta measures characters as this crate does. 0.18 has
/// older tables: it adds up the parts of an emoji, and a tab is nothing to it
/// where it cuts a line in one column.
fn measures_alike() -> bool {
    let opts = Options { side_by_side: true, line_numbers: false, width: 20, ..options() };
    let row: String = read("👩\u{200d}🚀\n", "x\n", &opts).lines[0].spans.iter().map(|span| span.text.as_str()).collect();
    row.split('x').next().unwrap().matches(' ').count() == 8
}

/// How a changed line is laid out. `taken` is every width in this test of what
/// stands before the text in each half: line number and sign.
struct Layout<'a> {
    side_by_side: bool,
    wrap: bool,
    line_numbers: bool,
    taken: &'a [usize],
}

/// Changed lines that end right before and right after the point where delta
/// begins to cut, with every kind of character in them. `tab` is how wide delta
/// draws one.
fn assert_cuts_are_counted(base: &Options, tab: usize, layout: &Layout) {
    let &Layout { side_by_side, wrap, line_numbers, taken } = layout;
    // An odd width, where the right half is a column wider than the left.
    let halves = [38, 39];
    let opts = Options { side_by_side, wrap, line_numbers, width: 77, ..base.clone() };
    // Every row but the last gives a column to the wrap mark.
    let rows = if wrap { MAX_WRAP_LINES as usize + 1 } else { 1 };
    let mut fits: Vec<usize> = if side_by_side {
        halves.iter().flat_map(|half| taken.iter().map(move |taken| rows * (half - taken - 1) + 1)).collect()
    } else {
        vec![MAX_LINE_LENGTH as usize - 1]
    };
    fits.sort_unstable();
    fits.dedup();
    let line = |pattern: &str, each: usize, length: usize, last: char| {
        let filler = "x".repeat((length - 1) % each);
        format!("{}{filler}{last}\n", pattern.repeat((length - 1) / each))
    };
    let plain = |last| fits.iter().flat_map(|&fits| [fits, fits + 1])
        .map(|length| line("a", 1, length, last)).collect::<String>();
    // A tab is one character where delta counts what it reads.
    let tab = if side_by_side { tab } else { 1 };
    let alike = measures_alike();
    // The second row holds a sign that only an invisible character makes wide, an emoji made
    // of two, and the colour of a pasted log, which delta takes out of the text. The sign has
    // a space after it, or delta would measure that character with the changed word.
    let every = |last| plain(last) + &[
        ("日", 2), ("\t", tab), ("한x", 3), ("😀", 2), ("e\u{301}", 1), ("✅", 2), ("⭐ ", 3),
        ("⚠\u{fe0f} ", 3), ("👩\u{200d}🚀", 2), ("\u{1b}[32mok\u{1b}[0m", 2),
    ].iter()
        .filter(|(pattern, _)| alike || !(pattern.contains('\u{200d}') || *pattern == "\t" && !side_by_side))
        .flat_map(|&(pattern, each)| {
            // A wide character that no longer fits leaves a gap in every row.
            let gap = if side_by_side && wrap { MAX_WRAP_LINES as usize } else { 1 };
            [fits[0] - gap, fits[0] - gap + 1, fits[0], fits[0] + 1].map(|length| line(pattern, each, length, last))
        }).collect::<String>();
    let mut cases = vec![
        (String::new(), String::new(), every('1'), every('2')),
        // Long on the left alone, or the halves could be taken for each other.
        (String::new(), String::new(), plain('1'), "2\n".into()),
    ];
    if side_by_side && line_numbers {
        // A fifth digit widens both number columns, whichever side has it.
        let after = 9_999 - 2 * fits.len();
        cases.extend([(after - 1, 0), (after, 0), (after - 200, 500)].map(|(above, inserted)| {
            let same = "k\n".repeat(above);
            (same.clone(), "new\n".repeat(inserted) + &same, plain('1'), plain('2'))
        }));
    }
    for (number, (old, new, before, now)) in cases.into_iter().enumerate() {
        let diff = read(&(old + &before), &(new + &now), &opts);
        let marks = marks(&diff, side_by_side);
        let case = format!("case {number}, side_by_side={side_by_side} wrap={wrap} line_numbers={line_numbers}");
        assert!((1..2 * before.lines().count()).contains(&marks), "{case}: {marks} lines are cut, so no edge is tested");
        assert_eq!(diff.fit.cut, marks, "{case}");
    }
}

#[test]
fn every_wrapped_line_delta_cuts_is_counted_and_no_other() {
    let opts = options();
    assert_cuts_are_counted(&opts, 8, &Layout { side_by_side: true, wrap: true, line_numbers: true, taken: &[6, 7] });
    assert_cuts_are_counted(&opts, 8, &Layout { side_by_side: true, wrap: true, line_numbers: false, taken: &[0] });
}

#[test]
fn every_line_cut_at_the_edge_of_its_half_is_counted_and_no_other() {
    let opts = options();
    assert_cuts_are_counted(&opts, 8, &Layout { side_by_side: true, wrap: false, line_numbers: true, taken: &[6, 7] });
    assert_cuts_are_counted(&opts, 8, &Layout { side_by_side: true, wrap: false, line_numbers: false, taken: &[0] });
}

/// In a wide window the rows have room for more than delta reads of a line.
#[test]
fn a_line_too_long_for_a_wide_window_is_counted_and_no_other() {
    let opts = Options { side_by_side: true, width: 400, ..options() };
    // The sign is one of the columns.
    let both = |last| [1, 0].map(|less| "a".repeat(MAX_LINE_LENGTH as usize - 1 - less) + last).concat();
    let diff = read(&both("1\n"), &both("2\n"), &opts);
    assert!(diff.fit.limits.wrap_lines < MAX_WRAP_LINES, "the rows are not what ends these lines");
    // This limit leaves the mark it has in one column.
    assert_eq!((diff.fit.cut, marks(&diff, false)), (2, 2));
}

#[test]
fn every_line_too_long_for_one_column_is_counted_and_no_other() {
    for line_numbers in [true, false] {
        assert_cuts_are_counted(&options(), 8, &Layout { side_by_side: false, wrap: true, line_numbers, taken: &[] });
    }
}

/// What stands in front of the text is up to the user, and with both numbers in a format delta
/// writes one even in the rows that go on with a line. Behind it is the whole text and nothing else.
#[test]
fn the_text_of_a_hunk_stands_in_the_columns_that_are_said() {
    if !under_gitconfig("the_text_of_a_hunk_stands_in_the_columns_that_are_said", concat!(
        "[delta \"line\"]\n\tline-numbers-left-format = \"\"\n\tline-numbers-right-format = \"│ \"\n",
        "[delta \"both\"]\n\tline-numbers-left-format = \"{nm:>2} {np:<2}┊\"\n",
        "\tline-numbers-right-format = \"{nm:>2}|{np:<2}┊ \"\n",
        "[delta \"signs\"]\n\tkeep-plus-minus-markers = true\n",
    ), &[]) {
        return;
    }
    let long = |word: &str| (0..40).map(|i| format!("{word}{i:02}")).collect::<Vec<_>>().join(" ");
    // The numbers of the second hunk are wider than what the formats ask for.
    let text = |word: &str| (1..=12_000).map(|i| if i == 5 || i == 11_000 { long(word) + "\n" } else { "same\n".into() }).collect::<String>();
    let (base, candidate) = (text("old"), text("new"));
    for (feature, line_numbers) in [("", true), ("", false), ("line", true), ("both", true), ("signs", true), ("signs", false)] {
        // An even and an odd number of columns.
        for width in [120, 121] {
            let features = Some(feature.to_owned()).filter(|name| !name.is_empty()).into_iter().collect();
            let mut opts = Options { side_by_side: true, line_numbers, width, features, ..inheriting() };
            opts.inherited = config::discover(None).unwrap().inherited_by(&opts);
            let diff = read(&base, &candidate, &opts);
            let hunks = diff.hunks.as_ref().unwrap();
            assert_eq!(hunks.len(), 2);
            for (hunk, rows) in hunks {
                let halves = text_columns(&opts, hunk).expect("there are two halves");
                for (columns, word) in halves.into_iter().zip(["old", "new"]) {
                    let drawn: String = diff.lines[rows.clone()].iter().map(|row| {
                        let part: String = row.plain_text().chars().skip(columns.start).take(columns.len()).collect();
                        // Only a broken row is full, and then it ends with the mark.
                        part.strip_suffix('↵').map_or_else(|| part.trim_end().to_owned(), str::to_owned)
                    }).collect();
                    assert_eq!(drawn, long(word), "{feature:?}, numbers {line_numbers}, {width} columns, {columns:?}");
                }
            }
            assert_eq!(text_columns(&Options { side_by_side: false, ..opts }, &hunks[0].0), None);
        }
    }
}

/// Number formats, tabs and signs all come out of the room a line has.
#[test]
fn cuts_are_counted_under_the_users_own_layout_settings() {
    if !under_gitconfig("cuts_are_counted_under_the_users_own_layout_settings", concat!(
        "[delta]\n\ttabs = 3\n\tkeep-plus-minus-markers = true\n",
        "\tline-numbers-left-format = \"{nm:>6} | \"\n\tline-numbers-right-format = \"{np:^7}|\"\n",
    ), &[]) {
        return;
    }
    let opts = inheriting();
    for wrap in [true, false] {
        assert_cuts_are_counted(&opts, 3, &Layout { side_by_side: true, wrap, line_numbers: true, taken: &[9, 10] });
    }
    assert_cuts_are_counted(&opts, 3, &Layout { side_by_side: true, wrap: false, line_numbers: false, taken: &[1] });
    assert_cuts_are_counted(&opts, 3, &Layout { side_by_side: false, wrap: true, line_numbers: true, taken: &[] });
}

/// In one column the user's own limit stands. Side by side with Wrap on, delta
/// itself raises it to what the rows have room for.
#[test]
fn a_length_limit_from_the_users_configuration_is_kept_and_counted() {
    if !under_gitconfig("a_length_limit_from_the_users_configuration_is_kept_and_counted",
        "[delta]\n\tmax-line-length = 200\n[delta \"whole\"]\n\tmax-line-length = 0\n", &[]) {
        return;
    }
    let line = |length: usize, last: &str| format!("{}{last}\n", "a".repeat(length - 1));
    // The sign counts as one of the 200.
    let (base, candidate) = (line(199, "1") + &line(200, "1"), line(199, "2") + &line(200, "2"));
    let one_column = inheriting();
    let diff = read(&base, &candidate, &one_column);
    assert_eq!((diff.fit.cut, marks(&diff, false)), (2, 2));
    assert_eq!(diff.fit.limits.length, None, "a limit is stated over the user's own");

    let wide = Options { side_by_side: true, width: 240, ..one_column.clone() };
    let long = |last| line(5_000, last);
    let diff = read(&long("1"), &long("2"), &wide);
    assert_eq!((diff.fit.cut, marks(&diff, true)), (0, 0));

    // 0 is delta's way of saying never, and here it comes from a preset.
    let mut whole = Options { features: vec!["whole".into()], ..one_column };
    whole.inherited = config::discover(None).unwrap().inherited_by(&whole);
    assert_eq!(whole.inherited["max-line-length"], "200", "[delta] wins over a preset");
    whole.inherited.insert("max-line-length".into(), "0".into());
    let diff = read(&line(20_000, "1"), &line(20_000, "2"), &whole);
    assert_eq!(diff.fit.cut, 0);
}

/// `length` characters of words, without a digit or a mark of any kind.
fn prose(length: usize) -> String {
    "a line of plain words that goes on and on ".chars().cycle().take(length).collect()
}

/// `text` with one character replaced at each of these places.
fn edited(text: &str, places: &[usize], with: char) -> String {
    text.chars().enumerate().map(|(i, c)| if places.contains(&i) { with } else { c }).collect()
}

/// The backgrounds along a row, one for each stretch of the same colour.
fn backgrounds(row: &Line) -> Vec<Color> {
    let mut stretches: Vec<_> = row.spans.iter().filter_map(|span| span.style.bg).collect();
    stretches.dedup();
    stretches
}

fn drawn(diff: &Comparison) -> String {
    diff.lines.iter().map(|row| row.plain_text()).collect()
}

#[test]
fn a_change_late_in_a_long_line_is_on_screen_side_by_side() {
    // A paragraph on one line, with one character changed in its last quarter.
    // Nine rows of a 60-column half end long before that.
    let text = prose(989);
    let (old, new) = (edited(&text, &[761], '1') + "\n", edited(&text, &[761], '2') + "\n");
    let opts = Options { side_by_side: true, line_numbers: false, ..options() };
    let diff = read(&old, &new, &opts);
    assert!(drawn(&diff).contains('1') && drawn(&diff).contains('2'), "the change is not drawn");
    assert_eq!(diff.fit.cut, 0);
    // Without Wrap both halves end at their edge, and the count says so.
    let diff = read(&old, &new, &Options { wrap: false, ..opts });
    assert!(!drawn(&diff).contains('1') && !drawn(&diff).contains('2'));
    assert_eq!(diff.fit.cut, 2);
}

#[test]
fn a_change_past_deltas_own_limit_is_on_screen_in_one_column() {
    let text = prose(5_500);
    let (old, new) = (edited(&text, &[5_000], '1') + "\n", edited(&text, &[5_000], '2') + "\n");
    let diff = read(&old, &new, &Options { line_numbers: false, ..options() });
    assert!(drawn(&diff).contains('1') && drawn(&diff).contains('2'), "the change is not drawn");
    assert_eq!(diff.fit.cut, 0);
}

/// The limits exist for this case: without one, delta takes seconds here.
#[test]
fn a_minified_line_is_drawn_up_to_the_limits_and_its_rest_is_counted() {
    let line = |last| format!("{{\"payload\":\"{}\",\"value\":{last}}}\n", "abcde".repeat(22_200));
    let side_by_side = read(&line(1), &line(2), &Options { side_by_side: true, width: 160, ..options() });
    assert_eq!(side_by_side.fit.cut, 2);
    let rows = side_by_side.lines.iter().filter(|row| row.plain_text().contains("abcde")).count();
    assert_eq!(rows, 1 + MAX_WRAP_LINES as usize);

    let one_column = read(&line(1), &line(2), &Options { line_numbers: false, ..options() });
    assert_eq!(one_column.fit.cut, 2);
    let widths: Vec<_> = one_column.lines.iter().map(|row| row.plain_text().chars().count()).collect();
    assert_eq!(widths, [MAX_LINE_LENGTH as usize; 2]);
}

/// Every extra row costs delta time and the window memory, so a file full of
/// long lines gets fewer of them for each.
#[test]
fn many_long_lines_share_a_budget_of_rows() {
    let text = prose(1_200);
    let lines = |with: char| (0..200).map(|i| edited(&text, &[i, 800 + i], with) + "\n").collect::<String>();
    let diff = read(&lines('1'), &lines('2'), &Options { side_by_side: true, width: 60, ..options() });
    let limit = diff.fit.limits.wrap_lines;
    assert!(MIN_WRAP_LINES < limit && limit < MAX_WRAP_LINES, "{limit} rows");
    let least = 2 * 200 * (MIN_WRAP_LINES as usize + 1);
    assert!(diff.lines.len() <= least + 10_000, "{} rows", diff.lines.len());
    assert_eq!(diff.fit.cut, 400, "what the budget leaves out is still said");
}

/// delta gives up on two lines with too many tokens between their changes, some
/// 3,100 in 0.25.0. It then marks nothing, and side by side draws the new line
/// below the old one instead of next to it. Digits and tables have the most
/// tokens for their length: every comma, and every space a tab stands for.
#[test]
fn changes_far_apart_in_a_long_line_are_still_marked() {
    let repeated = |pattern: &str, length| pattern.chars().cycle().take(length).collect::<String>();
    // The sign is one of the columns.
    let longest = MAX_LINE_LENGTH as usize - 1;
    let texts = [
        ("prose", prose(longest)),
        ("code", repeated("if(a){b(c.d)}", longest)),
        ("digits", repeated("7,", longest)),
        ("a table", repeated("7\t", 2_000)),
    ];
    for ((name, text), granularity) in texts.iter().flat_map(|text| {
        [Granularity::Character, Granularity::Word].map(|granularity| (text, granularity))
    }) {
        let line = |with| edited(text, &[200, text.len() - 200], with) + "\n";
        let opts = Options { granularity, ..options() };
        let one_column = read(&line('1'), &line('2'), &opts);
        assert_eq!(one_column.fit.cut, 0, "{name}");
        for row in one_column.lines.iter().filter(|row| row.fill_to_eol.is_some()) {
            let stretches = backgrounds(row);
            assert!(stretches.len() >= 5, "{name}, {granularity:?}: a change does not stand out: {stretches:?}");
        }
        let side_by_side = read(&line('1'), &line('2'), &Options { side_by_side: true, width: 160, ..opts });
        let first = side_by_side.lines[0].plain_text();
        assert_eq!(first.matches('↵').count(), 2, "{name}, {granularity:?}: only one line in the first row: {first}");
    }
}

/// Coloured as a whole, two long lines are compared all the same, and delta has
/// to accept the flags that go with it.
#[test]
fn nothing_stands_out_in_long_lines_that_are_coloured_whole() {
    let line = |with| edited(&prose(5_000), &[200, 4_800], with) + "\n";
    let diff = read(&line('1'), &line('2'), &Options { granularity: Granularity::Line, ..options() });
    assert_eq!(diff.fit, Fit { limits: LineLimits { length: Some(5_001), whole_words: true, ..LineLimits::default() }, cut: 0 });
    for row in diff.lines.iter() {
        assert_eq!(backgrounds(row).len(), 1, "{:?}", backgrounds(row));
    }
}
