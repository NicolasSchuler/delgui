//! The three versions of a file that Git hands over for a merge: what of the two
//! sides goes together by itself, and what a result lacks of them.

use std::panic::resume_unwind;
use std::thread;

use delgui_core::comparison::{HunksError, exact_hunks};
use delgui_core::delta::{Cancel, Delta, Input, Options};
use delgui_core::merge::{self, Changes, Hunk, Outstanding, Side};

use super::MAX_PANEL_BYTES;
use super::document::{Panel, SourceId};

/// A side of a merge, by Git's name for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Branch {
    Ours,
    Theirs,
}

/// How much a result lacks of a merge.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Lacks {
    /// Conflicts that nobody decided.
    pub(super) conflicts: usize,
    /// Changes of one side that are gone.
    pub(super) changes: usize,
}

impl From<Outstanding> for Lacks {
    fn from(outstanding: Outstanding) -> Self {
        let Outstanding { conflicts, ours, theirs } = outstanding;
        Self { conflicts: conflicts.len(), changes: ours.len() + theirs.len() }
    }
}

struct Version {
    /// What the panel with this version is known by, wherever it stands by now.
    source: SourceId,
    text: String,
    /// What it changed in the ancestor.
    own: Vec<Hunk>,
}

/// Kept as Git handed them over, whatever becomes of their panels: a save is
/// checked against what the commit is made of, and not against an edited copy.
pub(super) struct Versions {
    ancestor: Version,
    ours: Version,
    theirs: Version,
    changes: Changes,
    seed: String,
}

impl Versions {
    /// Compare each side with the ancestor, both at once, because the window
    /// opens only after that. The panels are Git's three files in its order.
    ///
    /// The error is for the reader: nothing else depends on what went wrong.
    pub(super) fn compare(delta: &Delta, panels: &[Panel], preferences: &Options) -> Result<Self, String> {
        let [ancestor, ours, theirs] = panels else {
            return Err("Git handed over something else than three versions of a file.".into());
        };
        let version = |panel: &Panel| {
            let own = hunks(delta, &ancestor.text, &panel.text, preferences, &Cancel::default())?;
            Ok(Version { source: panel.id().source(), text: panel.text.clone(), own })
        };
        let of = |version: Result<Version, HunksError>| version.map_err(|error| error.to_string());
        let (ours, theirs) = both(|| version(ours), || version(theirs));
        let (ancestor, ours, theirs) = (of(version(ancestor))?, of(ours)?, of(theirs)?);
        let [our_side, their_side] = [&ours, &theirs].map(|side| Side { text: &side.text, hunks: &side.own });
        let changes = merge::independent(our_side, their_side);
        let merged = [Side { hunks: &changes.ours, ..our_side }, Side { hunks: &changes.theirs, ..their_side }];
        let seed = merge::take_all(&ancestor.text, &merged).ok_or_else(|| HunksError::Unverified.to_string())?;
        if seed.len() > MAX_PANEL_BYTES {
            return Err(format!("With the changes of both sides, the file is larger than {} MB.", MAX_PANEL_BYTES / 1_000_000));
        }
        Ok(Self { ancestor, ours, theirs, changes, seed })
    }

    /// The ancestor with every change that collides with none of the other side:
    /// what Git merges by itself, with the ancestor's lines in each conflict.
    pub(super) fn seed(&self) -> &str {
        &self.seed
    }

    pub(super) fn ancestor(&self) -> &str {
        &self.ancestor.text
    }

    pub(super) fn is_ancestor(&self, panel: &Panel) -> bool {
        self.ancestor.source == panel.id().source()
    }

    /// How many changes the [`seed`](Self::seed) has of both sides together.
    pub(super) fn merged(&self) -> usize {
        self.changes.ours.len() + self.changes.theirs.len()
    }

    pub(super) fn changes(&self) -> &Changes {
        &self.changes
    }

    pub(super) fn source(&self, branch: Branch) -> SourceId {
        match branch {
            Branch::Ours => self.ours.source,
            Branch::Theirs => self.theirs.source,
        }
    }

    /// The hunks from the ancestor to `text`, if it is one of Git's versions.
    pub(super) fn own(&self, text: &str) -> Option<&[Hunk]> {
        [&self.ancestor, &self.ours, &self.theirs].into_iter().find(|version| version.text == text)
            .map(|version| version.own.as_slice())
    }

    /// Which side made these changes, hunks from the ancestor to `result`. None
    /// if they are not one side's changes line for line.
    pub(super) fn author(&self, made: &[&Hunk], result: &[&str]) -> Option<Branch> {
        let made_by = |side: &Version| {
            let lines = merge::lines(&side.text);
            !made.is_empty() && made.iter().all(|made| {
                side.own.iter().any(|own| own.old == made.old && lines.get(own.new.clone()) == result.get(made.new.clone()))
            })
        };
        if made_by(&self.ours) {
            Some(Branch::Ours)
        } else {
            made_by(&self.theirs).then_some(Branch::Theirs)
        }
    }

    /// What `text` lacks of both sides, as lines of `text`.
    pub(super) fn outstanding(&self, delta: &Delta, text: &str, preferences: &Options) -> Result<Outstanding, HunksError> {
        let to_text = |from: &str| hunks(delta, from, text, preferences, &Cancel::default());
        let (since_seed, made) = both(|| to_text(&self.seed), || to_text(&self.ancestor.text));
        Ok(self.changes.outstanding(&since_seed?, &made?))
    }
}

/// Git's hunks between two texts, and no process for two that are the same.
pub(super) fn hunks(
    delta: &Delta, left: &str, right: &str, preferences: &Options, cancel: &Cancel,
) -> Result<Vec<Hunk>, HunksError> {
    if left == right {
        return Ok(Vec::new());
    }
    exact_hunks(delta, &Input::new(left), &Input::new(right), preferences, cancel)
}

/// Run both at the same time.
pub(super) fn both<A: Send, B>(one: impl FnOnce() -> A + Send, other: impl FnOnce() -> B) -> (A, B) {
    thread::scope(|scope| {
        let one = scope.spawn(one);
        let other = other();
        (one.join().unwrap_or_else(|panic| resume_unwind(panic)), other)
    })
}
