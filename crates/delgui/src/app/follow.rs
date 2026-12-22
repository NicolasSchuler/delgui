//! Translate filesystem events into independent reload deadlines.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use delgui_core::watch::FileWatcher;

use super::document::{Reload, SourceId};
use super::files::same_entry;
use super::{Panel, WATCH_DEBOUNCE, WATCH_LIMIT, WATCH_LIVENESS, saved_file_stamp};

pub(super) struct Reloads {
    /// The panels whose comparisons need refreshing. A file that could not be
    /// read is not among them: its panel says so.
    pub(super) changed: Vec<usize>,
    pub(super) watch_error: Option<(String, Vec<PathBuf>)>,
}

/// The first and the last write to a file since it was read.
pub(super) struct Written {
    first: Instant,
    last: Instant,
}

pub(super) struct Following {
    watcher: Option<FileWatcher>,
    /// What was followed at the last [`Self::sync`].
    followed: Vec<SourceId>,
    pub(super) pending: HashMap<PathBuf, Written>,
    pub(super) checked: Instant,
}

impl Following {
    pub(super) fn new() -> Self {
        Self { watcher: None, followed: Vec::new(), pending: HashMap::new(), checked: Instant::now() }
    }

    pub(super) fn sync(
        &mut self,
        panels: &[Panel],
        ctx: &egui::Context,
    ) -> Result<Vec<(PathBuf, String)>, String> {
        let followed: Vec<_> = panels.iter().filter(|p| p.watch)
            .filter_map(|panel| Some((panel.id().source(), panel.path.as_ref()?))).collect();
        for (source, path) in &followed {
            // It can have been saved between reading it and now, and no event will say so.
            if !self.followed.contains(source) {
                self.changed((*path).clone(), Instant::now());
            }
        }
        let mut wanted: Vec<&PathBuf> = Vec::new();
        for (_, path) in &followed {
            if !wanted.iter().any(|seen| same_entry(seen, path)) {
                wanted.push(*path);
            }
        }
        self.followed = followed.iter().map(|(source, _)| *source).collect();
        self.pending.retain(|path, _| wanted.iter().any(|w| same_entry(w, path)));
        if wanted.is_empty() {
            self.watcher = None;
            return Ok(Vec::new());
        }
        if self.watcher.is_none() {
            let ctx = ctx.clone();
            self.watcher = Some(FileWatcher::new(move || ctx.request_repaint()).map_err(|e| e.to_string())?);
        }
        let watcher = self.watcher.as_mut().expect("watcher created above");
        // A removed panel can no longer say which directory to release.
        for path in watcher.watched() {
            if !wanted.iter().any(|wanted| same_entry(wanted, &path)) {
                watcher.unwatch(&path);
            }
        }
        let mut failed = Vec::new();
        for path in wanted {
            if !watcher.is_watching(path) && let Err(error) = watcher.watch(path) {
                failed.push((path.clone(), error.to_string()));
            }
        }
        Ok(failed)
    }

    pub(super) fn changed(&mut self, path: PathBuf, at: Instant) {
        self.pending.entry(path)
            .and_modify(|written| *written = Written { first: written.first.min(at), last: at })
            .or_insert(Written { first: at, last: at });
    }

    pub(super) fn poll(&mut self) -> Option<(String, Vec<PathBuf>)> {
        let watcher = self.watcher.as_mut()?;
        let changed = watcher.poll();
        let errors = watcher.poll_errors();
        let now = Instant::now();
        for path in changed {
            self.changed(path, now);
        }
        let latest = errors.last()?;
        let affected = if errors.iter().any(|e| e.paths.is_empty()) {
            Vec::new()
        } else {
            errors.iter().flat_map(|e| e.paths.iter().cloned()).collect()
        };
        Some((latest.to_string(), affected))
    }

    /// The OS can miss replacement of an ancestor of a watched directory.
    fn check_directories(
        &mut self,
        panels: &[Panel],
        ctx: &egui::Context,
    ) -> Option<(String, Vec<PathBuf>)> {
        if !panels.iter().any(|p| p.watch && p.path.is_some()) {
            return None;
        }
        let wait = WATCH_LIVENESS.saturating_sub(self.checked.elapsed());
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
            return None;
        }
        self.checked = Instant::now();
        ctx.request_repaint_after(WATCH_LIVENESS);
        let mut backend_error = None;
        if let Some(watcher) = &mut self.watcher {
            watcher.check_directories();
            // Drain right away so replaced directories rebind and schedule
            // their reload deadlines on this tick instead of waiting another
            // liveness interval.
            backend_error = self.poll();
        }
        for path in panels.iter().filter(|p| p.watch && p.disk_stale.is_none()).filter_map(|p| p.path.as_ref()) {
            let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            if !parent.is_dir() && !self.pending.keys().any(|existing| same_entry(existing, path)) {
                self.pending.insert(path.clone(), Written { first: self.checked, last: self.checked });
            }
        }
        backend_error
    }

    /// Reconcile only the paths whose deadlines expired. Local edits suspend
    /// reloading but still need a warning if the file changed or disappeared on disk.
    pub(super) fn reload_due(&mut self, panels: &mut [Panel], ctx: &egui::Context) -> Reloads {
        let watch_error = self.check_directories(panels, ctx);
        let due = self.take_due(ctx);
        let mut changed = Vec::new();
        if due.is_empty() {
            return Reloads { changed, watch_error };
        }
        for (i, panel) in panels.iter_mut().enumerate() {
            let Some(path) = panel.path.as_ref() else { continue };
            // The watcher names a file once, however many ways its path was written here.
            if !panel.watch || !due.iter().any(|due| same_entry(due, path)) {
                continue;
            }
            if panel.edited {
                match saved_file_stamp(path) {
                    None => {
                        panel.changed_on_disk = false;
                        panel.removed_on_disk = true;
                    }
                    Some(stamp) => {
                        panel.removed_on_disk = false;
                        panel.changed_on_disk = Some(stamp) != panel.loaded;
                    }
                }
            } else if panel.reload() == Reload::Changed {
                changed.push(i);
            }
        }
        // A failed or paused reload has no render worker to repaint its warning.
        ctx.request_repaint();
        Reloads { changed, watch_error }
    }

    fn take_due(&mut self, ctx: &egui::Context) -> Vec<PathBuf> {
        let now = Instant::now();
        let mut due = Vec::new();
        self.pending.retain(|path, written| {
            let wait = WATCH_DEBOUNCE.saturating_sub(now.duration_since(written.last))
                .min(WATCH_LIMIT.saturating_sub(now.duration_since(written.first)));
            if wait.is_zero() {
                due.push(path.clone());
                false
            } else {
                ctx.request_repaint_after(wait);
                true
            }
        });
        due
    }
}
