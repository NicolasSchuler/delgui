//! Single-flight scheduling, cancellation and comparison cache.
//! A displayable result can outlive an edit. Only an exact key authorizes a take.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use delgui_core::comparison::{self, Mode};
use delgui_core::delta::{Cancel, Delta, DeltaError, Input, Options};
use delgui_core::{Hunk, Line};

use super::{ABANDON_AFTER, Context, DocumentId, Panel, title};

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
    /// Find searches the last rendered context while a replacement is in flight.
    pub(super) context: Context,
    pub(super) args: Vec<String>,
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
    /// The column count delta laid this out against. The window's current width
    /// is not the same thing while a re-render is in flight, and padding the
    /// `ESC[K` fill to the wrong one is visible as a ragged right edge.
    pub(super) columns: usize,
}

pub(super) enum Job {
    Done(Cached, Duration),
    Failed(RenderKey, String, Duration),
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
        hunks,
        problem,
        warnings: comparison.warnings,
        changes: comparison.changes,
    })
}

/// What the banner says when a render fails.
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

struct Running {
    key: RenderKey,
    cancel: Cancel,
    started: Instant,
}

impl Running {
    fn new(key: RenderKey) -> Self {
        Self { key, cancel: Cancel::default(), started: Instant::now() }
    }
}

pub(super) enum Update {
    Display { panel: usize, warnings: Vec<String>, problem: Option<String> },
    Error(String),
}

pub(super) struct RenderController {
    pub(super) cache: HashMap<usize, Cached>,
    running: Option<Running>,
    pub(super) failed: Option<RenderKey>,
    /// Why, until the next render starts or the reader has dismissed it.
    pub(super) failure: Option<String>,
    pub(super) requested: bool,
    tx: Sender<(Cancel, Job)>,
    rx: Receiver<(Cancel, Job)>,
}

impl RenderController {
    pub(super) fn new() -> Self {
        let (tx, rx) = channel();
        Self { cache: HashMap::new(), running: None, failed: None, failure: None, requested: false, tx, rx }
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
    }

    pub(super) fn current(&self, key: &RenderKey) -> Option<&Cached> {
        self.cache.get(&key.shown).filter(|cached| cached.key == *key)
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
        if self.current(key).is_some() || self.failed.as_ref() == Some(key) {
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
        merging: bool,
    ) {
        // Only abandon a worker once we have its replacement. A stale input
        // or a failed reload may make it impossible to launch a new job.
        if let Some(active) = self.running.take() {
            active.cancel.cancel();
            eprintln!("delgui: abandoned a render after {} ms", active.started.elapsed().as_millis());
        }
        let (reference, shown) = (key.reference, key.shown);
        let left = panels[reference].snapshot();
        let right = panels[shown].snapshot();
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        let running = Running::new(key.clone());
        let cancel = running.cancel.clone();
        eprintln!(
            "delgui: rendering panel {} against {} ({} bytes, {} columns)",
            title(shown), title(reference), panels[reference].text.len() + panels[shown].text.len(), opts.width,
        );
        self.running = Some(running);
        self.failure = None;
        self.requested = false;
        std::thread::spawn(move || {
            let started = Instant::now();
            let job = match render_job(&delta, &left, &right, &opts, key.clone(), merging, &cancel) {
                Ok(cached) => Job::Done(cached, started.elapsed()),
                Err(DeltaError::Cancelled) => return,
                Err(error) => Job::Failed(key, describe_render_failure(&error), started.elapsed()),
            };
            let _ = tx.send((cancel, job));
            ctx.request_repaint();
        });
    }

    pub(super) fn poll(&mut self, current: &RenderKey, automatic: bool) -> Option<Update> {
        while let Ok((cancel, job)) = self.rx.try_recv() {
            // A worker might have finished immediately before cancellation.
            // Never let its queued completion release another job's slot.
            if cancel.is_cancelled() {
                continue;
            }
            let (key, elapsed) = match &job {
                Job::Done(cached, elapsed) => (&cached.key, *elapsed),
                Job::Failed(key, _, elapsed) => (key, *elapsed),
            };
            if self.in_flight() == Some(key) {
                self.running = None;
            }
            // A large manual comparison may be the last one until Compare.
            // Keep it as stale only for the same two documents. Never replace
            // a current comparison or report a failure from an obsolete job.
            if key != current && (
                automatic || self.running.is_some() || self.requested || self.current(current).is_some()
                || key.reference != current.reference || key.shown != current.shown
                || key.baseline.0 != current.baseline.0 || key.candidate.0 != current.candidate.0
                || matches!(job, Job::Failed(..))
            ) {
                eprintln!("delgui: discarded a render that took {} ms", elapsed.as_millis());
                continue;
            }
            return Some(match job {
                Job::Done(mut cached, elapsed) => {
                    let panel = cached.key.shown;
                    eprintln!(
                        "delgui: render completed in {} ms ({} rows, {} differences)",
                        elapsed.as_millis(), cached.lines.len(), cached.hunks.len(),
                    );
                    let warnings = std::mem::take(&mut cached.warnings);
                    let problem = cached.problem.clone();
                    self.cache.insert(panel, cached);
                    Update::Display { panel, warnings, problem }
                }
                Job::Failed(key, error, elapsed) => {
                    self.failed = Some(key);
                    eprintln!("delgui: render failed after {} ms, keeping the previous diff", elapsed.as_millis());
                    Update::Error(error)
                }
            });
        }
        None
    }

    #[cfg(test)]
    pub(super) fn simulate_running(&mut self, key: RenderKey, elapsed: Duration) -> Cancel {
        let mut running = Running::new(key);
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

    #[cfg(test)]
    pub(super) fn complete(&self, job: Job) {
        self.complete_with_token(Cancel::default(), job);
    }

    #[cfg(test)]
    pub(super) fn complete_with_token(&self, cancel: Cancel, job: Job) {
        self.tx.send((cancel, job)).unwrap();
    }
}

impl Drop for RenderController {
    fn drop(&mut self) {
        if let Some(active) = &self.running {
            active.cancel.cancel();
        }
    }
}
