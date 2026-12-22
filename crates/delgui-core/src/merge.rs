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
//!
//! With the hunks of two sides against one ancestor, [`independent`] tells the
//! changes that can be taken at once from the conflicts, and
//! [`Changes::outstanding`] what a result still lacks of them. [`effect`] tells
//! a change that a version made from the original text it merely kept. All three
//! compare line ranges: there is no second diff or merge algorithm here, only
//! Git's hunks.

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

/// Every separate change in a unified diff, as the hunk it would be without
/// context: a run of removed and added lines with nothing unchanged between them.
///
/// At zero context these are the hunks that [`parse`] finds.
pub fn runs(unified_diff: &[u8]) -> Vec<Hunk> {
    let mut runs: Vec<Hunk> = Vec::new();
    // Which line of each side comes next, and what the header above named.
    let mut at: Option<(usize, usize, String)> = None;
    let mut in_run = false;
    for line in unified_diff.split(|byte| *byte == b'\n') {
        if line.starts_with(b"diff --git ") {
            at = None;
            in_run = false;
            continue;
        }
        let sign = line.first();
        // Inside a hunk a header is the only line that can begin with `@`.
        if sign == Some(&b'@') {
            at = parse_header(&String::from_utf8_lossy(line)).map(|hunk| (hunk.old.start, hunk.new.start, hunk.context));
            in_run = false;
            continue;
        }
        // The two file-name lines above the first header begin with `-` and `+` too.
        let Some((old, new, context)) = &mut at else { continue };
        match sign {
            Some(sign @ (b'-' | b'+')) => {
                if !in_run {
                    runs.push(Hunk { old: *old..*old, new: *new..*new, context: context.clone() });
                    in_run = true;
                }
                if let Some(run) = runs.last_mut() {
                    let (line, range) = if *sign == b'-' { (old, &mut run.old) } else { (new, &mut run.new) };
                    *line = line.saturating_add(1);
                    range.end = *line;
                }
            }
            // `\ No newline at end of file` annotates the line above it, so a
            // removed line and its replacement on either side are one change.
            Some(b'\\') => {}
            _ => (*old, *new, in_run) = (old.saturating_add(1), new.saturating_add(1), false),
        }
    }
    runs
}

/// How many separate changes a unified diff holds, see [`runs`].
///
/// The same as the number of hunks at zero context, and more than it at any
/// other width -- far more when the context is the whole file, where git
/// reports a single hunk however many places the two sides differ in. Counted
/// from the diff, like everything else here, so no rendering option can change
/// it. Where each one was *drawn* is not known and is not derived: side by
/// side, delta decides how removed and added lines share rows.
pub fn change_count(unified_diff: &[u8]) -> usize {
    runs(unified_diff).len()
}

/// Which hunks have `text` in one of their lines, as positions in [`parse`]'s
/// list.
///
/// This finds what no drawn row contains, because delta wrapped the line in the
/// middle of it. Case counts, and an empty text is found nowhere.
pub fn hunks_containing(unified_diff: &[u8], text: &str) -> Vec<usize> {
    let mut found: Vec<usize> = Vec::new();
    if text.is_empty() {
        return found;
    }
    let finder = memchr::memmem::Finder::new(text);
    let mut headers = 0usize;
    for line in unified_diff.split(|byte| *byte == b'\n') {
        if line.starts_with(b"@@ -") && parse_header(&String::from_utf8_lossy(line)).is_some() {
            headers += 1;
            continue;
        }
        // Zero headers so far means the file names above the first hunk.
        let Some(hunk) = headers.checked_sub(1) else { continue };
        // `\ No newline at end of file` is a remark of Git's, not a line of the text.
        if let Some((b' ' | b'+' | b'-', content)) = line.split_first()
            && found.last() != Some(&hunk)
            && finder.find(content).is_some()
        {
            found.push(hunk);
        }
    }
    found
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

/// A candidate and hunks of it, all measured against the same base.
#[derive(Clone, Copy, Debug)]
pub struct Side<'a> {
    /// The text that [`Hunk::new`] counts lines in.
    pub text: &'a str,
    /// Its hunks, in order.
    pub hunks: &'a [Hunk],
}

/// `base` with separate hunks of one or more candidates taken together.
///
/// The text is the same as with one [`take`] after the other from the last hunk
/// to the first, which is the order in which none of them moves the lines that
/// another one names.
///
/// `None` if a range falls outside its text, and also if two hunks replace the
/// same line or insert at the same point: which of them wins, or comes first,
/// is not for this function to decide.
pub fn take_all(base: &str, sides: &[Side<'_>]) -> Option<String> {
    let texts: Vec<Vec<&str>> = sides.iter().map(|side| lines(side.text)).collect();
    let mut picks = Vec::new();
    for (side, text) in sides.iter().zip(&texts) {
        for hunk in side.hunks {
            picks.push((&hunk.old, text.get(hunk.new.clone())?));
        }
    }
    picks.sort_by_key(|(old, _)| (old.start, old.end));
    if picks.windows(2).any(|pair| pair[1].0.start < pair[0].0.end || pair[1].0 == pair[0].0) {
        return None;
    }
    let kept = lines(base);
    let (mut out, mut at) = (String::with_capacity(base.len()), 0);
    for (old, new) in picks {
        kept.get(old.clone())?;
        for line in kept.get(at..old.start)?.iter().chain(new) {
            append(&mut out, line);
        }
        at = old.end;
    }
    for line in kept.get(at..)? {
        append(&mut out, line);
    }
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

/// The hunks of a merge on screen, in the places where
/// [`exact_hunks`](crate::comparison::exact_hunks) has them. [`effect`] and
/// [`Changes::conflict_at`] compare places, so they need them from here.
///
/// A line added among equal ones could be any of these, and Git names the last.
/// Without context lines it does not look that far: it first drops what both texts
/// end with, in blocks of a kilobyte. Taking the hunk gives the same text in both
/// places, but only one of them is where another diff has the same change.
pub fn as_exact<'a>(hunks: impl IntoIterator<Item = &'a Hunk>, old: &str, new: &str) -> Vec<Hunk> {
    let mut hunks: Vec<Hunk> = hunks.into_iter().cloned().collect();
    // Below every other hunk Git has seen the text up to the next one.
    if let Some(last) = hunks.last_mut() {
        let steps = match (last.old.is_empty(), last.new.is_empty()) {
            (true, false) => repeats(new, &last.new),
            (false, true) => repeats(old, &last.old),
            // Lines that were replaced stay with each other.
            _ => 0,
        };
        for range in [&mut last.old, &mut last.new] {
            *range = range.start.saturating_add(steps)..range.end.saturating_add(steps);
        }
    }
    hunks
}

/// How many lines further down `range` could stand in `text` without a difference.
fn repeats(text: &str, range: &Range<usize>) -> usize {
    let lines = lines(text);
    let (Some(from), Some(below)) = (lines.get(range.start..), lines.get(range.end..)) else { return 0 };
    from.iter().zip(below).take_while(|(line, below)| line == below).count()
}

/// What two sides changed in one ancestor, as [`independent`] sorts it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Hunks of ours that can be taken at once, including those that both sides
    /// made alike.
    pub ours: Vec<Hunk>,
    /// Hunks of theirs that can be taken at once.
    pub theirs: Vec<Hunk>,
    /// Lines of the ancestor that the sides changed in different ways. Empty,
    /// but still a place, where both only inserted something.
    pub conflicts: Vec<Range<usize>>,
    /// Where one side inserted something in a conflict: before these lines.
    insertions: Vec<usize>,
}

/// Sort the changes of two sides into those Git merges by itself and conflicts.
///
/// Both lists are exact hunks against the same ancestor, as
/// [`comparison::exact_hunks`](crate::comparison::exact_hunks) returns them. The
/// rule is Git's: hunks collide when they share a line or have no unchanged line
/// between them, colliding hunks are one conflict, and the same edit on both
/// sides is none.
///
/// The ancestor with [`Changes::ours`] and [`Changes::theirs`] taken, by
/// [`take_all`], is the *seed* of a merge. It is what `git merge-file --diff3`
/// writes, with the ancestor's lines in the place of every block of conflict
/// markers.
pub fn independent(ours: Side<'_>, theirs: Side<'_>) -> Changes {
    let (our_lines, their_lines) = (lines(ours.text), lines(theirs.text));
    let (mut a, mut b) = (ours.hunks.iter().peekable(), theirs.hunks.iter().peekable());
    let mut changes = Changes::default();
    while let (Some(&x), Some(&y)) = (a.peek(), b.peek()) {
        if x.old.end < y.old.start {
            changes.ours.extend(a.next().cloned());
        } else if y.old.end < x.old.start {
            changes.theirs.extend(b.next().cloned());
        } else if x.old == y.old
            && our_lines
                .get(x.new.clone())
                .zip(their_lines.get(y.new.clone()))
                .is_some_and(|(ours, theirs)| ours == theirs)
        {
            changes.ours.extend(a.next().cloned());
            b.next();
        } else {
            let mut region = x.old.start.min(y.old.start)..x.old.end.max(y.old.end);
            while let Some(hunk) = a
                .next_if(|hunk| hunk.old.start <= region.end)
                .or_else(|| b.next_if(|hunk| hunk.old.start <= region.end))
            {
                region.end = region.end.max(hunk.old.end);
                changes.insertions.extend(hunk.old.is_empty().then_some(hunk.old.start));
            }
            changes.conflicts.push(region);
        }
    }
    changes.ours.extend(a.cloned());
    changes.theirs.extend(b.cloned());
    changes
}

/// What a result still lacks of two sides' [`Changes`], as lines of the result.
///
/// An empty range is the place between two lines where something was inserted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outstanding {
    /// Conflicts in which nothing was taken or typed yet.
    pub conflicts: Vec<Range<usize>>,
    /// Where the ancestor's text is back in the place of a change of ours.
    pub ours: Vec<Range<usize>>,
    /// Where the ancestor's text is back in the place of a change of theirs.
    pub theirs: Vec<Range<usize>>,
}

impl Changes {
    /// The conflicts nobody has decided and the changes a result has lost.
    ///
    /// `since_seed` are the exact hunks from the seed (see [`independent`]) to
    /// the result, and `made` those from the ancestor to the result.
    ///
    /// It takes both. Git joins added lines to a change just above them when
    /// the lines between look like the end of the addition, as the closing
    /// brace and the blank line of a new function do. The hunks from the
    /// ancestor can then show a change of ours and one of theirs as a single
    /// one, and neither where its own side has it. Against the seed there is
    /// nothing to join as long as nobody has edited the result, so only what
    /// changed since then is looked up in the ancestor.
    ///
    /// Taking or typing anything in a conflict decides it, also where the sides
    /// changed several lines of it separately. Where both only added something,
    /// that takes a new line there: work on the lines around it decides nothing.
    /// Neither does a new line above or below a conflict, unless one of the
    /// sides has one there, because then this is how taking that side looks.
    pub fn outstanding(&self, since_seed: &[Hunk], made: &[Hunk]) -> Outstanding {
        let mut taken: Vec<&Hunk> = self.ours.iter().chain(&self.theirs).collect();
        taken.sort_by_key(|hunk| hunk.old.start);
        // Lines added and removed by the first n of them.
        let mut moved = vec![(0, 0)];
        moved.extend(taken.iter().scan((0, 0), |sum, hunk| {
            *sum = (sum.0 + hunk.new.len(), sum.1 + hunk.old.len());
            Some(*sum)
        }));
        // The place in the seed of `len` lines that begin at a line of the ancestor.
        let seeded = |line: usize, len: usize| {
            let (added, removed) = moved[taken.partition_point(|hunk| hunk.old.start < line)];
            let start = line + added - removed;
            start..start + len
        };
        let lost = |hunks: &[Hunk]| {
            hunks
                .iter()
                .filter(|hunk| !touching(since_seed, &seeded(hunk.old.start, hunk.new.len()), |hunk| &hunk.old).is_empty())
                .filter_map(|hunk| place(&hunk.old, made))
                .collect()
        };
        let undecided = |range: &Range<usize>| {
            let lines = seeded(range.start, range.len());
            // A pure insertion at `at` may be merged into an adjacent edit hunk
            // (e.g. editing the line above while taking an edge insertion);
            // `place(&(at..at), since_seed)` detects both standalone and merged
            // net insertions without treating a 1-to-1 adjacent edit as one.
            let inserted = |at: usize| place(&(at..at), since_seed).is_none();
            let taken = [(range.start, lines.start), (range.end, lines.end)]
                .into_iter()
                .any(|(line, at)| self.insertions.contains(&line) && inserted(at));
            if taken { None } else { place(&lines, since_seed) }
        };
        Outstanding {
            conflicts: self.conflicts.iter().filter_map(undecided).collect(),
            ours: lost(&self.ours),
            theirs: lost(&self.theirs),
        }
    }

    /// Which of the [`conflicts`](Self::conflicts) taking `hunk` would decide.
    ///
    /// `hunk` leads from a result to one of the two sides, as [`as_exact`] places
    /// it. `own` are that side's exact hunks against the ancestor, and `made`
    /// those of the result.
    pub fn conflict_at(&self, hunk: &Hunk, own: &[Hunk], made: &[Hunk]) -> Option<usize> {
        let own = concerned((own, &hunk.new), (made, &hunk.old));
        self.conflicts.iter().position(|range| own.iter().any(|change| collide(range, &change.old)))
    }
}

/// What taking a hunk does, seen from the original text that the result and the
/// candidate were both made from: the ancestor in a merge, or the version that a
/// result was started from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// It brings in the candidate's own change, where the result still has the
    /// original text. In a merge that includes a conflict nobody has decided:
    /// see [`Changes::conflict_at`].
    OwnChange,
    /// It brings in the candidate's own change and removes another one that the
    /// result has in the same place.
    Contested,
    /// The candidate kept the original text there, so all it does is to remove
    /// what the result has changed.
    RestoresOriginal,
    /// It brings in the candidate's own change, and also puts original text back
    /// over something else that the result has changed.
    Mixed,
}

/// Classify a hunk from a result to a candidate, as [`as_exact`] places it.
///
/// `own` are the exact hunks from the original text to the candidate, and `made`
/// those from it to the result. Only ranges are compared. A change counts if the
/// hunk has a line that it added, or the other version still has one there that
/// it removed. A change that removed more than it added counts as well if the
/// other version has something else in that place.
///
/// - If no own change counts, the candidate's lines are original text:
///   [`Effect::RestoresOriginal`].
/// - If own changes cover all of them, it is the candidate's change. A hunk
///   without candidate lines is always covered: it repeats a deletion the
///   candidate made.
/// - If they cover a part of them, the rest is original text: [`Effect::Mixed`].
///
/// A covered hunk can still remove unrelated work, because Git may show two
/// neighbouring changes as one hunk (see [`Changes::outstanding`]). It is
/// [`Effect::Mixed`] too if it undoes a change in `made` that was made in
/// another place of the original than the own changes, and
/// [`Effect::Contested`] if it undoes one in the same place.
pub fn effect(hunk: &Hunk, own: &[Hunk], made: &[Hunk]) -> Effect {
    let undone = replaced(hunk, own, made);
    let own = concerned((own, &hunk.new), (made, &hunk.old));
    let covered = own.iter().fold(hunk.new.start, |line, change| {
        if change.new.start <= line { line.max(change.new.end) } else { line }
    });
    let elsewhere = |change: &&Hunk| !own.iter().any(|own| collide(&own.old, &change.old));
    if own.is_empty() {
        Effect::RestoresOriginal
    } else if covered < hunk.new.end || undone.iter().any(elsewhere) {
        Effect::Mixed
    } else if undone.is_empty() {
        Effect::OwnChange
    } else {
        Effect::Contested
    }
}

/// Which of the changes in `made` would go if `hunk` was taken. The arguments are
/// those of [`effect`].
pub fn replaced<'a>(hunk: &Hunk, own: &[Hunk], made: &'a [Hunk]) -> Vec<&'a Hunk> {
    concerned((made, &hunk.old), (own, &hunk.new))
}

/// The changes of one version that count for a hunk between it and another one, as
/// [`effect`] has it.
///
/// Each version comes with its exact hunks against the original text and its lines
/// in the hunk.
fn concerned<'a>((changes, here): (&'a [Hunk], &Range<usize>), (others, there): (&[Hunk], &Range<usize>)) -> Vec<&'a Hunk> {
    let has_surviving_line_in_there = |old: &Range<usize>| -> bool {
        if old.is_empty() || there.is_empty() {
            return false;
        }
        // Walk unchanged segments of `old` between `others` hunks instead of
        // probing every line in `old` individually.
        let mut idx = others.partition_point(|hunk| hunk.old.end <= old.start);
        let (mut added, mut removed) = (0usize, 0usize);
        for hunk in &others[..idx] {
            added += hunk.new.len();
            removed += hunk.old.len();
        }
        let mut cursor = old.start;
        while cursor < old.end {
            let next_start = others.get(idx).map_or(old.end, |hunk| hunk.old.start.min(old.end));
            if cursor < next_start {
                let mapped_start = cursor + added - removed;
                let mapped_end = next_start + added - removed;
                if mapped_start.max(there.start) < mapped_end.min(there.end) {
                    return true;
                }
            }
            let Some(hunk) = others.get(idx) else { break };
            if hunk.old.start >= old.end {
                break;
            }
            cursor = cursor.max(hunk.old.end);
            added += hunk.new.len();
            removed += hunk.old.len();
            idx += 1;
        }
        false
    };
    let counts = |change: &&Hunk| {
        let shares_a_line = change.new.start.max(here.start) < change.new.end.min(here.end);
        let deleted = || change.old.len() > change.new.len() && touches(&change.new, here) && there.len() > here.len();
        shares_a_line || has_surviving_line_in_there(&change.old) || deleted()
    };
    // A deletion beside the hunk can be one with a change of the line above it.
    let first = changes.partition_point(|change| change.new.end < here.start);
    changes[first..].iter().take_while(|change| change.new.start <= here.end).filter(counts).collect()
}

/// Whether two hunks lead to some of the same lines of a candidate, or to the
/// same place between two of them.
pub fn shares_lines(a: &Hunk, b: &Hunk) -> bool {
    touches(&a.new, &b.new)
}

/// The candidate's own changes that can be taken together, as hunks from the
/// result to the candidate for [`take_all`].
///
/// Both sides are measured against the original text, as in [`effect`]. Left out
/// are changes that collide with one in the result, that the result already has,
/// or that lie in one of the `conflicts` of a merge.
///
/// They come from the candidate's hunks against the original and not from those
/// between result and candidate. Where lines repeat, Git may show a change of
/// the candidate in two pieces there, or together with another one, and a piece
/// is not something to take unseen.
pub fn undisputed(result: Side<'_>, candidate: Side<'_>, conflicts: &[Range<usize>]) -> Vec<Hunk> {
    independent(result, candidate)
        .theirs
        .into_iter()
        .filter(|change| !conflicts.iter().any(|range| collide(range, &change.old)))
        .filter_map(|change| Some(Hunk { old: place(&change.old, result.hunks)?, ..change }))
        .collect()
}

/// Git's test for a conflict: two edits need an unchanged line between them.
fn collide(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start <= b.end && b.start <= a.end
}

/// Whether two ranges share a line, or an empty one sits in or next to the other.
fn touches(a: &Range<usize>, b: &Range<usize>) -> bool {
    if a.is_empty() || b.is_empty() { collide(a, b) } else { a.start < b.end && b.start < a.end }
}

/// The hunks whose range on one side touches `range`. Hunks of one diff are in
/// order with an unchanged line between them, so these are neighbours.
fn touching<'a>(hunks: &'a [Hunk], range: &Range<usize>, side: fn(&Hunk) -> &Range<usize>) -> &'a [Hunk] {
    let before = |hunk: &Hunk| side(hunk).end <= range.start && !touches(side(hunk), range);
    let rest = &hunks[hunks.partition_point(before)..];
    &rest[..rest.partition_point(|hunk| touches(side(hunk), range))]
}

/// Where lines of the left buffer are in the right one, or `None` if a hunk
/// changed them. What is added above or below lines does not change them. The
/// place between two lines is changed by what is added there, and not by an edit
/// of the line above or below it.
fn place(range: &Range<usize>, hunks: &[Hunk]) -> Option<Range<usize>> {
    let beside = |hunk: &Hunk| hunk.old.is_empty() && (hunk.old.start == range.start || hunk.old.start == range.end);
    let changes = |hunk: &Hunk| if range.is_empty() { hunk.new.len() > hunk.old.len() } else { !beside(hunk) };
    if touching(hunks, range, |hunk| &hunk.old).iter().any(changes) {
        return None;
    }
    // After a hunk, a line is as far from the hunk's end in both buffers.
    let before = hunks.partition_point(|hunk| hunk.old.end <= range.start);
    let start = match hunks.get(before) {
        Some(around) if around.old.start < range.start => {
            around.new.end.min(around.new.start + range.start - around.old.start)
        }
        _ => hunks[..before].last().map_or(range.start, |hunk| range.start - hunk.old.end + hunk.new.end),
    };
    Some(start..start + range.len())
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

    fn hunk(old: Range<usize>, new: Range<usize>) -> Hunk {
        Hunk { old, new, context: String::new() }
    }

    #[test]
    fn hunks_of_several_texts_are_taken_together() {
        let (ours, theirs) = ([hunk(0..1, 0..2), hunk(3..3, 4..5)], [hunk(1..2, 0..0)]);
        // In whatever order the sides come, and with a line added at each end.
        let sides = [Side { text: "new\nA\nb\nc\nend", hunks: &ours }, Side { text: "a\nc\n", hunks: &theirs }];
        for sides in [sides, [sides[1], sides[0]]] {
            assert_eq!(take_all("a\nb\nc", &sides).as_deref(), Some("new\nA\nc\nend"));
        }
        assert_eq!(take_all("a\nb", &[]).as_deref(), Some("a\nb"));
        assert_eq!(take_all("", &[Side { text: "x", hunks: &[hunk(0..0, 0..1)] }]).as_deref(), Some("x"));
        // An insertion right before a replaced line is another place than the line.
        let next = [hunk(1..1, 0..1), hunk(1..2, 1..2)];
        assert_eq!(take_all("a\nb\n", &[Side { text: "x\nB\n", hunks: &next }]).as_deref(), Some("a\nx\nB\n"));
    }

    #[test]
    fn hunks_that_overlap_or_do_not_fit_are_not_taken_together() {
        let text = "1\n2\n3\n";
        let refused = [
            [hunk(0..2, 0..1), hunk(1..3, 1..2)],
            [hunk(0..1, 0..1), hunk(0..1, 0..1)],
            // Two insertions at one point have no order, and one inside a replaced run no place.
            [hunk(1..1, 0..1), hunk(1..1, 1..2)],
            [hunk(0..2, 0..1), hunk(1..1, 1..2)],
            [hunk(0..1, 0..1), hunk(2..4, 1..2)],
            [hunk(0..1, 0..1), hunk(2..3, 2..4)],
            [hunk(0..1, 0..1), hunk(4..4, 1..2)],
            #[expect(clippy::reversed_empty_ranges, reason = "a malformed range is the case")]
            [hunk(0..1, 0..1), hunk(3..2, 1..2)],
        ];
        for [one, other] in refused {
            let [one, other] = [&one, &other].map(|hunk| Side { text, hunks: std::slice::from_ref(hunk) });
            assert_eq!(take_all(text, &[one, other]), None, "{one:?} and {other:?}");
            assert_eq!(take_all(text, &[other, one]), None, "{other:?} and {one:?}");
        }
    }

    #[test]
    fn a_text_is_found_in_the_lines_of_a_hunk_and_nowhere_else() {
        let patch = b"diff --git a/needle b/needle\n--- a/needle\n+++ b/needle\n@@ -1,2 +1,2 @@ needle\n one\n-two\n+2\n\
                      @@ -9,3 +9,4 @@\n a needle here\n-needle\n+Needle and needle\n\\ No newline at end of file\n\
                      @@ -20 +21 @@\n--- needle\n++++ x\n";
        assert_eq!(hunks_containing(patch, "needle"), [1, 2], "names and headers are not lines, and a hunk counts once");
        assert_eq!(hunks_containing(patch, "Needle"), [1], "case counts");
        assert_eq!(hunks_containing(patch, "2"), [0]);
        assert_eq!(hunks_containing(patch, "-- needle"), [2]);
        for absent in ["", "No newline", "+2", "one\n", "NEEDLE", "@@"] {
            assert_eq!(hunks_containing(patch, absent), [], "{absent:?}");
        }
        assert_eq!(hunks_containing(b"", "x"), []);
        assert_eq!(hunks_containing(b"@@ -1 +1 @@\n-\xff caf\xc3\xa9\n+x\n", "caf\u{e9}"), [0], "beside bytes that are not UTF-8");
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
    fn a_change_between_two_hunks_is_noticed_although_the_lines_add_up() {
        assert!(!verify("a\nb\nc\nd\n", "a\nX\nc\nD\n", &[hunk(3..4, 3..4)]));
    }

    #[test]
    fn hunks_that_overlap_on_one_side_only_are_rejected() {
        assert!(!verify("a\nb\n", "x\ny\n", &[hunk(0..1, 0..2), hunk(1..2, 1..2)]));
        assert!(!verify("x\ny\n", "a\nb\n", &[hunk(0..2, 0..1), hunk(1..2, 1..2)]));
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
