//! Map Git hunk positions to delta rows without interpreting styled file text.

use std::ops::Range;

use crate::ansi::Line;

/// Marks the row delta draws at the start of each hunk, via `--hunk-label`.
///
/// U+241F is also valid file content. [`crate::comparison::compare`] avoids
/// marking patches that already contain it.
pub const HUNK_LABEL: &str = "␟";

/// The rows of the rendering each hunk covers, its marker row excluded.
///
/// `None` when the marks delta drew do not number exactly the hunks git
/// reported: a mismatch means we cannot say which rows belong to which hunk, and
/// a control row placed by guesswork would act on lines it does not sit beside.
///
/// `rows` must be the same slice that gets drawn -- [`ansi::body`](crate::ansi::body)
/// trims the blank row delta prints between files, and indices taken before
/// that trim are off by one.
pub fn locate(rows: &[Line], hunks: usize) -> Option<Vec<Range<usize>>> {
    let marks: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            row.spans
                .first()
                .is_some_and(|s| s.text.starts_with(HUNK_LABEL))
        })
        .map(|(i, _)| i)
        .collect();
    if marks.len() != hunks {
        return None;
    }
    let blank = |row: &Line| row.spans.is_empty() && row.fill_to_eol.is_none();
    Some(
        marks
            .iter()
            .enumerate()
            .map(|(k, &start)| {
                let start = start + 1;
                let mut end = marks.get(k + 1).copied().unwrap_or(rows.len());
                // delta separates hunks with a blank row. Merge mode draws its
                // own separator -- a rule and the control row -- so that one is
                // left out. A *changed* empty line is not blank in this sense:
                // it carries the `ESC[K` fill that paints its background.
                while end > start && blank(&rows[end - 1]) {
                    end -= 1;
                }
                start..end
            })
            .collect(),
    )
}

/// The rows to draw, and where each hunk sits among them.
///
/// `--hunk-label` is the only way to be told which row a hunk starts on, and the
/// label is *visible*, so the marked rows are taken back out here. Either they
/// go entirely -- merge mode draws its own control row in their place, and a
/// plain render with hunk headers switched off wants nothing there at all -- or,
/// when the user did ask for headers, the row stays and only the mark comes off
/// the front of it.
///
/// On a marker count mismatch the spans are `None` and every row is preserved.
/// Stripping rows in that case can erase the difference itself.
///
/// `rows` must already be the body: [`ansi::body`] trims the blank row delta
/// prints between files, and the trim is applied again afterwards because
/// dropping a marker can expose a blank line the marker was hiding.
///
/// [`ansi::body`]: crate::ansi::body
pub fn prepare_rows(
    rows: &[Line],
    hunks: usize,
    keep_marked_rows: bool,
) -> (Vec<Line>, Option<Vec<Range<usize>>>) {
    let mut rows = rows.to_vec();
    let spans = prepare(&mut rows, hunks, keep_marked_rows);
    (rows, spans)
}

/// The worker owns these rows and can remove markers without cloning every
/// span and hyperlink in the comparison.
pub(crate) fn prepare(
    rows: &mut Vec<Line>,
    hunks: usize,
    keep_marked_rows: bool,
) -> Option<Vec<Range<usize>>> {
    let mut spans = locate(rows, hunks)?;
    rows.retain_mut(|row| {
        let Some(first) = row.spans.first() else { return true };
        let Some(rest) = first.text.strip_prefix(HUNK_LABEL) else { return true };
        if !keep_marked_rows {
            return false;
        }
        // delta writes the label as a span of its own followed by a space.
        if rest.trim().is_empty() {
            row.spans.remove(0);
            if row.spans.first().is_some_and(|s| s.text.trim().is_empty()) {
                row.spans.remove(0);
            }
        } else {
            row.spans[0].text = rest.to_string();
        }
        true
    });

    // Dropping a marker can expose a blank context row at either edge.
    let body = crate::ansi::body_range(rows);
    rows.truncate(body.end);
    rows.drain(..body.start);
    for (index, span) in spans.iter_mut().enumerate() {
        // A kept marker is the hunk's header. Dropping it also shifts the
        // hunk by all preceding markers, one for each previous hunk.
        let dropped = if keep_marked_rows { 0 } else { index + 1 };
        let header = usize::from(keep_marked_rows);
        span.start = (span.start - dropped - header).saturating_sub(body.start).min(rows.len());
        span.end = (span.end - dropped).saturating_sub(body.start).clamp(span.start, rows.len());
    }
    Some(spans)
}
