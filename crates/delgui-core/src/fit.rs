//! How much of its long lines one rendering shows, chosen from the patch.
//!
//! delta cuts a line that does not fit and leaves a `→` for the rest: side by
//! side after `--wrap-max-lines` rows, in one column after `--max-line-length`
//! columns. A change behind the cut is not on screen at all, so both limits
//! follow the patch: enough for its longest line, within what stays quick to
//! draw. What is cut even so is counted, for the frontend to say.
//!
//! The count comes from the patch and from the rules delta lays lines out by,
//! never from the rendering, where a `→` can be file content.
//! `tests/long_lines.rs` holds it against the marks delta draws.
//!
//! The times below are CPU seconds on an Apple M4 at 160 columns, with delta
//! 0.25.0 where no version is named.

use std::borrow::Cow;
use std::iter;
use std::ops::Range;

use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use crate::ansi;
use crate::merge::{Hunk, parse_header};

/// Rows any line may continue on, side by side with Wrap on.
pub const MIN_WRAP_LINES: u32 = 8;

/// Rows the longest changed line of a patch can raise [`MIN_WRAP_LINES`] to.
///
/// That is about 4,500 characters in one half of 160 columns. A pair of lines
/// of 111 KB took 0.04 s at 8 rows, 0.02 s at 60 and 5.8 s with no limit.
pub const MAX_WRAP_LINES: u32 = 60;

/// Rows beyond [`MIN_WRAP_LINES`] that all lines of a patch may take together.
///
/// delta needs about 0.05 s for a thousand rows, so this is half a second at
/// most. 200 changed lines of 4,500 characters took 0.3 s at 8 rows and 1.4 s at 60.
const EXTRA_ROWS: usize = 10_000;

/// Columns of a line that delta draws in one column unless it is told more.
pub const MIN_LINE_LENGTH: u32 = 3_000;

/// Columns the longest line of a patch can raise [`MIN_LINE_LENGTH`] to.
///
/// What costs is comparing two such lines. delta 0.18.2 keeps a table of every
/// token of one against every token of the other: 0.13 s and 230 MB at its own
/// limit, 1.3 s and 1.6 GB for 8,000 characters. 0.25.0 is quick, but marks
/// nothing in a pair with more than some 3,100 tokens between two changes.
/// [`LONG_LINE_TOKENS`] makes at most half as many tokens as there are
/// characters, so at twice the length neither has more to do than on its own.
pub const MAX_LINE_LENGTH: u32 = 2 * MIN_LINE_LENGTH;

/// What delta compares in lines that are too long to compare by character, as
/// its `--word-diff-regex`: each word together with what follows it.
///
/// delta's own `\w+` leaves every comma and space a token of its own, and a row
/// of single digits then has as many tokens as characters. Here every token
/// between the first and the last has two characters or more. As with
/// [`Granularity::Word`](crate::delta::Granularity::Word), none begins with an
/// accent or a joiner.
pub const LONG_LINE_TOKENS: &str = r"[^\W\p{M}\p{Join_Control}]\w*[\W\p{M}\p{Join_Control}]*|[\W\p{M}\p{Join_Control}]+";

/// Columns beyond [`MIN_LINE_LENGTH`] that all lines of a patch may take
/// together in one column.
///
/// A frontend lays out whole rows, however few of their columns are in view.
/// The window needs about 0.13 µs and 200 bytes a column.
const EXTRA_COLUMNS: usize = 500_000;

/// The characters of a removed line times those of an added one, up to which
/// delta compares the two as it is asked to. This is the most it comes to with
/// delta's own limit and no tabs, and from there on [`LONG_LINE_TOKENS`] apply.
const COMPARED_BY_CHARACTER: usize = (MIN_LINE_LENGTH as usize).pow(2);

/// How delta is told to treat long lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineLimits {
    /// `--wrap-max-lines`: rows a line may continue on, side by side. Only
    /// stated with [`Options::wrap`](crate::Options::wrap) on; off is 0 rows.
    pub wrap_lines: u32,
    /// `--max-line-length`: columns delta reads of a line, its `+` or `-`
    /// included. `None` states nothing, which leaves delta's own
    /// [`MIN_LINE_LENGTH`] or the value in the user's configuration.
    pub length: Option<u32>,
    /// Compare by [`LONG_LINE_TOKENS`], whatever the granularity asks for,
    /// because two of the lines are too long for anything finer.
    pub whole_words: bool,
}

impl Default for LineLimits {
    fn default() -> Self {
        Self { wrap_lines: MIN_WRAP_LINES, length: None, whole_words: false }
    }
}

/// The limits chosen for one patch, and what they still leave out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fit {
    /// What delta was told.
    pub limits: LineLimits,
    /// Changed lines with an end that is not drawn. The two sides of a changed
    /// line are two lines, as they are in the patch.
    pub cut: usize,
}

/// The room a rendering has for a line.
pub(crate) struct Room<'a> {
    /// Columns of the left and the right half side by side. `None` for the
    /// single column, which runs on to the right and never wraps.
    pub(crate) halves: Option<[usize; 2]>,
    /// Whether a line may continue on further rows of its half.
    pub(crate) wrap: bool,
    /// delta's formats for the line numbers in front of the left and right half.
    pub(crate) numbers: [&'a str; 2],
    /// Columns one tab is drawn as, at least 1.
    pub(crate) tab: usize,
    /// Whether the `+` or `-` is drawn in front of the text.
    pub(crate) signs: bool,
    /// The user's own `max-line-length`. 0 cuts nothing.
    pub(crate) own_length: Option<usize>,
}

/// A line that may not fit.
struct Long {
    changed: bool,
    /// Rows it fills in its half; 1 in the single column.
    rows: usize,
    /// Columns delta reads of it, the sign included. It measures the line as
    /// Git wrote it, where a tab is still one character.
    length: usize,
}

/// The line with the most characters among the removed or the added ones of a
/// run of changes.
#[derive(Clone, Copy, Default)]
struct Compared {
    /// Characters after its tabs have become spaces, which is what delta
    /// compares.
    characters: usize,
    /// Columns before that, as in [`Long::length`].
    length: usize,
}

impl Compared {
    /// The characters that are left once the line is cut after `length` columns.
    fn within(self, length: usize) -> usize {
        if self.length <= length { self.characters } else { self.characters * length / self.length }
    }
}

/// Choose the limits for `patch`, a unified diff.
pub(crate) fn fit(patch: &[u8], room: &Room) -> Fit {
    let least_rows = MIN_WRAP_LINES as usize;
    let wrapping = room.halves.is_some() && room.wrap;
    let base = match room.own_length {
        Some(0) => usize::MAX,
        Some(own) => own,
        None => MIN_LINE_LENGTH as usize,
    };
    let (long, pairs) = long_lines(patch, room, base);

    let wrap_lines = if wrapping {
        let needed = long.iter().filter(|line| line.changed).map(|line| line.rows - 1).max().unwrap_or(0);
        largest(least_rows, needed.min(MAX_WRAP_LINES as usize), |limit| {
            long.iter().map(|line| line.rows.min(limit + 1).saturating_sub(least_rows + 1)).sum::<usize>() <= EXTRA_ROWS
        })
    } else {
        least_rows
    };
    let needed = long.iter().map(|line| line.length).max().unwrap_or(0).min(MAX_LINE_LENGTH as usize);
    let length = if wrapping {
        // delta raises this one to what wrapping needs, whoever set it, but
        // works that out for a terminal of 80 columns. A wider window would
        // lose the end of a line that the rows had room for.
        base.max(needed)
    } else if room.halves.is_none() && room.own_length.is_none() {
        largest(base, needed, |limit| {
            long.iter().map(|line| line.length.min(limit).saturating_sub(base)).sum::<usize>() <= EXTRA_COLUMNS
        })
    } else {
        base
    };

    let rows = if wrapping { wrap_lines + 1 } else { 1 };
    Fit {
        limits: LineLimits {
            wrap_lines: wrap_lines as u32,
            length: (length > base).then_some(length as u32),
            whole_words: pairs.iter().any(|[removed, added]| {
                removed.within(length).saturating_mul(added.within(length)) > COMPARED_BY_CHARACTER
            }),
        },
        cut: long.iter().filter(|line| line.changed && (line.rows > rows || line.length > length)).count(),
    }
}

/// The lines of a patch that fill more than one row or are longer than
/// `length`, and the longest removed and the longest added line of each run of
/// changes that has both. Those are the lines delta compares with each other.
fn long_lines(patch: &[u8], room: &Room, length: usize) -> (Vec<Long>, Vec<[Compared; 2]>) {
    let (mut long, mut pairs) = (Vec::new(), Vec::new());
    let mut columns = None;
    let mut run = [Compared::default(); 2];
    let both = |run: [Compared; 2]| run.iter().all(|side| side.characters > 0).then_some(run);
    for line in patch.split(|byte| *byte == b'\n') {
        // Inside a hunk only its header begins with `@`, and what stands above
        // the first one is file names.
        if line.starts_with(b"@@ -") {
            columns = parse_header(&String::from_utf8_lossy(line)).map(|hunk| room.columns(&hunk));
        }
        let Some(columns) = columns else { continue };
        let sides: &[usize] = match line.first() {
            Some(b'-') => &[0],
            Some(b'+') => &[1],
            Some(b'\\') => continue,
            _ => &[0, 1],
        };
        let changed = sides.len() == 1;
        if !changed {
            pairs.extend(both(run));
            run = Default::default();
        }
        // No character takes more columns than bytes, except a tab.
        let spaces = memchr::memchr_iter(b'\t', line).count() * (room.tab - 1);
        let narrowest = sides.iter().map(|side| columns[*side]).min().unwrap_or(usize::MAX);
        let compared = if line.len() + spaces <= length.min(narrowest) {
            Compared { characters: line.len() + spaces, length: line.len() }
        } else {
            let text = String::from_utf8_lossy(&line[1..]);
            let text = drawn(text.strip_suffix('\r').unwrap_or(&text));
            let read = 1 + text.width();
            long.push(Long {
                changed,
                rows: sides.iter().map(|side| rows(&text, columns[*side], room.tab)).max().unwrap_or(1),
                length: read,
            });
            Compared { characters: 1 + text.chars().count() + spaces, length: read }
        };
        if changed && compared.characters > run[sides[0]].characters {
            run[sides[0]] = compared;
        }
    }
    pairs.extend(both(run));
    (long, pairs)
}

impl Room<'_> {
    /// Columns left for text in each half of this hunk.
    fn columns(&self, hunk: &Hunk) -> [usize; 2] {
        // Room for one wide character and the wrap mark, or nothing ever fits.
        self.texts(hunk).map_or([usize::MAX; 2], |texts| texts.map(|columns| columns.len().max(3)))
    }

    /// Where the text stands in each half of this hunk. `None` for the single column.
    pub(crate) fn texts(&self, hunk: &Hunk) -> Option<[Range<usize>; 2]> {
        let [left, right] = self.halves?;
        // Both number columns are as wide as the line number after the hunk.
        let after = [&hunk.old, &hunk.new].map(|side| side.end + usize::from(!side.is_empty()));
        let digits = after[0].max(after[1]).max(1).ilog10() as usize + 1;
        let [before_left, before_right] = self.numbers.map(|format| format_width(format, digits) + usize::from(self.signs));
        Some([before_left.min(left)..left, left + before_right.min(right)..left + right])
    }
}

/// Columns a line-number format such as `│{nm:^4}│` takes up.
fn format_width(format: &str, digits: usize) -> usize {
    let mut columns = 0;
    let mut rest = format;
    while let Some((before, (field, after))) =
        rest.split_once('{').and_then(|(before, field)| Some((before, field.split_once('}')?)))
    {
        // `nm` or `np`, then perhaps a fill, an alignment and the least width.
        let least = field.rsplit([':', '<', '^', '>']).next().and_then(|width| width.parse().ok());
        columns += before.chars().count() + least.unwrap_or(0).max(digits);
        rest = after;
    }
    columns + rest.chars().count()
}

/// Rows `text` fills. Every row but the last ends in a wrap mark, and a wide
/// character that would not fit in front of it moves to the next row.
fn rows(text: &str, columns: usize, tab: usize) -> usize {
    // Tabs become spaces before delta wraps, and those can be split.
    let (mut rest, mut widths) = (0, Vec::with_capacity(text.len()));
    for character in characters(text) {
        let (count, each) = if character == "\t" { (tab, 1) } else { (1, character.width()) };
        widths.extend(iter::repeat_n(each, count));
        rest += count * each;
    }
    let mut widths = widths.into_iter().peekable();
    let mut rows = 1;
    while rest > columns {
        let mut used = 0;
        while let Some(width) = widths.next_if(|width| used + width < columns) {
            used += width;
        }
        rest -= used;
        rows += 1;
    }
    rows
}

/// What delta draws of `text`: it takes out the colours of a pasted log.
fn drawn(text: &str) -> Cow<'_, str> {
    if !text.contains('\u{1b}') {
        return Cow::Borrowed(text);
    }
    let rows = ansi::parse(text.as_bytes());
    Cow::Owned(rows.into_iter().flat_map(|row| row.spans).map(|span| span.text).collect())
}

/// `text` one character after the other as a reader sees them. What makes the one
/// before it no wider belongs to that, such as an accent, and so does the sign
/// without a width that turns `⚠` into an emoji of two columns.
fn characters(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    iter::from_fn(move || {
        let mut end = rest.chars().next()?.len_utf8();
        // The last part with a width of its own is all that the next one can join,
        // and a line can consist of thousands of parts that do.
        let mut last = 0;
        for next in rest[end..].chars().take_while(|next| !next.is_ascii()) {
            let longer = end + next.len_utf8();
            if next.width() != Some(0) {
                if rest[last..longer].width() > rest[last..end].width() {
                    break;
                }
                last = end;
            }
            end = longer;
        }
        let (character, after) = rest.split_at(end);
        rest = after;
        Some(character)
    })
}

/// The largest limit from `least` to `most` that `affordable` accepts. It is
/// taken to accept `least`, and to refuse everything above what it refuses.
fn largest(least: usize, most: usize, affordable: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (least, most.max(least));
    while low < high {
        let middle = high - (high - low) / 2;
        if affordable(middle) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    low
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALVES: Room = Room { halves: Some([80, 80]), wrap: true, numbers: ["", ""], tab: 8, signs: false, own_length: None };
    const ONE_COLUMN: Room = Room { halves: None, ..HALVES };

    /// `count` removed lines of `length` characters, each with an added one.
    fn patch(count: usize, length: usize) -> Vec<u8> {
        let line = "x".repeat(length);
        let side = |sign: &str| format!("{sign}{line}\n").repeat(count);
        format!("--- a\n+++ b\n@@ -1,{count} +1,{count} @@\n{}{}", side("-"), side("+")).into_bytes()
    }

    #[test]
    fn a_patch_of_ordinary_lines_changes_no_limit() {
        for room in [HALVES, Room { wrap: false, ..HALVES }, ONE_COLUMN] {
            assert_eq!(fit(&patch(500, 80), &room), Fit::default());
        }
        // Up to delta's own limits nothing has to be stated either.
        assert_eq!(fit(&patch(3, 9 * 79 + 1), &HALVES), Fit::default());
        assert_eq!(fit(&patch(3, 2_999), &ONE_COLUMN), Fit::default());
        assert_eq!(fit(b"", &HALVES), Fit::default());
    }

    #[test]
    fn limits_follow_the_longest_line_up_to_their_caps() {
        let rows = |length| fit(&patch(1, length), &HALVES).limits.wrap_lines;
        assert_eq!([rows(9 * 79 + 2), rows(20 * 79 + 1), rows(20 * 79 + 2)], [9, 19, 20]);
        assert_eq!(rows(61 * 79 + 2), MAX_WRAP_LINES);
        let length = |length| fit(&patch(1, length), &ONE_COLUMN).limits.length;
        assert_eq!([length(3_000), length(5_999), length(6_000)], [Some(3_001), Some(6_000), Some(6_000)]);
    }

    /// The more long lines, the fewer rows and columns for each, and never
    /// fewer than an ordinary patch gets.
    #[test]
    fn many_long_lines_share_a_budget() {
        let narrow = Room { halves: Some([20, 20]), ..HALVES };
        let rows = [10, 300, 1_000, 6_000].map(|count| (count, fit(&patch(count, 600), &narrow).limits.wrap_lines as usize));
        for (count, limit) in rows {
            assert!(2 * count * (limit - MIN_WRAP_LINES as usize) <= EXTRA_ROWS, "{rows:?}");
        }
        assert!(rows.windows(2).all(|pair| pair[0].1 > pair[1].1), "{rows:?}");
        assert_eq!(rows[3].1, MIN_WRAP_LINES as usize);
        let columns = |count| fit(&patch(count, 5_900), &ONE_COLUMN).limits.length.unwrap_or(MIN_LINE_LENGTH) as usize;
        assert_eq!(columns(10), 5_901);
        assert!((MIN_LINE_LENGTH as usize..5_901).contains(&columns(100)));
        assert!(2 * 100 * (columns(100) - MIN_LINE_LENGTH as usize) <= EXTRA_COLUMNS);
    }

    /// The characters that delta gets to compare decide it: not those behind a
    /// cut, a wide one only once, and a tab as the spaces it becomes.
    #[test]
    fn a_line_is_measured_in_the_characters_a_reader_sees() {
        let split = |text: &str| characters(text).map(str::to_owned).collect::<Vec<_>>();
        let each = ["a", "e\u{301}", "日", "⚠\u{fe0f}", "👩\u{200d}🚀", "✅", "."];
        assert_eq!(split(&each.concat()), each);
        assert_eq!(split(""), [""; 0]);
        // Measured from its start again for every part, this one takes minutes.
        let joined = "👩\u{200d}".repeat(100_000);
        assert_eq!((split(&joined).len(), rows(&joined, 3, 8)), (1, 1));
        assert_eq!(drawn("\u{1b}[1;32mok\u{1b}[0m \u{1b}]8;;https://example.com\u{7}here\u{1b}]8;;\u{7}"), "ok here");
    }

    #[test]
    fn lines_are_compared_by_words_only_when_too_much_of_them_is_left() {
        let whole_words = |removed: &str, added: &str, room: &Room| {
            fit(format!("@@ -1 +1 @@\n-{removed}\n+{added}\n").as_bytes(), room).limits.whole_words
        };
        let pair = |line: &str, room: &Room| whole_words(line, line, room);
        // The sign is one of the 3,000.
        assert!(!pair(&"x".repeat(2_999), &ONE_COLUMN) && pair(&"x".repeat(3_000), &ONE_COLUMN));
        assert!(!pair(&"x".repeat(9_000), &Room { wrap: false, ..HALVES }));
        assert!(!pair(&"日".repeat(9_000), &ONE_COLUMN), "no more than 3,000 of them fit");
        assert!(!pair(&"x\t".repeat(333), &ONE_COLUMN) && pair(&"x\t".repeat(334), &ONE_COLUMN));
        assert!(!pair(&"x\t".repeat(334), &Room { tab: 4, ..ONE_COLUMN }));
        // A long line is cheap to compare with a short one, or with none.
        assert!(!whole_words(&"x".repeat(5_000), "x", &ONE_COLUMN) && !whole_words(&"x".repeat(5_000), "", &ONE_COLUMN));
    }

    /// An unchanged line is cut by the same limits, but nobody misses a change
    /// behind it, and it is no reason to give every line more rows.
    #[test]
    fn unchanged_lines_are_not_what_the_rows_or_the_count_are_for() {
        let patch = format!("@@ -1,2 +1,2 @@\n {}\n-a\n+b\n", "x".repeat(4_000));
        assert_eq!(fit(patch.as_bytes(), &HALVES).limits.wrap_lines, MIN_WRAP_LINES);
        assert_eq!(fit(patch.as_bytes(), &HALVES).cut, 0);
    }
}
