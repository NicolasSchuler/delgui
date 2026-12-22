//! Single-flight scheduling, cancellation and comparison cache.
//! A displayable result can outlive an edit. Only an exact key authorizes a take.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use delgui_core::comparison::{self, HunksError, Mode};
use delgui_core::delta::{Cancel, Delta, DeltaError, Input, Options};
use delgui_core::fit::Fit;
use delgui_core::{Hunk, Line, ansi};

use super::document::SourceId;
use super::effects::{Effects, Original};
use super::versions::both;
use super::{ABANDON_AFTER, Context, DocumentId, Panel, QUICK_COMPARISON};

/// Identifies a rendered diff cheaply enough to rebuild every frame.
///
/// It deliberately holds a revision counter rather than the panel text: this is
/// constructed on each repaint to decide whether anything needs re-rendering,
/// and copying multi-megabyte buffers sixty times a second to answer "did
/// anything change?" would cost more than the rendering it guards.
#[derive(Default, PartialEq, Clone, Debug)]
pub(super) struct RenderKey {
    /// Rendering/configuration generation shared by every pair.
    pub(super) revision: u64,
    pub(super) reference: usize,
    pub(super) shown: usize,
    pub(super) baseline: (DocumentId, u64),
    pub(super) candidate: (DocumentId, u64),
    /// What the differences are measured against, while there is something to take.
    pub(super) original: Option<OriginalId>,
    /// Find searches the last rendered context while a replacement is in flight.
    pub(super) context: Context,
    pub(super) args: Vec<String>,
}

/// Which [`Original`] a comparison was asked for with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum OriginalId {
    /// Git's ancestor. The merge keeps it as it was, so it needs no version.
    Ancestor,
    Panel(DocumentId, u64),
}

impl RenderKey {
    fn sources(&self) -> SourcePair {
        SourcePair::of(self.baseline.0, self.candidate.0)
    }
}

/// Two panels' contents, whichever of them is the baseline.
#[derive(PartialEq, Eq, Hash)]
pub(super) struct SourcePair(SourceId, SourceId);

impl SourcePair {
    pub(super) fn of(a: DocumentId, b: DocumentId) -> Self {
        let (a, b) = (a.source(), b.source());
        Self(a.min(b), a.max(b))
    }
}

pub(super) struct Cached {
    pub(super) key: RenderKey,
    /// The same Git patch handed to delta. Copy needs its unwrapped signed lines,
    /// which a side-by-side rendering communicates with colour and position.
    pub(super) patch: Box<[u8]>,
    /// Shared with the prepared layout, which reads the text out of these
    /// rather than keeping a copy of its own.
    pub(super) lines: Arc<[Line]>,
    /// Row ranges support navigation in either mode. A merge also verifies
    /// the ranges against the input buffers before making them actionable.
    pub(super) hunks: Vec<(Hunk, Range<usize>)>,
    /// Why a diff that should have carried take controls does not.
    pub(super) problem: Option<String>,
    /// What delta said on stderr while rendering this successfully.
    pub(super) warnings: Vec<String>,
    /// How many separate changes the patch holds, which is more than
    /// `hunks.len()` whenever context joins two of them into one hunk -- and at
    /// whole-file context that is all of them.
    pub(super) changes: usize,
    /// What taking each difference does. `None` if nothing can be taken, or if
    /// it is not known what the result was started from.
    pub(super) effects: Option<Effects>,
    /// How long lines were drawn, and how many changed ones are cut off.
    pub(super) fit: Fit,
    /// The column count delta laid this out against. The window's current width
    /// is not the same thing while a re-render is in flight, and padding the
    /// `ESC[K` fill to the wrong one is visible as a ragged right edge.
    pub(super) columns: usize,
    /// Exact rendering options that produced this diff, so Find over a stale
    /// cached diff still uses the tab width, layout mode and wrap marks that
    /// were actually rendered.
    pub(super) options: Options,
    /// How long Git and delta took. Measured by the worker, because a window
    /// that is covered may look at the result much later.
    pub(super) took: Duration,
}

impl Cached {
    /// True when delta printed neither text nor a background fill.
    ///
    /// The comparison's patch determines equality independently of the rendering.
    pub(super) fn is_blank(&self) -> bool {
        ansi::body(&self.lines).is_empty()
    }
}

pub(super) fn comparison_mode(merging: bool) -> Mode {
    if merging { Mode::Merge } else { Mode::Read }
}

/// The core owns comparison policy. The GUI adds the scheduling key and layout width.
pub(super) fn render_job(
    delta: &Delta,
    left: &Input,
    right: &Input,
    opts: &Options,
    key: RenderKey,
    merging: bool,
    cancel: &Cancel,
) -> Result<Cached, DeltaError> {
    let started = Instant::now();
    let comparison = comparison::compare(delta, left, right, opts, comparison_mode(merging), cancel)?;
    let (hunks, problem) = match comparison.hunks {
        Ok(hunks) => (hunks, None),
        Err(reason) => (Vec::new(), Some(reason.to_string())),
    };
    Ok(Cached {
        key,
        patch: comparison.patch,
        lines: comparison.lines,
        columns: usize::from(opts.width),
        options: opts.clone(),
        hunks,
        problem,
        warnings: comparison.warnings,
        changes: comparison.changes,
        effects: None,
        fit: comparison.fit,
        took: started.elapsed(),
    })
}

/// What a comparison is for.
pub(super) enum Purpose {
    Reading,
    /// Taking differences into the result on the left. What that does is known
    /// only together with the text the result was started from.
    Taking(Option<Original>),
}

/// [`render_job`] for a result and a candidate, and what each take does.
///
/// Without an answer to the second the first is not worth showing: a button
/// that puts the original text back would look like one that takes a change.
pub(super) fn take_job(
    delta: &Delta,
    result: &Input,
    candidate: &Input,
    opts: &Options,
    key: RenderKey,
    original: &Original,
    cancel: &Cancel,
) -> Result<Cached, DeltaError> {
    fn text(input: &Input) -> &str {
        std::str::from_utf8(input.as_bytes()).expect("panels hold text")
    }
    let started = Instant::now();
    let (left, right) = (text(result), text(candidate));
    let (measured, cached) = both(
        || original.measure(delta, left, right, opts, cancel),
        || render_job(delta, result, candidate, opts, key, true, cancel),
    );
    let mut cached = cached?;
    cached.effects = match measured {
        Ok(measured) => Some(original.effects(&measured, left, right, cached.hunks.iter().map(|(hunk, _)| hunk))),
        Err(HunksError::Git(error)) => return Err(error),
        Err(HunksError::Unverified) => None,
    };
    cached.took = started.elapsed();
    Ok(cached)
}

/// Why a comparison failed, as the window says it.
///
/// A timeout is the one failure the user can do something about from inside
/// the app, so it says what. delta's time follows the patch, and context is
/// most of a patch that differs sparsely: "Differences only" took two 4 MB panels
/// with 5% of lines changed from 3.2 s at whole-file context to 0.4 s, and a
/// pair with two thirds changed from 4.2 s to 2.7 s (research.md §20).
pub(super) fn describe_render_failure(error: &DeltaError) -> String {
    match error {
        DeltaError::TimedOut { .. } => format!(
            "{error}. delta's time grows with how much it has to draw: choose {} in \
             Settings to leave out the unchanged lines, or compare smaller inputs.",
            Context::Tight.label()
        ),
        _ => error.to_string(),
    }
}

/// How a job ended: the diff, or why there is none plus worker-measured duration.
type Outcome = Result<Cached, (String, Duration)>;

struct Running {
    key: RenderKey,
    cancel: Cancel,
    started: Instant,
    /// This job's own way back. What a replaced job still sends arrives
    /// nowhere, and a channel closed without an answer says that the job died.
    done: Receiver<Outcome>,
}

impl Running {
    fn new(key: RenderKey, done: Receiver<Outcome>) -> Self {
        Self { key, cancel: Cancel::default(), started: Instant::now(), done }
    }
}

/// Draws a frame once a job is over, however it ended.
struct Wake(egui::Context);

impl Drop for Wake {
    fn drop(&mut self) {
        self.0.request_repaint();
    }
}

pub(super) struct RenderController {
    pub(super) cache: HashMap<usize, Cached>,
    running: Option<Running>,
    /// The comparison that failed last, and why. Remembered by its key, or the
    /// next frame would start the same one again.
    failed: Option<(RenderKey, String)>,
    pub(super) requested: bool,
    /// The pairs whose last comparison took less than [`QUICK_COMPARISON`].
    quick: HashSet<SourcePair>,
}

impl RenderController {
    pub(super) fn new() -> Self {
        Self { cache: HashMap::new(), running: None, failed: None, requested: false, quick: HashSet::new() }
    }

    pub(super) fn in_flight(&self) -> Option<&RenderKey> {
        self.running.as_ref().map(|running| &running.key)
    }

    /// Edits may keep a stale preview. A replacement has no previous preview.
    pub(super) fn retain_documents(&mut self, panels: &[Panel]) {
        self.cache.retain(|_, cached| {
            let key = &cached.key;
            panels.get(key.reference).is_some_and(|p| p.id() == key.baseline.0)
                && panels.get(key.shown).is_some_and(|p| p.id() == key.candidate.0)
        });
        let held = |source| panels.iter().any(|panel| panel.id().source() == source);
        self.quick.retain(|SourcePair(a, b)| held(*a) && held(*b));
    }

    /// Whether the last comparison of these two, in either direction, was quick.
    pub(super) fn was_quick(&self, a: DocumentId, b: DocumentId) -> bool {
        self.quick.contains(&SourcePair::of(a, b))
    }

    pub(super) fn current(&self, key: &RenderKey) -> Option<&Cached> {
        self.cache.get(&key.shown).filter(|cached| cached.key == *key)
    }

    /// Why the comparison `key` asks for failed, if it is the one that did.
    pub(super) fn failure(&self, key: &RenderKey) -> Option<&str> {
        self.failed.as_ref().filter(|(failed, _)| failed == key).map(|(_, reason)| reason.as_str())
    }

    pub(super) fn fail(&mut self, key: RenderKey, reason: String) {
        self.failed = Some((key, reason));
    }

    /// Let the comparison that failed be started again.
    pub(super) fn forget_failure(&mut self) {
        self.failed = None;
    }

    /// Keep a manual request pending until the old worker is eligible for
    /// cancellation. Short jobs should finish even under continuous typing.
    pub(super) fn can_start(&mut self, key: &RenderKey, ctx: &egui::Context) -> bool {
        if let Some(active) = &self.running {
            if active.key == *key {
                self.requested = false;
                return false;
            }
            let wait = ABANDON_AFTER.saturating_sub(active.started.elapsed());
            if !wait.is_zero() {
                ctx.request_repaint_after(wait);
                return false;
            }
        }
        if self.current(key).is_some() || self.failure(key).is_some() {
            self.requested = false;
            return false;
        }
        true
    }

    pub(super) fn start(
        &mut self,
        ctx: &egui::Context,
        key: RenderKey,
        panels: &[Panel],
        delta: Delta,
        opts: Options,
        purpose: Purpose,
    ) {
        let left = panels[key.reference].snapshot();
        let right = panels[key.shown].snapshot();
        let asked_for = key.clone();
        self.run(ctx, key, move |cancel| match &purpose {
            Purpose::Taking(Some(original)) => take_job(&delta, &left, &right, &opts, asked_for, original, cancel),
            Purpose::Taking(None) => render_job(&delta, &left, &right, &opts, asked_for, true, cancel),
            Purpose::Reading => render_job(&delta, &left, &right, &opts, asked_for, false, cancel),
        });
    }

    /// Give the one slot to `work`, on a thread of its own.
    pub(super) fn run(
        &mut self,
        ctx: &egui::Context,
        key: RenderKey,
        work: impl FnOnce(&Cancel) -> Result<Cached, DeltaError> + Send + 'static,
    ) {
        // Only abandon a worker once we have its replacement: too large an
        // input may make it impossible to launch a new job.
        if let Some(active) = self.running.take() {
            active.cancel.cancel();
            // It may have become slow, which nobody will find out now. The one
            // that replaces it runs to its end and tells.
            self.quick.remove(&active.key.sources());
        }
        let (answer, done) = channel();
        let running = Running::new(key, done);
        let (cancel, wake) = (running.cancel.clone(), Wake(ctx.clone()));
        self.running = Some(running);
        self.failed = None;
        self.requested = false;
        std::thread::spawn(move || {
            // Dropped in reverse, and also when `work` panics: the window has to
            // look at the channel after it was closed, not before.
            let _wake = wake;
            let answer = answer;
            let started = Instant::now();
            let outcome = match work(&cancel) {
                // Replaced, so nobody is listening any more.
                Err(DeltaError::Cancelled) => return,
                outcome => outcome.map_err(|error| (describe_render_failure(&error), started.elapsed())),
            };
            let _ = answer.send(outcome);
        });
    }

    /// Take in how the running job ended, and name the panel that has a new diff.
    /// `small` pairs are compared again by themselves, however long it takes.
    pub(super) fn poll(&mut self, current: &RenderKey, small: bool) -> Option<usize> {
        let outcome = match self.running.as_ref()?.done.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return None,
            // Waiting for a dead job would hold the only slot for good.
            Err(TryRecvError::Disconnected) => Err((
                "The comparison stopped before it was finished.".into(),
                self.running.as_ref().map_or(Duration::ZERO, |r| r.started.elapsed()),
            )),
        };
        let Running { key, .. } = self.running.take()?;
        match &outcome {
            Ok(cached) if cached.took < QUICK_COMPARISON => {
                self.quick.insert(key.sources());
            }
            // A refused option says nothing about how long a comparison takes.
            Err((_, took)) if *took < QUICK_COMPARISON => {}
            Ok(_) | Err(_) => {
                self.quick.remove(&key.sources());
            }
        }
        let automatic = small || self.quick.contains(&current.sources());
        // A large manual comparison may be the last one until Compare.
        // Keep it as stale only for the same two documents. Never replace
        // a current comparison or report a failure from an obsolete job.
        if key != *current && (
            automatic || self.requested || self.current(current).is_some()
            || key.reference != current.reference || key.shown != current.shown
            || key.baseline.0 != current.baseline.0 || key.candidate.0 != current.candidate.0
            || outcome.is_err()
        ) {
            return None;
        }
        match outcome {
            Ok(cached) => {
                self.cache.insert(key.shown, cached);
                Some(key.shown)
            }
            Err((reason, _)) => {
                self.fail(key, reason);
                None
            }
        }
    }

    /// A job that never ends by itself.
    #[cfg(test)]
    pub(super) fn simulate_running(&mut self, key: RenderKey, elapsed: Duration) -> Cancel {
        let (answer, done) = channel();
        // Dropping it would say that the job died.
        std::mem::forget(answer);
        let mut running = Running::new(key, done);
        running.started -= elapsed;
        let cancel = running.cancel.clone();
        self.running = Some(running);
        cancel
    }

    #[cfg(test)]
    pub(super) fn finish(&mut self) {
        self.running = None;
    }

    #[cfg(test)]
    pub(super) fn running_cancel(&self) -> Cancel {
        self.running.as_ref().unwrap().cancel.clone()
    }

    /// A job for `key` that has just ended like this, in place of any other.
    #[cfg(test)]
    pub(super) fn complete(&mut self, key: &RenderKey, outcome: Result<Cached, String>) {
        let (answer, done) = channel();
        let mut running = Running::new(key.clone(), done);
        // What `simulate_running` said about how long it has been running stays.
        if let Some(active) = self.running.take().filter(|active| active.key == *key) {
            running.started = active.started;
        }
        let elapsed = running.started.elapsed();
        answer.send(outcome.map_err(|reason| (reason, elapsed))).unwrap();
        self.running = Some(running);
    }
}

impl Drop for RenderController {
    fn drop(&mut self) {
        if let Some(active) = &self.running {
            active.cancel.cancel();
        }
    }
}
