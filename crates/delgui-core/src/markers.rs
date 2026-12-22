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
/// delta sized the box with the mark in it, so the side would stand `removed`
/// columns inside the corners. With `box ul` the lower line runs on to the edge
/// of the rendering, and that end has to stay where it is.
fn close_box(rows: &mut [Line], header: usize, removed: usize) {
    if removed == 0 {
        return;
    }
    // No other header has a corner above it, whatever text it quotes.
    let Some(top) = header.checked_sub(1).filter(|top| is_box_top(&rows[*top])) else { return };
    let corner = rows[top].plain_text().chars().count() - 1;
    let height = rows[header..].iter().take_while(|row| row.plain_text().ends_with(['│', '┃'])).count();
    let bottom = header + height;
    let lower: Vec<char> = rows.get(bottom).map(|row| row.plain_text().chars().collect()).unwrap_or_default();
    let Some(&lower_corner) = lower.get(corner) else { return };
    if height == 0 || corner <= removed || !matches!(lower_corner, '┘' | '┛' | '┴' | '┻') {
        return;
    }
    if height > 1 {
        // Too long for one row, so the box is as wide as the rendering.
        if let Some(side) = rows[header].spans.last_mut().map(|span| &mut span.text) {
            let end = side.trim_end_matches(['│', '┃']).len();
            side.insert_str(end, &" ".repeat(removed));
        }
        return;
    }
    for border in [top, bottom] {
        trim_leading_chars(&mut rows[border], removed);
    }
    let rule = match lower_corner {
        '┴' => Some('─'),
        '┻' => Some('━'),
        _ => lower.get(corner + 1).copied(),
    };
    if let Some(rule) = rule
        && let Some(end) = rows[bottom].spans.last_mut()
    {
        end.text.extend(std::iter::repeat_n(rule, removed));
    }
}

fn trim_leading_chars(row: &mut Line, mut count: usize) {
    while count > 0 && !row.spans.is_empty() {
        let len = row.spans[0].text.chars().count();
        if len <= count {
            count -= len;
            row.spans.remove(0);
        } else {
            let split = row.spans[0].text.char_indices().nth(count).map_or(row.spans[0].text.len(), |(i, _)| i);
            row.spans[0].text.drain(..split);
            break;
        }
    }
}

fn is_box_top(row: &Line) -> bool {
    row.plain_text().ends_with(['┐', '┓'])
}

/// Whether `row` directly above a kept header is that header's own top border
/// or overline rule (and therefore belongs to that hunk, not the previous one).
fn is_header_top_decoration(row: &Line) -> bool {
    if is_box_top(row) {
        return true;
    }
    let plain = row.plain_text();
    let trimmed = plain.trim();
    !trimmed.is_empty() && trimmed.chars().all(|c| matches!(c, '─' | '━' | '═'))
}

/// Remove `HUNK_LABEL` and at most one separator space after it, returning how
/// many display columns were removed.
fn strip_label(row: &mut Line) -> usize {
    let Some(first) = row.spans.first() else { return 0 };
    let Some(rest) = first.text.strip_prefix(HUNK_LABEL) else { return 0 };
    if rest.is_empty() {
        row.spans.remove(0);
        if let Some(next) = row.spans.first_mut()
            && let Some(after) = next.text.strip_prefix(' ')
        {
            if after.is_empty() {
                row.spans.remove(0);
            } else {
                next.text = after.to_string();
            }
            return 2;
        }
        1
    } else if let Some(after) = rest.strip_prefix(' ') {
        if after.is_empty() {
            row.spans.remove(0);
        } else {
            row.spans[0].text = after.to_string();
        }
        2
    } else {
        row.spans[0].text = rest.to_string();
        1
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
    let mut top_decorations = Vec::with_capacity(spans.len());
    if keep_marked_rows {
        let blank = |row: &Line| row.spans.is_empty() && row.fill_to_eol.is_none();
        for span in &spans {
            let header = span.start - 1;
            let has_top = header > 0 && is_header_top_decoration(&rows[header - 1]);
            top_decorations.push(has_top);
        }
        // Pull each hunk's end back before the next hunk's top border and any
        // blank separator rows above it.
        for (index, span) in spans.iter_mut().enumerate() {
            if top_decorations.get(index + 1).copied() == Some(true) {
                let mut end = span.end.saturating_sub(1);
                while end > span.start && blank(&rows[end - 1]) {
                    end -= 1;
                }
                span.end = end;
            }
        }
        for span in &spans {
            let header = span.start - 1;
            let removed = strip_label(&mut rows[header]);
            close_box(rows, header, removed);
        }
    } else {
        rows.retain(|row| !row.spans.first().is_some_and(|s| s.text.starts_with(HUNK_LABEL)));
    }

    // Dropping a marker can expose a blank context row at either edge.
    let body = crate::ansi::body_range(rows);
    rows.truncate(body.end);
    rows.drain(..body.start);
    for (index, span) in spans.iter_mut().enumerate() {
        // A kept marker is the hunk's header. Dropping markers shifts each hunk
        // by all preceding markers.
        let dropped = if keep_marked_rows { 0 } else { index + 1 };
        let header = usize::from(keep_marked_rows);
        span.start = (span.start - dropped - header).saturating_sub(body.start).min(rows.len());
        span.end = (span.end - dropped).saturating_sub(body.start).clamp(span.start, rows.len());
    }
    Some(spans)
}
