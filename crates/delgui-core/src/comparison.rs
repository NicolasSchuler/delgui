//! A comparison of the two inputs, from Git's patch to the rows a frontend draws.
//!
//! The patch answers whether the inputs differ under the requested filters.
//! Rendering supplies positions for navigation and taking changes. Losing that
//! mapping must never erase the difference or enable a speculative edit.

use std::ops::Range;
use std::sync::Arc;

use crate::config::parse_bool;
use crate::delta::{Cancel, Delta, DeltaError, IgnoreRules, Input, Options, Rendering};
use crate::fit::{Fit, Room, fit};
use crate::{Hunk, Line, ansi, markers, merge};

/// The operation for which a comparison is being prepared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Display the filtered comparison and locate its hunks for navigation.
    Read,
    /// Compare exact snapshots and verify the ranges before offering edits.
    Merge,
}

impl Mode {
    /// Apply the comparison policy to a copy of the user's preferences.
    ///
    /// Frontends use this same operation to derive their cache key and describe
    /// the commands. A merge must expose every difference separately. Ignoring
    /// lines would invalidate the unchanged regions checked by [`merge::verify`].
    pub fn options(self, preferences: &Options) -> Options {
        let mut opts = preferences.clone();
        opts.marked_hunks = true;
        if self == Self::Merge {
            opts.hunk_headers = false;
            opts.pin_hunk_structure = true;
            opts.context = 0;
            opts.ignore = IgnoreRules::default();
        }
        opts
    }
}

/// Why a changed comparison has no safe hunk actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HunkUnavailable {
    /// The rendered rows cannot be associated unambiguously with Git's hunks.
    Unmapped,
    /// The ranges could not be verified against both UTF-8 buffer snapshots.
    Unverified,
    /// Git found differences but delta produced no displayable rows.
    NoRows,
}

impl std::fmt::Display for HunkUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unmapped => "The differences could not be located in the rendering. Navigation and taking changes are unavailable.",
            Self::Unverified => "The differences could not be verified against these inputs. Taking changes is unavailable.",
            Self::NoRows => "Git found differences, but delta produced no rows to display. Check the patch or try another view.",
        })
    }
}

/// A successful comparison, including the original patch for copying.
#[derive(Debug)]
pub struct Comparison {
    /// The filtered unified diff that was passed to delta.
    pub patch: Box<[u8]>,
    /// Display rows after removing unambiguous markers and outer separators.
    pub lines: Arc<[Line]>,
    /// Git hunks paired with half-open row ranges in [`lines`](Self::lines).
    ///
    /// Only [`Mode::Merge`] verifies that these ranges can be used for edits.
    pub hunks: Result<Vec<(Hunk, Range<usize>)>, HunkUnavailable>,
    /// Distinct diagnostics from a successful delta invocation, after
    /// [`WITHOUT_SYNTAX`] if delta could draw it only that way.
    pub warnings: Vec<String>,
    /// Contiguous runs of changed lines, before context joins them into hunks.
    pub changes: usize,
    /// How long lines were drawn, and how many changed ones are still cut off.
    pub fit: Fit,
}

impl Comparison {
    /// Whether Git found no difference under the active filters.
    pub fn is_equal(&self) -> bool {
        self.patch.is_empty()
    }
}

/// Said of delta, as the first of the [`Comparison::warnings`], if it could draw a
/// comparison only without the colours of the syntax.
pub const WITHOUT_SYNTAX: &str = "it crashed over the syntax colours of a long line, so they are left out.";

/// What a program written in Rust exits with after a panic.
const PANICKED: i32 = 101;

/// Run one Git diff and draw that same patch with delta.
///
/// Edits offered in [`Mode::Merge`] apply to the two snapshots in the
/// [`Input`]s. A missing mapping leaves the displayed rows and the original patch
/// available to the caller.
///
/// # Errors
///
/// Returns the error from [`Delta::diff_cancellable`] or
/// [`Delta::render_patch_reporting`], including [`DeltaError::Cancelled`] when
/// the caller abandons this comparison.
pub fn compare(
    delta: &Delta,
    left: &Input,
    right: &Input,
    preferences: &Options,
    mode: Mode,
    cancel: &Cancel,
) -> Result<Comparison, DeltaError> {
    let mut opts = mode.options(preferences);
    let patch = delta.diff_cancellable(left, right, &opts, cancel)?;
    // A user row can begin with the label when line numbers are hidden. Even
    // counting markers can give a false match if a style suppresses a header.
    // Ask for a clean, unmarked rendering in that case and preserve the text.
    if memchr::memmem::find(&patch, markers::HUNK_LABEL.as_bytes()).is_some() {
        opts.marked_hunks = false;
    }
    let fit = fit(&patch, &room(&opts));
    opts.limits = fit.limits;
    let Rendering { output, warnings } = draw(delta, &patch, &opts, cancel)?;
    if cancel.is_cancelled() {
        return Err(DeltaError::Cancelled);
    }
    let mut lines = ansi::parse(&output);
    let body = ansi::body_range(&lines);
    lines.truncate(body.end);
    lines.drain(..body.start);

    let changes = merge::change_count(&patch);
    let hunks = merge::parse(&patch);
    let spans = if opts.marked_hunks {
        markers::prepare(&mut lines, hunks.len(), opts.hunk_headers)
    } else {
        None
    };
    let hunks = if patch.is_empty() {
        Ok(Vec::new())
    } else if lines.is_empty() {
        Err(HunkUnavailable::NoRows)
    } else if let Some(spans) = spans
        && !spans.is_empty()
        && spans.iter().all(|span| !span.is_empty())
    {
        if mode == Mode::Merge && !verified(left, right, &hunks) {
            Err(HunkUnavailable::Unverified)
        } else {
            Ok(hunks.into_iter().zip(spans).collect())
        }
    } else {
        Err(HunkUnavailable::Unmapped)
    };
    if cancel.is_cancelled() {
        return Err(DeltaError::Cancelled);
    }
    Ok(Comparison {
        patch: patch.into_boxed_slice(),
        lines: lines.into(),
        hunks,
        warnings,
        changes,
        fit,
    })
}

/// Let delta draw `patch`, without the colours of the syntax if it takes that.
///
/// Side by side, delta breaks a long line into rows twice, once by the colours of
/// its syntax and once by its changes, and panics if the two do not agree. For
/// that it is enough that a syntax has a colour of its own for the end of an emoji,
/// as delta 0.25 has it in the template strings of JavaScript.
fn draw(delta: &Delta, patch: &[u8], opts: &Options, cancel: &Cancel) -> Result<Rendering, DeltaError> {
    let panicked = match delta.render_patch_reporting(patch, opts, cancel) {
        Err(error @ DeltaError::Refused { code: Some(PANICKED), .. }) => error,
        Err(DeltaError::Refused { code: None, message }) if message.contains("panicked at") => {
            DeltaError::Refused { code: None, message }
        }
        done => return done,
    };
    if opts.syntax_theme.as_deref().is_some_and(|theme| theme.eq_ignore_ascii_case("none")) {
        return Err(panicked);
    }
    let plain = Options { syntax_theme: Some("none".into()), ..opts.clone() };
    match delta.render_patch_reporting(patch, &plain, cancel) {
        Ok(mut rendering) => {
            rendering.warnings.insert(0, WITHOUT_SYNTAX.into());
            rendering.warnings.truncate(crate::delta::MAX_WARNINGS);
            Ok(rendering)
        }
        Err(DeltaError::Cancelled) => Err(DeltaError::Cancelled),
        // The first one is about what was asked for.
        Err(_) => Err(panicked),
    }
}

/// Why [`exact_hunks`] has no answer.
#[derive(Debug)]
pub enum HunksError {
    /// Git did not deliver a patch, or the caller abandoned the comparison.
    Git(DeltaError),
    /// Git's ranges do not turn the left input into the right one.
    Unverified,
}

impl std::fmt::Display for HunksError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Git(error) => error.fmt(f),
            Self::Unverified => f.write_str("The differences could not be verified against these inputs."),
        }
    }
}

impl std::error::Error for HunksError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Git(error) => Some(error),
            Self::Unverified => None,
        }
    }
}

impl From<DeltaError> for HunksError {
    fn from(error: DeltaError) -> Self {
        Self::Git(error)
    }
}

/// Git's hunks between two buffers, exact and verified, without a rendering.
///
/// These are the hunks [`compare`] offers in [`Mode::Merge`]: one for each
/// difference, whatever the preferences ignore on screen. Only their places can
/// differ, see [`merge::as_exact`]. The rules in [`merge`] take them, for an
/// ancestor and a side as well as for an ancestor and a result.
///
/// # Errors
///
/// - [`HunksError::Git`] with the error from [`Delta::diff_cancellable`].
/// - [`HunksError::Unverified`] if [`merge::verify`] refuses the ranges, as it
///   must for a buffer that is not UTF-8.
pub fn exact_hunks(
    delta: &Delta,
    left: &Input,
    right: &Input,
    preferences: &Options,
    cancel: &Cancel,
) -> Result<Vec<Hunk>, HunksError> {
    // A line of context makes Git read both texts to their ends. Without any it
    // drops equal blocks there, and `git merge-file`, which these places have to
    // agree with, does not.
    let opts = Options { context: 1, ..Mode::Merge.options(preferences) };
    let patch = delta.diff_cancellable(left, right, &opts, cancel)?;
    let hunks = merge::runs(&patch);
    if verified(left, right, &hunks) { Ok(hunks) } else { Err(HunksError::Unverified) }
}

fn verified(left: &Input, right: &Input, hunks: &[Hunk]) -> bool {
    fn text(input: &Input) -> Option<&str> {
        std::str::from_utf8(input.as_bytes()).ok()
    }
    text(left).zip(text(right)).is_some_and(|(base, candidate)| merge::verify(base, candidate, hunks))
}

/// The columns that the text of `hunk` has in the left and in the right half of a
/// rendering with these options. `None` if it has a single column.
///
/// The line numbers stand in front of them, in whatever format the user's
/// configuration has, and with it the sign if that is kept. A line that delta
/// breaks goes on in the same columns of the next row. Its last column there is
/// the mark that says so, or a space behind the mark if a wide character did not
/// fit.
pub fn text_columns(opts: &Options, hunk: &Hunk) -> Option<[Range<usize>; 2]> {
    room(opts).texts(hunk)
}

/// The room delta has for a line under these options.
fn room(opts: &Options) -> Room<'_> {
    let number = |key| opts.configured(key).and_then(|value| value.parse::<usize>().ok());
    // delta gives the odd column to the right half.
    let (width, left) = (usize::from(opts.width), usize::from(opts.width) / 2);
    // What delta puts in front of each half of its side-by-side layout.
    let numbers = [("line-numbers-left-format", "│{nm:^4}│"), ("line-numbers-right-format", "│{np:^4}│")];
    Room {
        halves: opts.side_by_side.then_some([left, width - left]),
        wrap: opts.wrap,
        numbers: numbers.map(|(key, own)| if opts.line_numbers { opts.configured(key).unwrap_or(own) } else { "" }),
        tab: opts.tab_width(),
        signs: opts.configured("keep-plus-minus-markers").and_then(parse_bool) == Some(true),
        own_length: number("max-line-length"),
    }
}
