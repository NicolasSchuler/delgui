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
/// when the user did ask for headers, the row stays, the mark comes off the front
/// of it, and a box around it is closed again.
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

/// Close the box around a header whose mark is about to go.
///
/// delta sized the box with the mark in it, so the side would stand two columns
/// inside the corners. With `box ul` the lower line runs on to the edge of the
/// rendering, and that end has to stay where it is.
fn close_box(rows: &mut [Line], header: usize) {
    // The label and the space delta puts after it.
    const MARK: usize = 2;
    // No other header has a corner above it, whatever text it quotes.
    let Some(top) = header.checked_sub(1).filter(|top| rows[*top].plain_text().ends_with(['┐', '┓'])) else { return };
    let corner = rows[top].plain_text().chars().count() - 1;
    let height = rows[header..].iter().take_while(|row| row.plain_text().ends_with(['│', '┃'])).count();
    let bottom = header + height;
    let lower: Vec<char> = rows.get(bottom).map(|row| row.plain_text().chars().collect()).unwrap_or_default();
    if height == 0 || corner <= MARK || !matches!(lower.get(corner), Some('┘' | '┛' | '┴' | '┻')) {
        return;
    }
    if height > 1 {
        // Too long for one row, so the box is as wide as the rendering.
        if let Some(side) = rows[header].spans.last_mut().map(|span| &mut span.text) {
            let end = side.trim_end_matches(['│', '┃']).len();
            side.insert_str(end, &" ".repeat(MARK));
        }
        return;
    }
    for border in [top, bottom] {
        let line = &mut rows[border].spans[0].text;
        *line = line.chars().skip(MARK).collect();
    }
    if let Some(rule) = lower.get(corner + 1)
        && let Some(end) = rows[bottom].spans.last_mut()
    {
        end.text.extend([rule; MARK]);
    }
}

/// The worker owns these rows and can remove markers without cloning every
/// span and hyperlink in the comparison.
pub(crate) fn prepare(
    rows: &mut Vec<Line>,
    hunks: usize,
    keep_marked_rows: bool,
) -> Option<Vec<Range<usize>>> {
    let mut spans = locate(rows, hunks)?;
    if keep_marked_rows {
        for span in &spans {
            close_box(rows, span.start - 1);
        }
    }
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
