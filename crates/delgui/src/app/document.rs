//! One editable document. Panel order is presentation state, never document identity.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use delgui_core::{Input, language};

use super::files::{matches_snapshot, same_entry};
use super::{MAX_PANEL_BYTES, ReadFailure, SavedFileStamp, read_panel_text, saved_file_stamp};

/// What a panel was filled with: one paste, or one file however often it is read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct SourceId(u64);

/// One text in a panel, through all its edits. Reading a file again gives a new
/// one, so that undo and the previous diff end with the text they belong to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) struct DocumentId {
    source: SourceId,
    reading: u64,
}

impl DocumentId {
    fn new() -> Self {
        let reading = Self::next();
        Self { source: SourceId(reading), reading }
    }

    fn read_again(self) -> Self {
        Self { reading: Self::next(), ..self }
    }

    fn next() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    pub(super) fn source(self) -> SourceId {
        self.source
    }
}

/// A text by its length and hash: enough to know it again without keeping a copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TextStamp {
    bytes: usize,
    hash: u64,
}

impl TextStamp {
    pub(super) fn of(text: &str) -> Self {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        Self { bytes: text.len(), hash: hasher.finish() }
    }

    /// The stamp that a copy of `text` has once it is pasted. egui-winit pastes every
    /// `\r\n` as `\n`.
    pub(super) fn of_copy(text: &str) -> Self {
        Self::of(&text.replace("\r\n", "\n"))
    }

    /// Hashes only a text of the right length, so this costs nothing while someone types.
    pub(super) fn matches(self, text: &str) -> bool {
        self.bytes == text.len() && self == Self::of(text)
    }
}

/// An edit would have made a panel larger than [`MAX_PANEL_BYTES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TooLarge;

/// What reading a panel's file again came to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Reload {
    /// A comparison of the panel still describes its file.
    Same,
    Changed,
    /// The file could not be read. `Panel::disk_stale` says why.
    Failed,
}

/// What the header of a panel can say about its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tag {
    Baseline,
    Edited,
    Following,
    FollowPaused,
    ChangedOnDisk,
    RemovedOnDisk,
    ReloadFailed,
    NotText,
}

impl Tag {
    /// In the order they are drawn in. One that is missing here is never used, which
    /// the compiler reports.
    pub(crate) const ALL: [Self; 8] = [
        Self::Baseline,
        Self::Edited,
        Self::Following,
        Self::FollowPaused,
        Self::ChangedOnDisk,
        Self::RemovedOnDisk,
        Self::ReloadFailed,
        Self::NotText,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::Edited => "edited",
            Self::Following => "following",
            Self::FollowPaused => "follow paused",
            Self::ChangedOnDisk => "changed on disk",
            Self::RemovedOnDisk => "removed on disk",
            Self::ReloadFailed => "reload failed",
            Self::NotText => "not text",
        }
    }

    /// Its tooltip, and what the reference says about it.
    pub(crate) fn meaning(self) -> &'static str {
        match self {
            Self::Baseline => "Every other panel is compared against this one.",
            Self::Edited => "The text here no longer matches the file. What you see is what gets compared.",
            Self::Following => "Changes saved to this file on disk are reloaded automatically.",
            Self::FollowPaused => {
                "Following is paused while this panel has edits, so a disk change cannot overwrite them."
            }
            Self::ChangedOnDisk => {
                "The file was written to after you edited this panel. Your text is what gets compared; Discard my edits loads the newer file."
            }
            Self::RemovedOnDisk => {
                "The file was removed or is no longer reachable while you edited this panel. Your text here may be the only copy left."
            }
            // The header has the reason at hand and says that instead.
            Self::ReloadFailed => {
                "The file could not be read again. The text here stays as it was; Reload from disk tries again."
            }
            Self::NotText => "Git handed over a file that is not text, so there is nothing to show on this side.",
        }
    }
}

pub(super) struct Panel {
    id: DocumentId,
    pub(super) text: String,
    pub(super) path: Option<PathBuf>,
    /// Git supplies the comparison direction, but does not identify a blob as the index or a revision.
    pub(super) git_diff_label: Option<String>,
    /// Git's source when there is no editable file binding, including its
    /// `/dev/null` sentinel for an absent input.
    pub(super) git_diff_source: Option<PathBuf>,
    /// The file this panel holds a version of, when `path` is a copy with a name
    /// of its own: for `Cargo.lock`, `git mergetool` writes `Cargo_LOCAL_123.lock`.
    pub(super) version_of: Option<PathBuf>,
    /// The buffer has drifted from the file it came from.
    pub(super) edited: bool,
    /// Every text that one paste has filled this panel with. Undo can bring back
    /// an earlier one.
    pasted: Vec<TextStamp>,
    /// Syntax sniffed from the panel's own content, recomputed only on edit.
    /// `None` means "this looks like prose", which is a perfectly good answer.
    pub(super) detected: Option<&'static str>,
    /// What the user said the syntax is, overriding both of the above.
    pub(super) language: Option<String>,
    /// Re-read and re-diff when the bound file changes on disk.
    pub(super) watch: bool,
    /// Why a requested or watched reload could not be read, if it could not. The
    /// previous buffer is preserved, but it must not continue supporting a
    /// "fresh" or "identical" claim until a reload succeeds or the user takes
    /// local control by editing it.
    pub(super) disk_stale: Option<String>,
    /// The file as it was when its text was last read into this panel: how a
    /// buffer typed back to what was loaded, and a file rewritten under an
    /// edited panel, are both recognised without keeping a second copy of the
    /// text.
    pub(super) loaded: Option<SavedFileStamp>,
    /// The file was written to after this panel was edited, so following it
    /// is paused over something newer than the panel was opened from. Without
    /// this a paused panel still in step with its file and one that is not look
    /// the same.
    pub(super) changed_on_disk: bool,
    /// The followed file disappeared while this panel was edited, so Discard my
    /// edits cannot load a newer file and this buffer may be the last copy.
    pub(super) removed_on_disk: bool,
    /// The name of the file Git handed over for this side of a difftool pair,
    /// when its bytes are not text -- an image, say. The panel keeps its label
    /// so the window still names the file, and the pair is never rendered: the
    /// buffer is empty, and diffing an empty buffer would report a changed
    /// image as deleted, or as identical to its other half.
    pub(super) not_text: Option<String>,
    /// This panel is being assembled out of the others rather than compared with
    /// them. While it is, it is the baseline, so every diff on screen reads "my
    /// result against a candidate" and taking a difference writes here.
    pub(super) result: bool,
    /// Where this result was last written.
    ///
    /// Deliberately not `path`: binding it there would make the result a
    /// file-backed panel, which switches on *Reload from disk*, *Discard my
    /// edits* and *Follow changes on disk* in its menu -- three one-click ways to
    /// throw the merge away, in the menu you open to copy it out.
    pub(super) saved_to: Option<PathBuf>,
    /// The exact text written by the last successful save in this process.
    ///
    /// A path alone cannot tell whether another editor replaced the file after
    /// that save. Keeping the snapshot lets the next plain Save refuse to
    /// overwrite newer work; Save As remains the explicit path for choosing and
    /// confirming a replacement through the native file dialog.
    pub(super) saved_snapshot: Option<Arc<str>>,
    /// Cheap identity of the file created by the last canonical save. This is
    /// checked on repaint so an external replacement withdraws the saved/Git
    /// resolution state without re-reading a multi-megabyte result every frame.
    pub(super) saved_stamp: Option<SavedFileStamp>,
    /// The result holds work that is not on disk. Distinct from `edited`, which
    /// means "diverged from the file this panel was opened from" and is false for
    /// a result that has never been saved anywhere.
    pub(super) dirty: bool,
    /// Content generation used by render keys. Changing panel C must not make a
    /// cached comparison of A and B stale.
    revision: u64,
    /// Cached with language detection whenever the text changes. Panel headers
    /// are painted every frame, so they must not rescan a multi-megabyte buffer.
    pub(super) line_count: usize,
}

impl Panel {
    pub(super) fn empty() -> Self {
        Self {
            id: DocumentId::new(),
            text: String::new(),
            path: None,
            git_diff_label: None,
            git_diff_source: None,
            version_of: None,
            edited: false,
            pasted: Vec::new(),
            detected: None,
            language: None,
            watch: false,
            disk_stale: None,
            loaded: None,
            changed_on_disk: false,
            removed_on_disk: false,
            not_text: None,
            result: false,
            saved_to: None,
            saved_snapshot: None,
            saved_stamp: None,
            dirty: false,
            revision: 0,
            line_count: 0,
        }
    }

    pub(super) fn id(&self) -> DocumentId {
        self.id
    }

    pub(super) fn version(&self) -> (DocumentId, u64) {
        (self.id, self.revision)
    }

    pub(super) fn changed(&mut self) {
        self.revision += 1;
    }

    pub(super) fn editor_id(&self) -> egui::Id {
        egui::Id::new(("document-editor", self.id))
    }

    pub(super) fn language_id(&self) -> egui::Id {
        self.editor_id().with("language")
    }

    /// The worker must compare these bytes even if a bound file changes on disk.
    pub(super) fn snapshot(&self) -> Input {
        Input::new(self.text.as_bytes())
    }

    /// Start again with a text that came in one piece, the way a paste does.
    pub(super) fn replace(&mut self, text: String) {
        self.clear();
        self.text = text;
        self.came_by_paste();
        self.resniff();
    }

    /// One paste brought the whole text.
    pub(super) fn came_by_paste(&mut self) {
        self.pasted.push(TextStamp::of(&self.text));
    }

    /// The whole text was moved here out of one that was made in this window.
    pub(super) fn came_from_here(&mut self) {
        self.pasted.clear();
    }

    /// Whether this input holds text that was typed or edited in it. What was only
    /// pasted or opened can be had again where it came from.
    pub(super) fn made_here(&self) -> bool {
        if self.path.is_some() {
            self.edited
        } else {
            !self.text.is_empty() && !self.pasted.iter().any(|pasted| pasted.matches(&self.text))
        }
    }

    /// Take over the text an editor has made of this one, unless that is more
    /// than a panel may hold. The panel then keeps the text it had.
    pub(super) fn accept_edit(&mut self, text: String) -> Result<(), TooLarge> {
        if text.len() > MAX_PANEL_BYTES {
            return Err(TooLarge);
        }
        self.text = text;
        Ok(())
    }

    pub(super) fn resniff(&mut self) {
        self.detected = language::detect(&self.text);
        self.line_count = if self.text.is_empty() {
            0
        } else {
            self.text.lines().count().max(1)
        };
    }

    /// What this panel would tell delta about its own syntax, in order of how
    /// much we trust it. A path still speaks even once the buffer has been
    /// edited -- the bytes then travel as a pipe, so `--default-language` is
    /// what carries the file name across.
    ///
    /// `known` are the names delta lists, or none while it has not answered.
    pub(super) fn language_hint(&self, known: &[String]) -> Option<String> {
        if let Some(explicit) = self
            .language
            .as_ref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            return Some(explicit.to_string());
        }
        self.language_of_file(known).or_else(|| self.detected.map(String::from))
    }

    /// The language a file name stands for, by delta's own rule: the whole name
    /// if delta lists it, as it does `Makefile` and `Cargo.lock`, and else the
    /// extension. delta leaves files with a bare name of up to four bytes plain
    /// even if it lists the name, `make` for one.
    pub(super) fn language_of_file(&self, known: &[String]) -> Option<String> {
        [&self.version_of, &self.path, &self.saved_to].into_iter().flatten().find_map(|path| {
            let (name, extension) = (path.file_name()?.to_string_lossy(), path.extension());
            let looked_up = extension.is_some() || name.len() > 4;
            if looked_up && known.binary_search(&name.to_lowercase()).is_ok() {
                return Some(name.into_owned());
            }
            Some(extension?.to_string_lossy().into_owned())
        })
    }

    pub(super) fn has_file(&self) -> bool {
        self.path.is_some() || self.saved_to.is_some()
    }

    /// The input file bound to this panel, including a non-text Git difftool
    /// source so saving a result cannot overwrite it.
    pub(super) fn input_path(&self) -> Option<&Path> {
        self.path.as_deref().or(self.git_diff_source.as_deref())
    }

    /// Free to be filled by a paste or a dropped file.
    ///
    /// A result panel never is, however empty it looks: `--paste`, the global
    /// hotkey and drag-and-drop all fill the first empty slot, and the hotkey
    /// fires from other applications -- so an empty result would be claimed out
    /// of sight, which is the one thing that must not happen to it.
    pub(super) fn is_empty(&self) -> bool {
        self.text.is_empty() && self.path.is_none() && self.git_diff_label.is_none() && !self.result
    }

    pub(super) fn name(&self) -> String {
        if self.result {
            return self
                .saved_to
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Result".into());
        }
        match &self.path {
            Some(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            None if let Some(label) = &self.git_diff_label => label.clone(),
            None if self.text.is_empty() => "Empty".into(),
            None => "Pasted text".into(),
        }
    }

    pub(super) fn header_tooltip(&self, label: &str) -> String {
        self.path.as_ref().or(self.git_diff_source.as_ref()).map_or_else(
            || label.to_owned(),
            |path| path.display().to_string(),
        )
    }

    /// What to say about a file that could not be read again.
    pub(super) fn unreadable(&self) -> Option<String> {
        let reason = self.disk_stale.as_ref()?;
        let shown = if self.edited { "Your edits are still here." } else { "The last version that could be read is still shown." };
        Some(format!("{reason} {shown}"))
    }

    /// What the header says about this panel.
    pub(super) fn tags(&self, is_baseline: bool) -> impl Iterator<Item = Tag> {
        Tag::ALL.into_iter().filter(move |tag| match tag {
            Tag::Baseline => is_baseline,
            Tag::Edited => self.edited,
            Tag::Following => self.watch && !self.edited && self.disk_stale.is_none(),
            Tag::FollowPaused => self.watch && self.edited,
            Tag::ChangedOnDisk => self.watch && self.edited && self.changed_on_disk,
            Tag::RemovedOnDisk => self.watch && self.edited && self.removed_on_disk,
            Tag::ReloadFailed => self.disk_stale.is_some(),
            Tag::NotText => self.not_text.is_some(),
        })
    }

    /// The one-line subtitle under the name. Lines, not bytes: a diff is counted
    /// in lines, and `2097152 bytes` was never a sentence anyone read.
    pub(super) fn detail(&self) -> Option<String> {
        if self.text.is_empty() {
            return None;
        }
        let lines = self.line_count.max(1);
        Some(format!("{lines} line{}", if lines == 1 { "" } else { "s" }))
    }

    pub(super) fn bind(&mut self, path: PathBuf) -> Result<(), String> {
        // Reported rather than swallowed: `unwrap_or_default` here produced a
        // panel that looked empty but still handed delta the real file, so the
        // panel and the diff disagreed about what was being compared.
        // Snapshot the stamp *before* reading so a concurrent write looks
        // changed rather than already loaded.
        let stamp = saved_file_stamp(&path);
        let text = read_panel_text(&path)?;
        self.hold(path, text, stamp);
        Ok(())
    }

    /// Become the file at `path`, whose text has just been read.
    fn hold(&mut self, path: PathBuf, text: String, stamp: Option<SavedFileStamp>) {
        self.id = DocumentId::new();
        self.text = text;
        self.loaded = stamp;
        self.changed_on_disk = false;
        self.removed_on_disk = false;
        self.pasted.clear();
        self.path = Some(path);
        self.git_diff_label = None;
        self.git_diff_source = None;
        self.version_of = None;
        self.edited = false;
        self.disk_stale = None;
        self.not_text = None;
        self.language = None;
        self.resniff();
    }

    pub(super) fn bind_git_diff_input(&mut self, path: PathBuf, side: usize, other: &Path) -> Result<(), String> {
        if path == Path::new("/dev/null") {
            // Git uses this sentinel for a file that did not exist. Keep an empty
            // comparison input without binding a device to Reload or Follow.
            self.clear();
            self.git_diff_source = Some(path);
            let role = if side == 0 { "Absent before" } else { "Absent after" };
            self.git_diff_label = Some(other.file_name().map_or_else(
                || role.into(), |name| format!("{role} · {}", name.to_string_lossy()),
            ));
        } else {
            // Even --cached can pass a relative working-tree file if its bytes
            // match the index. Only the comparison direction is unambiguous.
            let role = if side == 0 { "Before" } else { "After" };
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let stamp = saved_file_stamp(&path);
            match read_panel_text(&path) {
                Ok(text) => self.hold(path, text, stamp),
                // Still Git's file and still changed, so it keeps its label. It
                // used to fall through as an error, which left two panels
                // reading "Empty" under the first-run text -- an image looked
                // like a glitch, or like a file with nothing in it.
                Err(ReadFailure::NotText(_)) => {
                    self.clear();
                    self.git_diff_source = Some(path);
                    self.not_text = Some(name.clone());
                }
                Err(other) => return Err(other.into()),
            }
            self.git_diff_label = Some(format!("{role} · {name}"));
        }
        Ok(())
    }

    /// Read the file again. An atomic save can replace the file without changing
    /// the text, so always update the stamp.
    pub(super) fn reload(&mut self) -> Reload {
        let Some(path) = self.path.clone() else {
            return Reload::Same;
        };
        let stamp = saved_file_stamp(&path);
        let text = match read_panel_text(&path) {
            Ok(text) => text,
            Err(reason) => {
                self.disk_stale = Some(reason.into());
                return Reload::Failed;
            }
        };
        // Compare also reloads unchanged files. Keep focus and the cursor in
        // that case, but never let undo restore a version we discarded.
        let replaced = self.edited || self.text != text;
        if replaced {
            self.id = self.id.read_again();
            self.text = text;
            self.resniff();
        }
        let refresh = replaced || self.disk_stale.is_some();
        self.loaded = stamp;
        self.changed_on_disk = false;
        self.removed_on_disk = false;
        self.edited = false;
        self.disk_stale = None;
        if refresh { Reload::Changed } else { Reload::Same }
    }

    /// The buffer was typed into: decide again whether it has left its file.
    ///
    /// Sniffing is bounded but not free, so it happens here, on edit, rather
    /// than every frame.
    pub(super) fn edited_by_hand(&mut self) {
        self.resniff();
        // Editing takes deliberate local control of the snapshot. It may differ
        // from disk, which `edited` and `follow paused` say; it is no longer
        // pretending a failed disk reload succeeded. And typed text is text,
        // whatever Git's file was.
        self.disk_stale = None;
        self.not_text = None;
        // Editing a file-backed panel detaches the buffer from the file.
        // Anything else means delta renders the file while the panel shows
        // something else. Undone all the way back, it is attached again: the
        // panel stayed "edited", and was listed as unsaved work on quitting,
        // with nothing in it that the file did not hold.
        let matching_stamp = self.matching_file_stamp();
        self.edited = self.path.is_some() && matching_stamp.is_none();
        if !self.edited {
            self.loaded = matching_stamp;
            self.changed_on_disk = false;
            self.removed_on_disk = false;
        }
    }

    /// Reattach an edited buffer only if it matches the current file. Check
    /// its current length before reading and its stamp again after the read.
    fn matching_file_stamp(&self) -> Option<SavedFileStamp> {
        let path = self.path.as_deref()?;
        let stamp = saved_file_stamp(path)?;
        (self.text.len() as u64 == stamp.len
            && read_panel_text(path).is_ok_and(|on_disk| on_disk == self.text)
            && saved_file_stamp(path) == Some(stamp)).then_some(stamp)
    }

    pub(super) fn record_save(&mut self, path: PathBuf) -> Arc<str> {
        self.saved_stamp = saved_file_stamp(&path);
        self.saved_to = Some(path);
        let snapshot: Arc<str> = Arc::from(self.text.as_str());
        self.saved_snapshot = Some(snapshot.clone());
        self.dirty = false;
        snapshot
    }

    fn saved_snapshot_at(&self, target: &Path) -> Option<&str> {
        if self.dirty || !same_entry(self.saved_to.as_deref()?, target) {
            return None;
        }
        self.saved_snapshot.as_deref()
    }

    pub(super) fn saved_at(&self, target: &Path) -> bool {
        self.saved_snapshot_at(target).is_some()
            && self.saved_stamp.is_some_and(|stamp| saved_file_stamp(target) == Some(stamp))
    }

    pub(super) fn saved_bytes_match(&self, target: &Path) -> bool {
        self.saved_snapshot_at(target).is_some_and(|snapshot| {
            matches_snapshot(target, snapshot.as_bytes()).unwrap_or(false)
        })
    }

    /// On close the cheap per-frame stamp is insufficient. Verify exact bytes
    /// and require a stable stamp across that read.
    pub(super) fn verify_last_save(&mut self) {
        let Some(target) = self.saved_to.as_deref() else { return };
        if !self.dirty {
            self.saved_stamp = saved_file_stamp(target).filter(|stamp| {
                self.saved_bytes_match(target) && saved_file_stamp(target).as_ref() == Some(stamp)
            });
        }
    }

    pub(super) fn clear(&mut self) {
        // Including `watch`: there is no longer a file to follow. Not the result
        // role, though -- an emptied result is the "start from nothing" case,
        // not a way out of building one.
        let result = self.result;
        *self = Self::empty();
        self.result = result;
    }
}
