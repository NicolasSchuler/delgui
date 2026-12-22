//! Tests that pin the arithmetic a result panel is assembled by.
//!
//! Like `fidelity.rs`, these run against the delta and git actually installed:
//! the hunks under test are the ones those two binaries produced, not a fixture.
//! The property that matters is in `taking_every_hunk_reproduces_the_candidate`
//! -- every dangerous bug here is one integer, none of them is visible by
//! inspection, and all of them produce output that looks plausible in a buffer
//! the user is about to write to disk.

mod common;

use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::under_gitconfig;
use delgui_core::ansi::{self, Line};
use delgui_core::comparison::{Comparison, HunkUnavailable, HunksError, Mode, compare, exact_hunks};
use delgui_core::delta::{Cancel, Delta, DeltaError, IgnoreRules, Input, Options, Whitespace};
use delgui_core::merge::{self, Changes, Effect, Hunk, Outstanding, Side};

fn delta() -> &'static Delta {
    static DELTA: OnceLock<Delta> = OnceLock::new();
    DELTA.get_or_init(|| {
        Delta::discover().expect("these tests require `delta` on PATH (brew install git-delta)")
    })
}

/// Exactly what merge mode passes.
fn options() -> Options {
    Options {
        inherit_gitconfig: false,
        marked_hunks: true,
        // Merge mode asks for both: marks to find the hunks by, and no header,
        // because it draws its own control row there and delta's header
        // decoration would be drawn inside the hunk instead of above it.
        hunk_headers: false,
        pin_hunk_structure: true,
        context: 0,
        default_language: Some("rs".into()),
        ..Options::default()
    }
}

/// The diff step alone, for tests that check hunk arithmetic without reading
/// delta's rendered output.
fn hunks(base: &str, cand: &str, opts: &Options) -> Vec<Hunk> {
    let (left, right) = (
        Input::new(base.as_bytes().to_vec()),
        Input::new(cand.as_bytes().to_vec()),
    );
    let patch = delta().diff(&left, &right, opts).expect("git diff");
    merge::parse(&patch)
}

/// The two steps merge mode runs: our own diff, then delta over it.
fn pipeline(base: &str, cand: &str, opts: &Options) -> (Vec<Hunk>, Vec<Line>) {
    let delta = delta();
    let (left, right) = (
        Input::new(base.as_bytes().to_vec()),
        Input::new(cand.as_bytes().to_vec()),
    );
    let patch = delta.diff(&left, &right, opts).expect("git diff");
    let rendered = delta.render_patch(&patch, opts).expect("delta");
    (merge::parse(&patch), ansi::parse(&rendered))
}

/// Runs independent subprocess-heavy cases across a bounded worker pool so a
/// matrix test does not serialize dozens of `git diff`/`delta` spawns.
fn par_for_each<T: Sync>(items: &[T], work: impl Fn(&T) + Sync) {
    let workers = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4)
        .clamp(1, 8)
        .min(items.len());
    if workers <= 1 {
        items.iter().for_each(work);
        return;
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(i) else { break };
                work(item);
            });
        }
    });
}

fn par_map<T: Sync, R: Send + Sync>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let slots: Vec<OnceLock<R>> = (0..items.len()).map(|_| OnceLock::new()).collect();
    let indices: Vec<usize> = (0..items.len()).collect();
    par_for_each(&indices, |&i| {
        let _ = slots[i].set(work(&items[i]));
    });
    slots.into_iter().map(|s| s.into_inner().unwrap()).collect()
}

fn rows(lines: &[Line]) -> &[Line] {
    ansi::body(lines)
}

/// base, candidate -- every shape of edit that has its own off-by-one.
const CASES: &[(&str, &str, &str)] = &[
    ("one line changed", "a\nb\nc\n", "a\nB\nc\n"),
    ("insert at the start", "b\nc\n", "a\nb\nc\n"),
    ("insert at the end", "a\nb\n", "a\nb\nc\n"),
    ("delete at the start", "a\nb\nc\n", "b\nc\n"),
    ("delete at the end", "a\nb\nc\n", "a\nb\n"),
    ("a single line, whole file", "x\n", "y\n"),
    ("empty into content", "", "one\ntwo\nthree\n"),
    ("content into empty", "one\ntwo\nthree\n", ""),
    ("no newline on both sides", "a\nb", "a\nB"),
    ("no newline on the base only", "a\nb", "a\nb\nc\n"),
    ("no newline on the candidate only", "a\nb\nc\n", "a\nb"),
    ("no newline, spliced in the middle", "a\nb\nc", "A\nb\nC"),
    ("crlf on both sides", "a\r\nb\r\n", "a\r\nB\r\n"),
    ("crlf against lf", "a\r\nb\r\n", "a\nB\n"),
    ("blank lines", "a\n\n\nb\n", "a\n\nb\n"),
    ("unicode", "héllo\nwörld\n", "héllo\nwörld!\n"),
    (
        "scattered changes",
        "l0\nl1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\n",
        "L0\nl1\nl2\nX\nl3\nl4\nl6\nl7\nL8\nl9\n",
    ),
    (
        // The reason the structure is read from the diff and not the render: a
        // line of content here is indistinguishable from a hunk header once the
        // styling is stripped.
        "two patches",
        "head\n@@ -1,5 +1,5 @@\nbody one\ntail\n",
        "head\n@@ -1,5 +1,5 @@\nbody two\ntail\n",
    ),
];

/// The property everything else rests on: the hunks are a complete, correct
/// description of the difference, so taking all of them lands exactly on the
/// candidate. Bottom-up, because taking a hunk renumbers the ones below it.
#[test]
fn taking_every_hunk_reproduces_the_candidate() {
    let opts = options();
    par_for_each(CASES, |&(name, base, cand)| {
        let hunks = hunks(base, cand, &opts);
        assert!(
            !hunks.is_empty(),
            "{name}: no hunks for two different buffers"
        );
        assert!(
            merge::verify(base, cand, &hunks),
            "{name}: the hunks do not describe these buffers"
        );
        let mut got = base.to_string();
        for h in hunks.iter().rev() {
            got = merge::take(&got, cand, h).unwrap_or_else(|| panic!("{name}: take refused"));
        }
        assert_eq!(&got, cand, "{name}");
    });
}

/// The same in the other order, which is what a user clicking down the list
/// does: after each take the diff is recomputed, and the hunk that was first is
/// simply gone.
#[test]
fn taking_the_first_hunk_repeatedly_converges_on_the_candidate() {
    let opts = options();
    par_for_each(CASES, |&(name, base, cand)| {
        let mut got = base.to_string();
        let mut current = hunks(&got, cand, &opts);
        let mut left = current.len();
        let mut guard = left + 2;
        while left > 0 {
            got = merge::take(&got, cand, &current[0]).expect("take");
            left -= 1;
            guard -= 1;
            assert!(guard > 0, "{name}: not converging");
            current = hunks(&got, cand, &opts);
            assert_eq!(
                current.len(),
                left,
                "{name}: a take changed more than one hunk"
            );
        }
        assert_eq!(&got, cand, "{name}");
    });
}

/// Every render is marked now, not only the ones a result is being built from,
/// because that is where Previous/Next difference gets its list of differences. This
/// is what makes that free: with the marked rows taken back out, what is left is
/// exactly what `--hunk-header-style=omit` would have drawn.
///
/// If this fails after a delta upgrade, plain comparisons have started rendering
/// differently from the way they always have -- which is worth failing over.
#[test]
fn dropping_the_marked_rows_restores_the_unmarked_rendering() {
    let delta = delta();
    let patch_jobs: Vec<_> = [0u32, 3]
        .into_iter()
        .flat_map(|context| CASES.iter().map(move |&case| (context, case)))
        .collect();
    let patches = par_map(&patch_jobs, |&(context, (name, base, cand))| {
        let diff_opts = Options {
            context,
            ..options()
        };
        // Neither `side_by_side` nor `marked_hunks` reaches `git diff`, so
        // compute the patch once per `(context, case)` instead of four times.
        let (left, right) = (
            Input::new(base.as_bytes().to_vec()),
            Input::new(cand.as_bytes().to_vec()),
        );
        let patch = delta.diff(&left, &right, &diff_opts).expect("git diff");
        let hunks = merge::parse(&patch);
        (context, name, patch, hunks)
    });
    let render_jobs: Vec<_> = (0..patches.len())
        .flat_map(|p| [(false, true), (false, false), (true, true)].map(|layout| (p, layout)))
        .collect();
    par_for_each(&render_jobs, |&(p, (side_by_side, line_numbers))| {
        let (context, name, patch, hunks) = &patches[p];
        let marked = Options {
            hunk_headers: false,
            side_by_side,
            line_numbers,
            context: *context,
            ..options()
        };
        let unmarked = Options {
            marked_hunks: false,
            ..marked.clone()
        };
        let lines = ansi::parse(&delta.render_patch(patch, &marked).expect("delta"));
        let (drawn, spans) = merge::prepare_rows(rows(&lines), hunks.len(), false);
        assert!(
            spans.is_some() || hunks.is_empty(),
            "{name}: could not locate {} hunks at context {context}",
            hunks.len(),
        );
        let plain = ansi::parse(&delta.render_patch(patch, &unmarked).expect("delta"));
        assert_eq!(
            drawn,
            ansi::body(&plain),
            "{name}: side_by_side={side_by_side} line_numbers={line_numbers} context={context} -- \
             asking delta to mark the hunks changed what is drawn",
        );
    });
}

/// The other half: with hunk headers on, the marked row stays and becomes the
/// header. delta sizes the box around a header to its text, the mark included,
/// so the box has to shrink with it or its lines stick out past the side.
#[test]
fn a_kept_header_is_the_one_delta_draws_without_a_mark() {
    // A header quotes the line above its hunk that looks like the start of
    // something. This one is wider than the narrow rendering below.
    let quoted = "fn a_function_whose_name_goes_on_for_a_good_while(argument: &str) {";
    let long = format!("{quoted}\n{}", "  let a = 1;\n".repeat(9));
    let pairs = [(CASES[16].1, CASES[16].2.to_owned()), (long.as_str(), format!("{long}  let b = 2;\n"))];
    let patches = pairs.map(|(base, cand)| {
        let input = |text: &str| Input::new(text);
        delta().diff(&input(base), &input(&cand), &Options { context: 1, ..options() }).expect("git diff")
    });
    let looks = [
        ("blue box", "line-number syntax"),
        ("blue box", "file line-number syntax"),
        ("box", "line-number syntax"),
        ("bold blue box", "line-number syntax"),
        ("blue box ul", "line-number syntax"),
        ("box ul", "line-number syntax"),
        ("bold yellow box ul", "line-number syntax"),
        ("blue ul", "line-number syntax"),
        ("none", "line-number syntax"),
    ];
    let jobs: Vec<_> = looks.into_iter()
        .flat_map(|look| [(false, true), (false, false), (true, true), (true, false)].map(|layout| (look, layout)))
        .collect();
    par_for_each(&jobs, |&((decoration, style), (side_by_side, line_numbers))| {
        let drawn = |patch: &[u8], width, marked_hunks| {
            let opts = Options {
                hunk_headers: true,
                marked_hunks,
                side_by_side,
                line_numbers,
                width,
                extra_args: vec![
                    format!("--hunk-header-decoration-style={decoration}"),
                    format!("--hunk-header-style={style}"),
                ],
                ..options()
            };
            let lines = ansi::parse(&delta().render_patch(patch, &opts).expect("delta"));
            if !marked_hunks {
                return rows(&lines).to_vec();
            }
            let (drawn, spans) = merge::prepare_rows(rows(&lines), merge::parse(patch).len(), true);
            assert!(spans.is_some(), "{decoration} / {style}: the marks do not match the hunks");
            drawn
        };
        let look = format!("{decoration} / {style}, side_by_side={side_by_side} line_numbers={line_numbers}");
        for patch in &patches {
            let (ours, own) = (drawn(patch, 120, true), drawn(patch, 120, false));
            assert_eq!(ours.len(), own.len(), "{look}");
            for (ours, own) in ours.iter().zip(&own) {
                assert_eq!(ours, own, "{look}: {:?} is {:?} without a mark", ours.plain_text(), own.plain_text());
            }
        }
        // delta 0.25 continues a header that is too long on the next row, two
        // characters earlier with a mark in front; 0.18 never does. The box has
        // to close all the same, around as many rows as without a mark.
        let [ours, own] = [true, false].map(|marked| {
            let rows: Vec<_> = drawn(&patches[1], 40, marked).iter().map(Line::plain_text).collect();
            let top = rows.iter().position(|row| row.ends_with(['┐', '┓']))?;
            let corner = rows[top].chars().count() - 1;
            let at_corner = |row: &String| row.chars().nth(corner).unwrap_or(' ');
            let sides = rows[top + 1..].iter().take_while(|row| "│┃".contains(at_corner(row))).count();
            assert!("┘┛┴┻".contains(at_corner(&rows[top + 1 + sides])), "{look}: {rows:#?}");
            Some(sides)
        });
        assert_eq!(ours, own, "{look}: rows inside the box");
        assert_ne!(ours, Some(0), "{look}: the box is open");
    });
}

/// Two changes far apart, read as one reads any diff: with lines around them.
fn two_changes(opts: &Options) -> Comparison {
    let text = |word: &str| -> String {
        (0..60).map(|n| if n == 5 || n == 45 { format!("line {n} {word}\n") } else { format!("line {n}\n") }).collect()
    };
    comparison(&text("old"), &text("new"), opts, Mode::Read)
}

/// delta puts an empty row between two hunks, which belongs to neither.
#[test]
fn a_hunk_ends_with_its_last_line_and_not_with_the_separator() {
    let drawn = two_changes(&Options { inherit_gitconfig: false, hunk_headers: false, ..Options::default() });
    let hunks = drawn.hunks.unwrap();
    assert_eq!(hunks.len(), 2);
    for (_, rows) in hunks {
        let last = drawn.lines[rows.end - 1].plain_text();
        assert!(last.contains("line"), "{last:?}");
    }
}

/// With headers on, a jump to a hunk has to show its header, and the mark must
/// not leave a gap in front of it.
#[test]
fn a_kept_header_is_the_first_row_of_its_hunk() {
    for line_numbers in [true, false] {
        let opts = Options { inherit_gitconfig: false, hunk_headers: true, line_numbers, ..Options::default() };
        let drawn = two_changes(&opts);
        let hunks = drawn.hunks.unwrap();
        assert_eq!(hunks.len(), 2);
        for (hunk, rows) in hunks {
            let first = drawn.lines[rows.start].plain_text();
            assert!(first.contains(&hunk.context) && first.contains('│'), "{first:?} is not the header of {hunk:?}");
            assert!(!first.starts_with(' '), "{first:?}");
        }
    }
}

/// Each hunk has to be findable on screen, or the control row lands beside lines
/// it does not act on. This is the one thing still read out of the rendering, so
/// it is where a delta upgrade should draw blood.
#[test]
fn every_hunk_is_marked_exactly_once_in_the_rendering() {
    let delta = delta();
    let diff_opts = options();
    assert!(!diff_opts.hunk_headers, "unified mode covers hunk_headers=false");
    let patches = par_map(CASES, |&(name, base, cand)| {
        let (left, right) = (
            Input::new(base.as_bytes().to_vec()),
            Input::new(cand.as_bytes().to_vec()),
        );
        let patch = delta.diff(&left, &right, &diff_opts).expect("git diff");
        let hunks = merge::parse(&patch);
        (name, patch, hunks)
    });
    let modes = [
        ("unified", Options { ..options() }),
        (
            "side-by-side",
            Options {
                side_by_side: true,
                ..options()
            },
        ),
        (
            "no line numbers",
            Options {
                line_numbers: false,
                ..options()
            },
        ),
        (
            "side-by-side without line numbers",
            Options {
                side_by_side: true,
                line_numbers: false,
                ..options()
            },
        ),
        (
            "narrow, wrapped",
            Options {
                width: 24,
                ..options()
            },
        ),
        (
            "narrow, truncated",
            Options {
                width: 24,
                wrap: false,
                ..options()
            },
        ),
    ];
    let jobs: Vec<_> = (0..modes.len())
        .flat_map(|m| (0..patches.len()).map(move |p| (m, p)))
        .collect();
    par_for_each(&jobs, |&(m, p)| {
        let (mode, opts) = &modes[m];
        let (name, patch, hunks) = &patches[p];
        let lines = ansi::parse(&delta.render_patch(patch, opts).expect("delta"));
        let located = merge::locate(rows(&lines), hunks.len());
        let located = located.unwrap_or_else(|| {
            panic!("{mode}/{name}: marks do not match {} hunks", hunks.len())
        });
        assert_eq!(located.len(), hunks.len(), "{mode}/{name}");
        // The spans are ordered and disjoint, and everything between them
        // is a marker row or one of delta's blank separators -- never a row
        // of the diff that belongs to no hunk.
        let drawn = rows(&lines);
        let mut previous = 0;
        for span in &located {
            assert!(span.start >= previous, "{mode}/{name}: spans overlap");
            for row in &drawn[previous..span.start.saturating_sub(1)] {
                assert!(
                    row.spans.is_empty() && row.fill_to_eol.is_none(),
                    "{mode}/{name}: a row of the diff belongs to no hunk"
                );
            }
            previous = span.end;
        }
        for row in &drawn[previous..] {
            assert!(
                row.spans.is_empty() && row.fill_to_eol.is_none(),
                "{mode}/{name}: rows left over after the last hunk"
            );
        }
    });
}

/// The take unit must not depend on how the diff is drawn.
#[test]
fn side_by_side_and_unified_agree_on_the_hunks() {
    let unified = hunks(CASES[16].1, CASES[16].2, &options());
    let side = hunks(
        CASES[16].1,
        CASES[16].2,
        &Options {
            side_by_side: true,
            ..options()
        },
    );
    assert_eq!(unified, side);
}

/// Context is what decides how coarse a take is, and the default is far too
/// coarse to pick from: four independent edits in a thirteen-line file arrive as
/// one hunk covering the whole file.
#[test]
fn zero_context_is_what_makes_the_changes_separately_takeable() {
    let (base, cand) = (
        include_str!("../../../examples/config_before.rs"),
        include_str!("../../../examples/config_after.rs"),
    );
    let coarse = hunks(
        base,
        cand,
        &Options {
            context: 3,
            ..options()
        },
    );
    let fine = hunks(base, cand, &options());
    assert_eq!(coarse.len(), 1, "git's default context merges the lot");
    assert!(
        fine.len() >= 4,
        "zero context should separate the four changes, got {}",
        fine.len()
    );
}

/// The same pair at git's three context widths: one change count, however many
/// hunks it arrives in. Whole-file context is the case that matters -- there
/// the hunk count is one, and was what the "n of m" counter showed.
#[test]
fn the_change_count_does_not_depend_on_the_context_width() {
    let d = delta();
    let lines: Vec<String> = (0..60).map(|i| format!("line {i}\n")).collect();
    let mut changed = lines.clone();
    for i in [3, 5, 30, 31, 58] {
        changed[i] = format!("changed {i}\n");
    }
    let (left, right) = (
        Input::new(lines.concat().into_bytes()),
        Input::new(changed.concat().into_bytes()),
    );
    let mut hunks = Vec::new();
    for context in [0, 3, 1_000_000] {
        let patch = d.diff(&left, &right, &Options { context, ..options() }).unwrap();
        assert_eq!(merge::change_count(&patch), 4, "at context {context}");
        hunks.push(merge::parse(&patch).len());
    }
    assert_eq!(hunks, [4, 3, 1]);
}

/// Two buffers that match produce no hunks and nothing to take, rather than an
/// empty hunk that would splice nothing.
#[test]
fn identical_buffers_have_nothing_to_take() {
    let (hunks, lines) = pipeline("same\ntext\n", "same\ntext\n", &options());
    assert!(hunks.is_empty());
    assert!(rows(&lines).is_empty());
    assert!(merge::verify("same\ntext\n", "same\ntext\n", &hunks));
}

#[test]
fn mismatched_marks_never_remove_a_row_of_file_content() {
    // The one layout in which a row begins with the text of the file.
    let opts = Options { side_by_side: true, line_numbers: false, ..options() };
    let (hunks, rendered) = pipeline("␟foo\n", "␟bar\n", &opts);
    let (drawn, mapping) = merge::prepare_rows(rows(&rendered), hunks.len(), false);
    assert!(mapping.is_none());
    assert_eq!(drawn, rows(&rendered));
    assert!(drawn.iter().any(|line| line.plain_text().starts_with("␟foo")));
    assert!(drawn.iter().any(|line| line.plain_text().trim() == "␟bar"));
}

fn comparison(base: &str, candidate: &str, opts: &Options, mode: Mode) -> Comparison {
    compare(
        delta(),
        &Input::new(base.as_bytes().to_vec()),
        &Input::new(candidate.as_bytes().to_vec()),
        opts,
        mode,
        &Cancel::default(),
    ).unwrap()
}

#[test]
fn marker_content_is_drawn_verbatim_without_unsafe_actions() {
    for (side_by_side, mode) in [(false, Mode::Read), (false, Mode::Merge), (true, Mode::Read), (true, Mode::Merge)] {
        let opts = Options { side_by_side, line_numbers: false, ..options() };
        let diff = comparison("␟foo\n", "␟bar\n", &opts, mode);
        assert!(!diff.is_equal());
        assert_eq!(diff.hunks, Err(HunkUnavailable::Unmapped));
        let drawn: String = diff.lines.iter().map(|line| line.plain_text() + "\n").collect();
        if side_by_side {
            assert!(drawn.starts_with("␟foo") && drawn.trim_end().ends_with("␟bar"), "{drawn}");
        } else {
            assert_eq!(drawn, "-␟foo\n+␟bar\n");
        }
    }
}

/// Previous and Next scroll to the first row of a difference. A merge draws a
/// separator of its own after the last one.
#[test]
fn a_difference_starts_at_its_header_and_ends_before_the_separator() {
    let side = |mark: &str| -> String {
        let line = |i| if [5, 45].contains(&i) { format!("line {i} {mark}\n") } else { format!("line {i}\n") };
        (0..60).map(line).collect()
    };
    let ends = |hunk_headers| {
        let opts = Options { hunk_headers, ..options() };
        let diff = comparison(&side("old"), &side("new"), &opts, Mode::Read);
        let text = |row: usize| diff.lines[row].plain_text();
        diff.hunks.unwrap().iter().map(|(_, rows)| (text(rows.start), text(rows.end - 1))).collect::<Vec<_>>()
    };
    let bare = ends(false);
    assert_eq!(bare.len(), 2);
    // What delta draws in front of a line does not matter here.
    for ((first, last), i) in bare.iter().zip([5, 45]) {
        assert!(first.ends_with(&format!("line {i} old")) && last.ends_with(&format!("line {i} new")), "{bare:?}");
    }
    let headers = ends(true);
    assert!(headers[0].0.starts_with("6: line 4") && headers[1].0.starts_with("46: line 44"), "{headers:?}");
    assert!(headers[0].1.ends_with("line 5 new") && headers[1].1.ends_with("line 45 new"), "{headers:?}");
}

#[test]
fn a_blank_line_is_a_displayable_and_takeable_change() {
    let opts = Options { line_numbers: false, ..options() };
    let diff = comparison("", "\n", &opts, Mode::Merge);
    assert!(!diff.is_equal());
    assert_eq!(diff.lines.len(), 1);
    assert_eq!(diff.lines[0].plain_text(), "+");
    assert!(diff.lines[0].fill_to_eol.is_some());
    let [(hunk, span)] = diff.hunks.as_ref().unwrap().as_slice() else { panic!("expected one change") };
    assert_eq!(*span, 0..1);
    assert_eq!(merge::take("", "\n", hunk).as_deref(), Some("\n"));
}

#[test]
fn resolving_an_edge_insertion_conflict_with_an_adjacent_edit_decides_it() {
    let base = "a\nb\nc\nd\n";
    let ours = "a\nour-added\nb\nc\nd\n";
    let theirs = "a\nTHEIR_B\nc\nd\n";
    let our_hunks = exact_hunks(delta(), &Input::new(base), &Input::new(ours), &options(), &Cancel::default()).unwrap();
    let their_hunks = exact_hunks(delta(), &Input::new(base), &Input::new(theirs), &options(), &Cancel::default()).unwrap();
    let changes = merge::independent(Side { text: ours, hunks: &our_hunks }, Side { text: theirs, hunks: &their_hunks });
    assert_eq!(changes.conflicts.len(), 1);
    let seed = base;
    let resolved_with_adjacent_edit = "A\nour-added\nb\nc\nd\n";
    let since_seed = exact_hunks(delta(), &Input::new(seed), &Input::new(resolved_with_adjacent_edit), &options(), &Cancel::default()).unwrap();
    let made = since_seed.clone();
    assert!(changes.outstanding(&since_seed, &made).conflicts.is_empty());
    // Editing only the adjacent line without inserting still leaves the conflict undecided.
    let adjacent_only = "A\nb\nc\nd\n";
    let since_seed = exact_hunks(delta(), &Input::new(seed), &Input::new(adjacent_only), &options(), &Cancel::default()).unwrap();
    assert_eq!(changes.outstanding(&since_seed, &since_seed).conflicts.len(), 1);
}

/// Without a background, line numbers or signs, delta draws an added empty line like
/// the blank row between two hunks. A take would then have no row to stand beside.
#[test]
fn takes_are_not_offered_when_a_hunk_has_no_row_of_its_own() {
    let signs = "keep-plus-minus-markers";
    let gitconfig = format!("[delta]\n\t{signs} = false\n");
    if !under_gitconfig("takes_are_not_offered_when_a_hunk_has_no_row_of_its_own", &gitconfig, &[]) {
        return;
    }
    let opts = Options { line_numbers: false, extra_args: vec!["--plus-style=syntax".into()], ..options() };
    let compared = |opts: &Options| comparison("a\nb\nc\nd\n", "a\n\nb\nc\nD\n", opts, Mode::Merge);
    // The sign alone is such a row.
    assert_eq!(compared(&opts).hunks.unwrap().len(), 2);
    let opts = Options { inherit_gitconfig: true, inherited: [(signs.into(), "false".into())].into(), ..opts };
    let diff = compared(&opts);
    assert_eq!(merge::parse(&diff.patch).len(), 2);
    assert_eq!(diff.hunks, Err(HunkUnavailable::Unmapped));
    assert!(diff.lines.iter().any(|row| row.plain_text() == "D"), "the difference is still shown");
}

#[test]
fn equality_respects_filters_only_when_reading() {
    let opts = Options {
        ignore: IgnoreRules {
            whitespace: Whitespace::All,
            matching: Some(".*".into()),
            ..IgnoreRules::default()
        },
        context: 3,
        ..options()
    };
    let base = "one\ntwo\nthree\n";
    let candidate = " one\ntwo\n three\n";
    let read = comparison(base, candidate, &opts, Mode::Read);
    assert!(read.is_equal());
    assert!(read.hunks.unwrap().is_empty());
    let merging = comparison(base, candidate, &opts, Mode::Merge);
    assert!(!merging.is_equal());
    assert_eq!(merging.changes, 2);
    assert_eq!(merging.hunks.unwrap().len(), 2);
    assert_eq!(opts.context, 3);
    assert!(opts.ignore.describe().is_some());
}

/// `diff.algorithm` and `diff.indentHeuristic` in a gitconfig move hunks, and the
/// same take would then mean different lines on two computers.
#[test]
fn merging_does_not_leave_the_shape_of_hunks_to_the_gitconfig() {
    for opts in [Options::default(), Options { pin_hunk_structure: false, ..options() }] {
        let args = Mode::Merge.options(&opts).git_diff_args();
        for pinned in ["--diff-algorithm=myers", "--no-indent-heuristic", "--unified=0", "--inter-hunk-context=0"] {
            assert!(args.iter().any(|arg| arg == pinned), "{pinned} is not in {args:?}");
        }
    }
}

/// delta breaks a long line where its column ends, so a text can be in the diff
/// and in none of its rows.
#[test]
fn text_that_delta_wraps_over_several_rows_is_found_in_its_hunk() {
    let long = "0123456789".repeat(6);
    let opts = Options { width: 80, side_by_side: true, wrap: true, ..options() };
    let diff = comparison("one\ntwo\nthree\n", &format!("ONE\ntwo\n{long}\n"), &opts, Mode::Merge);
    assert!(!diff.lines.iter().any(|row| row.plain_text().contains(&long)), "delta did not wrap it, so this proves nothing");
    let [hunk] = merge::hunks_containing(&diff.patch, &long)[..] else { panic!("expected one hunk") };
    let (_, rows) = &diff.hunks.unwrap()[hunk];
    let drawn: String = diff.lines[rows.clone()].iter().map(Line::plain_text).collect();
    assert!(drawn.contains("0123456789"), "{drawn:?}");
}

#[test]
fn bytes_that_are_not_text_can_be_read_but_not_verified_for_takes() {
    let diff = compare(delta(), &Input::new(b"caf\xe9\n"), &Input::new("café\n"),
        &options(), Mode::Merge, &Cancel::default()).unwrap();
    assert!(!diff.is_equal());
    assert!(!diff.lines.is_empty());
    assert_eq!(diff.hunks, Err(HunkUnavailable::Unverified));
}

#[test]
fn comparison_keeps_ordered_presets_and_extra_delta_options() {
    let opts = Options {
        features: vec!["zebra".into(), "apple".into()],
        extra_args: vec!["--max-syntax-highlighting-length=40".into(), "--hyperlinks".into()],
        ..options()
    };
    for mode in [Mode::Read, Mode::Merge] {
        let args = mode.options(&opts).to_args();
        assert!(args.contains(&"--features=zebra apple".into()));
        assert!(args.ends_with(&opts.extra_args));
        let result = comparison("old\n", "new\n", &opts, mode);
        assert_eq!(result.hunks.unwrap().len(), 1);
    }
}

// ---- two versions made from one text ----------------------------------------

/// Git's hunks as the rules for two versions take them.
fn exact(from: &str, to: &str) -> Vec<Hunk> {
    exact_hunks(delta(), &Input::new(from), &Input::new(to), &options(), &Cancel::default())
        .unwrap_or_else(|error| panic!("{error}: {from:?} to {to:?}"))
}

/// The changes of two sides, and the ancestor with those that can be taken at once.
fn seed(base: &str, ours: &str, theirs: &str) -> (Changes, String) {
    let (a, b) = (exact(base, ours), exact(base, theirs));
    let changes = merge::independent(Side { text: ours, hunks: &a }, Side { text: theirs, hunks: &b });
    let sides = [Side { text: ours, hunks: &changes.ours }, Side { text: theirs, hunks: &changes.theirs }];
    let text = merge::take_all(base, &sides).expect("independent changes are apart");
    (changes, text)
}

/// A list of one range, which Clippy takes for a mistyped `a..b` if written as `[a..b]`.
fn only(range: std::ops::Range<usize>) -> Vec<std::ops::Range<usize>> {
    std::iter::once(range).collect()
}

/// Sixty lines, some of them changed by one side.
fn numbered(changed: &[usize], by: &str) -> String {
    (1..=60)
        .map(|n| if changed.contains(&n) { format!("line {n} changed by {by}\n") } else { format!("line {n}\n") })
        .collect()
}

/// The same sequence in every run.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// An ancestor and two edited copies.
///
/// Every other one is made of a few lines that repeat, which leaves Git a choice
/// of where a change is. Every third one is so short that the changes sit at the
/// ends of the file. Any of the three texts may lack its final newline.
fn three_versions(case: usize) -> [String; 3] {
    const REPEATED: [&str; 6] = ["}\n", "\n", "    }\n", "    return x;\n", "    x += 1;\n", "fn f() {\n"];
    let mut random = Random((case as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let line = |random: &mut Random, name: &str, n: usize| {
        if case % 2 == 1 { REPEATED[random.below(REPEATED.len())].to_string() } else { format!("{name} {n}\n") }
    };
    let count = if case.is_multiple_of(3) { random.below(5) } else { 30 };
    let base: Vec<String> = (0..count).map(|n| line(&mut random, "line", n)).collect();
    let mut texts = ["", "ours", "theirs"].map(|name| {
        let mut lines = base.clone();
        let edits = if name.is_empty() { 0 } else { 1 + random.below(4) };
        for n in 0..edits {
            let new = line(&mut random, name, n);
            let at = random.below(lines.len() + 1);
            match random.below(3) {
                0 if at < lines.len() => lines[at] = new,
                1 if at < lines.len() => drop(lines.remove(at)),
                _ => lines.insert(at, new),
            }
        }
        lines.concat()
    });
    for text in &mut texts {
        if random.below(4) == 0 {
            text.pop();
        }
    }
    texts
}

/// What `git merge-file` writes, with the ancestor's lines in the place of every
/// conflict, and the number of conflicts.
fn merged_by_git(name: &str, texts: &[String; 3]) -> (String, usize) {
    let dir = std::env::temp_dir().join(format!("delgui-merge-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in ["base", "ours", "theirs"].iter().zip(texts) {
        std::fs::write(dir.join(file), text).unwrap();
    }
    let out = Command::new("git")
        .args(["merge-file", "-p", "--diff3", "-L", "ours", "-L", "base", "-L", "theirs", "ours", "base", "theirs"])
        .current_dir(&dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .expect("git");
    std::fs::remove_dir_all(&dir).unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    let (mut text, mut conflicts, mut in_a_side) = (String::new(), 0, false);
    for line in out.split_inclusive('\n') {
        match line {
            "<<<<<<< ours\n" => (conflicts, in_a_side) = (conflicts + 1, true),
            "=======\n" => in_a_side = true,
            "||||||| base\n" | ">>>>>>> theirs\n" => in_a_side = false,
            _ if in_a_side => {}
            _ => text.push_str(line),
        }
    }
    // Git ends the last line of the ancestor, so that its marker has a line of its own.
    let base = &texts[0];
    if out.ends_with(">>>>>>> theirs\n") && !base.is_empty() && !base.ends_with('\n') {
        assert_eq!(text.pop(), Some('\n'));
    }
    (text, conflicts)
}

#[test]
fn changes_that_do_not_collide_are_taken_as_git_merges_them() {
    let cases: Vec<usize> = (0..120).collect();
    let (clean, conflicts) = (AtomicUsize::new(0), AtomicUsize::new(0));
    par_for_each(&cases, |&case| {
        let texts = three_versions(case);
        let [base, ours, theirs] = &texts;
        let (changes, text) = seed(base, ours, theirs);
        let expected = merged_by_git(&case.to_string(), &texts);
        assert_eq!((&text, changes.conflicts.len()), (&expected.0, expected.1), "case {case}: {texts:?}");

        let mut one_by_one: Vec<(&str, &Hunk)> = changes.ours.iter().map(|hunk| (ours.as_str(), hunk)).collect();
        one_by_one.extend(changes.theirs.iter().map(|hunk| (theirs.as_str(), hunk)));
        one_by_one.sort_by_key(|(_, hunk)| std::cmp::Reverse(hunk.old.start));
        let taken = one_by_one.iter().fold(base.clone(), |text, (side, hunk)| merge::take(&text, side, hunk).unwrap());
        assert_eq!(taken, text, "case {case}: {texts:?}");

        clean.fetch_add(one_by_one.len(), Ordering::Relaxed);
        conflicts.fetch_add(changes.conflicts.len(), Ordering::Relaxed);
    });
    // Merges that hold nothing to decide or nothing to take would prove little.
    let counted = (clean.into_inner(), conflicts.into_inner());
    assert!(counted.0 > 100 && counted.1 > 30, "{counted:?}");
}

/// A file of steps that look alike, as configuration often does, and what each of
/// two sides made of it. Everything below the edits is the same for kilobytes.
fn versions_with_equal_lines(case: usize) -> [String; 3] {
    let mut random = Random((case as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let step = ["  - name: build\n", "    run: make\n", "    retries: 3\n", "\n"];
    let steps = 12 + random.below(60);
    let base: Vec<&str> = std::iter::once("jobs:\n").chain((0..steps).flat_map(|_| step)).chain(["end: true\n"]).collect();
    let mut side = base.clone();
    // Most often both add or drop the same step, which each finds in its own way.
    let at = 1 + 4 * random.below(steps);
    let shared = random.below(3);
    let change = |side: &mut Vec<&str>, kind: usize, at: usize| match kind {
        0 => drop(side.splice(at..at, step)),
        1 => drop(side.splice(at..at + 4, [])),
        _ => side[at + 2] = "    retries: 5\n",
    };
    change(&mut side, shared, at);
    let (mut ours, mut theirs) = (side.clone(), if random.below(4) == 0 { base.clone() } else { side });
    for side in [&mut ours, &mut theirs] {
        match random.below(3) {
            0 => *side.last_mut().unwrap() = "end: false\n",
            1 => change(side, random.below(3), 1 + 4 * random.below(steps - 2)),
            _ => {}
        }
    }
    [base, ours, theirs].map(|lines| lines.concat())
}

/// Git leaves out what two texts end with before it compares them, but only
/// without context lines. A step added among equal ones then stood in another
/// place than on the other side, and the merge had it twice or not at all.
#[test]
fn equal_lines_at_the_end_do_not_move_a_change() {
    let row = "  - { name: worker, retries: 3 }\n";
    let table = |rows: usize, end: &str| format!("pool:\n{}{end}\n", row.repeat(rows));
    let base = table(60, "end: true");
    let by_hand = [
        [base.clone(), table(61, "end: true"), table(61, "end: false")],
        [base.clone(), table(59, "end: true"), table(59, "end: false")],
        [base.clone(), table(61, "end: true"), table(60, "end: false")],
    ];
    let cases: Vec<[String; 3]> = by_hand.into_iter().chain((0..80).map(versions_with_equal_lines)).collect();
    let numbers: Vec<usize> = (0..cases.len()).collect();
    par_for_each(&numbers, |&case| {
        let [base, ours, theirs] = &cases[case];
        let (changes, text) = seed(base, ours, theirs);
        let (expected, conflicts) = merged_by_git(&format!("equal-{case}"), &cases[case]);
        assert_eq!((changes.conflicts.len(), &text), (conflicts, &expected), "case {case}");
    });
}

/// The same step added by the candidate alone is its own change, wherever among
/// the equal ones the screen shows it.
#[test]
fn a_change_among_equal_lines_is_recognised_on_screen() {
    let row = "  - { name: worker, retries: 3 }\n";
    let table = |rows: usize| format!("pool:\n{}end: true\n", row.repeat(rows));
    let (short, long) = (table(60), table(61));
    let drawn = |left: &str, right: &str| hunks(left, right, &Mode::Merge.options(&options()));
    for (original, result, candidate, expected) in [
        (&short, &short, &long, Effect::OwnChange),
        (&long, &long, &short, Effect::OwnChange),
        (&short, &long, &short, Effect::RestoresOriginal),
        (&long, &short, &long, Effect::RestoresOriginal),
    ] {
        let shown = drawn(result, candidate);
        assert_ne!(shown, exact(result, candidate), "Git has both in one place, so this proves nothing");
        let placed = merge::as_exact(&shown, result, candidate);
        assert_eq!(placed, exact(result, candidate));
        assert_eq!(merge::take(result, candidate, &placed[0]), merge::take(result, candidate, &shown[0]));
        assert_eq!(merge::effect(&placed[0], &exact(original, candidate), &exact(original, result)), expected);
    }
    assert_eq!(merge::as_exact(&[], &short, &short), []);
}

/// Four changes on each side and one line that both changed: Git merges eight of
/// them, and taking a side for the ninth completes the file.
#[test]
fn a_merge_is_complete_once_its_one_conflict_is_decided() {
    let base = numbered(&[], "");
    let ours = numbered(&[5, 15, 25, 35, 50], "ours");
    let theirs = numbered(&[10, 20, 35, 45, 55], "theirs");
    let (changes, start) = seed(&base, &ours, &theirs);
    assert_eq!((changes.ours.len(), changes.theirs.len()), (4, 4));
    assert_eq!(changes.conflicts, only(34..35));

    let what_is_left = |result: &str| changes.outstanding(&exact(&start, result), &exact(&base, result));
    assert_eq!(what_is_left(&start), Outstanding { conflicts: only(34..35), ..Outstanding::default() });
    // Lines are counted in the result, which may have moved on.
    let noted = format!("a note\n{start}");
    assert_eq!(what_is_left(&noted), Outstanding { conflicts: only(35..36), ..Outstanding::default() });

    let decide = exact(&start, &ours).into_iter().find(|hunk| changes.conflict_at(hunk, &exact(&base, &ours), &[]) == Some(0));
    let decided = merge::take(&start, &ours, &decide.expect("ours differs in line 35")).unwrap();
    assert_eq!(what_is_left(&decided), Outstanding::default());
    let line_35 = "line 35 changed by ours\n";
    assert_eq!(decided, start.replace("line 35\n", line_35));

    // One side as it is has decided the conflict and lacks what only the other did.
    let lost = what_is_left(&ours);
    assert_eq!(lost, Outstanding { theirs: vec![9..10, 19..20, 44..45, 54..55], ..Outstanding::default() });
    // With all that is theirs alone, and nothing that is in dispute, it is the merge as well.
    let (own, made) = (exact(&base, &theirs), exact(&base, &ours));
    let sides = (Side { text: &ours, hunks: &made }, Side { text: &theirs, hunks: &own });
    let picks = merge::undisputed(sides.0, sides.1, &changes.conflicts);
    assert_eq!(picks.len(), 4);
    assert_eq!(merge::take_all(&ours, &[Side { text: &theirs, hunks: &picks }]), Some(decided));
}

/// Both sides added something else in one place, which leaves nothing there to
/// mark. Work on the lines around it must not pass for a decision.
#[test]
fn an_edit_beside_an_undecided_addition_does_not_decide_it() {
    let base = numbered(&[], "");
    let added = |by: &str| base.replace("line 5\n", &format!("line 5\nadded by {by}\n"));
    let (ours, theirs) = (added("ours"), added("theirs"));
    let (changes, start) = seed(&base, &ours, &theirs);
    assert_eq!((&changes.conflicts, &start), (&only(5..5), &base));
    let left = |result: &str| changes.outstanding(&exact(&start, result), &exact(&base, result)).conflicts;

    for (edit, place) in [
        (base.replace("line 5\n", "line five\n"), 5..5),
        (base.replace("line 6\n", "line six\n"), 5..5),
        (base.replace("line 5\nline 6\n", "line five\nline six\n"), 5..5),
        (base.replace("line 5\n", ""), 4..4),
        (base.replace("line 6\n", ""), 5..5),
        (base.replace("line 4\nline 5\nline 6\nline 7\n", ""), 3..3),
        (base.replace("line 1\n", "a note\nline 1\n"), 6..6),
    ] {
        assert_eq!(left(&edit), only(place), "{:?}", exact(&start, &edit));
    }
    for decided in [&ours, &theirs, &base.replace("line 5\n", "line five\nadded by both\n")] {
        assert_eq!(left(decided), []);
    }

    // The same for what one side added and somebody removed again.
    let (changes, start) = seed(&base, &ours, &base);
    assert_eq!(start, ours);
    let without = base.replace("line 5\n", "line five\n");
    let lost = changes.outstanding(&exact(&start, &without), &exact(&base, &without));
    assert_eq!(lost, Outstanding { ours: only(5..5), ..Outstanding::default() });
    let kept = start.replace("line 5\n", "line five\n").replace("added by ours", "added by our side");
    assert_eq!(changes.outstanding(&exact(&start, &kept), &exact(&base, &kept)), Outstanding::default());
}

/// The lines of a conflict are all still there then, and so is the question. A line that
/// stands where one of the sides adds some is different: that is how taking it looks.
#[test]
fn a_line_added_beside_an_undecided_conflict_does_not_decide_it() {
    let base = numbered(&[], "").replace("line 33\n", "\n\n\n");
    let changed = |numbers: &[usize], by: &str| {
        numbers.iter().fold(base.clone(), |text, n| text.replace(&format!("line {n}\n"), &format!("line {n} by {by}\n")))
    };
    let (ours, theirs) = (changed(&[1, 10, 36, 37, 60], "ours"), changed(&[1, 36, 37, 60], "theirs"));
    let (changes, start) = seed(&base, &ours, &theirs);
    assert_eq!(changes.conflicts, [0..1, 37..39, 61..62]);
    let left = |result: &str| changes.outstanding(&exact(&start, result), &exact(&base, result));
    let all = |conflicts: [std::ops::Range<usize>; 3]| Outstanding { conflicts: conflicts.to_vec(), ..Outstanding::default() };

    for (edit, places) in [
        (start.replace("line 1\n", "a note\nline 1\n"), [1..2, 38..40, 62..63]),
        (start.replace("line 1\n", "line 1\na note\n"), [0..1, 38..40, 62..63]),
        (start.replace("line 36\n", "a note\nline 36\n"), [0..1, 38..40, 62..63]),
        (start.replace("line 37\n", "line 37\na note\n"), [0..1, 37..39, 62..63]),
        // One more empty line above others. Git says that the last of them is the new one.
        (start.replace("line 34\n", "\nline 34\n"), [0..1, 38..40, 62..63]),
        (start.replace("line 60\n", "a note\nline 60\nfn added() {\n}\n"), [0..1, 37..39, 62..63]),
    ] {
        assert_eq!(left(&edit), all(places), "{:?}", exact(&start, &edit));
    }
    let with = |other: &str| start.replace("line 36\nline 37\n", other);
    for decided in [
        with("line 36 by ours\nline 37 by ours\n"), with("line 36\na note\nline 37\n"), with("line 36\n"), with(""),
        with("a note\nline 36 by both\nline 37\n"),
    ] {
        assert_eq!(left(&decided).conflicts.len(), 2, "{:?}", exact(&start, &decided));
    }

    // The same for a change that somebody put back to the ancestor's text.
    for note in ["a note\nline 10\n", "line 10\na note\n"] {
        let back = start.replace("line 10 by ours\n", note);
        assert_eq!(left(&back).ours.len(), 1, "{:?}", exact(&base, &back));
    }
}

#[test]
fn taking_lines_that_one_side_adds_beside_a_conflict_decides_it() {
    let base = numbered(&[], "");
    for added in ["added by ours\nline 35\n", "line 35\nadded by ours\n"] {
        let (ours, theirs) = (base.replace("line 35\n", added), numbered(&[35], "theirs"));
        let (changes, start) = seed(&base, &ours, &theirs);
        assert_eq!(changes.conflicts, only(34..35));
        let left = |result: &str| changes.outstanding(&exact(&start, result), &exact(&base, result)).conflicts.len();
        assert_eq!([&start, &ours, &theirs].map(|text| left(text)), [1, 0, 0]);
        // On the other side of the line neither of them adds anything.
        let beside = if added.starts_with("added") { "line 35\na note\n" } else { "a note\nline 35\n" };
        assert_eq!(left(&base.replace("line 35\n", beside)), 1);
    }
}

#[test]
fn two_files_added_under_one_name_are_one_conflict() {
    let (changes, text) = seed("", "one\ntwo\n", "one\nthree\n");
    assert_eq!((changes.conflicts.clone(), text.as_str()), (only(0..0), ""));
    let taken = "one\ntwo\n";
    assert_eq!(changes.outstanding(&[], &[]).conflicts, only(0..0));
    assert_eq!(changes.outstanding(&exact("", taken), &exact("", taken)), Outstanding::default());

    let (changes, text) = seed("", "same", "same");
    assert_eq!((changes.conflicts.len(), text.as_str()), (0, "same"));
    let (changes, text) = seed("", "", "theirs\n");
    assert_eq!((changes.conflicts.len(), text.as_str()), (0, "theirs\n"));
}

#[test]
fn conflicts_at_both_ends_of_a_file_are_found() {
    let base = "first\na\nb\nc\nlast";
    let (changes, text) = seed(base, "FIRST\na\nb\nc\nLAST", "a\nB\nc\nlast\nmore\n");
    assert_eq!(changes.conflicts, [0..1, 4..5]);
    assert_eq!(text, "first\na\nb\nc\nlast".replace('b', "B"));
    let undecided = changes.outstanding(&[], &exact(base, &text));
    assert_eq!(undecided, Outstanding { conflicts: vec![0..1, 4..5], ..Outstanding::default() });

    // Both added something before the first line, and after the last one.
    let (changes, text) = seed("a\nb\n", "x\na\nb\ny\n", "X\na\nb\nY\n");
    assert_eq!((changes.conflicts.as_slice(), text.as_str()), (&[0..0, 2..2][..], "a\nb\n"));
}

/// A statement changed by one side and a function added below it by the other are
/// a single hunk for Git once both are in one text, because the new function ends
/// like the old one. Neither may count as missing or be removed unannounced.
#[test]
fn a_function_added_below_a_changed_line_is_neither_missing_nor_removed_unseen() {
    let base = "fn a() {\n    one();\n}\n\nfn z() {\n}\n";
    let ours = "fn a() {\n    one();\n}\n\nfn b() {\n    two();\n}\n\nfn z() {\n}\n";
    let theirs = "fn a() {\n    ONE();\n}\n\nfn z() {\n}\n";
    let (changes, start) = seed(base, ours, theirs);
    assert_eq!(start, ours.replace("one", "ONE"));
    let (made, back) = (exact(base, &start), exact(ours, theirs));
    assert_eq!((made.len(), back.len()), (1, 1), "Git shows them apart, so this proves nothing");

    assert_eq!(changes.outstanding(&[], &made), Outstanding::default());
    let without_theirs = changes.outstanding(&exact(&start, ours), &exact(base, ours));
    assert_eq!(without_theirs, Outstanding { theirs: only(1..2), ..Outstanding::default() });
    assert_eq!(merge::effect(&back[0], &exact(base, theirs), &exact(base, ours)), Effect::Mixed);
}

#[test]
fn changes_that_the_result_has_or_contradicts_are_not_taken_with_the_others() {
    let original = numbered(&[], "");
    let result = numbered(&[10, 20, 30], "one").replace("line 40\n", "line 40\nadded\n");
    let candidate = numbered(&[21, 30, 50], "one").replace("line 10\n", "").replace("line 40\n", "line 40\nadded\n");
    let (made, own) = (exact(&original, &result), exact(&original, &candidate));
    let sides = (Side { text: &result, hunks: &made }, Side { text: &candidate, hunks: &own });
    // The candidate lacks line 10 and changed line 21, right below one that the result changed.
    // Line 30 and the addition below line 40 are the same in both, and line 50 is free.
    let picks = merge::undisputed(sides.0, sides.1, &[]);
    let taken = merge::take_all(&result, &[Side { text: &candidate, hunks: &picks }]);
    assert_eq!(taken, Some(result.replace("line 50\n", "line 50 changed by one\n")));
    assert_eq!(merge::undisputed(sides.0, sides.1, &only(49..50)), []);
}

/// What each hunk from `result` to `candidate` does if both were made from
/// `original`.
fn effects(original: &str, result: &str, candidate: &str) -> Vec<Effect> {
    let (own, made) = (exact(original, candidate), exact(original, result));
    exact(result, candidate).iter().map(|hunk| merge::effect(hunk, &own, &made)).collect()
}

#[test]
fn a_change_is_told_apart_from_the_original_text() {
    use Effect::{Contested, Mixed, OwnChange, RestoresOriginal};
    let original = "a\nb\nc\nd\ne\n";
    let cases: &[(&str, &str, &[Effect])] = &[
        ("A\nb\nc\nd\ne\n", "a\nb\nc\nd\nE\n", &[RestoresOriginal, OwnChange]),
        ("a\nb\nC\nd\ne\n", "a\nb\nX\nd\ne\n", &[Contested]),
        // One hunk over a line that only the result changed and one that only the candidate did.
        ("a\nB\nc\nd\ne\n", "a\nb\nC\nd\ne\n", &[Mixed]),
        // The final newline is part of its line: the candidate brings a line and puts the newline back.
        ("a\nb\nc\nd\ne", "a\nb\nc\nd\ne\nf\n", &[Mixed]),
        ("a\nx\nc\nd\ne\n", "a\nc\nd\ne\n", &[Contested]),
    ];
    for (result, candidate, expected) in cases {
        assert_eq!(effects(original, result, candidate), *expected, "{result:?} to {candidate:?}");
    }
}

/// Lines only one version has or lacks make a range empty, which has no line to
/// share with another. The ends of a file are where that is easiest to miss.
#[test]
fn additions_and_deletions_are_told_apart_at_both_ends_of_a_file() {
    let original = "a\nb\nc\n";
    for changed in ["x\na\nb\nc\n", "a\nb\nc\nx\n", "a\nx\nb\nc\n", "b\nc\n", "a\nb\n", "a\nc\n", "", "a\nb\nc"] {
        assert_eq!(effects(original, original, changed), [Effect::OwnChange], "{changed:?} in the candidate");
        assert_eq!(effects(original, changed, original), [Effect::RestoresOriginal], "{changed:?} in the result");
    }
    assert_eq!(effects("", "", "x\n"), [Effect::OwnChange]);
    assert_eq!(effects("", "x\n", ""), [Effect::RestoresOriginal]);
    assert_eq!(effects("", "x\n", "y\n"), [Effect::Contested]);
    // Both ends at once, one by each version.
    assert_eq!(effects(original, "b\nc\n", "a\nb\n"), [Effect::RestoresOriginal, Effect::OwnChange]);
    assert_eq!(effects(original, "a\nb\n", "b\nc\n"), [Effect::OwnChange, Effect::RestoresOriginal]);
}

/// One edit of a few lines: replace or delete one of them, or add one below so many.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edit {
    Replace(usize),
    Delete(usize),
    Add(usize),
}

const BLOCK: usize = 4;

fn every_edit() -> impl Iterator<Item = Option<Edit>> + Clone {
    let edits = (0..BLOCK).flat_map(|n| [Edit::Replace(n), Edit::Delete(n)]).chain((0..=BLOCK).map(Edit::Add));
    std::iter::once(None).chain(edits.map(Some))
}

/// Lines `case a` to `case d` with these edits, each by somebody. A later one has the last word.
fn block(case: usize, edits: &[(Option<Edit>, &str)]) -> Vec<String> {
    let mut lines: Vec<Option<String>> = (0..BLOCK).map(|n| Some(format!("{case} {}", char::from(b'a' + n as u8)))).collect();
    let mut added = vec![Vec::new(); BLOCK + 1];
    for (edit, who) in edits {
        match *edit {
            Some(Edit::Replace(n)) => lines[n] = Some(format!("{case} {} by {who}", char::from(b'a' + n as u8))),
            Some(Edit::Delete(n)) => lines[n] = None,
            Some(Edit::Add(n)) => added[n].push(format!("{case} new by {who}")),
            None => {}
        }
    }
    (0..=BLOCK).flat_map(|n| added[n].drain(..).chain(lines.get_mut(n).and_then(Option::take)).collect::<Vec<_>>()).collect()
}

/// Many small texts in one, so that Git runs once for all of them, and where each begins.
/// A line of its own keeps every text apart from the next.
fn joined(blocks: &[Vec<String>]) -> (String, Vec<usize>) {
    let (mut text, mut starts, mut line) = (String::new(), Vec::new(), 0);
    for (case, block) in blocks.iter().enumerate() {
        text += &format!("== {case}\n");
        starts.push(line + 1);
        line += 1 + block.len();
        block.iter().for_each(|line| text += &format!("{line}\n"));
    }
    (text, starts)
}

/// Two versions that share one edit, or none, and have another one each. What a button
/// promises has to agree with the lines that come and go.
#[test]
fn a_take_is_called_what_it_does_whatever_is_beside_it() {
    let cases: Vec<[Option<Edit>; 3]> = every_edit()
        .flat_map(|shared| every_edit().map(move |mine| [shared, mine]))
        .flat_map(|[shared, mine]| every_edit().map(move |theirs| [shared, mine, theirs]))
        .collect();
    let texts = |who: &str, own: usize| {
        let blocks: Vec<_> = cases.iter().enumerate().map(|(case, edits)| match own {
            0 => block(case, &[]),
            _ => block(case, &[(edits[0], "both"), (edits[own], who)]),
        }).collect();
        joined(&blocks).0
    };
    let (original, result, candidate) = (texts("", 0), texts("me", 1), texts("them", 2));
    let (own, made) = (exact(&original, &candidate), exact(&original, &result));
    let (left, right) = (merge::lines(&result), merge::lines(&candidate));
    let is_original = |line: &&str| !line.contains(" by ");
    let mut seen = [0; 4];
    for hunk in &exact(&result, &candidate) {
        let (goes, comes) = (&left[hunk.old.clone()], &right[hunk.new.clone()]);
        let case: usize = goes.iter().chain(comes).next().unwrap().split(' ').next().unwrap().parse().unwrap();
        let brings = !comes.iter().all(is_original) || goes.iter().any(is_original);
        let costs = !goes.iter().all(is_original) || comes.iter().any(is_original);
        let effect = merge::effect(hunk, &own, &made);
        let what = format!("{effect:?} for {:?}: {goes:?} becomes {comes:?}", cases[case]);
        // Without a line of the original to go by, a deletion and something else in its place
        // cannot be told from a deletion and something new beside it.
        let deletes = |who: usize| [cases[case][0], cases[case][who]].iter().any(|edit| matches!(edit, Some(Edit::Delete(_))));
        match effect {
            Effect::OwnChange => assert!(brings && !costs, "{what}"),
            Effect::RestoresOriginal => assert!(!brings, "{what}"),
            Effect::Contested | Effect::Mixed => {
                assert!(brings || deletes(2) && goes.len() > comes.len(), "{what}");
                assert!(costs || deletes(1) && comes.len() > goes.len(), "{what}");
            }
        }
        // Whose changes a note names: lines of the result that go, or original ones that come back.
        let replaced = merge::replaced(hunk, &own, &made);
        assert!(replaced.is_empty() || costs || deletes(1) && comes.len() > goes.len(), "{what} replaces {replaced:?}");
        assert!(!replaced.is_empty() || !costs, "{what} replaces nothing");
        seen[effect as usize] += 1;
    }
    assert!(seen.iter().all(|count| *count > 100), "{seen:?}");
}

/// Where the original lines `range` of a block are in a version of it, if they are all still
/// there. An empty range is the place between two lines, and is gone once something was
/// added there. `edges` are those where an added line counts as well.
fn still_there(version: &[String], range: std::ops::Range<usize>, edges: [bool; 2]) -> Option<std::ops::Range<usize>> {
    // Which line of the original this is, or takes the place of, and whether it is unchanged.
    let lines: Vec<(Option<usize>, bool)> = version.iter().map(|line| {
        let name = line.split(' ').nth(1).unwrap();
        ((name != "new").then(|| usize::from(name.as_bytes()[0] - b'a')), !line.contains(" by "))
    }).collect();
    let kept = |line: usize| lines.iter().position(|known| *known == (Some(line), true));
    // Between the unchanged lines above and below a place there is a line that nobody had before.
    let added = |at: usize| {
        let from = (0..at).rev().find_map(kept).map_or(0, |above| above + 1);
        let to = (at..BLOCK).find_map(kept).unwrap_or(version.len());
        lines[from..to].iter().any(|(line, _)| line.is_none())
    };
    let start = lines.iter().position(|(line, _)| line.is_some_and(|line| line >= range.start)).unwrap_or(version.len());
    let changed = if range.is_empty() {
        added(range.start)
    } else {
        range.clone().enumerate().any(|(n, line)| lines.get(start + n) != Some(&(Some(line), true)))
            || edges[0] && added(range.start) || edges[1] && added(range.end)
    };
    (!changed).then(|| start..start + range.len())
}

/// A merge of two single edits, and one more edit of what it starts with or of the ancestor.
#[derive(Clone, Copy, Debug)]
struct Merge {
    ours: Option<Edit>,
    theirs: Option<Edit>,
    /// The result is the ancestor and not what Git merges by itself.
    bare: bool,
    /// By line of what is there, wherever that line came from.
    then: Option<Edit>,
}

/// What is undecided or gone has to agree with the lines that are there.
#[test]
fn what_a_merge_lacks_is_what_is_still_the_original_text() {
    let edits = (0..6).flat_map(|n| [Edit::Replace(n), Edit::Delete(n)]).chain((0..7).map(Edit::Add));
    let cases: Vec<Merge> = every_edit()
        .flat_map(|ours| every_edit().map(move |theirs| (ours, theirs)))
        .flat_map(|(ours, theirs)| [false, true].map(|bare| (ours, theirs, bare)))
        .flat_map(|(ours, theirs, bare)| {
            std::iter::once(None).chain(edits.clone().map(Some)).map(move |then| Merge { ours, theirs, bare, then })
        })
        .collect();
    let blocks = |who: &str, edit: fn(&Merge) -> Option<Edit>| {
        cases.iter().enumerate().map(|(n, case)| block(n, &[(edit(case), who)])).collect::<Vec<_>>()
    };
    let (original, ours, theirs) = (blocks("", |_| None), blocks("ours", |case| case.ours), blocks("theirs", |case| case.theirs));
    let (base, places) = joined(&original);
    let (changes, start) = seed(&base, &joined(&ours).0, &joined(&theirs).0);

    let mut results: Vec<Vec<String>> = Vec::new();
    for line in start.lines() {
        if line.starts_with("== ") { results.push(Vec::new()) } else { results.last_mut().unwrap().push(line.to_owned()) }
    }
    for (n, case) in cases.iter().enumerate() {
        let lines = &mut results[n];
        if case.bare {
            lines.clone_from(&original[n]);
        }
        match case.then {
            Some(Edit::Replace(at)) if at < lines.len() => {
                let name = lines[at].split(' ').take(2).collect::<Vec<_>>().join(" ");
                lines[at] = format!("{name} by me");
            }
            Some(Edit::Delete(at)) if at < lines.len() => drop(lines.remove(at)),
            Some(Edit::Add(at)) if at <= lines.len() => lines.insert(at, format!("{n} new by me")),
            _ => {}
        }
    }
    let (result, starts) = joined(&results);
    let left = changes.outstanding(&exact(&start, &result), &exact(&base, &result));

    // A place at the end of a block is the first line of the next one.
    let expected = |ranges: Vec<std::ops::Range<usize>>, in_conflict: bool| -> Vec<_> {
        ranges.into_iter().filter_map(|range| {
            let n = places.partition_point(|place| *place <= range.start) - 1;
            let within = range.start - places[n]..range.end - places[n];
            let adds = |at: usize| in_conflict && [cases[n].ours, cases[n].theirs].contains(&Some(Edit::Add(at)));
            let there = still_there(&results[n], within.clone(), [adds(within.start), adds(within.end)])?;
            Some((n, starts[n] + there.start..starts[n] + there.end))
        }).collect()
    };
    let old = |hunks: &[Hunk]| hunks.iter().map(|hunk| hunk.old.clone()).collect::<Vec<_>>();
    for (what, found, expected) in [
        ("undecided", &left.conflicts, expected(changes.conflicts.clone(), true)),
        ("gone, by ours", &left.ours, expected(old(&changes.ours), false)),
        ("gone, by theirs", &left.theirs, expected(old(&changes.theirs), false)),
    ] {
        assert!(expected.len() > 300, "{what}: only {}", expected.len());
        for (n, range) in &expected {
            assert!(found.contains(range), "not said to be {what}: {:?}, {:?}", cases[*n], results[*n]);
        }
        for range in found {
            let n = starts.partition_point(|start| *start <= range.start) - 1;
            assert!(expected.contains(&(n, range.clone())), "said to be {what}: {range:?} of {:?}, {:?}", cases[n], results[n]);
        }
    }
}

/// What a warning beside a take is built from: whose change goes, and who else
/// changed the same lines.
#[test]
fn a_take_names_the_changes_it_removes_and_those_beside_it() {
    let original = numbered(&[], "");
    let result = numbered(&[10, 20], "ours").replace("line 30\n", "");
    let candidate = numbered(&[20, 40], "theirs");
    let (made, own) = (exact(&original, &result), exact(&original, &candidate));
    let takes = exact(&result, &candidate);
    let removed: Vec<_> = takes.iter()
        .map(|take| merge::replaced(take, &own, &made).iter().map(|change| change.old.clone()).collect::<Vec<_>>())
        .collect();
    // The candidate kept lines 10 and 30, changed line 20 too, and line 40 alone.
    assert_eq!(removed, [only(9..10), only(19..20), only(29..30), vec![]]);
    assert!(merge::replaced(&takes[0], &own, &[]).is_empty(), "a result without changes loses none");

    let beside = |take: &Hunk| own.iter().map(|change| merge::shares_lines(take, change)).collect::<Vec<_>>();
    assert_eq!(takes.iter().map(beside).collect::<Vec<_>>(), [[false, false], [true, false], [false, false], [false, true]]);
    // A deletion leads to no line, only to the place between two of them.
    let deletion = &exact(&original, &original.replace("line 30\n", ""))[0];
    assert!(deletion.new.is_empty() && merge::shares_lines(deletion, deletion));
    assert!(!merge::shares_lines(deletion, &own[0]) && !merge::shares_lines(deletion, &own[1]));
}

#[test]
fn exact_hunks_leave_out_nothing_that_the_screen_ignores() {
    let ignore = IgnoreRules { whitespace: Whitespace::All, matching: Some(".*".into()), ..IgnoreRules::default() };
    let ignoring = Options { ignore, context: 3, ..options() };
    let (left, right) = (Input::new("a\nb\nc\n"), Input::new(" a\nb\n c\n"));
    let hunks = exact_hunks(delta(), &left, &right, &ignoring, &Cancel::default()).unwrap();
    assert_eq!(hunks.iter().map(|hunk| hunk.old.clone()).collect::<Vec<_>>(), [0..1, 2..3]);
    assert_eq!(exact_hunks(delta(), &left, &left, &ignoring, &Cancel::default()).unwrap(), []);
}

#[test]
fn exact_hunks_are_refused_for_inputs_they_cannot_be_checked_against() {
    let text = Input::new("a\n");
    let answer = exact_hunks(delta(), &text, &Input::new(b"\xff\n"), &options(), &Cancel::default());
    assert!(matches!(answer, Err(HunksError::Unverified)), "not UTF-8: {answer:?}");
    let cancel = Cancel::default();
    cancel.cancel();
    let answer = exact_hunks(delta(), &text, &text, &options(), &cancel);
    assert!(matches!(answer, Err(HunksError::Git(DeltaError::Cancelled))), "{answer:?}");
}
