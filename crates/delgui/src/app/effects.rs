//! What taking the differences of a comparison does to a result, seen from the
//! text that the result was started from.

use std::ops::Range;
use std::sync::Arc;

use delgui_core::comparison::HunksError;
use delgui_core::delta::{Cancel, Delta, Options};
use delgui_core::merge::{self, Effect, Hunk, Side};

use super::versions::{Branch, Lacks, Versions, both, hunks};

/// The text that a result and its candidates are measured against.
pub(super) enum Original {
    /// Git's ancestor, with what is known about both sides of the merge.
    Ancestor(Arc<Versions>),
    /// The version of a panel that the result was started from.
    Panel(String),
}

/// What taking one difference does.
pub(super) struct Taking {
    pub(super) effect: Effect,
    /// Whose change in the result would go, if it is one side's of a merge.
    pub(super) replaces: Option<Branch>,
    /// Both sides of a merge changed these lines.
    pub(super) disputed: bool,
    /// It is, or contains, one of the changes that can be taken together.
    pub(super) included: bool,
}

/// The same for a whole comparison.
pub(super) struct Effects {
    /// One for each difference, in the same order.
    pub(super) takes: Vec<Taking>,
    /// The candidate's changes that replace nothing and decide no conflict, as
    /// hunks from the result to the candidate.
    pub(super) undisputed: Vec<Hunk>,
    /// What the result lacks of a merge.
    pub(super) lacks: Option<Lacks>,
}

impl Effects {
    /// How many differences bring in a change of the candidate. In the others it
    /// kept the original text.
    pub(super) fn changes(&self) -> usize {
        self.takes.iter().filter(|taking| taking.effect != Effect::RestoresOriginal).count()
    }

    pub(super) fn included(&self) -> usize {
        self.takes.iter().filter(|taking| taking.included).count()
    }
}

/// The hunks that tell what the candidate and the result each changed.
pub(super) struct Measured {
    own: Vec<Hunk>,
    made: Vec<Hunk>,
    /// From what a merge started with to the result.
    since_seed: Vec<Hunk>,
}

impl Original {
    fn text(&self) -> &str {
        match self {
            Self::Ancestor(versions) => versions.ancestor(),
            Self::Panel(text) => text,
        }
    }

    fn versions(&self) -> Option<&Versions> {
        match self {
            Self::Ancestor(versions) => Some(versions),
            Self::Panel(_) => None,
        }
    }

    /// Ask Git what the candidate and the result changed, all at the same time.
    pub(super) fn measure(
        &self, delta: &Delta, result: &str, candidate: &str, preferences: &Options, cancel: &Cancel,
    ) -> Result<Measured, HunksError> {
        let from = |left: &str, right: &str| hunks(delta, left, right, preferences, cancel);
        let known = self.versions().and_then(|versions| versions.own(candidate));
        let own = || known.map_or_else(|| from(self.text(), candidate), |own| Ok(own.to_vec()));
        let seed = self.versions().map_or(result, Versions::seed);
        let (own, (made, since_seed)) = both(own, || both(|| from(self.text(), result), || from(seed, result)));
        Ok(Measured { own: own?, made: made?, since_seed: since_seed? })
    }

    /// Say what each of the differences from `result` to `candidate` does.
    pub(super) fn effects<'a>(
        &self, measured: &Measured, result: &str, candidate: &str, differences: impl Iterator<Item = &'a Hunk>,
    ) -> Effects {
        let Measured { own, made, since_seed } = measured;
        let versions = self.versions();
        let lines = merge::lines(result);
        // Among equal lines, the screen can have a change in another place than `own`.
        let differences = merge::as_exact(differences, result, candidate);
        let conflicts: &[Range<usize>] = versions.map_or(&[], |versions| &versions.changes().conflicts);
        let (result, candidate) = (Side { text: result, hunks: made }, Side { text: candidate, hunks: own });
        let undisputed = merge::undisputed(result, candidate, conflicts);
        let takes = differences.iter().map(|hunk| {
            let effect = merge::effect(hunk, own, made);
            let disputed = versions.is_some_and(|versions| versions.changes().conflict_at(hunk, own, made).is_some());
            Taking {
                effect,
                replaces: versions.filter(|_| effect == Effect::Contested)
                    .and_then(|versions| versions.author(&merge::replaced(hunk, own, made), &lines)),
                disputed,
                included: effect == Effect::OwnChange
                    && !disputed
                    && undisputed.iter().any(|change| merge::shares_lines(change, hunk)),
            }
        }).collect();
        Effects { takes, undisputed, lacks: versions.map(|versions| versions.changes().outstanding(since_seed, made).into()) }
    }
}
