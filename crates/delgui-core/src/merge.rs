//! Reading Git hunks and splicing a candidate into a result.
//!
//! The structure is deliberately *not* parsed out of delta's rendered output.
//! delta's two-file mode shells out to `git diff --no-index`, so merge mode runs
//! that step itself and pipes the result into delta: one diff, read from a
//! grammar file content cannot imitate, drawn by the same binary as always.
//!
//! Reading `@@` back out of the render was the first design and it is a trap.
//! `--hunk-header-style` cannot be passed twice and the app already passes it,
//! so the flag alone kills the whole diff; a content line that looks like a
//! header is indistinguishable from one once a `[delta]` section has emptied the
//! line-number columns; and `[diff] context` in a gitconfig silently changes what
//! a hunk even is. In a unified diff none of that is possible: every body line
//! carries a ` `, `+`, `-` or `\` prefix, so only a real header starts with `@@`.
//!
//! [`crate::comparison`] connects these ranges to rendered rows and verifies
//! that a merge uses the same buffers as the patch.

use std::ops::Range;

// Preserve the low-level API for callers that already supply a rendering.
pub use crate::markers::{HUNK_LABEL, locate, prepare_rows};

/// One difference, as the two line ranges it spans.
///
/// Ranges are 0-based and half-open, over lines counted the way git counts them
/// (see [`lines`]). `old` indexes the left buffer -- the result being assembled
/// -- and `new` the right one, the candidate being taken from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// The lines this difference replaces in the left buffer, the result.
    ///
    /// Empty for a pure insertion, and its start is then the index the
    /// candidate's lines are inserted at: `@@ -5,0 +6,2 @@`, an append after
    /// git's line 5, is `5..5`.
    pub old: Range<usize>,
    /// The candidate's lines that replace them, in the right buffer.
    ///
    /// Empty for a pure deletion, so taking it removes [`old`](Self::old) and
    /// puts nothing in its place.
    pub new: Range<usize>,
    /// What git named as the enclosing context on the header line, if anything:
    /// the `fn main() {` in `@@ -2,1 +2,1 @@ fn main() {`. Taken from the diff
    /// rather than from the render, so no delta style option can withhold it.
    pub context: String,
}

/// Every hunk in a unified diff.
pub fn parse(unified_diff: &[u8]) -> Vec<Hunk> {
    String::from_utf8_lossy(unified_diff)
        .lines()
        .filter_map(parse_header)
        .collect()
}

/// How many separate changes a unified diff holds: runs of added and removed
/// lines with nothing unchanged between them.
///
/// The same as the number of hunks at zero context, and more than it at any
/// other width -- far more when the context is the whole file, where git
/// reports a single hunk however many places the two sides differ in. Counted
/// from the diff, like everything else here, so no rendering option can change
/// it. Where each one was *drawn* is not known and is not derived: side by
/// side, delta decides how removed and added lines share rows.
pub fn change_count(unified_diff: &[u8]) -> usize {
    let (mut count, mut in_hunk, mut in_change) = (0, false, false);
    for line in unified_diff.split(|byte| *byte == b'\n') {
        match line.first() {
            // The two file-name lines above the first hunk begin with `-` and
            // `+` as well, which is what `in_hunk` is for. Inside a hunk a
            // header is the only line that can begin with `@`.
            Some(b'@') if line.starts_with(b"@@ -") => (in_hunk, in_change) = (true, false),
            Some(b'+' | b'-') if in_hunk => {
                count += usize::from(!in_change);
                in_change = true;
            }
            // `\ No newline at end of file` annotates the line above it, so a
            // removed line and its replacement on either side are one change.
            Some(b'\\') => {}
            _ => in_change = false,
        }
    }
    count
}

/// `@@ -l,s +m,t @@ context` as two ranges.
///
/// Anything else is `None`, including every body line: they are prefixed, so
/// a line of content that reads like a header arrives here as `+@@ …` and does
/// not match.
pub fn parse_header(line: &str) -> Option<Hunk> {
    let rest = line.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(" +")?;
    let (new, context) = rest.split_once(" @@")?;
    Some(Hunk {
        old: side(old)?,
        new: side(new)?,
        context: context.trim().to_string(),
    })
}

/// One side of a header: `l,s`, or `l` when the length is one.
///
/// A length of zero is not an empty line 0 -- it is an insertion point *after*
/// line `l`, which is why the start is decremented only when there is a line
/// there to point at. `@@ -0,0 +1,3 @@` (into an empty buffer) and
/// `@@ -5,0 +6,2 @@` (append after line 5) both depend on it.
fn side(spec: &str) -> Option<Range<usize>> {
    let (start, len) = match spec.split_once(',') {
        Some((a, b)) => (a.parse::<usize>().ok()?, b.parse::<usize>().ok()?),
        None => (spec.parse::<usize>().ok()?, 1),
    };
    let start = if len == 0 {
        start
    } else {
        start.checked_sub(1)?
    };
    Some(start..start.checked_add(len)?)
}

/// Lines the way git counts them, keeping their terminators.
///
/// `split_inclusive` is exactly git's model: a trailing incomplete line is still
/// a line, and an empty buffer has no lines at all. `str::lines` is not -- it
/// discards the terminators, so rejoining could not tell `a\nb` from `a\nb\n`
/// and would quietly add a newline to a file that did not have one.
pub fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// `base` with one hunk's lines replaced by the candidate's.
///
/// `None` rather than a clamp when a range falls outside the buffers: that means
/// the hunk describes text these two panels no longer hold, and splicing
/// something plausible into a buffer the user is about to save is the one
/// outcome worth refusing.
pub fn take(base: &str, cand: &str, hunk: &Hunk) -> Option<String> {
    let old = line_bytes(base, &hunk.old)?;
    let new = line_bytes(cand, &hunk.new)?;
    let mut out = String::with_capacity(base.len() - old.len() + new.len() + 2);
    append(&mut out, &base[..old.start]);
    append(&mut out, &cand[new]);
    append(&mut out, &base[old.end..]);
    Some(out)
}

/// Find the two byte boundaries without allocating a slice per line or
/// scanning past the selected range. A final unterminated line also counts.
fn line_bytes(text: &str, range: &Range<usize>) -> Option<Range<usize>> {
    let count = range.end.checked_sub(range.start)?;
    let mut ends = memchr::memchr_iter(b'\n', text.as_bytes())
        .map(|i| i + 1)
        .chain((!text.is_empty() && !text.ends_with('\n')).then_some(text.len()));
    let start = if range.start == 0 { 0 } else { ends.nth(range.start - 1)? };
    let end = if count == 0 { start } else { ends.nth(count - 1)? };
    Some(start..end)
}

/// Append a run of lines, terminating what came before it first.
///
/// A buffer whose last line has no newline would otherwise be glued to the run
/// that follows it. The guard on the *incoming* run is what keeps that from
/// firing at the end: nothing is appended for an empty run, so a file that ended
/// without a newline still ends without one.
fn append(out: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(text);
}

/// Whether this hunk list really describes the difference between these two
/// buffers: the regions *between* hunks must be identical on both sides.
///
/// If that holds, applying any single hunk is correct by construction, because
/// the hunk is then exactly the region where the two disagree. It is the guard
/// against inputs the tests did not imagine -- a delta or git upgrade, an exotic
/// gitconfig -- and its answer is "offer no controls", never "splice anyway".
pub fn verify(base: &str, cand: &str, hunks: &[Hunk]) -> bool {
    let (b, c) = (lines(base), lines(cand));
    let (mut bi, mut ci) = (0usize, 0usize);
    for h in hunks {
        if h.old.start < bi || h.new.start < ci {
            return false; // overlapping or out of order
        }
        if b.get(h.old.clone()).is_none() || c.get(h.new.clone()).is_none() {
            return false;
        }
        if b[bi..h.old.start] != c[ci..h.new.start] {
            return false;
        }
        (bi, ci) = (h.old.end, h.new.end);
    }
    b[bi..] == c[ci..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_counted_within_and_across_hunks() {
        let diff = b"--- a/dev/fd/3\n+++ b/dev/fd/4\n@@ -1,7 +1,7 @@\n one\n-two\n+2\n three\n\
                     -four\n-five\n+4\n six\n seven\n@@ -20 +20 @@ fn main() {\n-old\n\
                     \\ No newline at end of file\n+new\n\\ No newline at end of file\n";
        assert_eq!(parse(diff).len(), 2);
        assert_eq!(change_count(diff), 3);
        assert_eq!(change_count(b""), 0);
        // A removed line of content that reads like a file header is a change.
        assert_eq!(change_count(b"--- a\n+++ b\n@@ -1,2 +1 @@\n keep\n--- gone\n"), 1);
        assert_eq!(change_count(b"Binary files a and b differ\n"), 0);
    }

    #[test]
    fn a_length_of_one_may_be_written_without_the_comma() {
        assert_eq!(parse_header("@@ -1 +1 @@").unwrap().old, 0..1);
        assert_eq!(parse_header("@@ -1 +1 @@").unwrap().new, 0..1);
    }

    /// A zero length is an insertion point after that line, not a line index.
    #[test]
    fn a_length_of_zero_points_between_lines() {
        assert_eq!(parse_header("@@ -0,0 +1,3 @@").unwrap().old, 0..0);
        assert_eq!(parse_header("@@ -5,0 +6,2 @@").unwrap().old, 5..5);
        assert_eq!(parse_header("@@ -1,3 +0,0 @@").unwrap().new, 0..0);
    }

    #[test]
    fn the_enclosing_context_is_kept() {
        let h = parse_header("@@ -2,7 +2,7 @@ fn main() {").unwrap();
        assert_eq!(h.context, "fn main() {");
        assert_eq!(parse_header("@@ -2,7 +2,7 @@").unwrap().context, "");
    }

    /// The reason the structure is read from the diff and not from the render:
    /// in a unified diff a line of content that looks like a header is prefixed,
    /// so it cannot be mistaken for one.
    #[test]
    fn a_diff_of_diffs_has_only_its_own_headers() {
        let patch = b"--- a/x\n+++ b/y\n@@ -1,2 +1,2 @@\n \x40\x40 -9,9 +9,9 @@\n-@@ -1 +1 @@\n+@@ -2 +2 @@\n";
        assert_eq!(parse(patch).len(), 1);
    }

    #[test]
    fn taking_splices_the_candidates_lines_over_the_base() {
        let h = parse_header("@@ -2 +2,2 @@").unwrap();
        assert_eq!(
            take("a\nb\nc\n", "a\nB\nX\nc\n", &h).as_deref(),
            Some("a\nB\nX\nc\n")
        );
    }

    /// The join exists so an unterminated buffer cannot be glued to what follows
    /// it -- and must not fire at the end, where there is nothing following.
    #[test]
    fn a_file_without_a_final_newline_keeps_not_having_one() {
        let h = parse_header("@@ -2 +2 @@").unwrap();
        assert_eq!(take("a\nb", "a\nX", &h).as_deref(), Some("a\nX"));
        let h = parse_header("@@ -1 +1 @@").unwrap();
        assert_eq!(take("a\nb", "X\nb", &h).as_deref(), Some("X\nb"));
        // …and does fire in the middle: the candidate's last line has no
        // terminator, but the base continues past it.
        let h = parse_header("@@ -1 +1 @@").unwrap();
        assert_eq!(take("a\nb\n", "X", &h).as_deref(), Some("X\nb\n"));
    }

    #[test]
    fn taking_counts_git_lines_and_preserves_every_other_byte() {
        let cases = [
            ("", "α\r\n終", 0..0, 0..2, "α\r\n終"),
            ("a\r\nβ\n終", "x\n\n", 1..2, 1..2, "a\r\n\n終"),
            ("a\r\nβ\n終", "x\n終", 1..2, 1..2, "a\r\n終\n終"),
            ("a\r\nβ\n終", "", 0..2, 0..0, "終"),
            ("a\r\nβ\n終", "x\n", 3..3, 0..1, "a\r\nβ\n終\nx\n"),
            ("\n\n", "a", 2..2, 1..1, "\n\n"),
        ];
        for (base, cand, old, new, expected) in cases {
            let h = Hunk { old, new, context: String::new() };
            assert_eq!(take(base, cand, &h).as_deref(), Some(expected), "{h:?}");
        }
    }

    #[test]
    fn a_hunk_outside_the_buffers_is_refused_rather_than_clamped() {
        let h = parse_header("@@ -9,2 +9,2 @@").unwrap();
        assert_eq!(take("a\n", "b\n", &h), None);
    }

    #[test]
    fn malformed_ranges_are_refused_before_slicing() {
        let overflow = format!("@@ -{},2 +1 @@", usize::MAX);
        assert!(parse_header(&overflow).is_none());
        for (start, end) in [(1, 0), (2, 0), (0, 2), (2, 2), (0, usize::MAX), (usize::MAX, usize::MAX)] {
            for bad_old in [false, true] {
                let mut h = parse_header("@@ -1 +1 @@").unwrap();
                if bad_old {
                    h.old = start..end;
                } else {
                    h.new = start..end;
                }
                assert_eq!(take("a\n", "b\n", &h), None);
                assert!(!verify("a\n", "b\n", &[h]));
            }
        }
    }

    /// What is being verified is the *result*: that applying these hunks turns
    /// the base into the candidate. A hunk that covers text which happens to
    /// match on both sides passes, and should -- taking it is a no-op, and the
    /// same tolerance is what makes a hunk list split more finely than git's own
    /// harmless rather than a hazard.
    #[test]
    fn verification_rejects_hunks_that_do_not_describe_these_buffers() {
        let h = vec![parse_header("@@ -2 +2 @@").unwrap()];
        assert!(verify("a\nb\nc\n", "a\nB\nc\n", &h));
        assert!(
            !verify("a\nb\nc\n", "a\nB\nCHANGED\n", &h),
            "a change it does not cover"
        );
        assert!(
            !verify("a\nb\nc\n", "a\nB\n", &h),
            "a line it does not account for"
        );
        assert!(verify("same\n", "same\n", &[]));
        assert!(
            !verify("one\n", "other\n", &[]),
            "a difference with no hunk at all"
        );
    }

    #[test]
    fn overlapping_or_unordered_hunks_are_rejected() {
        let h = vec![
            parse_header("@@ -3 +3 @@").unwrap(),
            parse_header("@@ -1 +1 @@").unwrap(),
        ];
        assert!(!verify("a\nb\nc\n", "A\nb\nC\n", &h));
    }
}
