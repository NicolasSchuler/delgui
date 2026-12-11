use std::collections::{BTreeSet, HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use delgui_core::ansi::{self, Line};
use delgui_core::config::{self, DeltaConfig};
use delgui_core::delta::{Appearance, Cancel, Delta, DeltaError, Input, Options, Whitespace};
use delgui_core::language;
use delgui_core::merge::{self, Hunk};
use delgui_core::watch::FileWatcher;
use egui::{Align, Color32, Frame, Key, Layout, Margin, RichText, Stroke, TextStyle, Vec2};

use crate::fonts::{self, Face, Family, Probe};
use crate::hotkey::Hotkey;
use crate::keys::{self, Action};
use crate::render::{self, Palette};
use crate::settings::{Context, MONO_PT, ResultPlacement, Settings, ThemeChoice, UI_PT};
use crate::theme::{Tokens, radius};
use crate::ui;

/// Beyond this, delta itself becomes the bottleneck: ~0.8 s at 2 MB and ~6.6 s
/// at 19 MB, producing roughly seven times the input in ANSI. We refuse rather
/// than hang, since a diff you wait ten seconds for is a diff you did by eye.
///
/// Decimal megabytes, because that is the unit the message reports in.
pub(crate) const MAX_PANEL_BYTES: usize = 4_000_000;

/// Above this, editing stops re-rendering by itself and waits to be asked.
/// delta takes well under a second per megabyte of a pair that barely differs
/// and seconds per megabyte of one that mostly does (research.md §20), and a
/// diff that recomputes while you type is worse than one you trigger.
pub(crate) const AUTO_RENDER_BYTES: usize = 1_000_000;

/// Delta re-runs on every width change, so resizing has to settle first.
pub(crate) const RESIZE_DEBOUNCE: Duration = Duration::from_millis(120);

/// Typing is a stream of changes, and each one would otherwise be a subprocess.
///
/// Long enough to wait for a pause between words, not between letters: a
/// render begun mid-word, on a pair that takes delta a second, is overtaken by
/// the next keystroke and thrown away, so starting it early buys nothing
/// (research.md §20).
pub(crate) const EDIT_DEBOUNCE: Duration = Duration::from_millis(300);

/// Below this pair size, typing waits only [`SMALL_PAIR_EDIT_DEBOUNCE`].
///
/// Two 25 KB panels with two thirds of their lines changed take 70 ms through
/// `git diff` and delta together, and half that when little differs, so the
/// wait is most of the latency and a render begun between letters is cheap to
/// throw away. Pasted snippets, which are most comparisons, live here.
pub(crate) const SMALL_PAIR_BYTES: usize = 50_000;
pub(crate) const SMALL_PAIR_EDIT_DEBOUNCE: Duration = Duration::from_millis(150);

/// How long typing must pause before a pair of this size is re-rendered.
pub(crate) fn edit_debounce(pair_bytes: usize) -> Duration {
    if pair_bytes < SMALL_PAIR_BYTES {
        SMALL_PAIR_EDIT_DEBOUNCE
    } else {
        EDIT_DEBOUNCE
    }
}

/// A render whose panels have changed is abandoned for the one that is wanted
/// -- but only once it has run this long.
///
/// Its result could only be discarded, so this is not about saving it. It
/// bounds how often a held key can restart delta: ⌘⏎ re-reads file-backed
/// panels and ⌘Z rewrites the result, so each would otherwise kill and respawn
/// a render as often as the key repeats -- the twenty-five processes a second
/// that single-flight was built to stop. A render quicker than this is never
/// interrupted, and waiting out the rest of a slower one costs at most this.
pub(crate) const ABANDON_AFTER: Duration = Duration::from_millis(250);

/// A save is rarely one filesystem event, and a file mid-write reads as
/// truncated, so watch events are coalesced before re-reading.
pub(crate) const WATCH_DEBOUNCE: Duration = Duration::from_millis(180);

/// How often a followed file's folder is checked for still being there.
///
/// The one thing following cannot hear about. Removing or renaming the folder
/// itself is reported, against the folder; removing or renaming one *above* it
/// is not reported at all -- measured on `FSEvents`, `rm -r` and `mv` of the
/// parent of a watched directory both deliver nothing to its watch within
/// three seconds. So `rm -rf build/` under a panel following
/// `build/out/report.txt` would leave it saying "following" for good. An
/// existence check on a handful of directories, and only while something is
/// followed; every other change still arrives as an event.
pub(crate) const WATCH_LIVENESS: Duration = Duration::from_secs(2);

/// Refresh Git's saved-result status even when no input wakes the window.
const MERGE_STATUS_REFRESH: Duration = Duration::from_secs(1);

/// delta is a two-way tool. More panels means more pairs against one reference,
/// and past a handful the columns are too narrow to read anyway.
pub(crate) const MAX_PANELS: usize = 6;

/// Takes to remember. These are snapshots of a buffer that may be megabytes, so
/// they are bounded twice; the Undo control goes quiet at the end of the history
/// rather than silently doing nothing.
/// How long a "Copied" or "Saved to …" confirmation stays up.
const FLASH: Duration = Duration::from_secs(4);

/// In a short Combine window, the source and result panels are both useful but
/// neither may consume the entire operation the screen exists for: inspecting
/// and taking a difference. These are outer panel sizes, including margins.
const MIN_DIFF_OUTER_HEIGHT: f32 = 128.0;
// Frame margins, one maximum-scale control row, its gap, and one complete
// monospace row. Below this the result's Save/Copy actions are reduced to a
// clipped sliver at the supported 720×480 / 20 pt combination.
const MIN_RESULT_OUTER_HEIGHT: f32 = 128.0;

/// What the toolbar says when it has had to switch gitconfig inheritance off.
/// A constant because switching it back on takes exactly this notice down.
const VIEW_OVERRIDES_GITCONFIG: &str =
    "The view controls now override your gitconfig; config inheritance was turned off.";

/// Why `+ Panel` and `Combine…` are disabled at [`MAX_PANELS`]. One string, so
/// the two controls that need a free slot give the same reason for lacking one.
const PANELS_FULL: &str = "All six panels are in use";

pub(crate) const UNDO_DEPTH: usize = 100;
pub(crate) const UNDO_BYTES: usize = 64_000_000;

/// Where `git mergetool` expects the merge to be written, and whether it was.
///
/// Git decides from the exit status whether to stage the file it handed over
/// (`mergetool.<tool>.trustExitCode`), so the answer has to outlive the window
/// -- hence the shared flag rather than a return value.
pub struct MergeTool {
    pub merged: PathBuf,
    pub resolved: Arc<AtomicBool>,
}

/// The exit status a session has to end with for Git, or `None` where the
/// process may end the way it was going to.
///
/// `resolved` is whether Git's file holds the merge, and `None` outside a
/// `--mergetool` session. Both ways out ask this one function -- `main` once
/// `eframe::run_native` returns, and [`App`]'s `on_exit` for a macOS quit after
/// which it never does -- so the two cannot tell Git different things.
pub fn mergetool_exit_status(resolved: Option<bool>) -> Option<i32> {
    // Git stages the file only on a zero exit, and only with `trustExitCode`.
    (resolved == Some(false)).then_some(1)
}

/// The bytes Git's output path held when this merge window opened. A first Save
/// must not replace a newer edit made by another program while the merge was
/// being assembled.
enum MergeTargetAtLaunch {
    Missing,
    Contents(Vec<u8>),
    Unreadable(String),
}

impl MergeTargetAtLaunch {
    fn read(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(bytes) => Self::Contents(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::Missing,
            Err(error) => Self::Unreadable(error.to_string()),
        }
    }

    fn still_matches(&self, path: &Path) -> Result<bool, String> {
        match (self, std::fs::read(path)) {
            (Self::Missing, Err(error)) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
            (Self::Contents(expected), Ok(current)) => Ok(*expected == current),
            (Self::Unreadable(error), _) => Err(error.clone()),
            (_, Err(error)) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(false),
        }
    }
}

/// What the command line asked for, as distinct from what is remembered.
///
/// One value rather than six parameters because it keeps growing: every launch
/// path the app gains -- a paste, a hotkey, git handing over a conflict -- adds
/// to it, and they are all the same question.
#[derive(Default)]
pub struct Launch {
    pub preload: Option<String>,
    /// `--paste` was given and the clipboard held no text. Said in the window,
    /// because otherwise the only sign is a file sitting in panel A where the
    /// paste was expected.
    pub paste_skipped: bool,
    /// What loading the preferences had to repair, a sentence each.
    pub notices: Vec<String>,
    /// The preferences file, for keeping what another window saved to it while
    /// this one was open. `None` leaves every save as this window's own view,
    /// which is what a test wants: it must not read the real profile.
    pub settings_file: Option<PathBuf>,
    /// Baseline from disk before startup repairs, so the first save keeps them.
    pub settings_before_repairs: Option<Settings>,
    pub files: Vec<PathBuf>,
    pub watch: bool,
    pub combine: bool,
    pub mergetool: Option<MergeTool>,
    pub hotkey: Option<Result<Hotkey, String>>,
}

pub struct Panel {
    pub text: String,
    pub path: Option<PathBuf>,
    /// Git supplies the comparison direction, but does not identify a blob as the index or a revision.
    git_diff_label: Option<String>,
    /// Git's source when there is no editable file binding, including its
    /// `/dev/null` sentinel for an absent input.
    git_diff_source: Option<PathBuf>,
    /// The buffer has drifted from the file it came from.
    ///
    /// This is the difference between handing delta a path and handing it the
    /// bytes on screen. Without it, typing into a panel opened from a file is
    /// silently discarded: delta re-reads the file and renders what is on disk,
    /// while the panel shows something else entirely.
    pub edited: bool,
    /// Syntax sniffed from the panel's own content, recomputed only on edit.
    /// `None` means "this looks like prose", which is a perfectly good answer.
    pub detected: Option<&'static str>,
    /// What the user said the syntax is, overriding both of the above.
    pub language: Option<String>,
    /// Re-read and re-diff when the bound file changes on disk.
    pub watch: bool,
    /// A requested or watched reload could not be read. The previous buffer is
    /// preserved, but it must not continue supporting a "fresh" or
    /// "identical" claim until a reload succeeds or the user takes local
    /// control by editing it.
    disk_stale: bool,
    /// The file as it was when its text was last read into this panel: how a
    /// buffer typed back to what was loaded, and a file rewritten under an
    /// edited panel, are both recognised without keeping a second copy of the
    /// text.
    loaded: Option<SavedFileStamp>,
    /// The file was written to after this panel was edited, so following it
    /// is paused over something newer than the panel was opened from. Without
    /// this a paused panel still in step with its file and one that is not look
    /// the same.
    changed_on_disk: bool,
    /// The name of the file Git handed over for this side of a difftool pair,
    /// when its bytes are not text -- an image, say. The panel keeps its label
    /// so the window still names the file, and the pair is never rendered: the
    /// buffer is empty, and diffing an empty buffer would report a changed
    /// image as deleted, or as identical to its other half.
    not_text: Option<String>,
    /// This panel is being assembled out of the others rather than compared with
    /// them. While it is, it is the baseline, so every diff on screen reads "my
    /// result against a candidate" and taking a difference writes here.
    pub result: bool,
    /// Where this result was last written.
    ///
    /// Deliberately not `path`: binding it there would make the result a
    /// file-backed panel, which switches on *Reload from disk*, *Discard my
    /// edits* and *Follow changes on disk* in its menu -- three one-click ways to
    /// throw the merge away, in the menu you open to copy it out.
    pub saved_to: Option<PathBuf>,
    /// The exact text written by the last successful save in this process.
    ///
    /// A path alone cannot tell whether another editor replaced the file after
    /// that save. Keeping the snapshot lets the next plain Save refuse to
    /// overwrite newer work; Save As remains the explicit path for choosing and
    /// confirming a replacement through the native file dialog.
    saved_snapshot: Option<String>,
    /// Cheap identity of the file created by the last canonical save. This is
    /// checked on repaint so an external replacement withdraws the saved/Git
    /// resolution state without re-reading a multi-megabyte result every frame.
    saved_stamp: Option<SavedFileStamp>,
    /// The result holds work that is not on disk. Distinct from `edited`, which
    /// means "diverged from the file this panel was opened from" and is false for
    /// a result that has never been saved anywhere.
    pub dirty: bool,
    /// Content generation used by render keys. Changing panel C must not make a
    /// cached comparison of A and B stale.
    revision: u64,
    /// Cached with language detection whenever the text changes. Panel headers
    /// are painted every frame, so they must not rescan a multi-megabyte buffer.
    line_count: usize,
}

impl Panel {
    fn empty() -> Self {
        Self {
            text: String::new(),
            path: None,
            git_diff_label: None,
            git_diff_source: None,
            edited: false,
            detected: None,
            language: None,
            watch: false,
            disk_stale: false,
            loaded: None,
            changed_on_disk: false,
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

    /// What to hand delta for this side.
    ///
    /// Core callers may hand an untouched file over as a path. The GUI forces a
    /// buffer snapshot so a later disk write cannot disagree with its cache key,
    /// and carries the extension separately as `--default-language`.
    fn to_input(&self, force_buffer: bool) -> Input {
        match &self.path {
            Some(p) if !self.edited && !force_buffer => Input::Path(p.clone()),
            _ => Input::Buffer(self.text.as_bytes().to_vec()),
        }
    }

    fn resniff(&mut self) {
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
    /// what carries the extension across.
    fn language_hint(&self) -> Option<String> {
        if let Some(explicit) = self
            .language
            .as_ref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            return Some(explicit.to_string());
        }
        for path in [self.path.as_ref(), self.saved_to.as_ref()]
            .into_iter()
            .flatten()
        {
            if let Some(ext) = path.extension() {
                return Some(ext.to_string_lossy().into_owned());
            }
        }
        self.detected.map(String::from)
    }

    /// Free to be filled by a paste or a dropped file.
    ///
    /// A result panel never is, however empty it looks: `--paste`, the global
    /// hotkey and drag-and-drop all fill the first empty slot, and the hotkey
    /// fires from other applications -- so an empty result would be claimed out
    /// of sight, which is the one thing that must not happen to it.
    fn is_empty(&self) -> bool {
        self.text.is_empty() && self.path.is_none() && self.git_diff_label.is_none() && !self.result
    }

    fn name(&self) -> String {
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

    fn header_tooltip(&self, label: &str) -> String {
        self.path.as_ref().or(self.git_diff_source.as_ref()).map_or_else(
            || label.to_owned(),
            |path| path.display().to_string(),
        )
    }

    /// The one-line subtitle under the name. Lines, not bytes: a diff is counted
    /// in lines, and `2097152 bytes` was never a sentence anyone read.
    fn detail(&self) -> Option<String> {
        if self.text.is_empty() {
            return None;
        }
        let lines = self.line_count.max(1);
        Some(format!("{lines} line{}", if lines == 1 { "" } else { "s" }))
    }

    fn bind(&mut self, path: PathBuf) -> Result<(), String> {
        // Reported rather than swallowed: `unwrap_or_default` here produced a
        // panel that looked empty but still handed delta the real file, so the
        // panel and the diff disagreed about what was being compared.
        let text = read_panel_text(&path)?;
        self.hold(path, text);
        Ok(())
    }

    /// Become the file at `path`, whose text has just been read.
    fn hold(&mut self, path: PathBuf, text: String) {
        self.text = text;
        self.loaded = saved_file_stamp(&path);
        self.changed_on_disk = false;
        self.path = Some(path);
        self.git_diff_label = None;
        self.git_diff_source = None;
        self.edited = false;
        self.disk_stale = false;
        self.not_text = None;
        self.language = None;
        self.resniff();
    }

    fn bind_git_diff_input(&mut self, path: PathBuf, side: usize, other: &Path) -> Result<(), String> {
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
            match read_panel_text(&path) {
                Ok(text) => self.hold(path, text),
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

    fn reload(&mut self) -> Result<(), String> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let text = read_panel_text(&path)?;
        self.text = text;
        self.loaded = saved_file_stamp(&path);
        self.changed_on_disk = false;
        self.edited = false;
        self.disk_stale = false;
        self.resniff();
        Ok(())
    }

    /// The buffer was typed into: decide again whether it has left its file.
    ///
    /// Sniffing is bounded but not free, so it happens here, on edit, rather
    /// than every frame.
    fn edited_by_hand(&mut self) {
        self.resniff();
        // Editing takes deliberate local control of the snapshot. It may differ
        // from disk, which `edited` and `follow paused` say; it is no longer
        // pretending a failed disk reload succeeded. And typed text is text,
        // whatever Git's file was.
        self.disk_stale = false;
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

    fn clear(&mut self) {
        // Including `watch`: there is no longer a file to follow. Not the result
        // role, though -- an emptied result is the "start from nothing" case,
        // not a way out of building one.
        let result = self.result;
        *self = Self::empty();
        self.result = result;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SavedFileStamp {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

fn saved_file_stamp(path: &Path) -> Option<SavedFileStamp> {
    let metadata = path.metadata().ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        Some(SavedFileStamp {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            dev: metadata.dev(),
            ino: metadata.ino(),
        })
    }
    #[cfg(not(unix))]
    {
        Some(SavedFileStamp {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

/// Why a file did not become a panel's text, as the sentence to show.
///
/// Two cases because one of them is not a failure of the path: a file that is
/// there and is not text is still a file Git can report as changed, and
/// `Panel::bind_git_diff_input` keeps its place in the comparison.
#[derive(Debug)]
enum ReadFailure {
    /// The bytes were read and are not UTF-8.
    NotText(String),
    /// Anything else: no such file, a folder, no permission, too large.
    Other(String),
}

impl From<ReadFailure> for String {
    fn from(failure: ReadFailure) -> Self {
        match failure {
            ReadFailure::NotText(message) | ReadFailure::Other(message) => message,
        }
    }
}

/// Read at most one byte beyond the supported panel size. Checking only after
/// `read_to_string` lets a multi-gigabyte file freeze or exhaust the GUI before
/// the friendly size error can ever be shown.
fn read_panel_text(path: &Path) -> Result<String, ReadFailure> {
    let meta = std::fs::metadata(path).map_err(|e| panel_read_error(path, &e))?;
    if meta.file_type().is_dir() {
        return Err(ReadFailure::Other(format!(
            "{} is a folder. delgui compares one pair of files at a time.",
            path.display()
        )));
    }
    if !meta.file_type().is_file() {
        return Err(ReadFailure::Other(format!(
            "Could not read {} as text: it is not a regular file.",
            path.display()
        )));
    }
    if meta.len() > MAX_PANEL_BYTES as u64 {
        return Err(panel_too_large(path, meta.len() as usize));
    }
    let mut file = File::open(path).map_err(|e| panel_read_error(path, &e))?;
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take((MAX_PANEL_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| panel_read_error(path, &e))?;
    if bytes.len() > MAX_PANEL_BYTES {
        return Err(panel_too_large(path, bytes.len()));
    }
    String::from_utf8(bytes).map_err(|e| {
        ReadFailure::NotText(format!(
            "Could not read {} as text: {e}. delgui compares text.",
            path.display()
        ))
    })
}

/// The operating system's reason, and nothing about text: a path that does not
/// exist used to be reported as "could not read as text … delgui compares
/// text", which is beside the point when the cause is the path.
fn panel_read_error(path: &Path, error: &std::io::Error) -> ReadFailure {
    ReadFailure::Other(format!("Could not read {}: {error}.", path.display()))
}

fn panel_too_large(path: &Path, bytes: usize) -> ReadFailure {
    ReadFailure::Other(format!(
        "Could not read {}: it is {:.1} MB. delgui stops at {} MB so the GUI stays responsive.",
        path.display(),
        bytes as f64 / 1e6,
        MAX_PANEL_BYTES / 1_000_000
    ))
}

/// `path`'s file name with `tag` in front of its extension: `notes.txt` and
/// `copy` give `notes.copy.txt`. A name for a file derived from another, which
/// must never be the other's own name.
fn tagged_file_name(path: &Path, tag: &str) -> String {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "result".into());
    match path.extension() {
        Some(ext) => format!("{stem}.{tag}.{}", ext.to_string_lossy()),
        None => format!("{stem}.{tag}"),
    }
}

/// What a launch says about the files it had no panel for.
///
/// Named, because at launch there is no other trace of them; capped, because
/// `delgui *` in a large directory would otherwise fill the window with the
/// notice.
fn not_loaded_notice(skipped: &[PathBuf]) -> String {
    const NAMED: usize = 4;
    let mut names = skipped
        .iter()
        .take(NAMED)
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    if skipped.len() > NAMED {
        names.push_str(&format!(" and {} more", skipped.len() - NAMED));
    }
    format!("Only {MAX_PANELS} panels can be opened. Not loaded: {names}.")
}

/// What stands beside the "n of m" counter when the blocks it counts hold more
/// changes than there are blocks.
fn joined_changes_note(changes: usize, blocks: usize) -> String {
    format!("{changes} changes in {blocks} block{}", if blocks == 1 { "" } else { "s" })
}

/// What a launch says about saved delta features the gitconfig no longer
/// defines. Named, because with several presets "a saved feature" does not say
/// which one went.
fn features_gone_notice(gone: &[&String]) -> Option<String> {
    let names = gone.iter().map(|name| format!("“{name}”")).collect::<Vec<_>>().join(", ");
    match gone.len() {
        0 => None,
        1 => Some(format!(
            "The saved delta feature {names} is no longer defined by your gitconfig, so it was disabled."
        )),
        _ => Some(format!(
            "The saved delta features {names} are no longer defined by your gitconfig, so they were disabled."
        )),
    }
}

/// What a drop says when it holds more files than there are panels after the
/// one it landed on.
fn drop_too_large_notice(files: usize, slots: usize) -> String {
    format!(
        "This drop has {files} files but only {slots} available panel slot{}. Nothing was loaded; drop fewer files or start at an earlier panel.",
        if slots == 1 { "" } else { "s" },
    )
}

fn paths_refer_to_same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if let (Ok(a), Ok(b)) = (a.canonicalize(), b.canonicalize())
        && a == b
    {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if let (Ok(a), Ok(b)) = (a.metadata(), b.metadata()) {
            return a.dev() == b.dev() && a.ino() == b.ino();
        }
    }
    false
}

/// A notify backend error can name the watched file, its sibling, or the
/// directory that is actually registered. An error with no paths is global.
fn watch_error_affects(path: &Path, affected: &[PathBuf]) -> bool {
    if affected.is_empty() {
        return true;
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    affected.iter().any(|affected| {
        paths_refer_to_same_file(path, affected)
            || paths_refer_to_same_file(parent, affected)
            || affected
                .parent()
                .filter(|affected_parent| !affected_parent.as_os_str().is_empty())
                .is_some_and(|affected_parent| {
                    paths_refer_to_same_file(parent, affected_parent)
                })
    })
}

static SAVE_NONCE: AtomicU64 = AtomicU64::new(0);

/// Replace `path` only after all bytes have reached a sibling file. A failed
/// write therefore leaves the previous saved result intact.
fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("result");
    let mut last_collision = None;
    for _ in 0..32 {
        let nonce = SAVE_NONCE.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".{name}.delgui-{}-{nonce}", std::process::id()));
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                last_collision = Some(e);
                continue;
            }
            Err(e) => return Err(e),
        };
        let result = (|| {
            if let Ok(meta) = path.metadata() {
                file.set_permissions(meta.permissions())?;
            }
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temp, path)?;
            // Best effort: not every platform lets a directory be opened, but
            // where it does this also makes the rename durable across power loss.
            if let Ok(dir) = File::open(parent) {
                let _ = dir.sync_all();
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        return result;
    }
    Err(last_collision.unwrap_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "could not reserve a save file",
        )
    }))
}

/// Panels are labelled by position, so the labels stay stable as a set rather
/// than travelling with a panel when one is removed.
fn title(i: usize) -> char {
    (b'A' + i as u8) as char
}

/// Identifies a rendered diff cheaply enough to rebuild every frame.
///
/// It deliberately holds a revision counter rather than the panel text: this is
/// constructed on each repaint to decide whether anything needs re-rendering,
/// and copying multi-megabyte buffers sixty times a second to answer "did
/// anything change?" would cost more than the rendering it guards.
#[derive(Default, PartialEq, Clone, Debug)]
struct RenderKey {
    /// Rendering/configuration generation shared by every pair.
    revision: u64,
    reference: usize,
    shown: usize,
    reference_revision: u64,
    shown_revision: u64,
    /// Find searches the last rendered context while a replacement is in flight.
    context: Context,
    args: Vec<String>,
}

struct Cached {
    key: RenderKey,
    /// The same Git patch handed to delta. Copy needs its unwrapped signed lines,
    /// which a side-by-side rendering communicates with colour and position.
    patch: Box<[u8]>,
    /// Shared with the prepared layout, which reads the text out of these
    /// rather than keeping a copy of its own.
    lines: Arc<[Line]>,
    /// Each difference and the rows delta drew for it, for a render made in
    /// merge mode where the two lined up. Empty otherwise, and empty is what
    /// makes the take controls absent rather than wrong.
    hunks: Vec<(Hunk, Range<usize>)>,
    /// Why a diff that should have carried take controls does not.
    problem: Option<String>,
    /// What delta said on stderr while rendering this successfully.
    warnings: Vec<String>,
    /// How many separate changes the patch holds, which is more than
    /// `hunks.len()` whenever context joins two of them into one hunk -- and at
    /// whole-file context that is all of them.
    changes: usize,
    /// The column count delta laid this out against. The window's current width
    /// is not the same thing while a re-render is in flight, and padding the
    /// `ESC[K` fill to the wrong one is visible as a ragged right edge.
    columns: usize,
}

#[derive(Clone, PartialEq)]
struct LayoutStyleKey {
    font: egui::FontId,
    ansi16: [Color32; 16],
    foreground: Color32,
    background: Color32,
    line_height: f32,
    pixels_per_point: f32,
    /// How tall each take control is, while merge mode cuts the diff at its
    /// hunks; `None` for a diff drawn as one block.
    control_height: Option<f32>,
}

struct PreparedDiff {
    render_key: RenderKey,
    style: LayoutStyleKey,
    layout: render::PreparedLayout,
}

/// What a panel's ⋯ menu asked for, applied once its borrows are over. A menu
/// closes on the first click, so at most one of these can be pending.
#[derive(Clone, Copy)]
enum PanelRequest {
    Open,
    Remove,
}

/// What the result band's header asked for, applied once its borrows are over.
#[derive(Default)]
struct BandActions {
    /// `Some(true)` asks for a dialog; `Some(false)` overwrites where it was.
    save: Option<bool>,
    copy: bool,
    placement: Option<ResultPlacement>,
    seed: Option<Option<usize>>,
    stop: bool,
    remove: bool,
}

struct ResultIdentityView {
    name: Option<String>,
    state: String,
    state_is_success: bool,
    destination: Option<String>,
    detail: Option<String>,
    flash: Option<String>,
}

#[derive(Clone)]
struct ResultUndo {
    generation: u64,
    before: String,
    after: String,
}

enum DestructiveAction {
    LoadFiles(Vec<(usize, PathBuf)>),
    Reload(usize),
    Clear(usize),
    Remove(usize),
    Reseed(Option<usize>),
}

enum Job {
    Done(usize, Cached, Duration),
    Failed(RenderKey, String, Duration),
}

/// One render, and -- in merge mode -- the hunks that go with it.
///
/// Merge mode runs the diff itself rather than letting delta run it internally:
/// the bytes `Delta::diff` returns are both what gets parsed for structure and
/// what gets piped back in to be drawn, so the take controls cannot end up
/// describing a comparison other than the one on screen. Reading `@@` back out
/// of the rendering was the first design and it cannot be made safe -- delta
/// rejects `--hunk-header-style` twice, and a line of file content is
/// indistinguishable from a header once a gitconfig has emptied the line-number
/// columns.
///
/// `cancel` is how `schedule` abandons a render whose panels have changed under
/// it: either child is killed, and the parse of a rendering nobody will look at
/// is skipped.
fn render_job(
    delta: &Delta,
    left: &Input,
    right: &Input,
    opts: &Options,
    key: RenderKey,
    merging: bool,
    cancel: &Cancel,
) -> Result<Cached, DeltaError> {
    // One path for every render. delta's two-file mode shells out to
    // `git diff --no-index` itself, so running that step here costs a process
    // spawn rather than a second diff, and `patch_path_matches_two_file_mode`
    // pins the two as byte-identical. What it buys is that the app knows the
    // diff it is showing: the context width, the hunk ranges, and anything else
    // decided before delta sees a patch never reaches delta's argv, so it cannot
    // be recovered from the rendering afterwards.
    let patch = delta.diff_cancellable(left, right, opts, cancel)?;
    // The reporting form, because delta can succeed while ignoring part of
    // what it was told -- an unknown `syntax-theme`, for one -- and only its
    // stderr says so.
    let delgui_core::delta::Rendering { output, warnings } =
        delta.render_patch_reporting(&patch, opts, cancel)?;
    // Up to seven times the input in ANSI, so parsing it is not free either.
    if cancel.is_cancelled() {
        return Err(DeltaError::Cancelled);
    }
    let rendered = ansi::parse(&output);
    // The column count delta laid this out against, read from the arguments it
    // was given rather than passed alongside them.
    let columns = usize::from(opts.width);
    let hunks = merge::parse(&patch);
    let changes = merge::change_count(&patch);
    // Every render is marked, so every render knows where its differences are --
    // which is all Previous/Next change needs. The marker rows come back out
    // here; `keep` decides whether the one delta drew stays as the header.
    let keep = !merging && opts.hunk_headers;
    let (lines, located) = merge::prepare_rows(ansi::body(&rendered), hunks.len(), keep);
    let lines = Arc::<[Line]>::from(lines);
    if !merging {
        return Ok(Cached {
            key,
            patch: patch.into_boxed_slice(),
            lines,
            columns,
            // Without spans there is nothing to navigate, which is a quieter
            // failure than merge mode's: no controls appear and the diff is
            // unaffected, so it is not worth a banner.
            hunks: located
                .map(|spans| hunks.into_iter().zip(spans).collect())
                .unwrap_or_default(),
            problem: None,
            warnings,
            changes,
        });
    }
    // Both sides are buffers in merge mode, so these are exactly the strings a
    // take will splice -- not a file that may have moved on since git read it.
    let texts = left
        .as_bytes()
        .zip(right.as_bytes())
        .and_then(|(a, b)| Some((std::str::from_utf8(a).ok()?, std::str::from_utf8(b).ok()?)));
    let (hunks, problem) = match (located, texts) {
        (Some(spans), Some((base, cand))) if merge::verify(base, cand, &hunks) => {
            (hunks.into_iter().zip(spans).collect(), None)
        }
        (None, _) => (
            Vec::new(),
            Some(
                "delgui cannot tell which rows each difference covers here, so it is not \
                 offering to take them. The diff itself is unaffected."
                    .to_string(),
            ),
        ),
        _ => (
            Vec::new(),
            Some(
                "The diff does not account for everything these panels differ by, so \
                 delgui is not offering to take from it. The diff itself is unaffected."
                    .to_string(),
            ),
        ),
    };
    Ok(Cached {
        key,
        patch: patch.into_boxed_slice(),
        lines,
        columns,
        hunks,
        problem,
        warnings,
        changes,
    })
}

/// What the banner says when a render fails.
///
/// A timeout is the one failure the user can do something about from inside
/// the app, so it says what. delta's time follows the patch, and context is
/// most of a patch that differs sparsely: "Changes only" took two 4 MB panels
/// with 5% of lines changed from 3.2 s at whole-file context to 0.4 s, and a
/// pair with two thirds changed from 4.2 s to 2.7 s (research.md §20).
fn describe_render_failure(error: &DeltaError) -> String {
    match error {
        DeltaError::TimedOut { .. } => format!(
            "{error}. delta's time grows with how much it has to draw: choose {} in \
             Settings to leave out the unchanged lines, or compare smaller inputs.",
            Context::Tight.label()
        ),
        _ => error.to_string(),
    }
}

/// The options a set of saved preferences asks for, before anything a single
/// render decides.
///
/// `App::new` seeds the toolbar's live state from this, and `docs::reference`
/// prints the pipeline it leads to. The reference used to start from
/// `Options::default()` instead -- core's default, with side-by-side off and
/// hunk headers on -- and so documented a pipeline the app never ran.
pub(crate) fn preferred_options(settings: &Settings) -> Options {
    Options {
        side_by_side: settings.side_by_side,
        line_numbers: settings.line_numbers,
        wrap: settings.wrap,
        hunk_headers: settings.hunk_headers,
        whitespace: settings.whitespace,
        granularity: settings.granularity,
        ignore_blank_lines: settings.ignore_blank_lines,
        ignore_cr_at_eol: settings.ignore_cr_at_eol,
        syntax_theme: settings.syntax_theme.clone(),
        inherit_gitconfig: settings.inherit_gitconfig,
        ..Options::default()
    }
}

/// The context width a render uses: the Show setting, or none while merging.
///
/// Zero while merging, because at git's default of three a thirteen-line file
/// with four independent changes is one hunk -- a single take for the whole
/// file, which is no way to pick anything.
fn render_context(chosen: Context, merging: bool) -> Context {
    if merging { Context::Tight } else { chosen }
}

/// What one render passes: `opts` as the toolbar has it, plus the settings that
/// live outside it and everything building a result forces.
///
/// Forced here rather than on `opts`, which `App::save` persists verbatim:
/// building a result once would otherwise rewrite the user's own toolbar
/// defaults for good. What only a running window knows -- the column count,
/// the language hint, the ticked presets -- is the caller's to fill in.
pub(crate) fn render_options(opts: &Options, settings: &Settings, merging: bool) -> Options {
    Options {
        // Always: the app locates every difference it draws, merging or
        // not, and `--hunk-label` is what makes that possible.
        marked_hunks: true,
        // Merge mode draws its own control row where the header was, and
        // delta's header decoration would land inside the hunk.
        hunk_headers: !merging && opts.hunk_headers,
        // Only merge mode: a take is a pair of line ranges, so it owns the
        // structure it splices from. A plain render leaves git's own
        // heuristics alone, because delta's two-file mode would have.
        pin_hunk_structure: merging,
        context: render_context(settings.context, merging).lines(),
        // Ignoring differences is a way of reading a diff, and merge mode is
        // not reading: a take splices a hunk's lines wholesale, and
        // `merge::verify` requires everything between the hunks to be
        // identical on both sides -- which is exactly what an ignore makes
        // false.
        whitespace: if merging { Whitespace::Exact } else { opts.whitespace },
        ignore_blank_lines: !merging && opts.ignore_blank_lines,
        ignore_cr_at_eol: !merging && opts.ignore_cr_at_eol,
        ignore_matching: (!merging)
            .then(|| settings.ignore_matching.trim())
            .filter(|pattern| !pattern.is_empty())
            .map(str::to_owned),
        ..opts.clone()
    }
}

/// Exits with a stashed status when `App` is dropped on the macOS `terminate:`
/// path that never returns from `eframe::run_native`.
///
/// Kept as a dedicated field rather than `impl Drop for App` so `App` stays
/// partially movable while still running its drop after `WgpuWinitRunning`
/// drops `integration` (`FileStorage::drop`, which joins the background
/// `window.ron` save thread) and after `painter.destroy()`.
#[derive(Default)]
struct ExitOnDrop(Option<i32>);

impl Drop for ExitOnDrop {
    fn drop(&mut self) {
        if let Some(status) = self.0 {
            std::process::exit(status);
        }
    }
}

pub struct App {
    delta: Delta,
    panels: Vec<Panel>,
    /// Panel every other panel is compared against.
    reference: usize,
    /// Panel whose diff against the reference is on screen. Never the reference.
    shown: usize,
    focused: usize,

    opts: Options,
    settings: Settings,
    /// What is currently installed in egui, so fonts are rebuilt on a change and
    /// not on every frame -- `set_fonts` compares the whole file byte by byte
    /// and then throws away the glyph atlas.
    installed: (Option<Face>, Option<Face>, Option<Face>, f32, f32),
    catalog: Vec<Family>,
    catalog_rx: Option<Receiver<Vec<Family>>>,
    catalog_started: bool,
    probe: Option<Probe>,
    /// The pass in which the font definitions were last replaced, until the
    /// pass after it has dropped what the old faces shaped and measured.
    fonts_replaced: Option<u64>,

    themes: Vec<(String, bool)>,
    /// What `delta --list-languages` accepts, once something has asked.
    known_languages: Option<Vec<String>>,
    gitconfig: DeltaConfig,
    features: BTreeSet<String>,
    /// The presets that were ticked when gitconfig inheritance was last
    /// switched off in this session, to be ticked again when it comes back.
    features_set_aside: Option<BTreeSet<String>>,
    show_settings: bool,
    show_help: bool,

    cache: HashMap<usize, Cached>,
    /// One slot, not a map keyed by panel: only `shown` is ever drawn, so every
    /// other entry was an unreachable galley kept alive -- and a stale entry
    /// also kept the find bar and *Copy diff* serving a comparison the cache no
    /// longer held, which is how *Copy diff* could put the previous pair's diff
    /// on the clipboard after a panel was removed.
    prepared: Option<PreparedDiff>,
    /// Matches belong to the prepared layout and current query, not to a frame.
    find_matches: Option<(String, Vec<usize>)>,
    /// The render currently running, if any. A single bool could not say *what*
    /// was running, so results arrived out of order and a failure could not be
    /// attributed -- which turned one failed render into an unbounded respawn
    /// loop, thousands of subprocesses a second.
    in_flight: Option<RenderKey>,
    /// How to abandon that render, and when it started. Set and cleared with
    /// `in_flight` by `schedule` and `poll`; a render without one is waited for.
    in_flight_cancel: Option<(Cancel, Instant)>,
    /// The last render that failed, so we do not immediately try it again.
    failed: Option<RenderKey>,
    error: Option<String>,
    startup_error: Option<String>,
    notice: Option<String>,
    /// Every warning delta has printed during a successful render this session
    /// that has already been shown, so each is shown once.
    reported_warnings: BTreeSet<String>,

    columns: usize,
    pending_resize: Option<Instant>,
    pending_edit: Option<Instant>,
    pending_reload: Option<Instant>,
    /// When the folders of followed files were last checked for existing.
    folders_checked: Instant,
    watcher: Option<FileWatcher>,
    hotkey: Option<Result<Hotkey, String>>,
    /// Native shortcut payloads held until the focused editor has applied the
    /// frame's ordinary typing and pastes.
    pending_panel_pastes: Vec<String>,
    /// Rects of the panels, recorded during layout so a dropped file can be
    /// routed to whichever one it landed on.
    panel_rects: Vec<egui::Rect>,
    /// True once the user has asked for a diff at least once. Until then the
    /// app shows guidance instead of running delta over two empty buffers.
    compared: bool,
    /// Bumped when rendering configuration or panel topology changes. Individual
    /// content changes use `Panel::revision`, so an unrelated panel does not
    /// invalidate the pair on screen.
    revision: u64,
    /// A render was asked for outright -- by ⌘Enter, or by taking a difference --
    /// rather than following from a keystroke. `tick` will not schedule one for a
    /// pair over `AUTO_RENDER_BYTES` and `schedule` drops it while another is in
    /// flight, so without this a take on a large pair would leave the diff stale
    /// and every control on it dead until the user pressed ⌘Enter.
    requested: bool,
    /// Result identity survives leaving take mode. This flag only controls
    /// whether the result is currently the writable baseline with take controls.
    building_result: bool,
    result_generation: u64,
    /// Compare with the seed only when text changes, never on every repaint.
    result_seed: Option<String>,
    result_matches_seed: bool,
    /// A save of the untouched Git seed needs an explicit decision first.
    seed_save: Option<(PathBuf, bool)>,
    quit_after_seed_save: bool,
    undo: VecDeque<ResultUndo>,
    redo: Vec<ResultUndo>,
    undo_bytes: usize,
    /// The take history is empty because typing into the result emptied it, not
    /// because nothing was taken. Read only by the disabled Undo control, whose
    /// "Nothing taken yet" was false at exactly the moment someone hovered it
    /// to find out where their takes had gone.
    takes_cleared_by_edit: bool,
    /// The baseline the result displaced when it became one, so removing the
    /// result puts the comparison back the way it was read before.
    baseline_before_result: Option<usize>,
    /// Set when git launched the app to resolve a conflict, which changes two
    /// things: where a save goes, and what the process exit means.
    mergetool: Option<MergeTool>,
    mergetool_load_failed: bool,
    dismissed_merge_status: Option<String>,
    initial_merge_target: Option<MergeTargetAtLaunch>,
    /// Where each hunk is drawn, as (top, height) relative to the start of the
    /// diff's content, so a take can put the viewport back where it was and
    /// Previous/Next change know where to go. Arithmetic on the prepared
    /// layout, so it covers every hunk, drawn or not.
    hunk_boxes: Vec<(f32, f32)>,
    /// How tall a take control row came out when last drawn. Merge mode places
    /// every hunk by arithmetic, culled controls included, so it has to know
    /// before drawing any; until one has been drawn it is estimated.
    hunk_control_height: Option<f32>,
    hunk_cursor: usize,
    /// A jump asked for by the keyboard, waiting for the frame that knows how
    /// many differences there are and where they were drawn.
    pending_hunk_move: isize,
    pending_find_move: isize,
    show_find: bool,
    find_query: String,
    find_cursor: usize,
    focus_find: bool,
    find_jump: bool,
    /// The diff's scroll offset as of last frame; where to put it back once the
    /// render a take asked for has landed; and where to put it back now.
    diff_offset: f32,
    pending_offset: Option<f32>,
    restore_offset: Option<f32>,
    /// A close request held back while the result holds unsaved work, and the
    /// answer once it has been given.
    quit_guard: bool,
    /// The prompt above is up for an unresolved Git merge whose target another
    /// program has changed, so a save there would be refused.
    quit_target_changed: bool,
    /// Whether the platform menu's Quit has been pointed at the window rather
    /// than at the process. Retried each frame until it takes, because the menu
    /// winit builds may not exist on the first one. See [`crate::menu`].
    quit_menu_guarded: bool,
    closing: bool,
    /// `App::logic` already held this frame's close request, so `quit_guard`
    /// need not re-read Git's file or emit a second `CancelClose`.
    close_held_in_logic: bool,
    /// A `close_requested` was allowed through to close the window, so
    /// `eframe::run_native` will return to `main` after teardown rather than
    /// `AppKit` ending the process directly via `terminate:`.
    close_allowed: bool,
    /// Exit status for `Drop` to report to Git on the macOS `terminate:` path
    /// that never returns from `run_native`; set only by `App::on_exit` so
    /// dropping an `App` in tests never exits the process.
    exit_on_drop: ExitOnDrop,
    destructive: Option<DestructiveAction>,
    focus_panel: Option<usize>,
    /// One-shot requests that keep a keyboard-selected source card and
    /// candidate tab visible inside their independent horizontal scroll areas.
    reveal_panel: Option<usize>,
    reveal_pair: Option<usize>,
    /// Stable editor to restore after a destructive confirmation closes.
    /// Popup items disappear before the modal is drawn, so the currently
    /// focused id is not necessarily a valid restoration target.
    destructive_restore_focus: Option<egui::Id>,
    /// The active modal, the control that had focus before it opened, and the
    /// modal's safe default control. egui traps focus to a modal layer, but it
    /// does not choose or restore a meaningful control for us.
    modal_focus: Option<(egui::Id, Option<egui::Id>, egui::Id)>,
    /// Focus below a modal is still disabled for the pass in which that modal
    /// disappears. Restore on the following pass, after the old modal layer has
    /// been retired, rather than requesting an id egui cannot yet register.
    pending_modal_focus_restore: Option<(egui::Id, u64)>,
    /// A short confirmation next to the result's own controls -- "Copied",
    /// "Saved to …". Not a banner: these answer a button that was just pressed,
    /// and a dismissible strip across the diff is too much furniture for that.
    flash: Option<(String, Instant)>,
    last_window_title: Option<String>,
    /// Where the preferences are kept, and this session's own view of them as
    /// of its last save -- or as loaded, before the first. Together they are
    /// how `save` tells a preference this window changed from one another
    /// window changed in the file meanwhile.
    settings_file: Option<PathBuf>,
    last_saved: Settings,
    tx: Sender<Job>,
    rx: Receiver<Job>,
}

/// Every label the settings drawer draws through [`ui::field`], as a set --
/// "Theme" labels both the app theme and the syntax theme. [`ui::field_column`]
/// sizes the label column from these and [`ui::field`] asserts that the label it
/// was handed is one of them, so a new field that is not added here fails
/// `settings_drawer_stays_inside_its_supported_narrow_width`.
const SETTINGS_FIELDS: &[&str] = &[
    "Theme",
    "Interface",
    "Interface size",
    "Diff",
    "Diff size",
    "Show",
    "Highlight",
    "Whitespace",
    "Ignore lines matching",
];

/// The width at which the drawer's label column and a usable control fit side
/// by side -- which is the whole reason the column is measured per drawer.
///
/// Measured, not guessed, and pinned by
/// `the_settings_drawer_aligns_its_fields_at_its_default_width`: at 13 pt in the
/// system UI font "Ignore lines matching" shapes to 165, plus 8 of gap and the
/// 180 the size sliders need is 353 of content; the drawer's own scroll
/// allowance is 6 and the frame's symmetric margin is 32. An earlier 360 was
/// arithmetic on a 124 pt guess at that label, and left the drawer stacked at
/// its own default width. A larger UI font stacks the whole drawer, as one,
/// which is the point of deciding it per drawer rather than per row.
const SETTINGS_DRAWER_WIDTH: f32 = 400.0;

impl App {
    pub fn new(delta: Delta, settings: Settings, launch: Launch) -> Self {
        let themes = delta.syntax_themes();
        let gitconfig = config::discover(None);
        Self::new_with_environment(delta, settings, launch, themes, gitconfig)
    }

    fn new_with_environment(
        delta: Delta,
        mut settings: Settings,
        launch: Launch,
        themes: Vec<(String, bool)>,
        gitconfig: DeltaConfig,
    ) -> Self {
        let Launch {
            preload,
            paste_skipped,
            notices: load_notices,
            settings_file,
            settings_before_repairs,
            files,
            watch,
            combine,
            mergetool,
            hotkey,
        } = launch;
        // Before anything below repairs it: a repair is a change this session
        // made, and has to win over the stale value still in the file.
        let last_saved = settings_before_repairs.unwrap_or_else(|| settings.clone());
        let (tx, rx) = channel();
        let mut panels = vec![Panel::empty(), Panel::empty()];
        let mut error = None;
        let mut mergetool_load_failed = false;
        if let Some(text) = preload {
            panels[0].text = text;
        }
        // Reserve each command-line position even when a read fails. Reusing a
        // failed slot puts a later file under the wrong panel letter.
        let mut next_file_slot = if panels[0].is_empty() { 0 } else { 1 };
        //
        // Git's three files go in by position instead. An ancestor that is an
        // empty file is an ordinary conflict -- both sides added the file -- and
        // it would otherwise read as an empty panel for the next file to claim,
        // putting "ours" where the ancestor belongs.
        let git_diff = mergetool.is_none() && next_file_slot == 0 && files.len() == 2
            && std::env::var_os("GIT_DIFF_PATH_COUNTER").is_some()
            && std::env::var_os("GIT_DIFF_PATH_TOTAL").is_some();
        for (n, f) in files.iter().enumerate() {
            let slot = if mergetool.is_some() {
                while panels.len() <= n {
                    panels.push(Panel::empty());
                }
                n
            } else {
                let slot = next_file_slot;
                next_file_slot += 1;
                if slot >= MAX_PANELS {
                    error.get_or_insert(not_loaded_notice(&files[n..]));
                    break;
                }
                while panels.len() <= slot {
                    panels.push(Panel::empty());
                }
                slot
            };
            let bound = if git_diff {
                panels[slot].bind_git_diff_input(f.clone(), n, &files[1 - n])
            } else {
                panels[slot].bind(f.clone())
            };
            if let Err(e) = bound {
                mergetool_load_failed |= mergetool.is_some();
                error.get_or_insert(e);
            }
            panels[slot].watch = watch && panels[slot].path.is_some();
        }
        // `git difftool --dir-diff` hands over two folders. Each would be
        // reported alone as "is a folder", which says nothing about the pair or
        // about the flag that caused it, so the pair gets its own sentence.
        if mergetool.is_none() && files.len() == 2 && files.iter().all(|f| f.is_dir()) {
            error = Some(
                "Both arguments are folders. delgui compares one pair of files at a time; \
                 from Git, run git difftool without --dir-diff."
                    .into(),
            );
        }
        let initial_merge_target = mergetool
            .as_ref()
            .map(|tool| MergeTargetAtLaunch::read(&tool.merged));
        for p in panels.iter_mut() {
            p.resniff();
        }
        // An explicitly opened empty file is still an input. Only untouched
        // paste slots wait for the first comparison request -- and a side that
        // is not text has nothing to compare at all.
        let compared = !mergetool_load_failed
            && panels.iter().take(2).all(|p| !p.is_empty() && p.not_text.is_none());
        let syntax_theme_reset = settings.sanitise_syntax_theme(&themes);
        let available_features: BTreeSet<_> = gitconfig.selectable_features().into_iter().collect();
        let (features, features_gone): (BTreeSet<String>, Vec<&String>) = if settings.inherit_gitconfig {
            settings.features.as_ref().map_or_else(
                || (gitconfig.active.iter().cloned().collect(), Vec::new()),
                |saved| {
                    let (kept, gone): (Vec<_>, Vec<_>) =
                        saved.iter().partition(|name| available_features.contains(*name));
                    (kept.into_iter().cloned().collect(), gone)
                },
            )
        } else {
            (BTreeSet::new(), Vec::new())
        };
        let installed = (
            settings.ui_font.clone(),
            settings.ui_font_strong.clone(),
            settings.mono_font.clone(),
            settings.ui_pt,
            settings.mono_pt,
        );
        let mut startup_notices = load_notices;
        if syntax_theme_reset {
            startup_notices.push(if settings.inherit_gitconfig {
                "The saved delta syntax theme is no longer available, so delgui returned to your gitconfig."
            } else {
                "The saved delta syntax theme is no longer available, so delgui returned to delta's default."
            }.into());
        }
        if let Some(notice) = features_gone_notice(&features_gone) {
            startup_notices.push(notice);
        }
        if let Some(Err(message)) = &hotkey {
            startup_notices.push(message.clone());
        }
        if paste_skipped {
            startup_notices.push("The clipboard held no text, so --paste was skipped.".into());
        }
        let notice = (!startup_notices.is_empty()).then(|| startup_notices.join(" "));

        // Enumerating installed fonts takes a few hundred milliseconds warm and
        // considerably longer cold. Start it on the first frame the Settings
        // drawer is open (where `egui::Context` can wake the UI on completion):
        // a quick `git difftool` session or a headless test that never opens
        // Settings pays nothing.
        let show_settings = settings.settings_open;
        // The empty launch says the panels are ready to paste into, so make
        // that true without requiring a preparatory click. A launch carrying
        // files or text keeps focus neutral, and an open Settings drawer keeps
        // focus with the controls the user left visible.
        let focus_panel =
            (!show_settings && panels.iter().all(Panel::is_empty)).then_some(0);

        let mut app = Self {
            delta,
            panels,
            reference: 0,
            shown: 1,
            focused: 0,
            opts: preferred_options(&settings),
            installed,
            catalog: Vec::new(),
            catalog_rx: None,
            catalog_started: false,
            probe: None,
            fonts_replaced: None,
            settings,
            themes,
            known_languages: None,
            gitconfig,
            features,
            features_set_aside: None,
            show_settings,
            show_help: false,
            cache: HashMap::new(),
            prepared: None,
            find_matches: None,
            in_flight: None,
            in_flight_cancel: None,
            failed: None,
            error: None,
            startup_error: error,
            notice,
            reported_warnings: BTreeSet::new(),
            columns: 120,
            pending_resize: None,
            pending_edit: None,
            pending_reload: None,
            folders_checked: Instant::now(),
            watcher: None,
            hotkey,
            pending_panel_pastes: Vec::new(),
            panel_rects: Vec::new(),
            compared,
            revision: 0,
            requested: false,
            building_result: false,
            result_generation: 0,
            result_seed: None,
            result_matches_seed: false,
            seed_save: None,
            quit_after_seed_save: false,
            undo: VecDeque::new(),
            redo: Vec::new(),
            undo_bytes: 0,
            takes_cleared_by_edit: false,
            baseline_before_result: None,
            hunk_boxes: Vec::new(),
            hunk_control_height: None,
            hunk_cursor: 0,
            pending_hunk_move: 0,
            pending_find_move: 0,
            show_find: false,
            find_query: String::new(),
            find_cursor: 0,
            focus_find: false,
            find_jump: false,
            diff_offset: 0.0,
            pending_offset: None,
            restore_offset: None,
            quit_guard: false,
            quit_target_changed: false,
            quit_menu_guarded: false,
            closing: false,
            close_held_in_logic: false,
            close_allowed: false,
            exit_on_drop: ExitOnDrop::default(),
            destructive: None,
            focus_panel,
            reveal_panel: None,
            reveal_pair: None,
            destructive_restore_focus: None,
            modal_focus: None,
            pending_modal_focus_restore: None,
            flash: None,
            last_window_title: None,
            settings_file,
            last_saved,
            mergetool,
            mergetool_load_failed,
            dismissed_merge_status: None,
            initial_merge_target,
            tx,
            rx,
        };
        if app.mergetool_load_failed {
            let error = app.startup_error.take().unwrap_or_default();
            app.startup_error = Some(format!(
                "{error} Git merge cannot continue with an unreadable input. Close this window and retry; the conflict will remain unresolved."
            ));
        } else if combine || app.mergetool.is_some() {
            // Seeded from the first panel, which is the one `--combine a.rs b.rs`
            // names first and the likeliest starting point -- and, under
            // `--mergetool`, git's common ancestor. Starting from the ancestor
            // is what makes each side's changes a difference to take; starting
            // from git's own half-merged file would mean diffing against its
            // conflict markers.
            app.start_result(Some(0));
        }
        app
    }

    /// The preferences as this window would save them now.
    fn persisted(&self) -> Settings {
        Settings {
            side_by_side: self.opts.side_by_side,
            line_numbers: self.opts.line_numbers,
            wrap: self.opts.wrap,
            hunk_headers: self.opts.hunk_headers,
            whitespace: self.opts.whitespace,
            granularity: self.opts.granularity,
            ignore_blank_lines: self.opts.ignore_blank_lines,
            ignore_cr_at_eol: self.opts.ignore_cr_at_eol,
            syntax_theme: self.opts.syntax_theme.clone(),
            inherit_gitconfig: self.opts.inherit_gitconfig,
            features: Some(self.features.iter().cloned().collect()),
            settings_open: self.show_settings,
            ..self.settings.clone()
        }
    }

    // ---- comparison ------------------------------------------------------

    /// Resolve the syntax to hand delta, in order of how much we trust it.
    ///
    /// delta infers from the right-hand path only, so the shown panel is
    /// consulted first: whatever it says is what delta would conclude alone.
    fn resolve_language(&self) -> Option<String> {
        self.panels
            .get(self.shown)
            .and_then(Panel::language_hint)
            .or_else(|| self.panels[self.reference].language_hint())
    }

    /// Whether the diff on screen is "my result against a candidate".
    ///
    /// Merge mode is not a flag of its own: it *is* the baseline being a result
    /// panel. Clicking another panel's letter chip leaves it and clicking the
    /// result's letter returns, with no second piece of state to get out of step.
    fn merging(&self) -> bool {
        self.building_result && self.panels.get(self.reference).is_some_and(|p| p.result)
    }

    fn result_panel(&self) -> Option<usize> {
        self.panels.iter().position(|p| p.result)
    }

    fn panel_label(&self, i: usize) -> String {
        let panel = &self.panels[i];
        if let Some(label) = &panel.git_diff_label {
            return label.clone();
        }
        let name = panel.name();
        let duplicate = panel.path.is_some()
            && self
                .panels
                .iter()
                .enumerate()
                .any(|(j, other)| j != i && other.path.is_some() && other.name() == name);
        if duplicate && let Some(parent) = panel.path.as_deref().and_then(Path::parent)
            && !parent.as_os_str().is_empty()
        {
            return format!("{name} — {}", parent.display());
        }
        name
    }

    fn window_title(&self) -> String {
        if self.mergetool_load_failed {
            let target = self.mergetool.as_ref().expect("failed merge has target").merged.display();
            return format!("Git merge unavailable · {target} · delgui");
        }
        let comparison = format!(
            "{} vs {}",
            self.panel_label(self.reference),
            self.panel_label(self.shown)
        );
        if let Some(result) = self.result_panel() {
            let unsaved = if self.panels[result].saved_snapshot.is_none()
                || self.panel_has_unsaved_content(result)
            {
                "Unsaved "
            } else {
                ""
            };
            format!("{unsaved}Result · {comparison} · delgui")
        } else if self.panels.iter().any(|panel| !panel.is_empty()) {
            format!("{comparison} · delgui")
        } else {
            "delgui".into()
        }
    }

    fn effective_context(&self) -> Context {
        render_context(self.settings.context, self.merging())
    }

    fn effective_options(&self) -> Options {
        Options {
            width: self.columns as u16,
            default_language: self.resolve_language(),
            features: self.features.iter().cloned().collect(),
            ..render_options(&self.opts, &self.settings, self.merging())
        }
    }

    fn current_key(&self) -> RenderKey {
        RenderKey {
            revision: self.revision,
            reference: self.reference,
            shown: self.shown,
            reference_revision: self.panels[self.reference].revision,
            shown_revision: self.panels[self.shown].revision,
            context: self.effective_context(),
            args: self.effective_options().fingerprint(),
        }
    }

    /// Record that panel contents changed, invalidating cached diffs.
    fn touch(&mut self) {
        self.revision += 1;
        self.failed = None;
    }

    fn touch_panel(&mut self, i: usize) {
        if let Some(panel) = self.panels.get_mut(i) {
            panel.revision = panel.revision.wrapping_add(1);
            if panel.result {
                self.result_matches_seed = self.result_seed.as_deref() == Some(panel.text.as_str());
            }
        }
        self.failed = None;
    }

    /// Same, for a change that arrived one keystroke at a time.
    fn touch_edit(&mut self, i: usize) {
        self.touch_panel(i);
        self.pending_edit = Some(Instant::now());
    }

    fn pair(&self) -> (usize, usize) {
        (self.reference, self.shown)
    }

    /// Start a render if one is warranted and none is running.
    ///
    /// Single-flight on purpose: the previous shape spawned a thread per call
    /// site with a single `bool` to guard it, so holding ⌘Enter started twenty-five
    /// delta processes a second and whichever finished last won -- the visible
    /// diff could go backwards in time.
    ///
    /// Still one at a time when the running render is of panels that have
    /// changed since: that one is abandoned -- killed, and its result never
    /// sent -- before the render that is wanted starts. Waiting it out meant an
    /// edit queued behind seconds of delta whose output `poll` then discarded.
    fn schedule(&mut self, ctx: &egui::Context) {
        self.normalize();
        if !self.compared {
            return;
        }
        let key = self.current_key();
        if let Some(running) = &self.in_flight {
            if *running == key {
                return; // already rendering exactly this
            }
            match &self.in_flight_cancel {
                Some((_, started)) if started.elapsed() >= ABANDON_AFTER => {}
                Some((_, started)) => {
                    // Asked again once it is old enough to abandon, unless it
                    // lands first -- which also repaints.
                    ctx.request_repaint_after(ABANDON_AFTER.saturating_sub(started.elapsed()));
                    return;
                }
                None => return, // nothing to abandon it with, so wait for it
            }
        }
        // A render of the preserved snapshot cannot recover a failed reload.
        // It also must not clear that failure's actionable banner. A side that
        // is not text has no snapshot at all, only an empty buffer standing in.
        let (reference, shown) = self.pair();
        if self.panels[reference].disk_stale || self.panels[shown].disk_stale
            || self.pair_not_text().is_some()
        {
            self.requested = false;
            return;
        }
        if self.cache.get(&self.shown).is_some_and(|c| c.key == key) {
            self.requested = false;
            return; // already rendered for these inputs, flags and width
        }
        if self.failed.as_ref() == Some(&key) {
            self.requested = false;
            return; // it failed for exactly these inputs; wait to be asked again
        }
        let (reference, shown) = self.pair();
        for i in [reference, shown] {
            if self.panels[i].text.len() > MAX_PANEL_BYTES {
                self.error = Some(format!(
                    "Panel {} holds {:.1} MB. delgui stops at {} MB because delta can take \
                     seconds per megabyte when much of it differs, and produces seven times \
                     its input in styled output.",
                    title(i),
                    self.panels[i].text.len() as f64 / 1e6,
                    MAX_PANEL_BYTES / 1_000_000
                ));
                self.failed = Some(key);
                return;
            }
        }
        self.error = None;
        // Only here, where a render of the current panels takes its place in the
        // same breath. Abandoned anywhere else, the slot would sit empty with no
        // render of what the panels hold coming.
        if let Some((cancel, started)) = self.in_flight_cancel.take() {
            cancel.cancel();
            eprintln!(
                "delgui: abandoned a render after {} ms; its panels changed while it ran",
                started.elapsed().as_millis(),
            );
        }

        let (delta, opts) = (self.delta.clone(), self.effective_options());
        let merging = self.merging();
        // A render is a snapshot of what the editors show. Passing live paths
        // lets the file change after the key is built but before delta opens it,
        // producing output that belongs to neither the panel nor the cache key.
        let (left, right) = (
            self.panels[reference].to_input(true),
            self.panels[shown].to_input(true),
        );
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        let job_key = key.clone();
        let cancel = Cancel::default();
        let abandoned = cancel.clone();
        eprintln!(
            "delgui: rendering panel {} against {} ({} bytes, {} columns)",
            title(shown),
            title(reference),
            self.pair_bytes(),
            opts.width,
        );
        self.in_flight = Some(key);
        self.in_flight_cancel = Some((cancel, Instant::now()));
        self.requested = false;
        std::thread::spawn(move || {
            let started = Instant::now();
            let job = match render_job(
                &delta,
                &left,
                &right,
                &opts,
                job_key.clone(),
                merging,
                &abandoned,
            ) {
                Ok(cached) => Job::Done(shown, cached, started.elapsed()),
                // Nothing to report and nobody to tell: `schedule` replaced this
                // render in `in_flight` before it raised the flag, so neither a
                // banner nor `failed` may hear of it.
                Err(DeltaError::Cancelled) => return,
                Err(e) => Job::Failed(job_key, describe_render_failure(&e), started.elapsed()),
            };
            let _ = tx.send(job);
            ctx.request_repaint();
        });
    }

    /// Render now, whatever the cache thinks.
    ///
    /// Also re-reads the active pair: a file can change on disk without anything
    /// in the app noticing, but an unrelated broken panel must not block A vs B.
    fn compare_now(&mut self, ctx: &egui::Context) {
        if self.mergetool_load_failed {
            self.notice = Some("Git merge inputs did not load. Close this window and retry the merge.".into());
            return;
        }
        let (reference, shown) = self.pair();
        for i in [reference, shown] {
            if !self.panels[i].edited && self.panels[i].path.is_some() {
                if let Err(e) = self.panels[i].reload() {
                    self.panels[i].disk_stale = true;
                    self.error = Some(e);
                    return;
                }
                self.touch_panel(i);
            }
        }
        // Automatic scheduling suppresses a key that has already failed so a
        // transient delta error cannot spin. Compare is the explicit retry
        // path, so it must be allowed to try that same key exactly once.
        self.failed = None;
        self.compared = true;
        self.pending_edit = None;
        self.requested = true;
        self.schedule(ctx);
    }

    fn poll(&mut self) {
        while let Ok(job) = self.rx.try_recv() {
            let (key, elapsed) = match &job {
                Job::Done(_, cached, elapsed) => (&cached.key, *elapsed),
                Job::Failed(key, _, elapsed) => (key, *elapsed),
            };
            if self.in_flight.as_ref() == Some(key) {
                self.in_flight = None;
                self.in_flight_cancel = None;
            }
            // Overtaken: the panels changed while it ran, and a render of what
            // they hold now is already running or will start by itself. Kept,
            // it would be laid out on this thread -- measured at 0.7 s for 4 MB
            // -- only to be replaced, and that freeze landed on every keystroke
            // that outran a render. A failure is dropped for the same reason:
            // it is about inputs nobody is looking at, and the render that
            // follows will be attributed in its own right if it fails too.
            //
            // Over `AUTO_RENDER_BYTES` nothing follows unasked, so there the
            // result is still the newest diff there will be until ⌘⏎ -- and
            // dropping it would make that Compare look like it did nothing.
            if *key != self.current_key() && self.replacement_follows() {
                eprintln!(
                    "delgui: discarded a render that took {} ms; its panels changed while it ran",
                    elapsed.as_millis(),
                );
                continue;
            }
            match job {
                Job::Done(panel, cached, elapsed) => {
                    if panel == self.shown {
                        self.restore_offset = self.pending_offset.take();
                    }
                    // Raised here and not while drawing: a notice created in the
                    // draw path is recreated on the next frame, so dismissing it
                    // does nothing.
                    if let Some(problem) = &cached.problem {
                        self.notice = Some(problem.clone());
                    }
                    self.report_delta_warnings(&cached.warnings);
                    eprintln!(
                        "delgui: render completed in {} ms ({} rows, {} differences)",
                        elapsed.as_millis(),
                        cached.lines.len(),
                        cached.hunks.len(),
                    );
                    self.cache.insert(panel, cached);
                }
                Job::Failed(key, e, elapsed) => {
                    self.failed = Some(key);
                    eprintln!(
                        "delgui: render failed after {} ms; the previous diff was kept",
                        elapsed.as_millis(),
                    );
                    self.error = Some(e);
                }
            }
        }
    }

    /// Put what delta said during a successful render in front of the user,
    /// once per distinct text.
    ///
    /// Once, because delta says it again on every render -- each keystroke --
    /// and a notice that returns the moment it is dismissed is not dismissible.
    /// Appended to a notice already up rather than replacing it, since the one
    /// there may be the reason a take control is missing.
    fn report_delta_warnings(&mut self, warnings: &[String]) {
        let fresh: Vec<&String> = warnings
            .iter()
            .filter(|warning| self.reported_warnings.insert((*warning).clone()))
            .collect();
        if fresh.is_empty() {
            return;
        }
        eprintln!("delgui: delta rendered with {} warning(s)", fresh.len());
        let said = fresh.iter().map(|warning| warning.as_str()).collect::<Vec<_>>().join(" ");
        let text = format!("delta rendered this with a warning: {said}");
        self.notice = Some(match self.notice.take() {
            Some(existing) => format!("{existing} {text}"),
            None => text,
        });
    }

    fn shown_diff(&self) -> Option<&Cached> {
        self.cache.get(&self.shown)
    }

    /// Replace Git's anonymous pipe names with the panels the reader actually
    /// compared. Start at the first hunk so even content resembling a file
    /// header, CRLF lines and Git's missing-final-newline markers survive intact.
    fn clipboard_diff(&self) -> Option<String> {
        let cached = self.shown_diff().filter(|_| self.is_fresh())?;
        if cached.patch.is_empty() {
            return None;
        }
        let mut text = format!(
            "--- {} (baseline) · {}\n+++ {} (candidate) · {}\n",
            title(self.reference), self.panels[self.reference].name().replace(['\r', '\n', '\t'], " "),
            title(self.shown), self.panels[self.shown].name().replace(['\r', '\n', '\t'], " "),
        );
        let patch = String::from_utf8_lossy(&cached.patch);
        if let Some((_, hunks)) = patch.split_once("\n@@ ") {
            text.push_str("@@ ");
            text.push_str(hunks);
        } else {
            // Git treats text containing NUL as binary and emits no line hunks.
            text.push_str("Files differ without a text hunk.\n");
        }
        Some(text)
    }

    /// Whether what is on screen was rendered from what is in the panels now.
    fn is_fresh(&self) -> bool {
        let (reference, shown) = self.pair();
        if self.panels[reference].disk_stale || self.panels[shown].disk_stale
            || self.pair_not_text().is_some()
        {
            return false;
        }
        let key = self.current_key();
        self.cache.get(&self.shown).is_some_and(|c| c.key == key)
    }

    /// The file behind a side of the pair on screen that is not text, if either
    /// is. While this holds there is nothing to render and nothing to claim.
    fn pair_not_text(&self) -> Option<&str> {
        let (reference, shown) = self.pair();
        [reference, shown].into_iter().find_map(|i| self.panels[i].not_text.as_deref())
    }

    fn auto_renders(&self) -> bool {
        self.pair_bytes() <= AUTO_RENDER_BYTES
    }

    /// Whether a render of the panels as they are now is running or will start
    /// without anyone asking: another is in flight, one has been asked for, or
    /// the pair is small enough that `tick` starts one once typing settles.
    fn replacement_follows(&self) -> bool {
        self.in_flight.is_some() || self.requested || self.auto_renders()
    }

    fn pair_bytes(&self) -> usize {
        let (a, b) = self.pair();
        self.panels[a].text.len() + self.panels[b].text.len()
    }

    fn reports_no_differences(&self) -> bool {
        self.is_fresh()
            && self
                .shown_diff()
                .is_some_and(|cached| render::is_empty(&cached.lines))
    }

    /// Keep `reference`, `shown` and `focused` pointing at panels that exist,
    /// and keep the shown panel distinct from the reference.
    fn normalize(&mut self) {
        let n = self.panels.len();
        self.reference = self.reference.min(n - 1);
        self.focused = self.focused.min(n - 1);
        if self.shown >= n || self.shown == self.reference {
            self.shown = (0..n).find(|i| *i != self.reference).unwrap_or(0);
        }
    }

    // ---- panel management ------------------------------------------------

    fn panel_has_unsaved_content(&self, i: usize) -> bool {
        self.panels.get(i).is_some_and(|panel| {
            if panel.result {
                panel.dirty
                    || (panel.saved_to.is_some() && !self.result_last_save_is_current(i))
            } else if panel.path.is_some() {
                panel.edited
            } else {
                !panel.text.is_empty()
            }
        })
    }

    fn unsaved_panels(&self) -> Vec<usize> {
        (0..self.panels.len())
            .filter(|&i| self.panel_has_unsaved_content(i))
            .collect()
    }

    fn affected_panels(&self, action: &DestructiveAction) -> Vec<usize> {
        let mut affected = match action {
            DestructiveAction::LoadFiles(loads) => loads
                .iter()
                .filter_map(|(i, _)| (*i < self.panels.len()).then_some(*i))
                .collect(),
            DestructiveAction::Reload(i)
            | DestructiveAction::Clear(i)
            | DestructiveAction::Remove(i) => vec![*i],
            DestructiveAction::Reseed(_) => self.result_panel().into_iter().collect(),
        };
        affected.sort_unstable();
        affected.dedup();
        affected
    }

    fn request_destructive(&mut self, action: DestructiveAction) {
        let affected = self.affected_panels(&action);
        let loses_work = affected
            .iter()
            .any(|&i| self.panel_has_unsaved_content(i));
        if loses_work {
            // A confirmation often originates in a popup. Its focused menu
            // item vanishes when the popup closes, so restoring that id after
            // Cancel would only let egui's dead-man switch clear focus on the
            // next pass. Editors remain mounted and are a predictable fallback.
            self.destructive_restore_focus = match action {
                DestructiveAction::Remove(_) => Some(panel_edit_id(0)),
                _ => affected.first().map(|&i| {
                    if self.panels[i].result {
                        result_edit_id(i)
                    } else {
                        panel_edit_id(i)
                    }
                }),
            };
            self.destructive = Some(action);
        } else {
            self.destructive_restore_focus = None;
            self.apply_destructive(action);
        }
    }

    fn apply_destructive(&mut self, action: DestructiveAction) {
        match action {
            DestructiveAction::LoadFiles(loads) => {
                for (slot, file) in loads {
                    while slot >= self.panels.len() && self.panels.len() < MAX_PANELS {
                        self.panels.push(Panel::empty());
                    }
                    if slot < self.panels.len() {
                        self.open_into(slot, file);
                    }
                }
            }
            DestructiveAction::Reload(i) => self.reload_panel(i),
            DestructiveAction::Clear(i) => self.clear_panel(i),
            DestructiveAction::Remove(i) => self.remove_panel(i),
            DestructiveAction::Reseed(seed) => self.start_result(seed),
        }
    }

    fn modal_active(&self) -> bool {
        self.show_help || self.quit_guard || self.destructive.is_some() || self.seed_save.is_some()
    }

    fn enter_modal_focus(
        &mut self,
        ctx: &egui::Context,
        modal: egui::Id,
        safe_control: egui::Id,
        restore_focus: Option<egui::Id>,
    ) {
        if self.modal_focus.as_ref().is_some_and(|state| state.0 == modal) {
            return;
        }
        let pending_previous = self
            .pending_modal_focus_restore
            .take()
            .map(|(target, _)| target);
        let previous = self
            .modal_focus
            .take()
            .and_then(|(_, previous, _)| previous)
            .or(restore_focus)
            .or(pending_previous)
            .or_else(|| ctx.memory(|memory| memory.focused()));
        ctx.memory_mut(|memory| memory.request_focus(safe_control));
        self.modal_focus = Some((modal, previous, safe_control));
    }

    fn leave_modal_focus(&mut self, ctx: &egui::Context, modal: egui::Id) {
        let Some((active, previous, safe_control)) = self.modal_focus else {
            return;
        };
        if active != modal {
            return;
        }
        self.modal_focus = None;
        ctx.memory_mut(|memory| memory.surrender_focus(safe_control));
        self.pending_modal_focus_restore =
            previous.map(|previous| (previous, ctx.cumulative_pass_nr()));
    }

    fn restore_pending_modal_focus(&mut self, ctx: &egui::Context) {
        if self.modal_active() {
            return;
        }
        if let Some((target, closed_at)) = self.pending_modal_focus_restore
            && ctx.cumulative_pass_nr() > closed_at
        {
            self.pending_modal_focus_restore = None;
            ctx.memory_mut(|memory| memory.request_focus(target));
        }
    }

    fn mark_modal(
        ctx: &egui::Context,
        response: &egui::Response,
        role: egui::accesskit::Role,
        label: &'static str,
    ) {
        ctx.accesskit_node_builder(response.id, |node| {
            node.set_role(role);
            node.set_label(label);
            node.set_modal();
            node.set_bounds(egui::accesskit::Rect {
                x0: f64::from(response.rect.left()),
                y0: f64::from(response.rect.top()),
                x1: f64::from(response.rect.right()),
                y1: f64::from(response.rect.bottom()),
            });
        });
    }

    fn modal_dimensions(ctx: &egui::Context) -> (f32, f32) {
        let content = ctx.content_rect().size();
        (
            (content.x - 64.0).clamp(280.0, 420.0),
            // Leave room for the frame outside the inner Ui. Keeping this
            // budget independent of the variable body is what keeps the safe
            // footer on-screen at the supported 720×480 / 20 pt combination.
            (content.y - 112.0).clamp(180.0, 620.0),
        )
    }

    fn mark_scroll_view(
        ctx: &egui::Context,
        id: egui::Id,
        label: &'static str,
        bounds: Option<egui::Rect>,
    ) {
        ctx.accesskit_node_builder(id, |node| {
            node.set_role(ui::scroll_region_role());
            node.set_label(label);
            if let Some(bounds) = bounds {
                node.set_bounds(egui::accesskit::Rect {
                    x0: f64::from(bounds.left()),
                    y0: f64::from(bounds.top()),
                    x1: f64::from(bounds.right()),
                    y1: f64::from(bounds.bottom()),
                });
            }
        });
    }

    fn add_panel(&mut self) {
        if self.panels.len() < MAX_PANELS {
            self.panels.push(Panel::empty());
            self.focused = self.panels.len() - 1;
            self.focus_panel = Some(self.focused);
            self.reveal_panel = Some(self.focused);
        }
    }

    fn clear_panel(&mut self, i: usize) {
        let Some(panel) = self.panels.get_mut(i) else {
            return;
        };
        let result = panel.result;
        panel.clear();
        if result {
            panel.dirty = true;
            self.clear_result_history();
        }
        self.cache.remove(&i);
        self.touch_panel(i);
        self.focus_panel = Some(i);
    }

    fn remove_panel(&mut self, i: usize) {
        if self.panels.len() <= 2 {
            return;
        }
        let removed_result = self.panels.get(i).is_some_and(|p| p.result);
        // Only while the result is still the baseline: a baseline chosen by
        // hand since then is the user's, and is not to be overruled.
        let restore = (removed_result && self.reference == i)
            .then_some(self.baseline_before_result)
            .flatten();
        self.panels.remove(i);
        if removed_result {
            self.building_result = false;
            self.baseline_before_result = None;
            self.begin_result_generation();
        }
        // Cached diffs are keyed by index, which the removal has shifted.
        self.cache.clear();
        self.touch();
        // `>=`, not `>`: removing the baseline itself used to leave `reference`
        // pointing at whatever slid into that slot, so an unrelated panel
        // silently became the baseline. Same for the other two.
        for pointer in [&mut self.reference, &mut self.shown, &mut self.focused] {
            if *pointer >= i && *pointer > 0 {
                *pointer -= 1;
            }
        }
        // The remembered baseline follows its panel, and is forgotten with it.
        self.baseline_before_result = match self.baseline_before_result {
            Some(b) if b == i => None,
            Some(b) if b > i => Some(b - 1),
            other => other,
        };
        // Removing the result is the one removal with a right answer for the
        // new baseline. The shift above lands on the result's neighbour, so
        // with A, B and C open the comparison silently became "C vs A", drawn
        // the other way round from the one the result was started in.
        if let Some(b) = restore {
            self.reference = if b > i { b - 1 } else { b };
        }
        self.normalize();
        self.focus_panel = Some(self.focused);
    }

    fn set_reference(&mut self, i: usize) {
        self.reference = i;
        self.cache.clear();
        self.touch();
        self.normalize();
    }

    fn show_candidate(&mut self, i: usize) {
        self.shown = i;
        self.reveal_panel = (!self.panels[i].result).then_some(i);
        self.reveal_pair = Some(i);
    }

    /// Compare the same two panels the other way round.
    ///
    /// Which side a panel is on is the whole meaning of red and green: the
    /// baseline is "before", so `-` is what the baseline has and the shown panel
    /// does not. Reading the same pair as an undo of itself is an ordinary
    /// thing to want, and this is the one action that says so.
    ///
    /// It exchanges the two rather than adding a "reversed" flag beside them,
    /// because a second notion of direction is a second thing to keep in step:
    /// `RenderKey`, the language delta infers from the right-hand path, the pair
    /// strip's own labels and merge mode's line ranges all read `reference` and
    /// `shown` already, and all four would have had to learn about the flag.
    ///
    /// `MakeReference` is not this. It promotes the shown panel and lets
    /// `normalize` pick whatever is left, which with more than two panels is the
    /// first other one -- not the panel that was the baseline a moment ago.
    fn swap_sides(&mut self) {
        // The baseline is the result being built, and its candidates are what
        // it is built from; there is no other way round for that to be.
        if self.merging() {
            return;
        }
        let (reference, shown) = self.pair();
        if reference == shown {
            return;
        }
        // Assigned before `set_reference`, whose `normalize` would otherwise see
        // `shown == reference` and pick a third panel instead of this one.
        self.shown = reference;
        self.set_reference(shown);
    }

    fn paste_into_new_panel(&mut self, text: Option<String>) {
        let Some(text) = text else {
            self.notice = Some(
                "The clipboard holds no text. delgui compares text; images and files \
                 have to be dropped onto a panel instead."
                    .into(),
            );
            return;
        };
        let slot = match self.panels.iter().position(Panel::is_empty) {
            Some(i) => i,
            None if self.panels.len() < MAX_PANELS => {
                self.panels.push(Panel::empty());
                self.panels.len() - 1
            }
            // Never destroy: the hotkey fires from other applications, where
            // overwriting a panel would happen out of sight.
            None => {
                self.notice = Some(format!(
                    "All {MAX_PANELS} panels are full. Clear one from its ⋯ menu, or remove a panel."
                ));
                return;
            }
        };
        self.panels[slot].clear();
        self.panels[slot].text = text;
        self.panels[slot].resniff();
        self.touch_panel(slot);
        if slot != self.reference {
            self.show_candidate(slot);
        }
        self.focused = slot;
        self.focus_panel = Some(slot);
        self.compared = true;
    }

    // ---- building a result -----------------------------------------------

    /// Start, or re-seed, the result panel.
    ///
    /// It becomes the baseline, which is what puts the take controls on screen:
    /// every diff then reads "my result against a candidate". The shown tab moves
    /// to one that actually differs -- decided by comparing the text, since
    /// nothing has been rendered against it yet.
    fn start_result(&mut self, seed: Option<usize>) {
        if self.mergetool_load_failed {
            self.notice = Some("Git merge inputs did not load. Close this window and retry the merge.".into());
            return;
        }
        let (slot, created) = match self.result_panel() {
            Some(existing) => (existing, false),
            None if self.panels.len() < MAX_PANELS => {
                self.panels.push(Panel::empty());
                (self.panels.len() - 1, true)
            }
            None => {
                self.notice = Some(format!(
                    "All {MAX_PANELS} panels are in use. Remove one from its ⋯ menu first."
                ));
                return;
            }
        };
        let (text, language) = match seed {
            Some(i) => (self.panels[i].text.clone(), self.panels[i].language.clone()),
            None => (String::new(), None),
        };
        // A newly created or explicitly re-seeded result is a new lifecycle.
        // Old take snapshots must never be able to write into it.
        self.begin_result_generation();
        self.result_seed = self.mergetool.as_ref().map(|_| text.clone());
        let panel = &mut self.panels[slot];
        panel.clear();
        panel.result = true;
        panel.dirty = !text.is_empty();
        panel.text = text;
        panel.language = language;
        panel.resniff();
        self.touch_panel(slot);
        self.building_result = true;
        self.compared = true;
        self.make_result_baseline(slot);
        if let Some(i) = (0..self.panels.len())
            .find(|&i| i != slot && self.panels[i].text != self.panels[slot].text)
        {
            self.shown = i;
        }
        self.focused = slot;
        if created {
            self.focus_panel = Some(slot);
        }
        self.requested = true;
    }

    /// Leave merge mode, keeping the text.
    ///
    /// Not "remove the panel": `remove_panel` refuses below two panels, so with a
    /// result and one candidate the advertised way out would be greyed out
    /// exactly when it is wanted.
    fn stop_building(&mut self) {
        if self.result_panel().is_some() {
            self.building_result = false;
            self.cache.clear();
            self.touch();
        }
    }

    fn resume_result(&mut self, i: usize) {
        if self.panels.get(i).is_some_and(|p| p.result) {
            self.building_result = true;
            self.make_result_baseline(i);
        }
    }

    /// Make the result the baseline, remembering the one it displaces.
    fn make_result_baseline(&mut self, result: usize) {
        if self.reference != result {
            self.baseline_before_result = Some(self.reference);
        }
        self.set_reference(result);
    }

    /// Write a candidate's version of one difference into the result.
    fn take_hunk(&mut self, index: usize, ctx: &egui::Context) {
        let (reference, shown) = self.pair();
        let Some(hunk) = self
            .cache
            .get(&shown)
            .and_then(|c| c.hunks.get(index))
            .map(|(h, _)| h.clone())
        else {
            return;
        };
        let Some(text) = merge::take(
            &self.panels[reference].text,
            &self.panels[shown].text,
            &hunk,
        ) else {
            self.notice = Some(
                "That difference no longer describes what these panels hold. Comparing again \
                 brings the list up to date."
                    .into(),
            );
            return;
        };
        // Everything above the taken rows survives the re-render unchanged, so
        // the viewport only has to move when the take was above it. Without this
        // the content slides up under a fixed pixel offset and the next
        // difference moves out from under the pointer, on every single take.
        if let Some(&(top, height)) = self.hunk_boxes.get(index)
            && self.diff_offset > top
        {
            // Held until the render lands rather than applied now: until then the
            // rows on screen are still the old ones, and moving the viewport
            // against them would be a visible jump in the wrong direction.
            self.pending_offset = Some((self.diff_offset - height).max(top));
        }
        self.push_undo(reference, text.clone());
        self.write_result(reference, text, ctx);
        self.requested = true;
        self.schedule(ctx);
    }

    /// Replace the result's text from outside its own text field.
    fn write_result(&mut self, i: usize, text: String, ctx: &egui::Context) {
        self.panels[i].text = text;
        self.panels[i].resniff();
        self.panels[i].dirty = true;
        // `edited` as well: `compare_now` re-reads every panel that is not
        // edited, so on a saved result the next ⌘Enter would read the take straight
        // back off disk.
        self.panels[i].edited = self.panels[i].path.is_some();
        forget_text_undo(ctx, result_edit_id(i));
        self.touch_panel(i);
        self.pending_edit = None;
    }

    fn result_edited(&mut self, i: usize) {
        self.panels[i].resniff();
        self.panels[i].edited = self.panels[i].path.is_some();
        self.panels[i].dirty = true;
        self.takes_cleared_by_edit |= !self.undo.is_empty() || !self.redo.is_empty();
        self.clear_result_history();
        self.touch_edit(i);
    }

    /// Remember the result's text, so a take or a re-seed can be undone.
    fn push_undo(&mut self, i: usize, after: String) {
        let before = self.panels[i].text.clone();
        self.undo_bytes += before.len() + after.len();
        self.undo.push_back(ResultUndo {
            generation: self.result_generation,
            before,
            after,
        });
        self.redo.clear();
        self.takes_cleared_by_edit = false;
        while self.undo.len() > UNDO_DEPTH || self.undo_bytes > UNDO_BYTES {
            match self.undo.pop_front() {
                Some(dropped) => self.undo_bytes -= dropped.before.len() + dropped.after.len(),
                None => break,
            }
        }
    }

    fn clear_result_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.undo_bytes = 0;
    }

    fn begin_result_generation(&mut self) {
        self.result_generation = self.result_generation.wrapping_add(1);
        self.clear_result_history();
        self.takes_cleared_by_edit = false;
    }

    /// Why Undo has nothing to undo, for its disabled tooltip.
    fn undo_unavailable_reason(&self) -> &'static str {
        if self.takes_cleared_by_edit {
            "Editing the result cleared the take history"
        } else {
            "Nothing taken yet"
        }
    }

    /// Why a result cannot be started right now, if it cannot.
    ///
    /// The second case used to be discovered only after choosing a starting
    /// point from the menu, while `+ Panel` beside it was already disabled for
    /// the same reason.
    fn combine_unavailable_reason(&self) -> Option<&'static str> {
        if self.mergetool_load_failed {
            Some("A Git merge input failed to load. Close this window and retry the merge.")
        } else if self.result_panel().is_none() && self.panels.len() >= MAX_PANELS {
            Some(PANELS_FULL)
        } else {
            None
        }
    }

    fn undo_take(&mut self, ctx: &egui::Context) {
        let Some(i) = self.result_panel() else { return };
        let Some(entry) = self.undo.pop_back() else {
            return;
        };
        self.undo_bytes -= entry.before.len() + entry.after.len();
        if entry.generation != self.result_generation || self.panels[i].text != entry.after {
            self.clear_result_history();
            self.notice = Some(
                "Undo was cleared because the result changed after that take. Your newer edits were kept."
                    .into(),
            );
            return;
        }
        let before = entry.before.clone();
        self.write_result(i, before, ctx);
        self.redo.push(entry);
        self.requested = true;
        self.schedule(ctx);
    }

    fn redo_take(&mut self, ctx: &egui::Context) {
        let Some(i) = self.result_panel() else { return };
        let Some(entry) = self.redo.pop() else { return };
        if entry.generation != self.result_generation || self.panels[i].text != entry.before {
            self.clear_result_history();
            self.notice = Some(
                "Redo was cleared because the result changed. Your newer edits were kept.".into(),
            );
            return;
        }
        self.write_result(i, entry.after.clone(), ctx);
        self.undo_bytes += entry.before.len() + entry.after.len();
        self.undo.push_back(entry);
        self.requested = true;
        self.schedule(ctx);
    }

    fn copy_result(&mut self, ctx: &egui::Context) {
        let Some(i) = self.result_panel() else { return };
        ctx.copy_text(self.panels[i].text.clone());
        self.flash = Some(("Copied".into(), Instant::now()));
    }

    /// The destination a plain Save should use without opening a dialog.
    fn result_save_target(&self, i: usize) -> Option<PathBuf> {
        self.mergetool
            .as_ref()
            .map(|tool| tool.merged.clone())
            .or_else(|| self.panels[i].saved_to.clone())
    }

    fn seed_save_needs_confirmation(&self, i: usize) -> bool {
        self.mergetool.is_some()
            && self.panels[i].saved_to.is_none()
            && self.undo.is_empty()
            && self.result_seed.as_deref() == Some(self.panels[i].text.as_str())
    }

    /// Choose a destination, then guard it before writing the result.
    fn save_result(&mut self, ask: bool) -> bool {
        if self.mergetool_load_failed {
            self.error = Some("Git merge inputs did not load. Nothing was saved; close this window and retry the merge.".into());
            return false;
        }
        let Some(i) = self.result_panel() else {
            self.notice = Some(
                "There is no result to save yet. Combine… under the diff starts one from any \
                 panel."
                    .into(),
            );
            return false;
        };
        // Git named the destination when it launched us, so the first ⌘S has
        // somewhere to go without asking. Save as… still asks, which is the way
        // out if the answer belongs somewhere else after all.
        let known = self.result_save_target(i);
        let path = match known {
            Some(p) if !ask => p,
            _ => {
                let (name, folder) = self.save_dialog_start(i);
                let mut dialog = rfd::FileDialog::new().set_file_name(name);
                if let Some(folder) = folder {
                    dialog = dialog.set_directory(folder);
                }
                let Some(path) = dialog.save_file() else { return false };
                path
            }
        };
        // Saving over an input would leave that panel showing text the file no
        // longer holds, and take the difference it was there to show with it.
        if let Some(j) = self.panels.iter().position(|p| {
            p.path
                .as_ref()
                .is_some_and(|input| paths_refer_to_same_file(input, &path))
        }) {
            self.error = Some(format!(
                "{} is open in panel {}. Saving over it would replace what you are comparing \
                 against — choose another name.",
                path.display(),
                title(j)
            ));
            return false;
        }
        self.save_result_to(i, path, ask)
    }

    /// Write to a destination selected by `save_result`.
    ///
    /// `explicit_destination` means the native Save As dialog chose the path.
    /// In mergetool mode a different explicit destination is an export: Git's
    /// `MERGED` file remains the canonical Save target and the result stays
    /// dirty relative to it.
    fn save_result_to(
        &mut self,
        i: usize,
        path: PathBuf,
        explicit_destination: bool,
    ) -> bool {
        if self.seed_save_needs_confirmation(i)
            && self.mergetool.as_ref().is_some_and(|tool| paths_refer_to_same_file(&path, &tool.merged))
        {
            self.seed_save = Some((path, explicit_destination));
            return false;
        }
        self.write_result_to(i, path, explicit_destination)
    }

    fn write_result_to(&mut self, i: usize, path: PathBuf, explicit_destination: bool) -> bool {
        if self.mergetool_load_failed {
            self.error = Some("Git merge inputs did not load. Nothing was saved; close this window and retry the merge.".into());
            return false;
        }
        let export_only = self.mergetool.as_ref().is_some_and(|tool| {
            explicit_destination && !paths_refer_to_same_file(&path, &tool.merged)
        });
        if !explicit_destination && let Some(refusal) = self.plain_save_refusal(i, &path) {
            self.error = Some(refusal);
            return false;
        }

        match atomic_write(&path, self.panels[i].text.as_bytes()) {
            Ok(()) => {
                if export_only {
                    eprintln!(
                        "delgui: exported a result copy ({} bytes); the canonical target is unchanged",
                        self.panels[i].text.len(),
                    );
                    self.flash = Some((
                        format!("Exported a copy to {}", path.display()),
                        Instant::now(),
                    ));
                } else {
                    eprintln!(
                        "delgui: saved the result ({} bytes)",
                        self.panels[i].text.len(),
                    );
                    self.flash = Some((format!("Saved to {}", path.display()), Instant::now()));
                    self.panels[i].saved_stamp = saved_file_stamp(&path);
                    self.panels[i].saved_to = Some(path);
                    self.panels[i].saved_snapshot = Some(self.panels[i].text.clone());
                    self.panels[i].dirty = false;
                }
                // Saving and closing can happen in one frame. Publish here so
                // Git sees the write even when there is no next frame.
                self.publish_resolution();
                true
            }
            // Reported for the same reason a failed read is: a save that
            // silently did not happen is worse than no save button at all.
            Err(e) => {
                self.error = Some(format!("Could not write {}: {e}", path.display()));
                false
            }
        }
    }

    /// Why a plain Save must not replace `path`: it holds something this window
    /// did not put there. `None` means the save may go ahead.
    ///
    /// Asked by the save itself, and by the quit prompt before it offers to
    /// save -- which is why it is a question rather than a step of the write.
    fn plain_save_refusal(&self, i: usize, path: &Path) -> Option<String> {
        let conflict_recovery = if self.mergetool.is_some() {
            "Use Export copy… to preserve both versions, or choose Git's exact target there to confirm replacing it."
        } else {
            "Use Save as… to choose or confirm a destination."
        };

        // Git's target can change while the first merge is being assembled.
        // There is no last-save snapshot yet, so compare it with what was there
        // when this window opened before a plain Save replaces anything.
        if self.mergetool.is_some() && self.panels[i].saved_snapshot.is_none() {
            return match self.initial_merge_target.as_ref().map(|initial| initial.still_matches(path)) {
                Some(Ok(true)) => None,
                Some(Ok(false)) => Some(format!(
                    "{} changed outside delgui after this merge window opened. Nothing was overwritten. {conflict_recovery}",
                    path.display(),
                )),
                Some(Err(error)) => Some(format!(
                    "Could not verify {} before its first save: {error}. Nothing was overwritten. {conflict_recovery}",
                    path.display(),
                )),
                None => Some("Could not verify Git's merge target before saving. Nothing was overwritten.".into()),
            };
        }

        // A native Save As dialog owns overwrite confirmation. A later plain
        // Save does not, so compare the destination with the exact bytes this
        // process last put there before replacing anything.
        if self.panels[i]
            .saved_to
            .as_deref()
            .is_some_and(|saved| paths_refer_to_same_file(saved, path))
            && let Some(snapshot) = self.panels[i].saved_snapshot.as_deref()
        {
            return match std::fs::read(path) {
                Ok(current) if current == snapshot.as_bytes() => None,
                Ok(_) => Some(format!(
                    "{} changed outside delgui after the last save. Nothing was overwritten. {conflict_recovery}",
                    path.display(),
                )),
                Err(e) => Some(format!(
                    "Could not verify {} before saving: {e}. Nothing was overwritten. {conflict_recovery}",
                    path.display(),
                )),
            };
        }
        None
    }

    /// Whether a save to Git's target would be refused right now.
    fn merge_target_changed_outside(&self) -> bool {
        self.mergetool
            .as_ref()
            .zip(self.result_panel())
            .is_some_and(|(tool, i)| self.plain_save_refusal(i, &tool.merged).is_some())
    }

    fn shared_input_directory(&self) -> Option<PathBuf> {
        let mut parents = self.panels.iter().filter_map(|p| p.path.as_deref()).map(|p| {
            let parent = p.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
            parent.canonicalize().ok()
        });
        let first = parents.next()??;
        parents.all(|parent| parent.as_ref() == Some(&first)).then_some(first)
    }

    /// `config_after.merged.rs` -- never one of the inputs' own names.
    fn suggested_file_name(&self) -> String {
        let source = self
            .panels
            .get(self.shown)
            .and_then(|p| p.path.as_ref())
            .or_else(|| self.panels.iter().find_map(|p| p.path.as_ref()));
        match source {
            Some(path) => tagged_file_name(path, "merged"),
            None => "result.txt".into(),
        }
    }

    /// The name and folder a save dialog for result `i` opens with.
    ///
    /// Whatever the result is already tied to comes first. For Git that is the
    /// file being resolved: an export is a copy of *that*, so it is named after
    /// it and offered beside it -- the shown candidate is one of Git's temporary
    /// side files (`notes_REMOTE_15745.txt`), and the refusal that sends people
    /// to this dialog tells them to pick Git's target there. For a result
    /// saved before, it is that file: "Save as…" used to suggest
    /// `<candidate>.merged.<ext>` again, so pressing Save wrote a second file
    /// and silently moved the result to it.
    fn save_dialog_start(&self, i: usize) -> (String, Option<PathBuf>) {
        let folder = |path: &Path| {
            path.parent()
                .filter(|dir| !dir.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .canonicalize()
                .ok()
        };
        if let Some(tool) = &self.mergetool {
            return (tagged_file_name(&tool.merged, "copy"), folder(&tool.merged));
        }
        if let Some(saved) = &self.panels[i].saved_to
            && let Some(name) = saved.file_name()
        {
            return (name.to_string_lossy().into_owned(), folder(saved));
        }
        (self.suggested_file_name(), self.shared_input_directory())
    }

    // ---- files -----------------------------------------------------------

    fn can_open_in_panel(&mut self, i: usize) -> bool {
        if self.panels[i].result {
            self.notice = Some(
                "Open files in an input panel. Select an input's comparison tab, or add a panel, then open the file."
                    .into(),
            );
            return false;
        }
        true
    }

    fn open_into(&mut self, i: usize, path: PathBuf) {
        if !self.can_open_in_panel(i) {
            return;
        }
        match self.panels[i].bind(path) {
            Ok(()) => {
                self.cache.remove(&i);
                self.touch_panel(i);
                self.compared = true;
                self.focused = i;
                self.focus_panel = Some(i);
                if i != self.reference {
                    self.show_candidate(i);
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn choose_file_for_panel(&mut self, i: usize) {
        if !self.can_open_in_panel(i) {
            return;
        }
        if let Some(path) = rfd::FileDialog::new().pick_file() {
            self.request_destructive(DestructiveAction::LoadFiles(vec![(i, path)]));
        }
    }

    /// Reload a panel through the user-facing action contract: a failed read
    /// leaves the buffer and render revision alone, and explains why.
    fn reload_panel(&mut self, i: usize) {
        match self.panels[i].reload() {
            Ok(()) => {
                self.touch_panel(i);
                self.focus_panel = Some(i);
            }
            Err(e) => {
                self.panels[i].disk_stale = true;
                self.error = Some(format!("{e} The previous snapshot is still shown."));
            }
        }
    }

    /// Bring the watcher in line with the panels' `watch` flags.
    fn sync_watches(&mut self, ctx: &egui::Context) {
        let wanted: Vec<PathBuf> = self
            .panels
            .iter()
            .filter(|p| p.watch)
            .filter_map(|p| p.path.clone())
            .collect();
        if wanted.is_empty() && self.watcher.is_none() {
            return;
        }
        if self.watcher.is_none() {
            let ctx = ctx.clone();
            match FileWatcher::new(move || ctx.request_repaint()) {
                Ok(w) => self.watcher = Some(w),
                Err(e) => {
                    self.notice = Some(format!("Could not start file watching: {e}"));
                    for p in self.panels.iter_mut() {
                        p.watch = false;
                    }
                    return;
                }
            }
        }
        let failed = {
            let watcher = self.watcher.as_mut().expect("just constructed");
            // Reconciled against the watcher's own list, not the panels': a panel
            // that has since dropped its path cannot tell us what to stop watching,
            // and a stale watch on a busy directory wakes the UI forever.
            for path in watcher.watched() {
                if !wanted.contains(&path) {
                    watcher.unwatch(&path);
                }
            }

            let mut failed = Vec::new();
            for path in &wanted {
                if !watcher.is_watching(path)
                    && let Err(e) = watcher.watch(path)
                {
                    failed.push((path.clone(), e.to_string()));
                }
            }
            failed
        };
        for (path, error) in failed {
            // A file whose whole folder was removed cannot be registered again,
            // and no reload is ever attempted for it -- so unlike a deleted
            // file, it used to leave the diff claiming to be current.
            let gone = !path.exists();
            // Clearing the request is deliberate. Otherwise every repaint
            // retries the same failed registration and recreates the notice
            // immediately after it is dismissed. Re-checking the menu item is
            // the explicit retry path.
            for panel in self.panels.iter_mut() {
                if panel.path.as_ref() == Some(&path) {
                    panel.watch = false;
                    // The same state a failed reload leaves: the snapshot is
                    // kept and stops vouching for the file. An edited panel
                    // never did vouch for it.
                    panel.disk_stale |= gone && !panel.edited;
                }
            }
            if gone {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(), |name| name.to_string_lossy().into_owned(),
                );
                eprintln!("delgui: a followed file and its folder are gone; its snapshot was kept");
                self.error = Some(format!(
                    "{name} and its folder are gone, so it is no longer followed. The last \
                     readable version is still shown; Reload from disk retries it."
                ));
            } else {
                self.notice = Some(format!("Cannot watch {}: {error}", path.display()));
            }
        }
    }

    fn poll_watches(&mut self) {
        let (changed, backend_error) = {
            let Some(watcher) = self.watcher.as_mut() else {
                return;
            };
            let changed = watcher.poll();
            let errors = watcher.poll_errors();
            let backend_error = errors.last().map(|latest| {
                let global = errors.iter().any(|error| error.paths.is_empty());
                let affected = if global {
                    Vec::new()
                } else {
                    errors
                        .iter()
                        .flat_map(|error| error.paths.iter().cloned())
                        .collect()
                };
                (latest.to_string(), affected)
            });
            (changed, backend_error)
        };
        if let Some((error, affected)) = backend_error {
            self.handle_watch_backend_error(&error, &affected);
        }
        if changed.is_empty() {
            return;
        }
        let relevant = self
            .panels
            .iter()
            .any(|p| p.watch && p.path.as_ref().is_some_and(|q| changed.contains(q)));
        if relevant {
            self.pending_reload = Some(Instant::now());
        }
    }

    fn handle_watch_backend_error(&mut self, error: &str, affected: &[PathBuf]) {
        let mut marked = 0;
        for panel in &mut self.panels {
            let Some(path) = panel.path.as_deref() else {
                continue;
            };
            if panel.watch
                && !panel.edited
                && watch_error_affects(path, affected)
                && !panel.disk_stale
            {
                panel.disk_stale = true;
                marked += 1;
            }
        }
        eprintln!(
            "delgui: file watcher backend error; {marked} followed panel snapshot(s) marked stale"
        );
        self.error = Some(if marked == 0 {
            format!("File watching reported an error and may be out of date: {error}")
        } else {
            format!(
                "File watching reported an error. {marked} followed panel snapshot(s) may be out of date: {error} Reload from disk retries them."
            )
        });
    }

    /// Ask for a reload of any followed panel whose folder has gone, so the
    /// ordinary failed-reload path says so. See [`WATCH_LIVENESS`] for why
    /// this one question is asked on a timer rather than answered by an event.
    fn check_followed_folders(&mut self, ctx: &egui::Context) {
        // The panels a reload would be attempted for, and has not failed for.
        let followed = |p: &&Panel| p.watch && !p.edited && !p.disk_stale;
        if !self.panels.iter().any(|p| followed(&p) && p.path.is_some()) {
            return;
        }
        // Following is otherwise silent between events, so this is what keeps
        // the question being asked while nothing else redraws the window.
        ctx.request_repaint_after(WATCH_LIVENESS);
        if self.folders_checked.elapsed() < WATCH_LIVENESS {
            return;
        }
        self.folders_checked = Instant::now();
        let gone = self.panels.iter().filter(followed).filter_map(|p| p.path.as_deref()).any(|path| {
            let folder = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
            !folder.is_dir()
        });
        if gone {
            self.pending_reload.get_or_insert_with(Instant::now);
        }
    }

    /// Panels a drop would land in, in order. Empty means the pointer is not
    /// over a panel, and the drop is refused rather than guessed at.
    fn drop_targets(&self, ctx: &egui::Context, count: usize) -> Vec<usize> {
        let pos = ctx.input(|i| i.pointer.latest_pos());
        let Some(first) = pos.and_then(|p| self.panel_rects.iter().position(|r| r.contains(p)))
        else {
            return Vec::new();
        };
        // The result is skipped rather than counted: its rect is `NOTHING` so a
        // drop cannot start on it, but a run of files dropped on an earlier
        // panel would otherwise spill into it and overwrite the merge.
        (first..)
            .take_while(|i| *i < MAX_PANELS.max(self.panels.len()))
            .filter(|i| self.panels.get(*i).is_none_or(|p| !p.result))
            .take(count)
            .collect()
    }

    /// Route dropped files to the panels they landed on, spilling into the
    /// following panels when several arrive at once.
    fn accept_drops(&mut self, ctx: &egui::Context) {
        if self.modal_active() {
            return;
        }
        let files: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if files.is_empty() {
            return;
        }
        let targets = self.drop_targets(ctx, files.len());
        if targets.is_empty() {
            self.notice = Some("Drop files onto a panel to load them.".into());
            return;
        }
        if targets.len() < files.len() {
            self.notice = Some(drop_too_large_notice(files.len(), targets.len()));
            return;
        }
        let loads = targets.into_iter().zip(files).collect();
        self.request_destructive(DestructiveAction::LoadFiles(loads));
    }

    // ---- input -----------------------------------------------------------

    fn take_view_control(&mut self, before: (bool, bool, bool)) {
        let inherited = self.gitconfig.inherited_view_modes(self.features.iter().map(String::as_str));
        // Turning side-by-side off also removes our empty number-column
        // override, so a Numbers-off choice must remain effective in unified.
        let disables_inherited_mode =
            (before.0 && !self.opts.side_by_side && inherited.side_by_side)
            || ((before.0 || before.1) && !self.opts.line_numbers
                && !self.opts.side_by_side && inherited.line_numbers);
        if self.opts.inherit_gitconfig && disables_inherited_mode {
            self.opts.inherit_gitconfig = false;
            self.set_aside_features();
            self.notice = Some(VIEW_OVERRIDES_GITCONFIG.into());
        }
    }

    /// Gitconfig inheritance went off: no preset applies, but which ones were
    /// ticked is remembered for when it comes back.
    fn set_aside_features(&mut self) {
        self.features_set_aside = Some(std::mem::take(&mut self.features));
    }

    /// Gitconfig inheritance came back on: put everything that depends on it
    /// back in step with the diff it will now produce.
    ///
    /// Three things used not to follow. The presets went back to the
    /// gitconfig's own list, discarding what had been ticked before the toolbar
    /// switched inheritance off. The notice saying it had been switched off
    /// stayed on screen. And the toolbar went on showing the mode that had
    /// caused the override, beside a diff drawn in the gitconfig's.
    fn resume_gitconfig(&mut self) {
        let selectable = self.gitconfig.selectable_features();
        self.features = match self.features_set_aside.take() {
            Some(chosen) => chosen.into_iter().filter(|name| selectable.contains(name)).collect(),
            None => self.gitconfig.active.iter().cloned().collect(),
        };
        if self.notice.as_deref() == Some(VIEW_OVERRIDES_GITCONFIG) {
            self.notice = None;
        }
        self.adopt_inherited_view_modes();
    }

    /// Raise the toolbar's toggles to what the gitconfig will draw regardless.
    ///
    /// delta has no flag that says no to an inherited `side-by-side`, nor to
    /// inherited line numbers outside it, so with inheritance on an "off"
    /// button there is not a choice -- it is a wrong label. Wrap is left alone:
    /// both of its positions are stated to delta outright.
    fn adopt_inherited_view_modes(&mut self) {
        if !self.opts.inherit_gitconfig {
            return;
        }
        let inherited = self.gitconfig.inherited_view_modes(self.features.iter().map(String::as_str));
        self.opts.side_by_side |= inherited.side_by_side;
        self.opts.line_numbers |= !self.opts.side_by_side && inherited.line_numbers;
    }

    fn capture_keys(&self, ctx: &egui::Context) -> Vec<Action> {
        if self.modal_active() {
            return Vec::new();
        }
        // egui's own undo fires only for the field that has focus, so ⌘Z over
        // the diff does nothing at all -- which is exactly where it gets pressed
        // after a take. Claiming it there and nowhere else is what keeps the two
        // undo histories from fighting over one buffer.
        let typing = ctx.text_edit_focused();
        let actions: Vec<_> = ctx.input(keys::pressed).into_iter().filter(|action| {
            !(typing && matches!(action, Action::UndoTake | Action::RedoTake))
        }).collect();
        for &action in &actions {
            ctx.input_mut(|input| keys::consume(input, action));
        }
        // Held Take is intentionally absent from actions, but its repeated
        // Enter must not activate the focused widget either.
        ctx.input_mut(|input| keys::consume(input, Action::TakeCurrentDifference));
        actions
    }

    fn handle_keys(&mut self, ctx: &egui::Context, actions: Vec<Action>) {
        let pastes = std::mem::take(&mut self.pending_panel_pastes);
        if self.modal_active() {
            return;
        }
        for text in pastes {
            self.paste_into_new_panel(Some(text));
        }
        let typing = ctx.text_edit_focused();
        for action in actions {
            match action {
                Action::OpenFile => self.choose_file_for_panel(self.shown),
                // One window, so quitting and closing it are the same request.
                // Both go through `close_requested`, which is the only thing
                // `quit_guard` can hook -- see the note on the ⌘Q binding.
                Action::CloseWindow | Action::Quit => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Action::Compare => self.compare_now(ctx),
                Action::AddPanel => self.add_panel(),
                Action::RemovePanel => {
                    let victim = self.shown;
                    self.request_destructive(DestructiveAction::Remove(victim));
                }
                Action::PasteIntoNewPanel => self.paste_into_new_panel(crate::clipboard_text()),
                Action::ShowDiff(i) => {
                    if i < self.panels.len() && i != self.reference {
                        self.show_candidate(i);
                    }
                }
                Action::MakeReference => {
                    let shown = self.shown;
                    self.set_reference(shown);
                }
                Action::SwapSides => self.swap_sides(),
                Action::ToggleSideBySide => {
                    let before = (self.opts.side_by_side, self.opts.line_numbers, self.opts.wrap);
                    self.opts.side_by_side = !self.opts.side_by_side;
                    self.take_view_control(before);
                }
                Action::ToggleLineNumbers => {
                    let before = (self.opts.side_by_side, self.opts.line_numbers, self.opts.wrap);
                    self.opts.line_numbers = !self.opts.line_numbers;
                    self.take_view_control(before);
                }
                Action::ToggleWrap => {
                    let before = (self.opts.side_by_side, self.opts.line_numbers, self.opts.wrap);
                    self.opts.wrap = !self.opts.wrap;
                    self.take_view_control(before);
                }
                Action::ToggleSettings => {
                    self.show_settings = !self.show_settings;
                    self.ensure_catalog(ctx);
                    if self.show_settings {
                        ctx.request_repaint();
                    }
                }
                Action::ToggleHelp => self.show_help = !self.show_help,
                Action::Find => self.open_find(),
                // Walking the matches only makes sense once there is something
                // to walk; before that ⌘G is the same request as ⌘F.
                Action::NextMatch | Action::PreviousMatch => {
                    if self.find_query.is_empty() {
                        self.open_find();
                    } else {
                        self.show_find = true;
                        self.pending_find_move = if action == Action::NextMatch { 1 } else { -1 };
                    }
                }
                Action::NextChange => self.pending_hunk_move = 1,
                Action::PreviousChange => self.pending_hunk_move = -1,
                Action::SaveResult => {
                    let _ = self.save_result(false);
                }
                Action::SaveResultAs => {
                    let _ = self.save_result(true);
                }
                Action::TakeCurrentDifference => {
                    let hunk_count = self.shown_diff().map_or(0, |cached| cached.hunks.len());
                    if self.merging() && self.is_fresh() && hunk_count > 0 {
                        self.take_hunk(self.hunk_cursor.min(hunk_count - 1), ctx);
                    }
                }
                Action::UndoTake => {
                    if !typing {
                        self.undo_take(ctx);
                    }
                }
                Action::RedoTake => {
                    if !typing {
                        self.redo_take(ctx);
                    }
                }
            }
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.show_help = false;
            self.show_find = false;
        }
    }

    /// Keep git's answer current every frame and immediately after a save.
    ///
    /// Not "did a save succeed once": the question git asks on exit is whether
    /// the file it handed over now holds the merge, and a save followed by more
    /// typing does not. Cheap enough to redo rather than track from six places
    /// -- the same reasoning `RenderKey` is rebuilt on.
    fn publish_resolution(&self) {
        let Some(tool) = &self.mergetool else {
            return;
        };
        let resolved = self
            .result_panel()
            .is_some_and(|i| self.result_is_saved_to(i, &tool.merged));
        tool.resolved.store(resolved, Ordering::Relaxed);
    }

    fn update_merge_status(&self, ctx: &egui::Context) {
        self.publish_resolution();
        if self.mergetool.is_some()
            && self.result_panel().is_some_and(|i| {
                let panel = &self.panels[i];
                panel.saved_to.is_some() && !panel.dirty
            })
        {
            ctx.request_repaint_after(MERGE_STATUS_REFRESH);
        }
    }

    fn merge_status(&self) -> Option<String> {
        let tool = self.mergetool.as_ref()?;
        let i = self.result_panel()?;
        let target = tool.merged.display();
        // The frame already checked the target stamp in publish_resolution.
        // Result editing happens before this banner is drawn, so also check
        // the local dirty bit for a change in this same frame.
        let panel = &self.panels[i];
        let message = if panel.saved_to.is_some() && !panel.dirty && tool.resolved.load(Ordering::Relaxed) {
            format!("Saved {target}. Close this window to return to Git.")
        } else if panel.saved_to.is_some() && !panel.dirty {
            format!("Git’s target {target} changed on disk. Check the file before saving again.")
        } else if panel.saved_to.is_none() && self.result_matches_seed && self.undo.is_empty() {
            format!("Resolving {target} for Git. Take changes or edit the result, then save before closing.")
        } else {
            format!("Unsaved changes for {target}. Save the result before returning to Git.")
        };
        Some(message)
    }

    fn result_is_saved_to(&self, i: usize, target: &Path) -> bool {
        self.panels.get(i).is_some_and(|panel| {
            !panel.dirty
                && panel.saved_snapshot.is_some()
                && panel
                    .saved_stamp
                    .is_some_and(|stamp| saved_file_stamp(target) == Some(stamp))
                && panel
                    .saved_to
                    .as_deref()
                    .is_some_and(|at| paths_refer_to_same_file(at, target))
        })
    }

    fn result_last_save_is_current(&self, i: usize) -> bool {
        self.panels
            .get(i)
            .and_then(|panel| panel.saved_to.as_deref())
            .is_some_and(|target| self.result_is_saved_to(i, target))
    }

    fn result_bytes_are_saved_to(&self, i: usize, target: &Path) -> bool {
        self.panels.get(i).is_some_and(|panel| {
            !panel.dirty
                && panel
                    .saved_to
                    .as_deref()
                    .is_some_and(|at| paths_refer_to_same_file(at, target))
                && panel.saved_snapshot.as_deref().is_some_and(|snapshot| {
                    std::fs::read(target)
                        .ok()
                        .is_some_and(|bytes| bytes == snapshot.as_bytes())
                })
        })
    }

    /// Reconcile the cheap saved-file stamp with the exact bytes at the point
    /// where a false saved claim could lose the only remaining copy: close.
    /// Repainting only stats the file; closing may read the result once.
    fn refresh_saved_result_from_disk(&mut self) {
        let Some(i) = self.result_panel() else {
            return;
        };
        let Some(target) = self.panels[i].saved_to.clone() else {
            return;
        };
        if self.panels[i].dirty || self.panels[i].saved_snapshot.is_none() {
            return;
        }
        self.panels[i].saved_stamp = if self.result_bytes_are_saved_to(i, &target) {
            saved_file_stamp(&target)
        } else {
            None
        };
    }

    fn merge_unresolved(&self) -> bool {
        self.mergetool.as_ref().is_some_and(|tool| {
            !self
                .result_panel()
                .is_some_and(|i| self.result_is_saved_to(i, &tool.merged))
        })
    }

    /// Decide from Git's file, read once more, whether the merge is still
    /// unresolved, and store the answer where the exit status is read from.
    ///
    /// Asked on the way out -- by a close request, and by `on_exit` for a quit
    /// that makes none -- because what the last drawn frame published is stale
    /// once another program rewrites the file, and a hidden window draws none.
    fn settle_merge_resolution(&mut self) -> bool {
        self.refresh_saved_result_from_disk();
        let unresolved = self.merge_unresolved();
        if let Some(tool) = &self.mergetool {
            tool.resolved.store(!unresolved, Ordering::Relaxed);
        }
        unresolved
    }

    /// The exit status Git has to be given if the process ended now; see
    /// [`mergetool_exit_status`].
    fn exit_status_for_git(&mut self) -> Option<i32> {
        let resolved = self.mergetool.is_some().then(|| !self.settle_merge_resolution());
        mergetool_exit_status(resolved)
    }

    /// Settle Git's file for `main`, and return the exit status `Drop` must
    /// emit if `eframe::run_native` will not return to `main` (macOS's
    /// `terminate:`).
    fn drop_exit_status_for_git(&mut self, returns_to_main: bool) -> Option<i32> {
        let status = self.exit_status_for_git();
        (!returns_to_main).then_some(status).flatten()
    }

    #[cfg(test)]
    fn merge_unresolved_on_disk(&self) -> bool {
        self.mergetool.as_ref().is_some_and(|tool| {
            !self
                .result_panel()
                .is_some_and(|i| self.result_bytes_are_saved_to(i, &tool.merged))
        })
    }

    /// The find bar, and the reason it is not there if it cannot be.
    fn open_find(&mut self) {
        if self
            .cache
            .get(&self.shown)
            .is_some_and(|cached| !render::is_empty(&cached.lines))
        {
            self.show_find = true;
            self.focus_find = true;
        } else {
            self.notice = Some("There is no rendered diff to search yet.".into());
        }
    }

    fn apply_global_captures(&mut self, ctx: &egui::Context, captures: Vec<Option<String>>) {
        if captures.is_empty() {
            return;
        }
        // Brought forward even when a modal holds the capture back: the
        // shortcut is pressed from another application, and the modal may be
        // the quit prompt a close held while the window was out of sight
        // (`hold_close_request`). Dropped unseen, the shortcut looked broken
        // and the prompt went on waiting where nobody could answer it.
        Self::show_window(ctx);
        if self.modal_active() {
            return;
        }
        for text in captures {
            self.paste_into_new_panel(text);
        }
    }

    /// Bring the window back from minimized or behind other windows, for
    /// something that needs the user while it may be out of sight.
    fn show_window(ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    // ---- appearance ------------------------------------------------------

    /// Bring egui and delta in line with the settings, and only when they have
    /// actually changed: rebuilding fonts throws away the whole glyph atlas.
    fn sync_appearance(&mut self, ctx: &egui::Context) {
        // The faces handed to `set_fonts` last pass are live as of this one,
        // and with them a new glyph atlas. Everything shaped or measured
        // against the old one goes now -- not when `set_fonts` was called,
        // which is a pass too early: the diff was reshaped with the outgoing
        // faces and drew every glyph as some other glyph from then on, and the
        // "not monospaced" warning described the font before the one chosen.
        if self.fonts_replaced.is_some_and(|pass| ctx.cumulative_pass_nr() > pass) {
            self.fonts_replaced = None;
            ui::font_definitions_replaced(ctx);
            self.prepared = None;
            self.probe = None;
        }
        let want = (
            self.settings.ui_font.clone(),
            self.settings.ui_font_strong.clone(),
            self.settings.mono_font.clone(),
            self.settings.ui_pt,
            self.settings.mono_pt,
        );
        if self.installed != want {
            let faces_changed = (&self.installed.0, &self.installed.1, &self.installed.2)
                != (&want.0, &want.1, &want.2);
            if faces_changed {
                ctx.set_fonts(fonts::definitions(
                    want.0.as_ref(),
                    want.1.as_ref(),
                    want.2.as_ref(),
                ));
                self.fonts_replaced = Some(ctx.cumulative_pass_nr());
                // Nothing else guarantees the pass that puts them to use.
                ctx.request_repaint();
            }
            ctx.all_styles_mut(|s| crate::theme::type_scale(s, want.3, want.4));
            self.installed = want;
        }
        ctx.set_theme(self.settings.theme.preference());
        // delta decides its own plus/minus backgrounds from a terminal query a
        // GUI cannot answer. Saying which mode we are in is what keeps a light
        // window from wrapping a dark diff.
        let appearance = if ctx.theme() == egui::Theme::Dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        self.opts.appearance = Some(appearance);
    }

    fn ensure_catalog(&mut self, ctx: &egui::Context) {
        if self.show_settings && !self.catalog_started {
            let (font_tx, catalog_rx) = channel();
            let repaint_ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = font_tx.send(fonts::scan());
                repaint_ctx.request_repaint();
            });
            self.catalog_rx = Some(catalog_rx);
            self.catalog_started = true;
        }
    }

    fn poll_catalog(&mut self, ctx: &egui::Context) {
        self.ensure_catalog(ctx);
        if let Some(rx) = &self.catalog_rx {
            match rx.try_recv() {
                Ok(found) => {
                    self.catalog = found;
                    self.catalog_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.catalog_rx = None;
                }
            }
        }
    }

    fn mono_font(&self) -> egui::FontId {
        egui::FontId::new(self.settings.mono_pt, egui::FontFamily::Monospace)
    }

    // ---- drawing ---------------------------------------------------------

    fn toolbar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let t = ui::tokens(ui);
        let ready = {
            let (a, b) = self.pair();
            (!self.panels[a].is_empty() || !self.panels[b].is_empty())
                && !self.mergetool_load_failed
                && self.pair_not_text().is_none()
        };
        let busy = self.in_flight.is_some();
        let label = if busy { "Rendering…" } else { "Compare" };
        let can_add_panel = self.panels.len() < MAX_PANELS;
        let mut compare = false;
        let mut view_changed = false;
        let mut add_panel = false;
        let mut toggle_settings = false;
        let mut toggle_help = false;
        let strip_height = ui
            .spacing()
            .interact_size
            .y
            .max(ui.text_style_height(&TextStyle::Body) + 2.0 * ui.spacing().button_padding.y)
            // The mode rail adds two points of margin and one of border on
            // each side. Reserve it before laying out any toolbar control.
            + 6.0;

        // Build focusable widgets in their visual order. The mode rail gets a
        // bounded lane so the utility buttons retain room at 720 pt / 20 pt.
        let before = (self.opts.side_by_side, self.opts.line_numbers, self.opts.wrap);
        let opts = &mut self.opts;
        let ui_pt = ui.style().text_styles[&TextStyle::Body].size;
        let utility_reserve = 215.0 * (ui_pt / 13.0).clamp(1.0, 1.6);
        let mode_width = (ui.available_width() - utility_reserve - ui.spacing().item_spacing.x)
            .max(0.0);
        let compare_reserve = 215.0 * (ui_pt / 20.0).clamp(0.65, 1.0);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), strip_height),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(mode_width, strip_height),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_max_width(mode_width);
                        // The mode rail is taller than an ordinary button.
                        // Center both controls within the reserved strip.
                        ui.horizontal_centered(|ui| {
                            compare = ui::primary(
                                ui,
                                &t,
                                label,
                                keys::compare_label(),
                                ready && !busy,
                            );
                            ui.add_space(8.0);
                            egui::ScrollArea::horizontal()
                                .id_salt("toolbar-modes")
                                .max_width((mode_width - compare_reserve).max(0.0))
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                                        node.set_role(ui::scroll_region_role());
                                        node.set_label("View modes");
                                    });
                                    ui.spacing_mut().interact_size.y = strip_height - 6.0;
                                    view_changed = ui::segmented(
                                        ui,
                                        &t,
                                        &mut [
                                            (
                                                "Side by side",
                                                &keys::side_by_side_hint(),
                                                &mut opts.side_by_side,
                                            ),
                                            (
                                                "Numbers",
                                                &keys::line_numbers_hint(),
                                                &mut opts.line_numbers,
                                            ),
                                            ("Wrap", &keys::wrap_hint(), &mut opts.wrap),
                                        ],
                                    );
                                });
                        });
                    },
                );
                ui.allocate_ui_with_layout(
                    Vec2::new(utility_reserve, strip_height),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        if ui::ghost_enabled(ui, "+ Panel", can_add_panel)
                            .on_disabled_hover_text(PANELS_FULL)
                            .clicked()
                        {
                            add_panel = true;
                        }
                        let gear = ui::disclosure(ui, "Settings", self.show_settings);
                        if gear.on_hover_text(keys::settings_hint()).clicked() {
                            toggle_settings = true;
                        }
                        if ui::icon(ui, "?", "Help", None)
                            .on_hover_text(keys::help_hint())
                            .clicked()
                        {
                            toggle_help = true;
                        }
                    },
                );
            },
        );

        if compare {
            self.compare_now(ctx);
        }
        if view_changed {
            // An inherited option can turn a mode back on after its button was
            // switched off. The toolbar is an explicit user command.
            self.take_view_control(before);
        }
        if add_panel {
            self.add_panel();
        }
        if toggle_settings {
            self.show_settings = !self.show_settings;
            self.ensure_catalog(ctx);
        }
        if toggle_help {
            self.show_help = !self.show_help;
        }
    }

    /// One card per panel: what it holds, where it came from, and everything you
    /// can do to it behind a single menu that does not move.
    fn panel_row(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let t = ui::tokens(ui);
        let n = self.panels.len();
        // Cleared as well as resized: a panel that has since become the result
        // must not keep the rect it had, or a dropped file would still land on
        // it. It keeps a slot so the indices line up, holding `Rect::NOTHING`,
        // which no pointer is ever inside.
        self.panel_rects.clear();
        self.panel_rects.resize(n, egui::Rect::NOTHING);
        let mut remove = None;
        let mut new_reference = None;
        let mut open = None;

        // The result has its own band under the diff: it is the buffer being
        // authored, and a sixth of a 260 px strip is not an editor.
        let inputs: Vec<usize> = (0..n).filter(|i| !self.panels[*i].result).collect();
        let reveal_target = self.reveal_panel.filter(|target| inputs.contains(target));
        let mut panel_revealed = self.reveal_panel.is_some() && reveal_target.is_none();
        let card_width = panel_card_width(ui.available_width(), inputs.len());
        egui::ScrollArea::horizontal()
            .id_salt("input-panels")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // The horizontal scrollbar reserves height, even while
                // floating. Measuring outside the scroll area made each card
                // six points too tall and grew the remembered source split
                // by another six points on every frame with many panels.
                let row_height = ui.available_height();
                ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                    node.set_role(ui::scroll_region_role());
                    node.set_label("Input panels");
                });
                ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                    for i in inputs {
                        let mut editor_gained_focus = false;
                        ui.allocate_ui_with_layout(
                            Vec2::new(card_width, row_height),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_min_width(card_width);
                let is_ref = i == self.reference;
                let is_shown = i == self.shown;
                let panel_label = self.panel_label(i);
                let frame = ui::card(&t, t.surface_raised, is_ref || is_shown)
                    .stroke(Stroke::new(
                        1.0,
                        if is_ref {
                            t.accent
                        } else if is_shown {
                            t.border_strong
                        } else {
                            t.border_subtle
                        },
                    ))
                    .inner_margin(Margin::ZERO);
                let card = frame.show(ui, |ui| {
                    ui.set_min_height(ui.available_height());
                    let header = Frame::new()
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            // One row, never wrapped, with fixed metadata and
                            // actions laid out before the flexible name.
                            //
                            // This used to be a `horizontal_wrapped` holding a
                            // second `horizontal_wrapped` for the actions. A
                            // nested wrapped layout wraps to *its own* left
                            // edge, which is halfway across the row, so as soon
                            // as a card got narrow the actions came off in a
                            // staircase: "Open…" on its own line at x≈340, "⋯"
                            // below that. It hit the reference panel first and
                            // hardest, because `baseline` is the tag that makes
                            // its header the widest. Reserve the right-hand
                            // widgets first, then give the name exactly the
                            // remaining width so it is the only flexible item.
                            ui.horizontal(|ui| {
                                let chip = ui::baseline_chip(ui, &title(i).to_string(), is_ref);
                                if chip
                                    .on_hover_text(if is_ref {
                                        "This panel is the baseline. Everything else is compared against it."
                                    } else {
                                        "Make this panel the baseline everything is compared against"
                                    })
                                    .clicked()
                                {
                                    new_reference = Some(i);
                                }

                                let panel = &self.panels[i];
                                let edited = panel.edited;
                                let disk_stale = panel.disk_stale;
                                let changed_on_disk = panel.changed_on_disk;
                                let not_text = panel.not_text.is_some();
                                let following = panel.watch;
                                let detail = panel.detail();
                                let tooltip = panel.header_tooltip(&panel_label);

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    match self.panel_menu(ui, i, &t) {
                                        Some(PanelRequest::Open) => open = Some(i),
                                        Some(PanelRequest::Remove) => remove = Some(i),
                                        None => {}
                                    }
                                    self.language_chip(ui, i, &t);
                                    let mut metadata = Vec::new();
                                    if is_ref {
                                        metadata.push((ui::micro("baseline").color(t.accent), ""));
                                    }
                                    if edited {
                                        metadata.push((ui::micro("edited").color(t.warning),
                                            "The text here no longer matches the file. What you see is what gets compared."));
                                    }
                                    if following && edited {
                                        metadata.push((ui::micro("follow paused").color(t.warning),
                                            "Following is paused while this panel has edits, so a disk change cannot overwrite them."));
                                        if changed_on_disk {
                                            metadata.push((ui::micro("changed on disk").color(t.warning),
                                                "The file was written to after you edited this panel. Your text is what gets compared; Discard my edits loads the newer file."));
                                        }
                                    } else if following && !disk_stale {
                                        metadata.push((ui::micro("following").color(t.accent),
                                            "Changes saved to this file on disk are reloaded automatically."));
                                    }
                                    if disk_stale {
                                        metadata.push((ui::micro("reload failed").color(t.danger),
                                            "The file could not be reloaded. The previous snapshot is still here; Reload from disk retries it."));
                                    }
                                    if not_text {
                                        metadata.push((ui::micro("not text").color(t.warning),
                                            "Git handed over a file that is not text, so there is nothing to show on this side."));
                                    }
                                    if let Some(detail) = detail {
                                        metadata.push((ui::small(detail).color(t.text_muted), ""));
                                    }
                                    if !metadata.is_empty() {
                                        let metadata: Vec<_> = metadata.into_iter().map(|(text, hint)| {
                                            (egui::WidgetText::from(text).into_galley(
                                                ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, TextStyle::Body,
                                            ), hint)
                                        }).collect();
                                        let natural_width = metadata.iter().map(|(text, _)| text.size().x).sum::<f32>()
                                            + ui.spacing().item_spacing.x * (metadata.len() - 1) as f32;
                                        // A crowded status row may scroll, but the file name
                                        // must retain enough width to identify the panel.
                                        let available = ui.available_width();
                                        let name_reserve = available.min(96.0);
                                        let width = natural_width.min((available - name_reserve).max(1.0));
                                        ui.allocate_ui_with_layout(Vec2::new(width, 22.0), Layout::left_to_right(Align::Center), |ui| {
                                            // Keep the panel letter and menu fixed even when
                                            // failure/edited/follow states need more width.
                                            egui::ScrollArea::horizontal()
                                                .id_salt(("panel-metadata", i))
                                                .max_width(width)
                                                .auto_shrink([true, true])
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        for (text, hint) in metadata {
                                                            let response = ui.add(egui::Label::new(text).extend());
                                                            if !hint.is_empty() {
                                                                response.on_hover_text(hint);
                                                            }
                                                        }
                                                    });
                                                });
                                        });
                                    }

                                    // The nested left-to-right box keeps the
                                    // truncated text at the card's left edge;
                                    // its width is whatever the metadata left.
                                    let name_width = ui.available_width().max(0.0);
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(name_width, 22.0),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            ui.set_min_size(Vec2::new(name_width, 22.0));
                                            ui.set_max_width(name_width);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&panel_label)
                                                        .color(t.text_primary),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(tooltip);
                                        },
                                    );
                                });
                            });
                        })
                        .response;
                    ui.painter().hline(
                        header.rect.x_range(),
                        header.rect.bottom(),
                        Stroke::new(1.0, t.border_subtle),
                    );
                    Frame::new().inner_margin(Margin::symmetric(4, 4)).show(ui, |ui| {
                        egui::ScrollArea::both()
                            .id_salt(i)
                            .auto_shrink([false, false])
                            // egui's 64 pt default minimum otherwise overrules
                            // this compact viewport and pushes the card below its row.
                            .min_scrolled_height(0.0)
                            .max_height(whole_rows(ui, EDITOR_PAD))
                            .show(ui, |ui| {
                                let editor_name = format!(
                                    "Panel {} editor, {}",
                                    title(i),
                                    self.panel_label(i)
                                );
                                let response = ui.add(
                                    egui::TextEdit::multiline(&mut self.panels[i].text)
                                        .id(panel_edit_id(i))
                                        .font(TextStyle::Monospace)
                                        .frame(Frame::new().inner_margin(Margin::symmetric(8, 6)))
                                        .background_color(t.surface_sunken)
                                        .desired_width(f32::INFINITY)
                                        .desired_rows(8)
                                        // Not "Panel A editor — …": the card is
                                        // already headed by an A chip, and the
                                        // screen reader gets `editor_name` below.
                                        .hint_text("Paste here, or drop a file"),
                                );
                                ui.ctx().accesskit_node_builder(response.id, |node| {
                                    node.set_label(editor_name);
                                });
                                if self.focus_panel == Some(i) {
                                    response.request_focus();
                                    self.focus_panel = None;
                                }
                                if response.has_focus() {
                                    self.focused = i;
                                    ui.painter().rect_stroke(
                                        response.rect,
                                        radius::CONTROL,
                                        Stroke::new(2.0, t.accent),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                if response.gained_focus() {
                                    editor_gained_focus = true;
                                }
                                if response.changed() {
                                    self.panels[i].edited_by_hand();
                                    self.touch_edit(i);
                                }
                            });
                    });
                });
                self.panel_rects[i] = card.response.rect;
                if reveal_target == Some(i) || editor_gained_focus {
                    card.response.scroll_to_me(Some(Align::Center));
                    panel_revealed = reveal_target == Some(i);
                }
                            },
                        );
                    }
                });
            });

        if panel_revealed {
            self.reveal_panel = None;
        }

        if let Some(i) = new_reference {
            self.set_reference(i);
        }
        if let Some(i) = open {
            self.choose_file_for_panel(i);
        }
        if let Some(i) = remove {
            self.request_destructive(DestructiveAction::Remove(i));
        }
        let _ = ctx;
    }

    /// Everything a panel can do, in one button that stays where it was. The
    /// old header grew and shrank as a panel changed state, so the control you
    /// were reaching for moved out from under the cursor.
    ///
    /// The two items that need the whole `App` back before they can run say so
    /// by returning; the rest borrow it here and are done.
    fn panel_menu(&mut self, ui: &mut egui::Ui, i: usize, t: &Tokens) -> Option<PanelRequest> {
        let mut request = None;
        let menu_name = format!("Panel {} options", title(i));
        let button = egui::Button::new(RichText::new("⋯").color(t.text_secondary))
            .frame_when_inactive(false)
            .corner_radius(radius::CHIP)
            .min_size(Vec2::splat(26.0));
        let (response, _) = egui::containers::menu::MenuButton::from_button(button).ui(ui, |ui| {
            let has_file = self.panels[i].path.is_some();
            // Moved in from the header, where it was the item that made the row
            // too wide to fit and came off in a staircase. Everything else a
            // panel can do was already here; leaving one action outside was
            // what kept the header growing.
            if ui.button("Open…").clicked() {
                request = Some(PanelRequest::Open);
                ui.close();
            }
            if i != self.reference && ui.button("Make baseline").clicked() {
                let target = i;
                self.set_reference(target);
                ui.close();
            }
            if has_file {
                if ui.button("Reload from disk").clicked() {
                    self.request_destructive(DestructiveAction::Reload(i));
                    ui.close();
                }
                if self.panels[i].edited && ui.button("Discard my edits").clicked() {
                    self.request_destructive(DestructiveAction::Reload(i));
                    ui.close();
                }
                let mut follow = self.panels[i].watch;
                if ui
                    .checkbox(&mut follow, "Follow changes on disk")
                    .on_hover_text(
                        "Re-read the file and re-compare whenever it is saved. \
                         Only file-backed panels have anything to follow.",
                    )
                    .changed()
                {
                    self.panels[i].watch = follow;
                }
            }
            ui.separator();
            if ui.button("Clear panel").clicked() {
                self.request_destructive(DestructiveAction::Clear(i));
                ui.close();
            }
            if self.panels.len() > 2 && ui.button("Remove panel").clicked() {
                request = Some(PanelRequest::Remove);
                ui.close();
            }
        });
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                response.enabled(),
                menu_name.clone(),
            )
        });
        request
    }

    /// The syntax delta will use for this panel, shown rather than hidden in a
    /// tooltip -- "why is my paste not coloured?" is the question it answers.
    fn language_chip(&mut self, ui: &mut egui::Ui, i: usize, t: &Tokens) {
        let panel = &self.panels[i];
        if panel.text.is_empty() && panel.path.is_none() {
            return; // "prose" is not a useful thing to say about nothing
        }
        let from_path = panel.language.is_none() && panel.path.is_some() && !panel.edited;
        let (label, colour) = match panel.language_hint() {
            Some(l) => (l, t.text_secondary),
            None => ("prose".to_string(), t.text_muted),
        };
        let accessible_name = format!("Panel {} language: {label}", title(i));
        let button = egui::Button::new(ui::small(label).color(colour))
            .frame_when_inactive(false)
            .corner_radius(radius::CHIP)
            .min_size(Vec2::new(0.0, 22.0));
        let response = egui::containers::menu::MenuButton::from_button(button)
            // A menu closes on any click by default, which is right for a list
            // of commands and wrong for one holding a text field: clicking
            // into the field to type dismissed it. The button below closes the
            // menu itself, and a click outside still does.
            .config(
                egui::containers::menu::MenuConfig::new()
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
            )
            .ui(ui, |ui| {
                ui.label(ui::micro("syntax").color(t.text_muted));
                if from_path {
                    ui.label(
                        RichText::new(
                            "The file extension supplies this language hint. Rendering uses a \
                             buffer snapshot, so typing a language below overrides it.",
                        )
                        .color(t.text_muted),
                    );
                }
                let mut text = self.panels[i].language.clone().unwrap_or_default();
                let language = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            // Its own id, not one counted from the widgets
                            // above it. The sentence above is drawn only until
                            // an override exists, so the first character typed
                            // removed it, the field's position-derived id
                            // changed, and focus -- which is held by id --
                            // stayed with a widget that was no longer there:
                            // "klingon" arrived as "k".
                            .id(language_edit_id(i))
                            .desired_width(140.0)
                            .hint_text("rs, py, json…"),
                    );
                ui.ctx().accesskit_node_builder(language.id, |node| {
                    node.set_label(format!("Panel {} language override", title(i)));
                });
                if language.changed() {
                    self.panels[i].language = (!text.trim().is_empty()).then_some(text);
                    self.touch_panel(i);
                }
                // Said, not refused: delta draws an unknown name without
                // syntax colours, which is also what a deliberate `txt` looks
                // like, so a slip -- `xtt` -- was invisible.
                if let Some(note) = self.unknown_language_note(i) {
                    ui.add(egui::Label::new(ui::small(note).color(t.warning)).wrap());
                }
                if ui.button("Detect automatically").clicked() {
                    self.panels[i].language = None;
                    self.touch_panel(i);
                    ui.close();
                }
            })
            .0;
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                response.enabled(),
                accessible_name.clone(),
            )
        });
        response.on_hover_text(if from_path {
            "Derived from the file's extension — click to override"
        } else {
            "Sniffed from the content — click to set it yourself"
        });
    }

    /// What to say under panel `i`'s language field when delta does not know
    /// the name typed there.
    ///
    /// The list is asked of delta the first time a chip menu with an override
    /// in it is drawn, and kept: it is one subprocess, and most sessions never
    /// open that menu. A delta that lists nothing marks nothing.
    fn unknown_language_note(&mut self, i: usize) -> Option<String> {
        let typed = self.panels[i].language.as_deref()?.trim();
        if typed.is_empty() {
            return None;
        }
        let known = self.known_languages.get_or_insert_with(|| self.delta.languages());
        if known.is_empty() || known.binary_search(&typed.to_lowercase()).is_ok() {
            return None;
        }
        Some(format!(
            "delta does not know “{typed}” as a syntax extension. Use a file extension such as rs, py or json."
        ))
    }

    fn result_seed_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.panels
            .iter()
            .enumerate()
            .filter_map(|(index, panel)| (!panel.text.is_empty()).then_some(index))
    }

    /// Which pair is on screen -- and, while a result is being built, what is
    /// being taken from and how much of it is left.
    ///
    /// Kept visible at two panels as well, where it is a caption rather than a
    /// tab strip: with it hidden, nothing at all said which side was the
    /// baseline. It is also where a result is started, because this is the line
    /// that names the pair the user is looking at.
    fn pair_strip(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let t = ui::tokens(ui);
        let (reference, shown) = self.pair();
        let merging = self.merging();
        let panel_labels = (0..self.panels.len())
            .map(|i| self.panel_label(i))
            .collect::<Vec<_>>();
        let seeds = self
            .result_seed_indices()
            .map(|i| (i, format!("{} · {}", title(i), panel_labels[i])))
            .collect::<Vec<_>>();
        let result_panel = self.result_panel();
        let result_exists = result_panel.is_some();
        let can_undo = !self.undo.is_empty();
        let reveal_pair = self.reveal_pair;
        let fresh = self.is_fresh();
        let merge_status = merging.then(|| {
            if !fresh {
                if self.in_flight.is_some() {
                    "Comparing…".to_owned()
                } else {
                    "Count out of date".to_owned()
                }
            } else if self
                .cache
                .get(&shown)
                .is_some_and(|cached| cached.problem.is_some())
            {
                "Take unavailable".to_owned()
            } else {
                let left = self.cache.get(&shown).map_or(0, |c| c.hunks.len());
                format!(
                    "{left} difference{} from {}",
                    if left == 1 { "" } else { "s" },
                    title(shown)
                )
            }
        });
        let mut seed: Option<Option<usize>> = None;
        let mut stop = false;
        let mut undo = false;
        let mut go = None;
        let mut resume = None;
        let mut swap = false;
        let has_candidate_tabs = merging || panel_labels.len() > 2;
        // A two-panel comparison has no candidate tab strip to scroll. Treat a
        // reveal request as satisfied now, or it can survive until a later
        // panel is added and scroll an unrelated candidate into view.
        let mut pair_revealed = reveal_pair.is_some() && !has_candidate_tabs;
        // Swapping two empty panels is a no-op. Combine stays live because its
        // menu can always start empty and can seed from a non-active panel.
        let pair_has_text =
            !self.panels[reference].text.is_empty() || !self.panels[shown].text.is_empty();
        let strip_height = ui
            .spacing()
            .interact_size
            .y
            .max(ui.text_style_height(&TextStyle::Body) + 12.0);

        egui::containers::Sides::new()
            .shrink_left()
            .height(strip_height)
            .show(
                ui,
                |ui| {
                    let selector_width = ui.available_width();
                    let selector = egui::ScrollArea::horizontal()
                        .id_salt("pair-selector")
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let mut tab_ids = Vec::new();
                            let mut focused_tab = None;
                            ui.horizontal(|ui| {
                                if merging {
                                    ui.label(ui::micro("building").color(t.accent));
                                    let full = panel_labels[reference].clone();
                                    let name_width = (egui::WidgetText::from(ui::strong(&full))
                                        .into_galley(
                                            ui,
                                            Some(egui::TextWrapMode::Extend),
                                            f32::INFINITY,
                                            TextStyle::Body,
                                        )
                                        .size()
                                        .x
                                        + 2.0)
                                        .min(selector_width.min(220.0));
                                    ui.add_sized(
                                        [name_width, strip_height],
                                        egui::Label::new(
                                            ui::strong(&full).color(t.text_primary),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&full);
                                    ui.label(ui::micro("from").color(t.text_muted));
                                } else {
                                    let lead = if panel_labels.len() <= 2 {
                                        "comparing"
                                    } else {
                                        "against"
                                    };
                                    ui.label(ui::micro(lead).color(t.text_muted));
                                    let reference_label = if panel_labels.len() <= 2 {
                                        format!(
                                            "{} · {}",
                                            title(reference), panel_labels[reference]
                                        )
                                    } else {
                                        panel_labels[reference].clone()
                                    };
                                    let name_width = if panel_labels.len() <= 2 {
                                        ((selector_width - 80.0) / 2.0).clamp(80.0, 240.0)
                                    } else {
                                        selector_width.min(220.0)
                                    };
                                    ui.add_sized(
                                        [name_width, strip_height],
                                        egui::Label::new(
                                            RichText::new(&reference_label)
                                                .color(t.text_secondary),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(&reference_label);
                                    if panel_labels.len() <= 2 {
                                        ui.label(RichText::new("→").color(t.text_muted));
                                        let shown_label = format!(
                                            "{} · {}",
                                            title(shown), panel_labels[shown]
                                        );
                                        ui.add_sized(
                                            [name_width, strip_height],
                                            egui::Label::new(
                                                ui::strong(&shown_label).color(t.text_primary),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&shown_label);
                                    }
                                }
                                if has_candidate_tabs {
                                    ui.add_space(6.0);
                                    ui.scope(|ui| {
                                        let tab_list_id = ui.unique_id();
                                        ui.ctx().accesskit_node_builder(tab_list_id, |node| {
                                            node.set_role(egui::accesskit::Role::TabList);
                                            node.set_label("Comparison candidates");
                                        });
                                        ui.horizontal(|ui| {
                                            for (i, panel_label) in panel_labels.iter().enumerate() {
                                                if i == reference {
                                                    continue;
                                                }
                                                let label =
                                                    format!("{} · {panel_label}", title(i));
                                                let font = TextStyle::Body.resolve(ui.style());
                                                let text_width = ui.fonts_mut(|fonts| {
                                                    fonts
                                                        .layout_no_wrap(
                                                            label.clone(),
                                                            font,
                                                            t.text_primary,
                                                        )
                                                        .size()
                                                        .x
                                                });
                                                let width = (text_width
                                                    + 2.0 * ui.spacing().button_padding.x)
                                                    .clamp(48.0, 240.0);
                                                let tab =
                                                    egui::Button::selectable(shown == i, &label)
                                                        .truncate()
                                                        .corner_radius(radius::CONTROL)
                                                        .min_size(Vec2::new(0.0, strip_height));
                                                let response = ui
                                                    .add_sized([width, strip_height], tab)
                                                    .on_hover_text(&label);
                                                ui.ctx().accesskit_node_builder(
                                                    response.id,
                                                    |node| {
                                                        node.set_role(egui::accesskit::Role::Tab);
                                                        node.set_label(label.as_str());
                                                        node.clear_toggled();
                                                        node.set_selected(shown == i);
                                                    },
                                                );
                                                if response.clicked() {
                                                    go = Some(i);
                                                }
                                                tab_ids.push((i, response.id));
                                                if response.has_focus() {
                                                    focused_tab = Some(tab_ids.len() - 1);
                                                    ui.memory_mut(|memory| {
                                                        memory.set_focus_lock_filter(
                                                            response.id,
                                                            egui::EventFilter {
                                                                horizontal_arrows: true,
                                                                ..Default::default()
                                                            },
                                                        );
                                                    });
                                                }
                                                if response.gained_focus()
                                                    || reveal_pair == Some(i)
                                                {
                                                    response.scroll_to_me(Some(Align::Center));
                                                    pair_revealed = reveal_pair == Some(i);
                                                }
                                            }
                                        });
                                        let bounds = ui.clip_rect().intersect(ui.min_rect());
                                        ui.ctx().accesskit_node_builder(tab_list_id, |node| {
                                            node.set_bounds(egui::accesskit::Rect {
                                                x0: f64::from(bounds.left()),
                                                y0: f64::from(bounds.top()),
                                                x1: f64::from(bounds.right()),
                                                y1: f64::from(bounds.bottom()),
                                            });
                                        });
                                    });
                                }
                            });
                            if let Some(current) = focused_tab {
                                let direction = ui.input_mut(|input| {
                                    if input.consume_key(egui::Modifiers::NONE, Key::ArrowRight) {
                                        1
                                    } else if input
                                        .consume_key(egui::Modifiers::NONE, Key::ArrowLeft)
                                    {
                                        -1
                                    } else {
                                        0
                                    }
                                });
                                if direction != 0 && !tab_ids.is_empty() {
                                    let next = moved_cursor(current, tab_ids.len(), direction);
                                    let (panel, id) = tab_ids[next];
                                    go = Some(panel);
                                    ui.memory_mut(|memory| {
                                        // A tab that only just gained focus still had the
                                        // default event filter when egui processed this
                                        // frame's input. Cancel that pending cardinal move
                                        // before applying the tab list's explicit wrap.
                                        memory.move_focus(egui::FocusDirection::None);
                                        memory.request_focus(id);
                                    });
                                }
                            }
                        });
                    let _ = selector;
                },
                |ui| {
                    if merging {
                    if ui::ghost(ui, "Stop building")
                        .on_hover_text("Keep the text, put the take controls away.")
                        .clicked()
                    {
                        stop = true;
                    }
                    if ui::ghost_enabled(ui, "Undo", can_undo)
                        .on_hover_text("Put the result back as it was before the last take")
                        .on_disabled_hover_text(self.undo_unavailable_reason())
                        .clicked()
                    {
                        undo = true;
                    }
                    ui.label(
                            ui::small(merge_status.as_deref().unwrap_or("Comparing…"))
                                .color(t.text_muted),
                    );
                } else {
                    let button = egui::Button::new("Combine…")
                        .corner_radius(radius::CONTROL)
                        .min_size(Vec2::new(0.0, 26.0));
                    if let Some(reason) = self.combine_unavailable_reason() {
                        ui.add_enabled(false, button).on_disabled_hover_text(reason);
                    } else {
                        egui::containers::menu::MenuButton::from_button(button)
                            .ui(ui, |ui| {
                                ui.label(ui::micro("start a result from").color(t.text_muted));
                                for (i, label) in &seeds {
                                    if ui.button(label).clicked() {
                                        seed = Some(Some(*i));
                                        ui.close();
                                    }
                                }
                                if ui.button("Start empty").clicked() {
                                    seed = Some(None);
                                    ui.close();
                                }
                            })
                            .0
                            .on_hover_text(
                                "Build a new panel out of these: take the differences you want \
                                 from either side, edit it by hand, then save or copy it.",
                            );
                    }
                    if result_exists
                        && ui::ghost(ui, "Back to the result")
                            .on_hover_text("Make the result the baseline again")
                            .clicked()
                    {
                        resume = result_panel;
                    }
                    // An action, so it sits with the actions rather than beside
                    // the description on the left. Spelled out rather than
                    // drawn as `⇄`: `ui::icon` may only be handed glyphs the
                    // font chain is known to have.
                    if ui::ghost_enabled(ui, "Swap", pair_has_text)
                        .on_hover_text(format!(
                            "Compare these two the other way round, so what is removed \
                             here is added there.  {}",
                            keys::swap_label(),
                        ))
                        .on_disabled_hover_text("Both panels are empty")
                        .clicked()
                    {
                        swap = true;
                    }
                    }
                },
            );
        if let Some(i) = go {
            self.show_candidate(i);
        } else if pair_revealed {
            self.reveal_pair = None;
        }
        if let Some(from) = seed {
            self.request_destructive(DestructiveAction::Reseed(from));
        }
        if let Some(i) = resume {
            self.resume_result(i);
        }
        if swap {
            self.swap_sides();
        }
        if stop {
            self.stop_building();
        }
        if undo {
            self.undo_take(ctx);
        }
    }

    /// Make sure `prepared` describes the comparison on screen, and refresh
    /// where every hunk is drawn.
    ///
    /// Cheap at any size: preparing is arithmetic over row counts, and shaping
    /// is left to the frames that draw the rows (see `render::PreparedLayout`).
    /// Which is also why a change of control height can afford to re-prepare.
    fn prepare_shown_diff(
        &mut self,
        ctx: &egui::Context,
        font: &egui::FontId,
        palette: &Palette,
        line_height: f32,
        control_height: f32,
    ) {
        let Some(cached) = self.cache.get(&self.shown) else {
            // `diff_area` calls this first and is called unconditionally from
            // the central panel, so dropping the slot here is what stops a
            // layout outliving the comparison it was built for by even a frame.
            self.prepared = None;
            self.find_matches = None;
            self.hunk_boxes.clear();
            return;
        };
        // Only merge mode cuts the diff at its hunks, to put a take control
        // above each. Everything else is one block with nothing between rows.
        let cut = self.merging() && !cached.hunks.is_empty();
        let style = LayoutStyleKey {
            font: font.clone(),
            ansi16: palette.ansi16,
            foreground: palette.foreground,
            background: palette.background,
            line_height,
            pixels_per_point: ctx.pixels_per_point(),
            control_height: cut.then_some(control_height),
        };
        // `RenderKey` carries `shown`, so a matching key already implies a
        // matching panel; the slot needs no index of its own.
        if self
            .prepared
            .as_ref()
            .is_some_and(|prepared| prepared.render_key == cached.key && prepared.style == style)
        {
            return;
        }
        let spans = cached
            .hunks
            .iter()
            .map(|(_, span)| span.clone())
            .collect::<Vec<_>>();
        let layout = render::prepare_layout(
            cached.lines.clone(),
            ansi::body_range(&cached.lines),
            if cut {
                render::Sections::Hunks {
                    spans: &spans,
                    control_height,
                }
            } else {
                render::Sections::Whole
            },
            cached.columns,
            font.clone(),
            palette,
            line_height,
        );
        // In merge mode a hunk's box starts at its control row. Otherwise it is
        // just the rows -- whether delta drew a header above them or not, the
        // header is one of them.
        self.hunk_boxes = spans
            .iter()
            .enumerate()
            .map(|(n, span)| {
                if cut {
                    layout.section_bounds(n)
                } else {
                    layout
                        .row_top(span.start)
                        .map(|top| (top, span.len() as f32 * line_height))
                }
                .unwrap_or_default()
            })
            .collect();
        self.prepared = Some(PreparedDiff {
            render_key: cached.key.clone(),
            style,
            layout,
        });
        self.find_matches = None;
    }

    fn diff_area(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, glyph: f32) {
        let t = ui::tokens(ui);
        // The scrollbar floats, so the only width the diff loses is this pad --
        // which has to be counted, since the column count is what delta laid out
        // against and a mismatch shows up as a ragged right edge.
        const PAD: f32 = 12.0;
        let cols = (((ui.available_width() - 2.0 * PAD) / glyph).floor() as usize).clamp(20, 1000);
        if cols != self.columns {
            self.columns = cols;
            self.pending_resize = Some(Instant::now());
        }

        if let Some(text) = self.startup_error.clone() {
            if ui::banner(ui, &t, ui::Tone::Error, &text) {
                self.startup_error = None;
            }
            ui.add_space(8.0);
        }
        if let Some(text) = self.merge_status()
            && self.dismissed_merge_status.as_ref() != Some(&text)
        {
            let dismissed = ui.push_id("git-merge-status", |ui| {
                ui::banner(ui, &t, ui::Tone::Info, &text)
            }).inner;
            self.dismissed_merge_status = dismissed.then_some(text);
            ui.add_space(8.0);
        }
        if let Some(text) = self.notice.clone() {
            if ui::banner(ui, &t, ui::Tone::Warning, &text) {
                self.notice = None;
            }
            ui.add_space(8.0);
        }
        if let Some(text) = self.error.clone() {
            if ui::banner(ui, &t, ui::Tone::Error, &text) {
                self.error = None;
            }
            ui.add_space(8.0);
        }

        let font = self.mono_font();
        let palette = Palette::from_tokens(&t);
        // On the pixel grid, because every position in the diff is a multiple
        // of it -- see `render::row_height`.
        let line_height = render::row_height(self.settings.mono_pt * 1.36, ctx.pixels_per_point());
        let control_height = self
            .hunk_control_height
            .unwrap_or_else(|| estimated_hunk_control_height(ui));
        self.prepare_shown_diff(ctx, &font, &palette, line_height, control_height);
        let restore = self.restore_offset.take();
        let fresh = self.is_fresh();
        // Claimed before anything borrows `self`, and defaulted to the keyboard's
        // pending move so a chord and a button click go through one path.
        let mut move_hunk = std::mem::take(&mut self.pending_hunk_move);
        let mut move_find = std::mem::take(&mut self.pending_find_move);
        let mut find_row = None;
        let mut take = None;
        let mut drawn_control_height = None;
        // Whether the diff owns the keyboard, learned inside the scroll area --
        // which is the only place that knows -- and painted after it.
        let mut focused = false;
        let mut offset = self.diff_offset;

        if let Some(prepared) = self.prepared.as_ref()
            && !prepared.layout.is_empty()
        {
            // Every difference, drawn or not: the counter and the walk are over
            // the whole diff, and merge mode culls only what is off screen.
            let hunk_count = self.cache.get(&self.shown).map_or(0, |c| c.hunks.len());
            // Said beside the counter whenever the two differ. The counter and
            // Previous/Next walk git's hunks, because a hunk is the only thing
            // whose drawn position is known -- and in Whole file view there is
            // one, so "1 of 1" stood alone over a diff with 900 changes in it.
            let changes = self.cache.get(&self.shown).map_or(0, |c| c.changes);
            let joined = (changes > hunk_count).then(|| joined_changes_note(changes, hunk_count));
            let unwalkable = match &joined {
                Some(_) => format!(
                    "Git reports these {changes} changes as one block at this context width. \
                     Choose {} or {} under Show in Settings to step through them.",
                    Context::Normal.label(), Context::Tight.label(),
                ),
                None => "Only one difference".to_owned(),
            };
            let mut close_find = false;
            let mut copy = false;
            let hunk_cursor = self.hunk_cursor;
            let ignoring = self.effective_options().ignoring();
            let copied_status = self.flash.as_ref().is_some_and(|(text, at)| {
                text == "Diff copied" && at.elapsed() < FLASH
            });
            let control_height = ui
                .spacing()
                .interact_size
                .y
                .max(ui.text_style_height(&TextStyle::Body) + 12.0);
            egui::containers::Sides::new()
                .shrink_left()
                .height(control_height)
                .show(
                    ui,
                    |ui| {
                        egui::ScrollArea::horizontal()
                            .id_salt("diff-navigation")
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                                    node.set_role(ui::scroll_region_role());
                                    node.set_label("Difference navigation");
                                });
                                ui.horizontal(|ui| {
                                    if hunk_count > 0 {
                                        // Live only when there is somewhere to go. With one
                                        // difference these wrapped to the same one, so they were
                                        // full-strength controls that visibly did nothing.
                                        let walkable = hunk_count > 1;
                                        let previous = ui::ghost_enabled(
                                            ui,
                                            "Previous change",
                                            walkable,
                                        )
                                        .on_disabled_hover_text(&unwalkable);
                                        if previous.gained_focus() {
                                            previous.scroll_to_me(Some(Align::Center));
                                        }
                                        if previous.clicked() {
                                            move_hunk = -1;
                                        }
                                        let count = ui.label(
                                            ui::small(format!(
                                                "{} of {}",
                                                hunk_cursor.min(hunk_count - 1) + 1,
                                                hunk_count
                                            ))
                                            .color(t.text_muted),
                                        );
                                        let current = hunk_cursor.min(hunk_count - 1);
                                        let position = self.cache.get(&self.shown)
                                            .and_then(|cached| cached.hunks.get(current))
                                            .map(|(hunk, _)| location(hunk))
                                            .unwrap_or_default();
                                        ui.ctx().accesskit_node_builder(count.id, |node| {
                                            node.set_role(egui::accesskit::Role::Status);
                                            node.set_live(egui::accesskit::Live::Polite);
                                            node.set_label(format!("Difference {} of {}: {}", current + 1, hunk_count, position));
                                        });
                                        let next = ui::ghost_enabled(ui, "Next change", walkable)
                                            .on_disabled_hover_text(&unwalkable);
                                        if next.gained_focus() {
                                            next.scroll_to_me(Some(Align::Center));
                                        }
                                        if next.clicked() {
                                            move_hunk = 1;
                                        }
                                        if let Some(note) = &joined {
                                            ui.label(ui::small(note).color(t.text_muted)).on_hover_text(
                                                "Previous and Next step through the blocks Git reports. \
                                                 With more context around each change, neighbouring \
                                                 changes share a block.",
                                            );
                                        }
                                    }
                                    if let Some(what) = &ignoring {
                                        ui.label(ui::small(what).color(t.text_muted)).on_hover_text(
                                            "Some differences are being left out of this diff, from Settings.",
                                        );
                                    }
                                });
                            });
                    },
                    |ui| {
                    // Beside the diff, which is the only thing it describes --
                    // it used to sit in the toolbar between the view modes and
                    // the actions, where it was shown even with both panels
                    // empty and nothing laid out to any width at all.
                    ui.label(ui::micro(format!("{} cols", self.columns)).color(t.text_muted))
                        .on_hover_text(
                            "delta lays out against a column count, so the window's width is \
                             translated back into columns and the diff re-rendered on resize.",
                        );
                    if ui::ghost_enabled(ui, "Copy diff", fresh)
                        .on_hover_text("Copy the unified diff with panel names and signed lines.")
                        .on_disabled_hover_text(
                            "Re-render the current panels before copying this diff.",
                        )
                        .clicked()
                    {
                        copy = true;
                    }
                    if copied_status || copy {
                        ui::status(ui, "Diff copied", t.success);
                    }
                    },
                );
            if copy && let Some(text) = self.clipboard_diff() {
                ctx.copy_text(text);
                self.flash = Some(("Diff copied".into(), Instant::now()));
            }
            if self.show_find {
                let scope = prepared.render_key.context;
                let can_expand = !self.merging() && self.settings.context != Context::Whole;
                let mut search_whole = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Find in diff");
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.find_query)
                            .id(egui::Id::new("find-in-diff"))
                            .desired_width(180.0)
                            .hint_text("Search rendered text"),
                    );
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.set_label("Find in rendered diff");
                    });
                    if self.focus_find {
                        response.request_focus();
                        // Selected, as every find bar does it: the next thing
                        // typed is usually a new query, and with the caret left
                        // at the end it was appended to the old one --
                        // "ap-southstatus=retry", no matches.
                        let mut state = egui::TextEdit::load_state(ui.ctx(), response.id)
                            .unwrap_or_default();
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(self.find_query.chars().count()),
                        )));
                        state.store(ui.ctx(), response.id);
                        self.focus_find = false;
                    }
                    if response.changed() {
                        self.find_cursor = 0;
                        self.find_jump = true;
                    }
                    // TextEdit has now applied this frame's input. Searching
                    // earlier jumped to the previous query's first match and
                    // consumed the request before the new matches existed.
                    if self
                        .find_matches
                        .as_ref()
                        .is_none_or(|(query, _)| query != &self.find_query)
                    {
                        self.find_matches = Some((
                            self.find_query.clone(),
                            prepared.layout.matching_rows(&self.find_query),
                        ));
                    }
                    let find_lines = &self.find_matches.as_ref().expect("matches computed above").1;
                    if ui::ghost(ui, "Previous").clicked() {
                        move_find = -1;
                    }
                    if ui::ghost(ui, "Next").clicked()
                        || (response.has_focus() && ui.input(|input| input.key_pressed(Key::Enter)))
                    {
                        move_find = 1;
                    }
                    if self.find_jump && !find_lines.is_empty() {
                        self.find_cursor = 0;
                        find_row = Some(find_lines[0]);
                        self.find_jump = false;
                    } else if move_find != 0 && !find_lines.is_empty() {
                        self.find_cursor = moved_cursor(self.find_cursor, find_lines.len(), move_find);
                        find_row = Some(find_lines[self.find_cursor]);
                    }
                    let feedback = if self.find_query.is_empty() {
                        "Type to search".to_string()
                    } else if find_lines.is_empty() {
                        "No matches".to_string()
                    } else {
                        format!("{} of {}", self.find_cursor.min(find_lines.len() - 1) + 1, find_lines.len())
                    };
                    ui::status(ui, &format!("{feedback} · {}", scope.label()), t.text_muted);
                    if !self.find_query.is_empty() && find_lines.is_empty()
                        && scope != Context::Whole && can_expand
                    {
                        search_whole = ui::ghost(ui, "Search whole file").clicked();
                    }
                    if ui::icon(ui, "×", "Close find", None)
                        .on_hover_text("Close find")
                        .clicked()
                    {
                        close_find = true;
                    }
                });
                if search_whole {
                    self.settings.context = Context::Whole;
                    self.find_jump = true;
                    // An explicit request, including for a pair above the auto-render ceiling.
                    self.requested = true;
                }
            }
            if move_hunk != 0 && hunk_count > 0 {
                self.hunk_cursor = moved_cursor(self.hunk_cursor, hunk_count, move_hunk);
                if let Some((top, _)) = self.hunk_boxes.get(self.hunk_cursor) {
                    self.restore_offset = Some(*top);
                }
            }
            if close_find {
                self.show_find = false;
            }
            ui.add_space(4.0);
        }

        ui::card(&t, t.surface_sunken, false)
            .inner_margin(Margin::symmetric(PAD as i8, 10))
            .show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                match self.cache.get(&self.shown) {
                    Some(c) if !render::is_empty(&c.lines) => {
                        let stale = !self.is_fresh();
                        let Some(prepared) = self.prepared.as_ref() else {
                            return;
                        };
                        let mut area = egui::ScrollArea::both()
                            // Salted per panel: one shared offset means switching
                            // candidate keeps a pixel position into a different
                            // document.
                            .id_salt(self.shown)
                            .auto_shrink([false, false]);
                        if let Some(y) = restore {
                            area = area.vertical_scroll_offset(y);
                        }
                        let out = area.show_viewport(ui, |ui, viewport| {
                            // delta's colours are reproduced exactly; the only
                            // thing that may be tinted is the selection over
                            // them, whose default washes out on a diff ground.
                            ui.visuals_mut().selection.bg_fill = t.diff_selection;
                            // Before the layout, and inside the viewport
                            // closure: that is what makes merge mode one tab
                            // stop too, puts the region's accessibility node in
                            // place before the first chunk or control row
                            // claims a parent, and sends a page-key scroll to
                            // *this* scroll area.
                            focused = render::diff_region(ui).has_focus();
                            // A plain diff has no control rows, so this is
                            // never called for one.
                            prepared.layout.show_viewport(ui, viewport, glyph, |ui, n| {
                                let Some((hunk, _)) = c.hunks.get(n) else {
                                    return;
                                };
                                let (control, clicked) = self.hunk_control(ui, &t, hunk, !stale);
                                if clicked {
                                    take = Some(n);
                                }
                                drawn_control_height = Some(control.height());
                            });
                        });
                        offset = out.state.offset.y;
                        render::scroll_edges(
                            ui,
                            &t,
                            out.inner_rect,
                            out.state.offset.x,
                            out.content_size.x,
                        );
                        // After the closure, so the ring is not buried under the
                        // erase fills the chunks paint.
                        if focused {
                            render::focus_ring(ui, out.inner_rect);
                        }
                        if stale {
                            self.stale_pill(ui, &t);
                        }
                    }
                    Some(_) if self.reports_no_differences() => self.no_difference(ui, &t),
                    Some(_) => {
                        self.stale_empty_diff(ui, &t);
                        self.stale_pill(ui, &t);
                    }
                    None => self.nothing_yet(ui, &t),
                }
            });

        self.diff_offset = offset;
        // Arithmetic, like every other position in the diff: a find lands on a
        // row whether or not it has ever been shaped. A match outside every
        // hunk merge mode draws has nowhere to scroll to.
        if let Some(top) = find_row.and_then(|row| self.prepared.as_ref()?.layout.row_top(row)) {
            self.restore_offset = Some(top);
        }
        // Measured, not predicted: the control row is a button and a label in
        // whatever font and spacing the theme has, and every hunk below is
        // placed by multiplying it. Off by even a pixel, each one would drift
        // further from where its control was drawn, so a mismatch re-prepares
        // the layout -- arithmetic, plus shaping what is on screen once more.
        // Recorded once and then only on a real change, so a measurement that
        // wobbled in the last bit could not re-prepare on every frame.
        if let Some(height) = drawn_control_height
            && self
                .hunk_control_height
                .is_none_or(|known| (known - height).abs() > 0.5)
        {
            self.hunk_control_height = Some(height);
            if (height - control_height).abs() > 0.5 {
                ctx.request_repaint();
            }
        }
        if let Some(n) = take {
            self.take_hunk(n, ctx);
        }
    }

    /// The row that replaces delta's hunk header: where this difference is, and
    /// the one control that takes it.
    ///
    /// Left-aligned and immediately above the rows it acts on, so which lines a
    /// click affects is a matter of looking rather than of remembering. Drawn
    /// only while it is near the viewport; the layout keeps its place either
    /// way, at the height the last one drawn measured.
    fn hunk_control(
        &self,
        ui: &mut egui::Ui,
        t: &Tokens,
        hunk: &Hunk,
        live: bool,
    ) -> (egui::Rect, bool) {
        let mut clicked = false;
        let rule_width = ui.available_width();
        let rect = Frame::new()
            .inner_margin(Margin::symmetric(0, 4))
            .show(ui, |ui| {
                ui.set_min_width(rule_width);
                ui.horizontal(|ui| {
                    let button = egui::Button::new(ui::small(format!(
                        "Use {}'s version",
                        title(self.shown)
                    )))
                    .corner_radius(radius::CHIP)
                    .min_size(Vec2::new(0.0, 22.0));
                    let response = ui
                        .add_enabled(live, button)
                        .on_hover_text(format!(
                            "Replace these lines of {} with {}'s.  {}",
                            self.panel_label(self.reference),
                            self.panel_label(self.shown),
                            keys::take_label(),
                        ))
                        .on_disabled_hover_text(
                            "Re-reading the panels — this list is a moment out of date.",
                        );
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.set_label(format!("Use {}'s version at {} — {}", title(self.shown), location(hunk), self.panel_label(self.shown)));
                    });
                    clicked = response.clicked();
                    ui.add(
                        egui::Label::new(ui::small(location(hunk)).color(t.text_muted))
                            .selectable(true),
                    )
                    .on_hover_text(header_text(hunk));
                });
            })
            .response
            .rect;
        ui.painter().hline(
            rect.x_range(),
            rect.top(),
            Stroke::new(1.0, t.border_subtle),
        );
        (rect, clicked)
    }

    fn result_identity_view(&mut self, i: usize) -> ResultIdentityView {
        let name = self.panels[i]
            .saved_to
            .is_some()
            .then(|| self.panel_label(i));
        let (state, state_is_success) = if let Some(tool) = &self.mergetool {
            if self.result_is_saved_to(i, &tool.merged) {
                ("saved".to_owned(), true)
            } else if self.panels[i].saved_to.is_none() && self.result_matches_seed && self.undo.is_empty() {
                ("Nothing taken yet · not saved".to_owned(), false)
            } else {
                ("not saved".to_owned(), false)
            }
        } else {
            match (
                &self.panels[i].saved_to,
                self.panels[i].dirty,
                self.result_last_save_is_current(i),
            ) {
                (None, _, _) => ("not saved".to_owned(), false),
                (Some(_), true, _) => ("unsaved changes".to_owned(), false),
                (Some(_), false, true) => ("saved".to_owned(), true),
                (Some(_), false, false) => ("saved file missing or changed".to_owned(), false),
            }
        };
        let destination = self
            .mergetool
            .as_ref()
            .map(|tool| format!("Git target: {}", tool.merged.display()))
            .or_else(|| {
                self.panels[i]
                    .saved_to
                    .as_ref()
                    .map(|path| format!("Saved to: {}", path.display()))
            });
        let flash = match self.flash.clone() {
            Some((text, at)) if at.elapsed() < FLASH => {
                Some(text)
            }
            Some(_) => {
                self.flash = None;
                None
            }
            None => None,
        };
        ResultIdentityView {
            name,
            state,
            state_is_success,
            destination,
            detail: self.panels[i].detail(),
            flash,
        }
    }

    /// What the result is called, how far it is from disk, and how big it is.
    fn result_identity(ui: &mut egui::Ui, t: &Tokens, view: &ResultIdentityView) {
        ui.label(ui::micro("result").color(t.accent));
        // The name only once it *is* one. Until the result is saved,
        // `Panel::name` has nothing to go on and answers "Result", so the band
        // read "RESULT Result not saved yet" -- the same fact three times, with
        // the tag and the status each saying it better than the middle one did.
        if let Some(name) = &view.name {
            ui.label(ui::strong(name).color(t.text_primary));
        }
        ui.label(ui::small(&view.state).color(if view.state_is_success {
            t.success
        } else {
            t.warning
        }));
        if let Some(full) = &view.destination {
            let response = ui
                .add_sized(
                    [ui.available_width().clamp(96.0, 320.0), 20.0],
                    egui::Label::new(ui::small(full).color(t.text_muted)).truncate(),
                )
                .on_hover_text(full);
            ui.ctx().accesskit_node_builder(response.id, |node| {
                node.set_description(full.as_str());
            });
        }
        if let Some(detail) = &view.detail {
            ui.label(ui::small(detail).color(t.text_muted));
        }
        if let Some(text) = &view.flash {
            ui::status(ui, text, t.success);
            ui.ctx().request_repaint_after(FLASH);
        }
    }

    /// Save As is an export in mergetool mode, so name the effect rather than
    /// suggesting that it retargets Git's canonical MERGED file.
    fn alternate_result_save_label(&self) -> &'static str {
        if self.mergetool.is_some() {
            "Export copy…"
        } else {
            "Save as…"
        }
    }

    /// The ways out of the feature: the clipboard, a file, or somewhere else.
    fn result_controls(&self, ui: &mut egui::Ui, t: &Tokens, i: usize, act: &mut BandActions) {
        let has_text = !self.panels[i].text.is_empty();
        let first_save = self.result_save_target(i).is_none();
        if ui::primary(
            ui,
            t,
            if first_save { "Save…" } else { "Save" },
            keys::save_label(),
            true,
        ) {
            act.save = Some(first_save);
        }
        if ui::ghost_enabled(ui, "Copy", has_text)
            .on_hover_text("Copy the whole result to the clipboard")
            .clicked()
        {
            act.copy = true;
        }
        let menu = egui::Button::new(RichText::new("⋯").color(t.text_secondary))
            .frame_when_inactive(false)
            .corner_radius(radius::CHIP)
            .min_size(Vec2::splat(26.0));
        let (response, _) = egui::containers::menu::MenuButton::from_button(menu).ui(ui, |ui| {
            if !first_save && ui.button(self.alternate_result_save_label()).clicked() {
                act.save = Some(true);
                ui.close();
            }
            ui.label(ui::micro("place").color(t.text_muted));
            for placement in ResultPlacement::ALL {
                let on = self.settings.result_placement == placement;
                if ui.radio(on, placement.label()).clicked() {
                    act.placement = Some(placement);
                    ui.close();
                }
            }
            ui.separator();
            // Re-seeding lives here because `Combine…` is gone from the strip
            // once a result exists, and starting over from a different panel is a
            // normal thing to want half way through.
            ui.label(ui::micro("start over from").color(t.text_muted));
            for j in 0..self.panels.len() {
                if self.panels[j].result || self.panels[j].text.is_empty() {
                    continue;
                }
                let label = format!("{} · {}", title(j), self.panel_label(j));
                if ui.button(label).clicked() {
                    act.seed = Some(Some(j));
                    ui.close();
                }
            }
            if ui.button("Start empty").clicked() {
                act.seed = Some(None);
                ui.close();
            }
            ui.separator();
            if ui.button("Stop building").clicked() {
                act.stop = true;
                ui.close();
            }
            if self.panels.len() > 2 && ui.button("Remove the result panel").clicked() {
                act.remove = true;
                ui.close();
            }
        });
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                response.enabled(),
                "Result options",
            )
        });
    }

    /// The result, in a band of its own.
    ///
    /// This is the buffer being authored, so it gets a whole edge of the window:
    /// as a column in the panel row it would be one sixth of a 260 px strip. The
    /// band being there at all is also what says the app is building something,
    /// which is a stronger signal than any label.
    fn result_band(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let t = ui::tokens(ui);
        let Some(i) = self.result_panel() else {
            return;
        };
        let identity = self.result_identity_view(i);
        let mut act = BandActions::default();
        let header_height = ui
            .spacing()
            .interact_size
            .y
            .max(ui.text_style_height(&TextStyle::Body) + 12.0);
        // Controls keep their hit bounds; the potentially long destination and
        // status own the flexible lane and scroll without adding another row to
        // the compact result editor.
        egui::containers::Sides::new()
            .shrink_left()
            .height(header_height)
            .show(
                ui,
                |ui| {
                    let identity_scroll = egui::ScrollArea::horizontal()
                        .id_salt("result-identity")
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let scroll_id = ui.unique_id();
                            Self::mark_scroll_view(
                                ctx,
                                scroll_id,
                                "Result status and destination",
                                None,
                            );
                            ui.horizontal(|ui| Self::result_identity(ui, &t, &identity));
                            scroll_id
                        });
                    Self::mark_scroll_view(
                        ctx,
                        identity_scroll.inner,
                        "Result status and destination",
                        Some(identity_scroll.inner_rect),
                    );
                },
                |ui| self.result_controls(ui, &t, i, &mut act),
            );
        ui.add_space(6.0);
        egui::ScrollArea::both()
            .id_salt("result-band")
            .auto_shrink([false, false])
            .min_scrolled_height(0.0)
            .max_height(whole_rows(ui, EDITOR_PAD))
            .show(ui, |ui| {
                let editor_name = format!("Result editor, {}", self.panel_label(i));
                let response = ui.add(
                    egui::TextEdit::multiline(&mut self.panels[i].text)
                        // Addressable, so a take can clear the field's own undo
                        // history rather than leave it describing a text that no
                        // longer exists.
                        .id(result_edit_id(i))
                        .font(TextStyle::Monospace)
                        .frame(Frame::new().inner_margin(Margin::symmetric(8, 6)))
                        .background_color(t.surface_sunken)
                        .desired_width(f32::INFINITY)
                        .desired_rows(6)
                        .hint_text("Result editor — take differences from the diff, or type here"),
                );
                ui.ctx().accesskit_node_builder(response.id, |node| {
                    node.set_label(editor_name);
                });
                if self.focus_panel == Some(i) {
                    response.request_focus();
                    self.focus_panel = None;
                }
                if response.has_focus() {
                    self.focused = i;
                    ui.painter().rect_stroke(
                        response.rect,
                        radius::CONTROL,
                        Stroke::new(2.0, t.accent),
                        egui::StrokeKind::Inside,
                    );
                }
                if response.changed() {
                    self.result_edited(i);
                }
            });
        if let Some(ask) = act.save {
            self.save_result(ask);
        }
        if act.copy {
            self.copy_result(ctx);
        }
        if let Some(placement) = act.placement {
            self.settings.result_placement = placement;
        }
        if let Some(from) = act.seed {
            self.request_destructive(DestructiveAction::Reseed(from));
        }
        if act.stop {
            self.stop_building();
        }
        if act.remove {
            self.request_destructive(DestructiveAction::Remove(i));
        }
    }

    fn stale_pill(&self, ui: &mut egui::Ui, t: &Tokens) {
        let (reference, shown) = self.pair();
        let text = if self.panels[reference].disk_stale || self.panels[shown].disk_stale {
            format!("Reload failed — {} to retry", keys::compare_label())
        } else if self.failed.as_ref() == Some(&self.current_key()) {
            format!("Render failed — {} to retry", keys::compare_label())
        } else if self.in_flight.is_some() {
            "Re-rendering…".to_string()
        } else if self.auto_renders() {
            "Out of date".to_string()
        } else {
            format!("Out of date — {} to re-render", keys::compare_label())
        };
        let bounds = ui.min_rect().intersect(ui.clip_rect()).shrink(8.0);
        if bounds.height() < ui.text_style_height(&TextStyle::Small) + 12.0
            || bounds.width() < 40.0
        {
            return;
        }
        // This overlays the diff without advancing its layout. A foreground
        // Area escaped the diff's clip when a failure banner left little room,
        // drawing the stale state over the result editor below it.
        let mut overlay = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("stale")
                .max_rect(bounds)
                .layout(Layout::right_to_left(Align::Min)),
        );
        overlay.set_clip_rect(bounds);
        Frame::new()
            .fill(t.surface_overlay)
            .stroke(Stroke::new(1.0, t.border_strong))
            .corner_radius(radius::CHIP)
            .inner_margin(Margin::symmetric(10, 5))
            .show(&mut overlay, |ui| {
                // Not selectable: it is drawn after the diff, and the diff's
                // copy mount relies on nothing selectable coming after it --
                // see `render::PreparedLayout::mount_plan`.
                ui.add(
                    egui::Label::new(ui::small(text).color(t.text_secondary))
                        .truncate()
                        .selectable(false),
                );
            });
    }

    fn no_difference(&self, ui: &mut egui::Ui, t: &Tokens) {
        let (a, b) = self.pair();
        let lines = self.panels[b].line_count;
        if self.panels[a].is_empty() && self.panels[b].is_empty() {
            ui::empty_state(
                ui,
                t,
                "Nothing to compare yet",
                "Both panels are empty.",
                &[],
            );
            return;
        }
        if self.merging() {
            ui::identical(
                ui,
                t,
                &format!(
                    "Your result already matches {} — {lines} line{}. Take from another \
                     panel, or save it.",
                    self.panel_label(b),
                    if lines == 1 { "" } else { "s" }
                ),
            );
            return;
        }
        // An ignore that turns a difference into "no differences" has to say so
        // here above all: this is the screen someone reads as "these are the
        // same file".
        let qualifier = match self.effective_options().ignoring() {
            Some(what) => format!(" — {what}"),
            None => String::new(),
        };
        ui::identical(
            ui,
            t,
            &format!(
                "{} and {} are identical — {lines} line{}{qualifier}.",
                self.panel_label(a),
                self.panel_label(b),
                if lines == 1 { "" } else { "s" }
            ),
        );
    }

    fn stale_empty_diff(&self, ui: &mut egui::Ui, t: &Tokens) {
        ui::empty_state(
            ui,
            t,
            "Comparison out of date",
            "The panels changed after the last comparison.",
            &[],
        );
    }

    fn nothing_yet(&mut self, ui: &mut egui::Ui, t: &Tokens) {
        if self.mergetool_load_failed {
            ui::empty_state(
                ui,
                t,
                "Git merge unavailable",
                "A Git input could not be read. Close this window and retry the merge; the conflict remains unresolved.",
                &[],
            );
            return;
        }
        // Before "Ready to compare": there is no comparison to be ready for, and
        // the first-run text below would read as "this file is empty".
        if let Some(name) = self.pair_not_text() {
            ui::empty_state(
                ui,
                t,
                "Not a text file",
                &format!(
                    "{name} is not text. Git reports it as changed; delgui compares text and \
                     cannot show it."
                ),
                &[],
            );
            return;
        }
        let (a, b) = self.pair();
        if !self.panels[a].is_empty() || !self.panels[b].is_empty() {
            if self.in_flight.is_some() {
                ui::empty_state(ui, t, "Comparing…", "Preparing the differences between these panels.", &[]);
            } else {
                let body = if self.auto_renders() {
                    "Choose Compare to see the differences between these panels."
                } else {
                    "Automatic comparison is paused for large inputs. Choose Compare to see the differences."
                };
                ui::empty_state(ui, t, "Ready to compare", body, &[(keys::compare_label(), "compare")]);
            }
            return;
        }
        let open_help = ui::getting_started(
            ui,
            t,
            "Nothing to compare yet",
            // Where "drop a file onto a panel" now lives. It was a row in the
            // list below, keyed on the word `paste` -- set in the chord style,
            // so a verb was drawn as a key you could press.
            "Put text in two panels, or drop a file onto one, and delgui will diff \
             them with the real delta binary.",
            &[
                (keys::paste_panel_label(), "paste into a new panel"),
                (keys::compare_label(), "compare"),
            ],
            // A link, so the screen that names the overlay also opens it: the
            // `?` in the toolbar is the only other way in without the chord.
            (keys::help_label(), "keyboard shortcuts"),
            // The baseline is the app's one idea a newcomer cannot guess, and the
            // letter chip that sets it looks like a label until it is clicked.
            "Click a panel's letter to make it the baseline the others are compared against.",
        );
        if open_help {
            self.show_help = true;
        }
    }

    // ---- settings --------------------------------------------------------

    fn settings_drawer(&mut self, ui: &mut egui::Ui) {
        let t = ui::tokens(ui);
        let drawer_width = ui.available_width().min(ui.clip_rect().width());
        // What the scroll area reserves for its own bar, asked for rather than
        // guessed: the 8 that used to sit here was only safe because the theme
        // asks for a floating bar, whose allowance is 6.
        let content_width = (drawer_width - ui.spacing().scroll.allocated_width()).max(1.0);
        egui::ScrollArea::both()
            .id_salt("settings-drawer-scroll")
            .max_width(drawer_width)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Keep ordinary rows on the drawer width. At the maximum UI
                // font, indivisible native controls may still be wider; the
                // horizontal axis is enabled as a last-resort path to them.
                ui.set_width(content_width);
                // Measured here rather than at each row: every `ui::field`
                // below is a direct child of this `Ui`, so `available_width` is
                // the same at this point as it is at each of them -- which is
                // what makes one measurement legitimate for all nine.
                let fields = ui::field_column(ui, SETTINGS_FIELDS);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Settings").text_style(TextStyle::Heading));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui::icon(ui, "×", "Close settings", None)
                            .on_hover_text("Close settings")
                            .clicked()
                        {
                            self.show_settings = false;
                        }
                    });
                });
                ui.add_space(12.0);

                // Section names are lower case, like every other `ui::micro`
                // tag: it uppercases them for display either way.
                ui::section(ui, &t, "appearance");
                let mut theme = self.settings.theme;
                let options: Vec<(ThemeChoice, &str)> =
                    ThemeChoice::ALL.iter().map(|c| (*c, c.label())).collect();
                ui::field(ui, &t, fields, "Theme", |ui| {
                    ui::choice(ui, &t, "Appearance theme", &mut theme, &options, |_| None);
                });
                self.settings.theme = theme;

                let catalog_ready = self.catalog_started && self.catalog_rx.is_none();
                ui::field(ui, &t, fields, "Interface", |ui| {
                    self.font_combo(ui, false, catalog_ready);
                });
                ui::field(ui, &t, fields, "Interface size", |ui| {
                    ui.spacing_mut().slider_width = 112.0;
                    ui::slider_visuals(ui, &t);
                    let response = ui.add(
                        egui::Slider::new(&mut self.settings.ui_pt, UI_PT).suffix(" pt"),
                    );
                    response.ctx.accesskit_node_builder(response.id, |node| {
                        node.set_label("Interface font size");
                    });
                });
                ui.add_space(6.0);
                ui::field(ui, &t, fields, "Diff", |ui| {
                    self.font_combo(ui, true, catalog_ready);
                });
                ui::field(ui, &t, fields, "Diff size", |ui| {
                    ui.spacing_mut().slider_width = 112.0;
                    ui::slider_visuals(ui, &t);
                    let response = ui.add(
                        egui::Slider::new(&mut self.settings.mono_pt, MONO_PT).suffix(" pt"),
                    );
                    response.ctx.accesskit_node_builder(response.id, |node| {
                        node.set_label("Diff font size");
                    });
                });
                if let Some(p) = self.probe {
                    if !p.fixed_pitch {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(
                                "That font is not monospaced. delta lays its output out in \
                             columns, so the diff will not line up.",
                            )
                            .color(t.warning),
                        );
                    } else if !p.cjk_aligns() {
                        ui.add_space(6.0);
                        ui.label(
                            ui::small(
                                "No double-width CJK in this font, so lines containing CJK will \
                             drift. delta pads them to two columns.",
                            )
                            .color(t.text_muted),
                        );
                    }
                }

                ui.add_space(16.0);
                let mut dirty = false;
                ui::section(ui, &t, "syntax");
                ui::field(ui, &t, fields, "Theme", |ui| {
                    let automatic = if self.opts.inherit_gitconfig {
                        "from your gitconfig"
                    } else {
                        "delta default"
                    };
                    let current = self
                        .opts
                        .syntax_theme
                        .clone()
                        .unwrap_or_else(|| automatic.into());
                    let combo = egui::ComboBox::from_id_salt("syntax-theme")
                        .selected_text(current)
                        .width(ui::control_width(ui))
                        .show_ui(ui, |ui| {
                            dirty |= ui
                                .selectable_value(
                                    &mut self.opts.syntax_theme,
                                    None,
                                    automatic,
                                )
                                .changed();
                            for (name, dark) in &self.themes {
                                let label =
                                    format!("{name}  ·  {}", if *dark { "dark" } else { "light" });
                                dirty |= ui
                                    .selectable_value(
                                        &mut self.opts.syntax_theme,
                                        Some(name.clone()),
                                        label,
                                    )
                                    .changed();
                            }
                        });
                    ui.ctx().accesskit_node_builder(combo.response.id, |node| {
                        node.set_label("Syntax theme");
                    });
                });
                // A syntax theme built for the other appearance is legible only by
                // accident: it sets the code colours, while --light/--dark sets the
                // ground they land on.
                if let Some(name) = &self.opts.syntax_theme {
                    let dark_theme = self.themes.iter().find(|(n, _)| n == name).map(|(_, d)| *d);
                    if let Some(dark) = dark_theme
                        && dark != t.dark
                    {
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{name} is a {} theme.",
                                    if dark { "dark" } else { "light" }
                                ))
                                .color(t.warning),
                            );
                            if ui::ghost(
                                ui,
                                if dark {
                                    "Switch to dark"
                                } else {
                                    "Switch to light"
                                },
                            )
                            .clicked()
                            {
                                self.settings.theme = if dark {
                                    ThemeChoice::Dark
                                } else {
                                    ThemeChoice::Light
                                };
                            }
                        });
                    }
                }

                ui.add_space(16.0);
                ui::section(ui, &t, "differences");
                let merging = self.merging();
                ui::field(ui, &t, fields, "Show", |ui| {
                    let options: Vec<(Context, &str)> =
                        Context::ALL.iter().map(|c| (*c, c.label())).collect();
                    dirty |= ui::choice(
                        ui,
                        &t,
                        "Show context",
                        &mut self.settings.context,
                        &options,
                        |c| {
                            Some(match c {
                                Context::Tight => {
                                    "Only the changed lines, so each separate change is its own \
                                     difference."
                                }
                                Context::Normal => {
                                    "Three unchanged lines around each change, git's own default."
                                }
                                Context::Whole => "The entire file, with the changes marked.",
                            })
                        },
                    );
                });
                ui::field(ui, &t, fields, "Whitespace", |ui| {
                    dirty |= ui::choice(
                        ui,
                        &t,
                        "Whitespace",
                        &mut self.opts.whitespace,
                        &[
                            (Whitespace::Exact, "Exact"),
                            (Whitespace::Amount, "Ignore amount"),
                            (Whitespace::All, "Ignore all"),
                        ],
                        |w| {
                            Some(match w {
                                Whitespace::Exact => {
                                    "Every change to whitespace is a difference. Git's default."
                                }
                                Whitespace::Amount => {
                                    "Passes -b. Changed indentation and trailing spaces are not \
                                     differences, but space added where there was none still is."
                                }
                                Whitespace::All => {
                                    "Passes -w. Whitespace is never a difference, indentation \
                                     included."
                                }
                            })
                        },
                    );
                });
                dirty |= ui
                    .checkbox(&mut self.opts.ignore_blank_lines, "Ignore blank lines")
                    .on_hover_text(
                        "Passes --ignore-blank-lines. A change that only adds or removes blank \
                         lines is not a difference.",
                    )
                    .changed();
                dirty |= ui
                    .checkbox(
                        &mut self.opts.ignore_cr_at_eol,
                        "Ignore Windows line endings",
                    )
                    .on_hover_text(
                        "A file saved with CRLF differs from the same file saved with LF on \
                         every single line.",
                    )
                    .changed();
                ui::field(ui, &t, fields, "Ignore lines matching", |ui| {
                    const HINT: &str = "Passes --ignore-matching-lines. A change whose lines \
                                        all match this regular expression, such as a timestamp \
                                        or a build number, is not a difference. Applied when \
                                        you leave the field.";
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.settings.ignore_matching)
                            .desired_width(ui::control_width(ui))
                            .hint_text("regular expression"),
                    );
                    ui.ctx().accesskit_node_builder(response.id, |node| {
                        node.set_label("Ignore lines matching regular expression");
                        node.set_description(HINT);
                    });
                    let response = response.on_hover_text(HINT);
                    // On losing focus, not on every keystroke: a half-typed
                    // pattern is usually not a valid one, and git refuses the
                    // whole diff over it.
                    dirty |= response.lost_focus();
                });
                if merging {
                    ui.add_space(6.0);
                    ui.label(
                        ui::small(
                            "While a result is being built these are off: a take copies a \
                             difference's lines exactly, so nothing may be left out of one.",
                        )
                        .color(t.text_muted),
                    );
                }

                ui.add_space(16.0);
                ui::section(ui, &t, "delta");
                // Here rather than under "differences": this is a delta flag and
                // it colours part of a changed line, where everything in that
                // section decides which lines are changed at all. Which is also
                // why it needs no merge-mode exception -- it cannot make
                // `merge::verify` false.
                ui::field(ui, &t, fields, "Highlight", |ui| {
                    use delgui_core::delta::Granularity;
                    dirty |= ui::choice(
                        ui,
                        &t,
                        "Highlight",
                        &mut self.opts.granularity,
                        &crate::settings::GRANULARITIES,
                        |g| {
                            Some(match g {
                                Granularity::Character => {
                                    "Only the characters that differ are picked out, so a \
                                     one-character change is hard to miss."
                                }
                                Granularity::Word => {
                                    "A changed word is marked whole. delta's own default."
                                }
                                Granularity::Line => {
                                    "Nothing is picked out within a line: removed and added \
                                     lines are coloured whole."
                                }
                            })
                        },
                    );
                });
                dirty |= ui
                    .checkbox(&mut self.opts.hunk_headers, "Hunk headers")
                    .on_hover_text(
                        "delta's boxed line number above each hunk. Worth having on a long \
                     diff, redundant on two pasted buffers.",
                    )
                    .changed();
                if self.merging() {
                    ui.label(
                        ui::small(
                            "While a result is being built, each hunk header is replaced by \
                             the control that takes it.",
                        )
                        .color(t.text_muted),
                    );
                }
                let inherit_changed = ui
                    .checkbox(&mut self.opts.inherit_gitconfig, "Use my [delta] gitconfig")
                    .on_hover_text(
                        "Off passes --no-gitconfig, which is the only way to get output that \
                     does not depend on your gitconfig or working directory.",
                    )
                    .changed();
                if inherit_changed {
                    if self.opts.inherit_gitconfig {
                        self.resume_gitconfig();
                    } else {
                        self.set_aside_features();
                    }
                    dirty = true;
                }

                if !self.opts.inherit_gitconfig {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "Gitconfig inheritance is off. Config-defined feature presets are disabled.",
                        )
                        .color(t.text_muted),
                    );
                } else if self.gitconfig.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "No [delta] section in your gitconfig, so delgui is using \
                         delta's own defaults.",
                        )
                        .color(t.text_muted),
                    );
                } else {
                    let names = self.gitconfig.selectable_features();
                    if !names.is_empty() {
                        ui.add_space(8.0);
                        ui.label(ui::micro("features from your gitconfig").color(t.text_muted));
                        for name in names {
                            let mut on = self.features.contains(&name);
                            let hover = self
                                .gitconfig
                                .features
                                .get(&name)
                                .map(|s| {
                                    s.iter()
                                        .map(|(k, v)| format!("{k} = {v}"))
                                        .collect::<Vec<_>>()
                                        .join("\n")
                                })
                                .unwrap_or_else(|| "a preset built into delta".into());
                            if ui.checkbox(&mut on, &name).on_hover_text(hover).changed() {
                                if on {
                                    self.features.insert(name.clone());
                                    // A preset can force a view mode too.
                                    self.adopt_inherited_view_modes();
                                } else {
                                    self.features.remove(&name);
                                }
                                dirty = true;
                            }
                        }
                    }
                    if !self.gitconfig.sources.is_empty() {
                        ui.add_space(6.0);
                        for src in &self.gitconfig.sources {
                            ui.label(ui::small(src.display().to_string()).color(t.text_muted));
                        }
                    }
                }

                ui.add_space(16.0);
                ui::section(ui, &t, "render pipeline");
                let argv = self.command_line();
                Frame::new()
                    .fill(t.surface_sunken)
                    .stroke(Stroke::new(1.0, t.border_subtle))
                    .corner_radius(radius::CONTROL)
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(ui::chord(argv.clone()).color(t.text_secondary))
                                .selectable(true)
                                .wrap(),
                        );
                    });
                ui.add_space(6.0);
                if ui::ghost(ui, "Copy pipeline shape").clicked() {
                    ui.ctx().copy_text(argv);
                }
                ui.label(
                    ui::small(
                        "/dev/fd/N marks private in-memory snapshots; this diagnostic shape is not a directly runnable command.",
                    )
                    .color(t.text_muted),
                );

                ui.add_space(16.0);
                ui.label(ui::small(self.delta.version_string.clone()).color(t.text_muted));
                ui.label(
                    ui::small(
                        "Comparisons use private snapshots. Only an explicit Save writes a result to disk.",
                    )
                    .color(t.text_muted),
                );

                if dirty {
                    self.touch();
                }
            });
    }

    /// The shape of the owned Git-to-delta pipeline. Snapshot descriptors are
    /// deliberately placeholders: exposing a process-local descriptor as a
    /// supposedly runnable command would be less truthful than naming it.
    fn command_line(&self) -> String {
        let options = self.effective_options();
        let git = options
            .git_diff_args()
            .into_iter()
            .chain(["/dev/fd/N".into(), "/dev/fd/N".into()])
            .map(|word| shell_quote(&word))
            .collect::<Vec<_>>()
            .join(" ");
        let delta = options
            .to_args()
            .into_iter()
            .map(|word| shell_quote(&word))
            .collect::<Vec<_>>()
            .join(" ");
        format!("git {git} | delta {delta}")
    }

    fn font_combo(&mut self, ui: &mut egui::Ui, mono: bool, ready: bool) {
        /// What `None` actually selects, said the same way in both pickers.
        ///
        /// It used to read "Default" in the interface picker, which was the one
        /// label it could not be: `Settings::default` sets `ui_font` to
        /// [`fonts::default_ui_face`] -- the system font -- while `None` means
        /// egui's bundled families with `Hack` pushed to the *front* of the
        /// proportional chain (`fonts::definitions`). Picking "Default" therefore
        /// put every label, heading and button in the app into a monospace face,
        /// which is the opposite of the default and reads as an unfinished app.
        /// The real default is reachable by name: `fonts::scan` lists the same
        /// face as "System Font", and it compares equal, so it shows as selected.
        const BUNDLED: &str = "Hack (bundled)";

        let current = if mono {
            self.settings.mono_font.clone()
        } else {
            self.settings.ui_font.clone()
        };
        let label = current
            .as_ref()
            .map(|f| f.family.clone())
            .unwrap_or_else(|| BUNDLED.into());
        let salt = if mono { "font-mono" } else { "font-ui" };
        let combo = egui::ComboBox::from_id_salt(salt)
            .selected_text(label)
            .width(ui::control_width(ui))
            .show_ui(ui, |ui| {
                let mut pick: Option<Option<(Face, Option<Face>)>> = None;
                if ui.selectable_label(current.is_none(), BUNDLED).clicked() {
                    pick = Some(None);
                }
                if !ready {
                    ui.label(ui::small("Looking for installed fonts…"));
                }
                for family in &self.catalog {
                    let selected = current.as_ref() == Some(&family.regular);
                    if ui.selectable_label(selected, family.name()).clicked() {
                        pick = Some(Some((family.regular.clone(), family.strong.clone())));
                    }
                }
                if let Some(choice) = pick {
                    match (mono, choice) {
                        (true, c) => self.settings.mono_font = c.map(|(r, _)| r),
                        (false, Some((regular, strong))) => {
                            self.settings.ui_font = Some(regular);
                            self.settings.ui_font_strong = strong;
                        }
                        (false, None) => {
                            self.settings.ui_font = None;
                            self.settings.ui_font_strong = None;
                        }
                    }
                }
            });
        ui.ctx().accesskit_node_builder(combo.response.id, |node| {
            node.set_label(if mono { "Diff font" } else { "Interface font" });
        });
    }

    /// Saving the starting text can be intentional, but must not silently
    /// resolve Git's conflict before the user has made that choice.
    fn seed_save_modal(&mut self, ctx: &egui::Context) {
        let Some((path, explicit_destination)) = self.seed_save.clone() else { return };
        // This modal takes the quit guard's drawing slot. Native window/menu
        // closes still need cancelling while the save decision is pending.
        if ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let t = Tokens::of(ctx.theme());
        let modal_id = egui::Id::new("save-unchanged-result");
        let (width, height) = Self::modal_dimensions(ctx);
        let mut confirm = false;
        let mut cancel = false;
        let mut safe_control = None;
        let response = egui::Modal::new(modal_id)
            .frame(Frame::new().fill(t.surface_overlay)
                .stroke(Stroke::new(1.0, t.border_strong))
                .corner_radius(egui::CornerRadius::same(12))
                .inner_margin(Margin::same(24)))
            .backdrop_color(t.modal_backdrop)
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.label(RichText::new("Save unchanged result?").text_style(TextStyle::Heading));
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .id_salt("seed-save-details")
                    .max_height((height - 168.0).max(72.0))
                    .show(ui, |ui| {
                        Self::mark_scroll_view(ctx, ui.unique_id(), "Unchanged result details", None);
                        ui.label("Nothing has been taken yet, and the result still matches its starting text. Saving to Git's target replaces the conflict with this unchanged text and marks it resolved.");
                    });
                ui.add_space(16.0);
                ui.horizontal_wrapped(|ui| {
                    confirm = ui::ghost(ui, "Save unchanged result").clicked();
                    safe_control = Some(ui.next_auto_id());
                    cancel = ui::primary(ui, &t, "Cancel", "Esc", true);
                });
            });
        Self::mark_modal(ctx, &response.response, egui::accesskit::Role::AlertDialog,
            "Save unchanged result?");
        if let Some(safe_control) = safe_control {
            self.enter_modal_focus(ctx, modal_id, safe_control, None);
        }
        if confirm || cancel || response.should_close() {
            self.seed_save = None;
            self.leave_modal_focus(ctx, modal_id);
            if confirm && self.result_panel().is_some_and(|i| self.write_result_to(i, path, explicit_destination)) {
                if self.quit_after_seed_save {
                    self.closing = true;
                    self.quit_guard = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else if let Some(action) = self.destructive.take() {
                    self.apply_destructive(action);
                }
            }
            self.quit_after_seed_save = false;
        }
    }

    fn destructive_modal(&mut self, ctx: &egui::Context) {
        let Some(action) = self.destructive.as_ref() else {
            self.restore_pending_modal_focus(ctx);
            return;
        };
        let affected = self.affected_panels(action);
        let names = affected
            .iter()
            .filter(|&&i| self.panel_has_unsaved_content(i))
            .map(|&i| format!("{} · {}", title(i), self.panel_label(i)))
            .collect::<Vec<_>>()
            .join(", ");
        let (heading, verb, explanation) = match action {
            DestructiveAction::LoadFiles(loads) => (
                "Replace unsaved panel contents?",
                if loads.len() == 1 {
                    "Replace panel"
                } else {
                    "Replace panels"
                },
                "Opening the selected file will replace text that exists only in delgui.",
            ),
            DestructiveAction::Reload(_) => (
                "Discard edits and reload?",
                "Discard and reload",
                "Reloading from disk will replace the edits currently in this panel.",
            ),
            DestructiveAction::Clear(_) => (
                "Clear unsaved panel contents?",
                "Clear panel",
                "Clearing removes text that has not been saved anywhere.",
            ),
            DestructiveAction::Remove(_) => (
                "Remove a panel with unsaved contents?",
                "Remove panel",
                "Removing this panel also removes text that has not been saved anywhere.",
            ),
            DestructiveAction::Reseed(_) => (
                "Start the result over?",
                "Start over",
                "Starting over replaces the current result and clears its take history.",
            ),
        };
        let result_affected = self
            .result_panel()
            .is_some_and(|i| self.panels[i].dirty && affected.contains(&i));
        let t = Tokens::of(ctx.theme());
        let mut confirm = false;
        let mut cancel = false;
        let mut save_first = false;
        let modal_id = egui::Id::new("destructive-confirmation");
        let mut safe_control = None;
        let (modal_width, modal_height) = Self::modal_dimensions(ctx);
        let response = egui::Modal::new(modal_id)
            .frame(
                Frame::new()
                    .fill(t.surface_overlay)
                    .stroke(Stroke::new(1.0, t.border_strong))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(Margin::same(24)),
            )
            .backdrop_color(t.modal_backdrop)
            .show(ctx, |ui| {
                ui.set_width(modal_width);
                ui.set_max_height(modal_height);
                ui.label(RichText::new(heading).text_style(TextStyle::Heading));
                ui.add_space(8.0);
                let details = egui::ScrollArea::vertical()
                    .id_salt("destructive-details")
                    .auto_shrink([false, true])
                    // The remaining budget covers a wrapped two-row footer at
                    // the maximum interface font plus its surrounding gaps.
                    .max_height((modal_height - 168.0).max(72.0))
                    .show(ui, |ui| {
                        let scroll_id = ui.unique_id();
                        Self::mark_scroll_view(
                            ctx,
                            scroll_id,
                            "Destructive action details",
                            None,
                        );
                        ui.label(RichText::new(explanation).color(t.text_secondary));
                        if !names.is_empty() {
                            ui.add_space(6.0);
                            ui.label(RichText::new(names).color(t.warning));
                        }
                        scroll_id
                    });
                Self::mark_scroll_view(
                    ctx,
                    details.inner,
                    "Destructive action details",
                    Some(details.inner_rect),
                );
                ui.add_space(16.0);
                ui.horizontal_wrapped(|ui| {
                    if result_affected && ui::ghost(ui, "Save result, then continue").clicked() {
                        save_first = true;
                    }
                    if ui::ghost(ui, verb).clicked() {
                        confirm = true;
                    }
                    safe_control = Some(ui.next_auto_id());
                    if ui::primary(ui, &t, "Cancel", "Esc", true) {
                        cancel = true;
                    }
                });
            });
        Self::mark_modal(
            ctx,
            &response.response,
            egui::accesskit::Role::AlertDialog,
            heading,
        );
        if let Some(safe_control) = safe_control {
            let restore_focus = self.destructive_restore_focus.take();
            self.enter_modal_focus(ctx, modal_id, safe_control, restore_focus);
        }
        if save_first && self.save_result(false) {
            confirm = true;
        }
        if confirm {
            if let Some(action) = self.destructive.take() {
                self.apply_destructive(action);
            }
        } else if cancel || response.should_close() {
            self.destructive = None;
        }
        if self.destructive.is_none() {
            self.leave_modal_focus(ctx, modal_id);
        }
    }

    /// Decide a close request without drawing anything, and say whether it was
    /// held: it is while any panel holds work that exists only in this process,
    /// or Git's merge is not saved. `quit_guard` draws the prompt.
    ///
    /// Separate from drawing because eframe skips `ui` for a minimized or
    /// covered window and decides the request on what `logic` sent alone
    /// (`update_logic_only`), then drops it: the frame that draws the window
    /// again never sees it.
    fn hold_close_request(&mut self, ctx: &egui::Context) -> bool {
        if !ctx.input(|i| i.viewport().close_requested()) {
            self.close_allowed = false;
            return false;
        }
        // `seed_save_modal` takes the quit prompt's place, and cancels for
        // itself only in a frame where it is drawn.
        if self.seed_save.is_some() {
            self.close_allowed = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            return true;
        }
        let unresolved = self.settle_merge_resolution();
        // A window whose Git inputs never loaded has no result and cannot make
        // one, so "Git merge is not saved" is a question with one answer. Git
        // is still told the conflict stands -- that was stored just above, and
        // is what the exit status is read from.
        let merge_unresolved = unresolved && !self.mergetool_load_failed;
        if self.closing || (self.unsaved_panels().is_empty() && !merge_unresolved) {
            self.close_allowed = true;
            return false;
        }
        self.close_allowed = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        self.show_help = false;
        self.destructive = None;
        self.quit_guard = true;
        // Asked as the prompt opens rather than on every frame it is up:
        // answering reads Git's file.
        self.quit_target_changed = merge_unresolved && self.merge_target_changed_outside();
        true
    }

    /// The prompt for a close request `hold_close_request` held. Result
    /// contents can be saved; other panels still require an explicit discard
    /// decision.
    fn quit_guard(&mut self, ctx: &egui::Context) {
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        // Re-check when `logic` did not already hold this frame's close, so an
        // edit drawn in this frame still holds it without duplicating the disk
        // check or `CancelClose`.
        if !std::mem::take(&mut self.close_held_in_logic) {
            self.hold_close_request(ctx);
        }
        let unsaved = self.unsaved_panels();
        // As `hold_close_request` decides it.
        let merge_unresolved = self.merge_unresolved() && !self.mergetool_load_failed;
        if !self.quit_guard {
            self.restore_pending_modal_focus(ctx);
            return;
        }
        if unsaved.is_empty() && !merge_unresolved {
            self.quit_guard = false;
            self.leave_modal_focus(ctx, egui::Id::new("quit-guard"));
            return;
        }
        let result = self
            .result_panel()
            .filter(|i| unsaved.contains(i));
        let has_result = self.result_panel().is_some();
        let other_unsaved = unsaved.iter().any(|i| Some(*i) != result);
        // Saving to Git's target would be refused, so it is not offered: the
        // button used to be the highlighted choice and do nothing, with the
        // refusal in a banner behind this prompt.
        let target_changed = merge_unresolved && self.quit_target_changed;
        let t = Tokens::of(ctx.theme());
        let mut discard = false;
        let mut keep = false;
        let mut save_and_quit = false;
        let mut save_result = false;
        let modal_id = egui::Id::new("quit-guard");
        let mut safe_control = None;
        let save_shortcut = ctx.input(|input| keys::pressed(input).contains(&Action::SaveResult));
        let (modal_width, modal_height) = Self::modal_dimensions(ctx);
        let response = egui::Modal::new(modal_id)
            .frame(
                Frame::new()
                    .fill(t.surface_overlay)
                    .stroke(Stroke::new(1.0, t.border_strong))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(Margin::same(24)),
            )
            .backdrop_color(t.modal_backdrop)
            .show(ctx, |ui| {
                ui.set_width(modal_width);
                ui.set_max_height(modal_height);
                ui.label(
                    RichText::new(if merge_unresolved {
                        "Git merge is not saved"
                    } else {
                        "Unsaved panel contents"
                    })
                    .text_style(TextStyle::Heading),
                );
                ui.add_space(8.0);
                let details = egui::ScrollArea::vertical()
                    .id_salt("quit-details")
                    .auto_shrink([false, true])
                    .max_height((modal_height - 168.0).max(72.0))
                    .show(ui, |ui| {
                        let scroll_id = ui.unique_id();
                        Self::mark_scroll_view(ctx, scroll_id, "Unsaved work details", None);
                        if merge_unresolved {
                            let target = self
                                .mergetool
                                .as_ref()
                                .map(|tool| tool.merged.display().to_string())
                                .unwrap_or_default();
                            ui.label(
                                RichText::new(if target_changed {
                                    format!(
                                        "Git's file {target} changed on disk, so saving this result there would overwrite that change. Keep working and use Export copy… to keep the result, or quit unresolved; the mergetool then reports failure."
                                    )
                                } else {
                                    format!(
                                        "Git's target has not been saved: {target}. Quitting unresolved makes the mergetool report failure."
                                    )
                                })
                                .color(t.text_secondary),
                            );
                            if other_unsaved {
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(format!(
                                        "{} other panel{} also contain unsaved text or edits.",
                                        unsaved.len().saturating_sub(usize::from(result.is_some())),
                                        if unsaved.len().saturating_sub(usize::from(result.is_some())) == 1 {
                                            ""
                                        } else {
                                            "s"
                                        },
                                    ))
                                    .color(t.warning),
                                );
                            }
                        } else {
                            ui.label(
                                RichText::new(format!(
                                    "{} panel{} contain{} text or edits that exist only in delgui.",
                                    unsaved.len(),
                                    if unsaved.len() == 1 { "" } else { "s" },
                                    if unsaved.len() == 1 { "s" } else { "" },
                                ))
                                .color(t.text_secondary),
                            );
                        }
                        ui.add_space(6.0);
                        let names = unsaved.iter()
                            .map(|&i| format!("{} · {}", title(i), self.panel_label(i)))
                            .collect::<Vec<_>>().join(", ");
                        if !names.is_empty() {
                            ui.label(RichText::new(names).color(t.warning));
                        }
                        scroll_id
                    });
                Self::mark_scroll_view(
                    ctx,
                    details.inner,
                    "Unsaved work details",
                    Some(details.inner_rect),
                );
                ui.add_space(16.0);
                ui.horizontal_wrapped(|ui| {
                    if target_changed {
                        // Nothing to save to; the text above says why.
                    } else if merge_unresolved && !other_unsaved && has_result {
                        if ui::primary(
                            ui,
                            &t,
                            "Save to Git target and quit",
                            keys::save_label(),
                            true,
                        ) {
                            save_and_quit = true;
                        }
                    } else if merge_unresolved && has_result {
                        if ui::primary(
                            ui,
                            &t,
                            "Save to Git target",
                            keys::save_label(),
                            true,
                        ) {
                            save_result = true;
                        }
                    } else if result.is_some() && !other_unsaved {
                        if ui::primary(ui, &t, "Save and quit", keys::save_label(), true) {
                            save_and_quit = true;
                        }
                    } else if result.is_some() && ui::ghost(ui, "Save result").clicked() {
                        save_result = true;
                    }
                    if ui::ghost(
                        ui,
                        if merge_unresolved {
                            if other_unsaved {
                                "Discard and quit unresolved"
                            } else {
                                "Quit unresolved"
                            }
                        } else {
                            "Discard and quit"
                        },
                    )
                    .clicked()
                    {
                        discard = true;
                    }
                    safe_control = Some(ui.next_auto_id());
                    if ui::ghost(ui, "Keep working").clicked() {
                        keep = true;
                    }
                });
            });
        Self::mark_modal(
            ctx,
            &response.response,
            egui::accesskit::Role::AlertDialog,
            if merge_unresolved {
                "Unresolved Git merge"
            } else {
                "Unsaved panel contents"
            },
        );
        if let Some(safe_control) = safe_control {
            self.enter_modal_focus(ctx, modal_id, safe_control, None);
        }
        if save_shortcut && !target_changed {
            if has_result && !other_unsaved && (merge_unresolved || result.is_some())
            {
                save_and_quit = true;
            } else if has_result && (merge_unresolved || result.is_some()) {
                save_result = true;
            }
        }
        if save_result && !self.save_result(false) {
            // The file can change while the prompt is up, too.
            self.quit_target_changed = merge_unresolved && self.merge_target_changed_outside();
        }
        if save_and_quit {
            if self.save_result(false) {
                self.closing = true;
                self.quit_guard = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if self.seed_save.is_some() {
                self.quit_after_seed_save = true;
            } else {
                self.quit_target_changed = merge_unresolved && self.merge_target_changed_outside();
            }
        }
        if discard {
            self.closing = true;
            self.quit_guard = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // A close request in the same frame as the answer to the last one is a
        // new request, not part of that answer. Which came first cannot be told
        // from inside a frame, and guessing "the answer" drops the request: the
        // prompt it reopened is closed again in the same pass, so the window
        // neither closes nor asks. Leaving the prompt up costs one more click.
        let dismissed = keep || response.should_close();
        if dismissed && !close_requested {
            self.quit_guard = false;
        }
        if !self.quit_guard {
            self.leave_modal_focus(ctx, modal_id);
        }
    }

    fn help_modal(&mut self, ctx: &egui::Context) {
        let modal_id = egui::Id::new("help");
        if !self.show_help {
            self.leave_modal_focus(ctx, modal_id);
            self.restore_pending_modal_focus(ctx);
            return;
        }
        let t = Tokens::of(ctx.theme());
        let content = ctx.content_rect().size();
        let modal_width = (content.x - 64.0).clamp(280.0, 420.0);
        // Account for the frame's 48 points of vertical margin plus the
        // heading/footer. A max on the inner Ui alone otherwise still lets the
        // visible Close action cross the bottom edge at 720×480 and 20 pt.
        let modal_height = (content.y - 112.0).clamp(140.0, 620.0);
        let mut close = false;
        let mut safe_control = None;
        let response = egui::Modal::new(modal_id)
            .frame(
                Frame::new()
                    .fill(t.surface_overlay)
                    .stroke(Stroke::new(1.0, t.border_strong))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(Margin::same(24)),
            )
            .backdrop_color(t.modal_backdrop)
            .show(ctx, |ui| {
                ui.set_width(modal_width);
                ui.set_max_height(modal_height);
                ui.label(RichText::new("Keyboard & gestures").text_style(TextStyle::Heading));
                ui.add_space(12.0);
                // Vertical only, so the contents are as wide as the overlay and
                // a long description wraps inside it. This was a two-way scroll
                // area around a `Grid`, neither of which wraps: the baseline
                // row ended in "compared ag" at the overlay's right edge and
                // the capture notice under the list lost the end of its line.
                egui::ScrollArea::vertical()
                    .id_salt("help-contents")
                    .auto_shrink([false, false])
                    .max_height((modal_height - 92.0).max(100.0))
                    .show(ui, |ui| {
                        ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                            node.set_role(ui::scroll_region_role());
                            node.set_label("Keyboard shortcuts");
                        });
                        const GAP: f32 = 24.0;
                        let rows = keys::help_rows();
                        let chord = |label: &str| {
                            ui::chord(label).color(t.text_primary).background_color(t.surface)
                        };
                        // The chord column is as wide as its widest chord,
                        // measured so that what is left is known before any
                        // description is laid out against it.
                        let chord_width = rows
                            .iter()
                            .map(|row| {
                                egui::WidgetText::from(chord(row.label))
                                    .into_galley(
                                        ui,
                                        Some(egui::TextWrapMode::Extend),
                                        f32::INFINITY,
                                        TextStyle::Body,
                                    )
                                    .size()
                                    .x
                            })
                            .fold(0.0, f32::max)
                            .ceil();
                        ui.spacing_mut().item_spacing = Vec2::new(GAP, 8.0);
                        let mut group = "";
                        for row in rows {
                            if row.group != group {
                                group = row.group;
                                ui.horizontal(|ui| {
                                    ui.set_min_height(22.0);
                                    ui.allocate_space(Vec2::new(chord_width, 0.0));
                                    ui.label(ui::micro(row.group).color(t.text_muted));
                                });
                            }
                            ui.horizontal(|ui| {
                                ui.set_min_height(22.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(chord_width, 22.0),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.set_min_width(chord_width);
                                        ui.label(chord(row.label));
                                    },
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(row.describe).color(t.text_secondary),
                                    )
                                    .wrap(),
                                );
                            });
                        }
                        if let Some(registration) = &self.hotkey {
                            ui.add_space(12.0);
                            let message = match registration {
                                Ok(_) => format!("{} pastes into delgui from anywhere while it runs", crate::hotkey::LABEL),
                                Err(message) => message.clone(),
                            };
                            ui.add(egui::Label::new(ui::small(message).color(t.text_muted)).wrap());
                        }
                    });
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    safe_control = Some(ui.next_auto_id());
                    if ui::primary(ui, &t, "Close", "Esc", true) {
                        close = true;
                    }
                });
            });
        Self::mark_modal(
            ctx,
            &response.response,
            egui::accesskit::Role::Dialog,
            "Keyboard and gestures",
        );
        if let Some(safe_control) = safe_control {
            self.enter_modal_focus(ctx, modal_id, safe_control, None);
        }
        if close || response.should_close() {
            self.show_help = false;
            self.leave_modal_focus(ctx, modal_id);
        }
    }

    /// Outline every panel a drop would land in -- all of them, not just the
    /// one under the cursor, since dropping three files writes three panels.
    fn draw_drop_hint(&self, ctx: &egui::Context, ui: &egui::Ui) {
        if self.modal_active() {
            return;
        }
        let hovering = ctx.input(|i| i.raw.hovered_files.len());
        if hovering == 0 {
            return;
        }
        let t = Tokens::of(ctx.theme());
        for i in self.drop_targets(ctx, hovering) {
            if let Some(rect) = self.panel_rects.get(i) {
                ui.painter().rect_stroke(
                    *rect,
                    radius::CARD,
                    Stroke::new(2.0, t.accent_hover),
                    egui::StrokeKind::Inside,
                );
            }
        }
    }

    /// Debounced work, run once per frame after everything has been drawn.
    fn tick(&mut self, ctx: &egui::Context) {
        self.check_followed_folders(ctx);
        // Re-read only once the writes stop, so a half-written file is never
        // what gets diffed.
        if let Some(at) = self.pending_reload {
            if at.elapsed() >= WATCH_DEBOUNCE {
                self.pending_reload = None;
                let mut reloaded = Vec::new();
                let mut reload_failures = Vec::new();
                for (i, p) in self.panels.iter_mut().enumerate() {
                    // Following a file must not silently destroy typing. An
                    // edited panel keeps its buffer and stops tracking.
                    if p.watch && !p.edited {
                        match p.reload() {
                            Ok(()) => reloaded.push(i),
                            Err(e) => {
                                p.disk_stale = true;
                                reload_failures.push((i, e));
                            }
                        }
                    } else if p.watch && let Some(path) = &p.path {
                        // Not reloaded, but not unnoticed either: say that the
                        // file moved on while the panel kept its edit.
                        p.changed_on_disk = saved_file_stamp(path) != p.loaded;
                    }
                }
                for i in reloaded {
                    self.touch_panel(i);
                }
                if let Some((i, error)) = reload_failures.pop() {
                    eprintln!(
                        "delgui: watched panel {} could not reload; the previous snapshot was kept",
                        title(i),
                    );
                    self.error = Some(format!(
                        "Panel {} could not reload: {error} The previous snapshot is still shown; retry Reload from disk when the file is available.",
                        title(i),
                    ));
                }
                // Reloads happen after drawing. A failed reload starts no
                // render job, so nothing else would repaint its new warning.
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(WATCH_DEBOUNCE);
            }
        }
        let settled = |at: &mut Option<Instant>, wait: Duration| -> bool {
            match *at {
                Some(t) if t.elapsed() >= wait => {
                    *at = None;
                    true
                }
                Some(_) => false,
                None => true,
            }
        };
        let edit_wait = edit_debounce(self.pair_bytes());
        let resized = settled(&mut self.pending_resize, RESIZE_DEBOUNCE);
        let typed = settled(&mut self.pending_edit, edit_wait);
        if !resized {
            ctx.request_repaint_after(RESIZE_DEBOUNCE);
        }
        if !typed {
            ctx.request_repaint_after(edit_wait);
        }
        // Every other change -- a toggle, a tab, a theme -- takes effect on its
        // own. Only the two streams above wait, and only a big pair waits for
        // the user to ask, since delta can take seconds per megabyte of it.
        if self.requested || should_auto_render(resized, typed, self.pair_bytes()) {
            self.schedule(ctx);
        }
    }
}

/// Quote one POSIX shell word. Single quotes suppress every metacharacter; an
/// embedded quote is represented by ending the quote, inserting an escaped
/// quote, and starting it again.
fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

fn moved_cursor(current: usize, len: usize, direction: isize) -> usize {
    debug_assert!(len > 0);
    let current = current.min(len - 1);
    if direction < 0 {
        current.checked_sub(1).unwrap_or(len - 1)
    } else {
        (current + 1) % len
    }
}

fn should_auto_render(resize_settled: bool, edit_settled: bool, pair_bytes: usize) -> bool {
    resize_settled && edit_settled && pair_bytes <= AUTO_RENDER_BYTES
}

/// How far a panel editor's first text row sits below the top of its viewport:
/// the top half of the `TextEdit` frame's `Margin::symmetric(8, 6)`.
///
/// The *top* margin only, deliberately. Row `k` spans
/// `pad + k * row ..= pad + (k + 1) * row`, so a viewport of `pad + n * row`
/// ends exactly where row `n` does. Counting both margins instead leaves the
/// bottom six pixels showing the top six pixels of the row after it, which is
/// the same sliced-glyph artefact one row further down.
const EDITOR_PAD: f32 = 6.0;

/// The tallest a text viewport can be here without ending in half a line.
///
/// A scroll viewport whose height is not `pad + n * row_height` clips its last
/// row through the middle of the glyphs, and a horizontally sliced `}` at the
/// bottom edge of a card reads as a rendering fault rather than as more content
/// below -- which is a bad thing for a diff tool to look like. The leftover
/// becomes padding inside the card, where it is invisible.
fn whole_rows(ui: &egui::Ui, pad: f32) -> f32 {
    // epaint rounds each laid-out row to a physical pixel; the raw font
    // metrics can be fractional (14.53 pt at the default 12.5 pt font).
    let scale = ui.ctx().pixels_per_point();
    let row = (ui.text_style_height(&TextStyle::Monospace) * scale).round() / scale;
    let rows = ((ui.available_height() - pad) / row).floor().max(1.0);
    pad + rows * row
}

fn panel_card_width(available: f32, count: usize) -> f32 {
    let count = count.max(1) as f32;
    ((available - 8.0 * (count - 1.0)) / count).max(280.0)
}

/// How tall the input row starts out, given the height left under the toolbar.
///
/// A share rather than a constant. At a flat 260 a taller window gave every one
/// of those pixels to the diff: at 1130 the panels still showed seven lines of a
/// thirteen-line file while 230 of empty card sat under the diff. The split is
/// draggable and eframe remembers it, so this only decides where it starts --
/// but where it starts is what most people ever see.
fn source_panel_sizes(available: f32) -> (f32, f32, f32) {
    if available < 640.0 {
        // The maximum is intentional. A split remembered from a tall window
        // used to survive a resize to 720×480 and leave a bottom Result plus no
        // central diff at all.
        (130.0, 96.0, 130.0)
    } else {
        // Capped, because past a point the panels are just a text editor with a
        // diff underneath, and the diff is the thing being read.
        (
            (available * 0.3).clamp(260.0, 420.0),
            160.0,
            f32::INFINITY,
        )
    }
}

fn effective_result_placement(width: f32, preferred: ResultPlacement) -> ResultPlacement {
    if width < 760.0 && preferred != ResultPlacement::Bottom {
        ResultPlacement::Bottom
    } else {
        preferred
    }
}

/// How big the result band starts out, given what is left under the pair strip.
///
/// The bottom placement is a share for the same reason the input row is, and it
/// needs one more: this is the buffer being *authored*. At a flat 240 -- minus
/// margins and its own header -- that was four or five visible lines while the
/// diff above it kept four hundred pixels, which is not an editor either, just a
/// less cramped one than a column in the panel row would have been.
fn result_panel_sizes(available: f32, placement: ResultPlacement) -> (f32, f32, f32) {
    match placement {
        ResultPlacement::Bottom => {
            // 45% of what is left, and note what "left" means: this is called
            // after the toolbar, the input row and the pair strip have taken
            // theirs, so on a default 860 window it is handed 504, not 860.
            // A `< 640` compact branch here -- written as though the argument
            // were the window height -- therefore matched *always*, which is
            // why the band was stuck at the compact 128 and showed four lines
            // of the buffer being authored on any screen.
            let max = (available - MIN_DIFF_OUTER_HEIGHT)
                .max(MIN_RESULT_OUTER_HEIGHT)
                .min(available.max(0.0));
            let default = (available * 0.45).clamp(128.0, 520.0).min(max);
            // Never a floor above the default, or a short window is given a
            // band there is no room for.
            (default, default.min(150.0), max)
        }
        // A side already shows the whole result at once, and every pixel here
        // is one delta does not get to lay the diff out in.
        ResultPlacement::Left | ResultPlacement::Right => (440.0, 260.0, f32::INFINITY),
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.close_held_in_logic = false;
        // eframe runs logic without drawing when the window is covered or minimized.
        if let Some(Ok(hotkey)) = &self.hotkey {
            let captures = hotkey.captures.try_iter().collect();
            self.apply_global_captures(ctx, captures);
        }
        // Every frame, and after the captures so text that just arrived counts:
        // for a hidden window eframe decides a close request on this alone
        // (`update_logic_only`) and never replays it to `ui`, so a guard only
        // there let the window manager, an accessibility tool or a menu Quit
        // aimed at a covered window close it with unsaved text and no prompt.
        // Not gated on visibility -- eframe 0.37's `LogicOnly` passes skip `ui`
        // for a Wayland window that never reports being hidden -- but only a
        // window known to be out of sight is raised, so the prompt does not
        // wait unseen and a visible window's close never takes focus.
        if self.hold_close_request(ctx) {
            self.close_held_in_logic = true;
            if ctx.input(|i| i.viewport().visible()) == Some(false) {
                Self::show_window(ctx);
            }
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if !self.modal_active() {
            keys::take_panel_pastes(input, ctx.input(|i| i.modifiers), &mut self.pending_panel_pastes);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let ours = self.persisted();
        if let Some(file) = &self.settings_file {
            if let Err(error) = ours.save_to(file, &self.last_saved) {
                let message = format!("Could not save preferences to {}: {error}", file.display());
                eprintln!("delgui: {message}");
                self.notice = Some(message);
                return;
            }
        } else {
            eframe::set_value(storage, eframe::APP_KEY, &ours);
        }
        self.last_saved = ours;
    }

    fn on_exit(&mut self) {
        // Always settle from Git's file so `main` reads the current state on
        // disk after a normal window close. macOS's `terminate:` -- the Dock's
        // Quit, logout, an AppleScript `quit` -- makes no close request
        // (`!close_allowed`), and after `LoopExiting` AppKit ends the process
        // itself without returning from `run_native`. Exiting right inside
        // `on_exit` would cut off `eframe`'s `save_and_destroy` before
        // `painter.destroy()` and before `FileStorage::drop` joins the
        // background `eframe_persist` thread writing `window.ron`. Stashing the
        // status for `Drop` exits after both, because `WgpuWinitRunning` drops
        // `integration` (which owns `FileStorage`) before `app` -- while normal
        // closes on macOS and every exit on Linux complete teardown and exit
        // from `main`. The unsaved text is still lost unasked on `terminate:`;
        // that needs an `applicationShouldTerminate:`, which this is not.
        let returns_to_main = !cfg!(target_os = "macos") || self.close_allowed;
        self.exit_on_drop.0 = self.drop_exit_status_for_git(returns_to_main);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        self.sync_appearance(ctx);
        self.poll();
        self.poll_catalog(ctx);
        self.poll_watches();
        // Consume shortcuts before widgets see Enter, then dispatch after the
        // editors have applied this frame's text. Save must include an edit
        // arriving in the same frame, and TextEdit keeps its own undo/redo.
        let actions = self.capture_keys(ctx);
        self.update_merge_status(ctx);
        if !self.quit_menu_guarded {
            self.quit_menu_guarded = crate::menu::guard_quit();
        }

        // delta lays out against a column count, so the GUI's pixel width has to
        // be translated back into columns and the diff re-rendered on resize.
        let font = self.mono_font();
        let glyph = ctx.fonts_mut(|f| f.glyph_width(&font, ' ')).max(1.0);
        if self.probe.is_none() {
            self.probe = Some(fonts::probe(ctx, &font));
        }

        let t = Tokens::of(ctx.theme());
        egui::Panel::top("toolbar")
            .frame(
                Frame::new()
                    .fill(t.surface_raised)
                    .inner_margin(Margin::symmetric(16, 10))
                    .stroke(Stroke::NONE),
            )
            .show(ui, |ui| self.toolbar(ui, ctx));

        if self.show_settings && ui.available_width() < 760.0 {
            // No title bar: `settings_drawer` draws its own heading and its own
            // close button, and egui's would stack a second "Settings" and a
            // second ✕ on top of them -- in default window chrome that matches
            // nothing else here, with a collapse triangle that folds the drawer
            // into a stub for no reason anyone asked for.
            egui::Window::new("Settings")
                .id(egui::Id::new("settings-overlay"))
                .title_bar(false)
                .resizable(true)
                .default_width(SETTINGS_DRAWER_WIDTH)
                .min_width(240.0)
                .max_width((ui.available_width() - 32.0).max(240.0))
                // Where the docked drawer would be, rather than over the panels
                // in the top-left corner. Only a default: the window remembers a
                // dragged position against its id.
                .default_pos(
                    ui.max_rect().right_top() + Vec2::new(-SETTINGS_DRAWER_WIDTH - 16.0, 12.0),
                )
                .frame(
                    Frame::window(&ctx.style_of(ctx.theme()))
                        .inner_margin(Margin::symmetric(16, 14)),
                )
                .show(ctx, |ui| self.settings_drawer(ui));
        } else if self.show_settings {
            // The cap leaves the diff at least 360: at the 760 the branch above
            // switches over at, that is exactly one default-width drawer.
            let max_width = (ui.available_width() - 360.0).clamp(240.0, 420.0);
            egui::Panel::right("settings")
                .resizable(true)
                .default_size(SETTINGS_DRAWER_WIDTH.min(max_width))
                .min_size(240.0)
                .max_size(max_width)
                .frame(
                    Frame::new()
                        .fill(t.surface_raised)
                        .inner_margin(Margin::symmetric(16, 14)),
                )
                .show(ui, |ui| self.settings_drawer(ui));
        }

        let compact_height = ui.available_height() < 640.0;
        let (source_default, source_min, source_max) =
            source_panel_sizes(ui.available_height());
        // Compact and regular splits have distinct ids. Otherwise clamping a
        // remembered tall split for a tiled window also overwrites the user's
        // preferred split when the window is widened again.
        let source_panel_id = if compact_height {
            "panels-compact"
        } else {
            "panels"
        };
        egui::Panel::top(source_panel_id)
            .resizable(true)
            .default_size(source_default)
            .min_size(source_min)
            .max_size(source_max)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(t.surface)
                    .inner_margin(Margin::symmetric(16, 12)),
            )
            .show(ui, |ui| self.panel_row(ui, ctx));

        egui::Panel::top("pair")
            .show_separator_line(false)
            .frame(Frame::new().fill(t.surface).inner_margin(Margin {
                left: 16,
                right: 16,
                top: 0,
                bottom: 10,
            }))
            .show(ui, |ui| self.pair_strip(ui, ctx));

        // The inputs stay across the top; the result takes a whole edge of what is
        // left, so the buffer being authored is never a sixth of the panel row.
        // Added after the top panels and before the diff, so a side placement
        // reaches from the pair strip to the bottom of the window.
        if self.result_panel().is_some() {
            // An id per placement, not one shared: egui remembers a panel's size
            // against its id, and a height dragged at the bottom is not a width
            // at the side.
            let placement =
                effective_result_placement(ui.available_width(), self.settings.result_placement);
            let (result_default, result_min, result_max) =
                result_panel_sizes(ui.available_height(), placement);
            let panel = match placement {
                // Costs the diff no width, which matters: delta lays out against
                // a column count, and side by side is the widest thing here.
                ResultPlacement::Bottom => {
                    let id = if compact_height {
                        "result-bottom-compact"
                    } else {
                        "result-bottom"
                    };
                    egui::Panel::bottom(id).default_size(result_default)
                }
                ResultPlacement::Left => {
                    egui::Panel::left("result-left").default_size(result_default)
                }
                ResultPlacement::Right => {
                    egui::Panel::right("result-right").default_size(result_default)
                }
            };
            panel
                .resizable(true)
                .min_size(result_min)
                .max_size(result_max)
                .frame(
                    Frame::new()
                        .fill(t.surface_raised)
                        .inner_margin(Margin::symmetric(16, 12)),
                )
                .show(ui, |ui| self.result_band(ui, ctx));
        }

        egui::CentralPanel::no_frame()
            .frame(Frame::new().fill(t.surface).inner_margin(Margin {
                left: 16,
                right: 16,
                top: 0,
                bottom: 16,
            }))
            .show(ui, |ui| self.diff_area(ui, ctx, glyph));

        self.handle_keys(ctx, actions);
        if self.seed_save.is_none() {
            self.quit_guard(ctx);
            if !self.quit_guard {
                self.destructive_modal(ctx);
            }
            if !self.quit_guard && self.destructive.is_none() && self.seed_save.is_none() {
                self.help_modal(ctx);
            }
        }
        self.seed_save_modal(ctx);
        self.accept_drops(ctx);
        self.sync_watches(ctx);
        self.draw_drop_hint(ctx, ui);
        self.tick(ctx);
        let title = self.window_title();
        if self.last_window_title.as_ref() != Some(&title) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_window_title = Some(title);
        }
    }
}

/// What a take control row should measure before one has been drawn: its
/// button -- at least 22 px, grown to the theme's interact height or to its
/// text and padding -- plus the 4 px margin above and below it. A first guess
/// only; `diff_area` uses the measured height once a row has been drawn.
fn estimated_hunk_control_height(ui: &egui::Ui) -> f32 {
    let spacing = ui.spacing();
    let button = spacing
        .interact_size
        .y
        .max(22.0)
        .max(ui.text_style_height(&TextStyle::Small) + 2.0 * spacing.button_padding.y);
    button + 8.0
}

/// Where a difference sits, in terms of the buffer being built rather than in
/// `@@` coordinates -- with git's own note of the enclosing function, which it
/// names better than any heuristic here would.
fn location(hunk: &Hunk) -> String {
    let line = hunk.old.start + 1;
    if hunk.context.is_empty() {
        format!("line {line}")
    } else {
        format!("line {line} · {}", hunk.context)
    }
}

/// The same as git wrote it, for anyone who would rather read that.
fn header_text(hunk: &Hunk) -> String {
    let side = |r: &Range<usize>| match r.len() {
        0 => format!("{},0", r.start),
        1 => format!("{}", r.start + 1),
        n => format!("{},{n}", r.start + 1),
    };
    format!(
        "@@ -{} +{} @@ {}",
        side(&hunk.old),
        side(&hunk.new),
        hunk.context
    )
}

/// The id of a result panel's editor, so its state can be reached from outside.
fn panel_edit_id(i: usize) -> egui::Id {
    egui::Id::new(("panel-edit", i))
}

fn language_edit_id(i: usize) -> egui::Id {
    egui::Id::new(("panel-language-override", i))
}

fn result_edit_id(i: usize) -> egui::Id {
    egui::Id::new(("result-edit", i))
}

/// Forget egui's own undo history for a field we just rewrote behind its back.
///
/// `TextEditState`'s undoer is fed only while the field has focus, at one-second
/// granularity. Take five differences with focus in the diff, click into the
/// result, press ⌘Z, and it restores the text from before all five -- the whole
/// merge gone in one keystroke, with the app's own undo stack still describing
/// something else. Clearing it means the field's undo can never step back past a
/// take.
fn forget_text_undo(ctx: &egui::Context, id: egui::Id) {
    if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
        state.clear_undoer();
        state.store(ctx, id);
    }
}

#[cfg(test)] mod showcase;

#[cfg(test)]
mod tests {
    use super::*;

    fn test_delta() -> Delta {
        Delta {
            path: PathBuf::from("delgui-test-delta-does-not-exist"),
            version: (0, 19, 0),
            version_string: "delta test".into(),
        }
    }

    fn test_app_with_launch(delta: Delta, settings: Settings, launch: Launch) -> App {
        App::new_with_environment(delta, settings, launch, Vec::new(), DeltaConfig::default())
    }

    fn test_app_with_settings(settings: Settings) -> App {
        test_app_with_launch(test_delta(), settings, Launch::default())
    }

    fn test_app() -> App {
        test_app_with_settings(Settings::default())
    }

    /// `docs::reference` prints the pipeline `render_options` builds from the
    /// default settings, so a fresh window has to render with exactly that. The
    /// reference once printed core's `Options::default()` instead, a pipeline
    /// with side-by-side off that the app never ran.
    #[test]
    fn a_fresh_window_renders_with_the_documented_options() {
        let settings = Settings::default();
        let documented = render_options(&preferred_options(&settings), &settings, false);
        assert_eq!(test_app().effective_options().fingerprint(), documented.fingerprint());
    }

    #[test]
    fn global_captures_restore_a_covered_window_and_keep_each_proposal() {
        use egui::ViewportCommand::{Focus, Minimized, Visible};
        let mut app = test_app();
        app.panels[0].text = "original".into();
        let ctx = egui::Context::default();
        let mut input = egui::RawInput { focused: false, ..Default::default() };
        let window = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        window.minimized = Some(true);
        window.occluded = Some(true);

        let output = ctx.run_logic(&input, |ctx| {
            app.apply_global_captures(ctx, vec![Some("first".into()), Some("second".into())]);
        });
        assert_eq!(output.viewport_commands[&egui::ViewportId::ROOT], [Visible(true), Minimized(false), Focus]);
        assert_eq!(app.panels.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["original", "first", "second"]);
        assert_eq!((app.reference, app.shown, app.focused), (0, 2, 2));

        // A modal holds the capture back, and the window still comes forward to
        // show what is in the way.
        app.show_help = true;
        let output = ctx.run_logic(&input, |ctx| {
            app.apply_global_captures(ctx, vec![Some("while help is open".into())]);
        });
        assert_eq!(output.viewport_commands[&egui::ViewportId::ROOT], [Visible(true), Minimized(false), Focus]);
        assert_eq!(app.panels.len(), 3);
        let output = ctx.run_logic(&input, |ctx| app.apply_global_captures(ctx, Vec::new()));
        assert!(output.viewport_commands.is_empty(), "no capture, no raise");
    }

    /// What each platform reports for a window eframe does not draw: macOS
    /// tracks only occlusion after startup, so minimized and covered look
    /// alike; X11 reports a minimized window as one.
    const HIDDEN_WINDOWS: [(Option<bool>, Option<bool>); 2] =
        [(Some(false), Some(true)), (Some(true), None)];

    /// A close request in the frame eframe runs instead of drawing a hidden
    /// window (`update_logic_only`): `logic` alone, and the root viewport's
    /// commands from it, which are all eframe consults to decide the request.
    fn logic_only_close(
        app: &mut App,
        ctx: &egui::Context,
        (minimized, occluded): (Option<bool>, Option<bool>),
    ) -> Vec<egui::ViewportCommand> {
        let mut input = egui::RawInput { focused: false, ..Default::default() };
        let window = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        (window.minimized, window.occluded) = (minimized, occluded);
        window.events.push(egui::ViewportEvent::Close);
        let mut frame = eframe::Frame::_new_kittest();
        let mut output = ctx.run_logic(&input, |ctx| eframe::App::logic(app, ctx, &mut frame));
        output.viewport_commands.remove(&egui::ViewportId::ROOT).unwrap_or_default()
    }

    /// A drawn frame as eframe runs one (`EpiIntegration::update`): `logic`,
    /// then `ui`, in the same pass.
    fn drawn_frame(app: &mut App, ctx: &egui::Context, input: egui::RawInput) -> egui::FullOutput {
        let mut frame = eframe::Frame::_new_kittest();
        let mut output = ctx.run_ui(input, |ui| {
            eframe::App::logic(app, ui.ctx(), &mut frame);
            eframe::App::ui(app, ui, &mut frame);
        });
        output.textures_delta.clear();
        output
    }

    /// eframe skips `ui` for a minimized or covered window and decides a close
    /// request on what `logic` sent. The guard lived only in `ui`, so a close
    /// from the window manager, an accessibility tool, or ⌘Q aimed at a
    /// covered key window took the pasted note with it, unasked.
    #[test]
    fn a_close_request_while_the_window_is_hidden_is_held_and_brings_it_back() {
        use egui::ViewportCommand::{CancelClose, Close, Focus, Minimized, Visible};
        for window in HIDDEN_WINDOWS {
            let mut app = test_app();
            app.panels[0].text = "pasted note\n".into();
            app.quit_menu_guarded = true;
            let (ctx, screen) = modal_test_context();
            let commands = logic_only_close(&mut app, &ctx, window);
            for command in [CancelClose, Visible(true), Minimized(false), Focus] {
                assert!(commands.contains(&command), "{window:?}: no {command:?} in {commands:?}");
            }
            assert!(app.quit_guard && !app.closing, "{window:?}");
            assert_eq!(app.panels[0].text, "pasted note\n");

            // eframe does not replay the request once the window is drawn
            // again, so the prompt has to stand without it -- and must not
            // close or cancel anything on its own.
            let drawn = drawn_frame(&mut app, &ctx, screen_input(screen));
            let commands = &drawn.viewport_output[&egui::ViewportId::ROOT].commands;
            assert!(!commands.contains(&CancelClose) && !commands.contains(&Close), "{window:?}: {commands:?}");
            let texts = node_texts(&drawn.platform_output.accesskit_update.unwrap());
            for label in ["Keep working", "Discard and quit"] {
                assert!(texts.iter().any(|text| text == label), "{window:?}: no {label} in {texts:?}");
            }
            assert!(app.quit_guard && !app.closing, "{window:?}");
        }
    }

    /// The control: a hidden window with nothing to lose closes as asked, and
    /// is not brought forward on its way out.
    #[test]
    fn a_hidden_close_with_nothing_unsaved_still_quits() {
        use egui::ViewportCommand::{CancelClose, Focus, Minimized};
        for window in HIDDEN_WINDOWS {
            let mut app = test_app();
            assert!(app.unsaved_panels().is_empty());
            let commands = logic_only_close(&mut app, &egui::Context::default(), window);
            assert!(
                !commands.iter().any(|command| matches!(command, CancelClose | Focus | Minimized(false))),
                "{window:?}: {commands:?}",
            );
            assert!(!app.quit_guard);
        }
    }

    /// Held from `logic` whatever the window reports, since eframe 0.37 can
    /// skip `ui` for a window that never says it is hidden -- but a window not
    /// known to be out of sight is not raised: only a prompt that would
    /// otherwise wait unseen is worth taking focus for.
    #[test]
    fn a_visible_close_is_held_without_taking_focus() {
        use egui::ViewportCommand::{CancelClose, Focus};
        for window in [(None, None), (Some(false), Some(false))] {
            let mut app = test_app();
            app.panels[0].text = "pasted note\n".into();
            let commands = logic_only_close(&mut app, &egui::Context::default(), window);
            assert!(commands.contains(&CancelClose) && !commands.contains(&Focus), "{window:?}: {commands:?}");
        }

        // A drawn close frame holds the request once in `logic` and does not
        // re-check or emit a second `CancelClose` in `ui`.
        let mut app = test_app();
        app.panels[0].text = "pasted note\n".into();
        app.quit_menu_guarded = true;
        let (ctx, screen) = modal_test_context();
        let drawn = drawn_frame(&mut app, &ctx, close_request(screen));
        let commands = &drawn.viewport_output[&egui::ViewportId::ROOT].commands;
        assert_eq!(commands.iter().filter(|c| **c == CancelClose).count(), 1, "{commands:?}");
        assert!(!commands.contains(&Focus), "{commands:?}");
        let texts = node_texts(&drawn.platform_output.accesskit_update.unwrap());
        assert_eq!(texts.iter().filter(|text| *text == "Keep working").count(), 1, "{texts:?}");
        assert!(app.quit_guard && !app.closing && !app.close_allowed);
        assert_eq!(app.panels[0].text, "pasted note\n");
    }

    /// Git acts on the exit status, which is stored as the window closes. A
    /// hidden close kept the value the last drawn frame published -- "resolved",
    /// even after Git's file changed underneath -- and closed without asking.
    #[test]
    fn a_hidden_close_of_a_git_merge_asks_and_reports_the_current_resolution() {
        use egui::ViewportCommand::{CancelClose, Focus};
        for window in HIDDEN_WINDOWS {
            let dir = temp_path("mergetool-hidden-close");
            std::fs::create_dir_all(&dir).unwrap();
            let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
            std::fs::write(&base, "").unwrap();
            std::fs::write(&local, "ours\n").unwrap();
            std::fs::write(&remote, "theirs\n").unwrap();
            let merged = dir.join("MERGED");
            let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
            let ctx = egui::Context::default();

            let commands = logic_only_close(&mut app, &ctx, window);
            assert!(commands.contains(&CancelClose) && commands.contains(&Focus), "{window:?}: {commands:?}");
            assert!(app.quit_guard && !resolved.load(Ordering::Relaxed), "{window:?}");

            app.quit_guard = false;
            let result = app.result_panel().unwrap();
            app.panels[result].text = "resolved text\n".into();
            app.panels[result].dirty = true;
            assert!(app.save_result(false));
            assert!(resolved.load(Ordering::Relaxed));
            std::fs::write(&merged, "edited outside\n").unwrap();
            let commands = logic_only_close(&mut app, &ctx, window);
            assert!(commands.contains(&CancelClose), "{window:?}: {commands:?}");
            assert!(app.quit_guard && !resolved.load(Ordering::Relaxed), "{window:?}");

            // Git's file holds the merge again: nothing to ask, and Git is told.
            app.quit_guard = false;
            std::fs::write(&merged, "resolved text\n").unwrap();
            let commands = logic_only_close(&mut app, &ctx, window);
            assert!(!commands.contains(&CancelClose) && !commands.contains(&Focus), "{window:?}: {commands:?}");
            assert!(!app.quit_guard && resolved.load(Ordering::Relaxed), "{window:?}");
            std::fs::remove_dir_all(dir).ok();
        }
    }

    /// "Save unchanged result?" takes the quit prompt's place, and cancelled a
    /// close for itself only in a frame where it was drawn.
    #[test]
    fn a_hidden_close_during_seed_confirmation_is_held() {
        use egui::ViewportCommand::{CancelClose, Focus, Minimized, Visible};
        for window in HIDDEN_WINDOWS {
            let mut app = test_app();
            app.seed_save = Some((temp_path("seed-confirmation-hidden-close"), false));
            let commands = logic_only_close(&mut app, &egui::Context::default(), window);
            for command in [CancelClose, Visible(true), Minimized(false), Focus] {
                assert!(commands.contains(&command), "{window:?}: no {command:?} in {commands:?}");
            }
            assert!(!app.closing && app.seed_save.is_some(), "{window:?}");
        }
    }

    /// The prompt a hidden close leaves waiting is answered in a later, drawn
    /// frame, and eframe does not replay the request it held -- so the answer's
    /// own `Close` is the only way out, and nothing after it may cancel that:
    /// not the next pass run without drawing, not a second close request.
    /// Every quitting answer, including the two that save without a dialog: a
    /// result already bound to a file, and Git's target.
    #[test]
    fn answering_a_held_hidden_close_closes_the_window() {
        use egui::ViewportCommand::{CancelClose, Close};
        let (ctx, screen) = modal_test_context();
        // Apply `set_fonts` once so the built font atlas survives per-case
        // `Memory` resets instead of rebuilding `Fonts` six times.
        ctx.run_ui(screen_input(screen), |_| {}).textures_delta.clear();
        for window in HIDDEN_WINDOWS {
            for answer in ["Discard and quit", "Save and quit", "Save to Git target and quit"] {
                ctx.memory_mut(|m| *m = Default::default());
                crate::theme::install(&ctx, 20.0, 24.0);
                let dir = temp_path("hidden-close-answered");
                std::fs::create_dir_all(&dir).unwrap();
                let saved = dir.join("result.txt");
                let merged = dir.join("MERGED");
                let (mut app, resolved) = match answer {
                    "Discard and quit" => {
                        let mut app = test_app();
                        app.panels[0].text = "pasted note\n".into();
                        (app, None)
                    }
                    "Save and quit" => {
                        let mut app = test_app();
                        app.start_result(None);
                        let result = app.result_panel().unwrap();
                        assert!(app.save_result_to(result, saved.clone(), true));
                        app.panels[result].text = "edited after saving\n".into();
                        app.panels[result].dirty = true;
                        (app, None)
                    }
                    _ => {
                        let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
                        std::fs::write(&base, "base\n").unwrap();
                        std::fs::write(&local, "ours\n").unwrap();
                        std::fs::write(&remote, "theirs\n").unwrap();
                        let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
                        let result = app.result_panel().unwrap();
                        app.panels[result].text = "merged\n".into();
                        app.panels[result].dirty = true;
                        (app, Some(resolved))
                    }
                };
                app.quit_menu_guarded = true;
                assert!(logic_only_close(&mut app, &ctx, window).contains(&CancelClose), "{window:?} {answer}");
                assert!(app.quit_guard, "{window:?} {answer}");

                let drawn = drawn_frame(&mut app, &ctx, screen_input(screen));
                let update = drawn.platform_output.accesskit_update.unwrap();
                let button = update.nodes.iter()
                    .find(|(_, node)| node.label().is_some_and(|label| {
                        label == answer || label.starts_with(&format!("{answer} "))
                    }))
                    .unwrap_or_else(|| panic!("{window:?}: no {answer} in {:?}", node_texts(&update)))
                    .0;
                let mut click = screen_input(screen);
                click.events.push(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Click, target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: button, data: None,
                }));
                let answered = drawn_frame(&mut app, &ctx, click);
                let commands = &answered.viewport_output[&egui::ViewportId::ROOT].commands;
                assert!(commands.contains(&Close) && !commands.contains(&CancelClose), "{window:?} {answer}: {commands:?}");
                assert!(app.closing && !app.quit_guard, "{window:?} {answer}");

                // The `Close` comes back as a close request, possibly in a pass
                // that does not draw the window, possibly twice.
                let commands = logic_only_close(&mut app, &ctx, window);
                assert!(!commands.contains(&CancelClose), "{window:?} {answer}: {commands:?}");
                let again = drawn_frame(&mut app, &ctx, close_request(screen));
                let commands = &again.viewport_output[&egui::ViewportId::ROOT].commands;
                assert!(!commands.contains(&CancelClose), "{window:?} {answer}: {commands:?}");

                match answer {
                    "Save and quit" => assert_eq!(std::fs::read_to_string(&saved).unwrap(), "edited after saving\n"),
                    "Save to Git target and quit" => {
                        assert_eq!(std::fs::read_to_string(&merged).unwrap(), "merged\n");
                        assert!(resolved.unwrap().load(Ordering::Relaxed), "{window:?}: Git is told it is resolved");
                    }
                    _ => {}
                }
                std::fs::remove_dir_all(dir).ok();
            }
        }
    }

    /// The capture shortcut is pressed from another application, so the window
    /// it reaches may be a hidden one with a held close's prompt waiting in it.
    /// Nothing lands under that prompt, but it has to come into view: dropped
    /// unseen, the shortcut looked broken and the question stayed out of sight.
    #[test]
    fn a_capture_under_a_waiting_quit_prompt_brings_the_prompt_into_view() {
        use egui::ViewportCommand::{Focus, Minimized, Visible};
        for window in HIDDEN_WINDOWS {
            let mut app = test_app();
            app.panels[0].text = "pasted note\n".into();
            let ctx = egui::Context::default();
            logic_only_close(&mut app, &ctx, window);
            assert!(app.quit_guard, "{window:?}");

            let mut input = egui::RawInput { focused: false, ..Default::default() };
            let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            (viewport.minimized, viewport.occluded) = window;
            let output = ctx.run_logic(&input, |ctx| {
                app.apply_global_captures(ctx, vec![Some("captured".into())]);
            });
            let commands = output.viewport_commands.get(&egui::ViewportId::ROOT).cloned().unwrap_or_default();
            assert_eq!(commands, [Visible(true), Minimized(false), Focus], "{window:?}");
            assert_eq!(app.panels.len(), 2, "{window:?}: nothing lands under the prompt");
            assert!(app.quit_guard, "{window:?}");
        }
    }

    /// Git reads the exit status, and both ways out of a merge session give it
    /// through this one function -- `main` once `run_native` returns, `on_exit`
    /// for a macOS quit after which it never does -- so they cannot disagree.
    #[test]
    fn git_hears_failure_exactly_when_the_merge_is_unresolved() {
        assert_eq!(mergetool_exit_status(Some(false)), Some(1));
        assert_eq!(mergetool_exit_status(Some(true)), None);
        assert_eq!(mergetool_exit_status(None), None, "not a merge session");
    }

    /// The Dock's Quit and logout make no close request, so the answer `on_exit`
    /// gives Git is settled from Git's file right there, as a close would settle
    /// it -- not taken from what the last drawn frame happened to publish.
    /// Returning paths (`returns_to_main = true`, i.e. normal window closes and
    /// Linux) still refresh `resolved` for `main` without arming `Drop` to exit
    /// early.
    #[test]
    fn exiting_without_a_close_request_tells_git_what_its_file_holds() {
        assert_eq!(test_app().drop_exit_status_for_git(false), None, "not a merge session");

        let dir = temp_path("mergetool-exit-status");
        std::fs::create_dir_all(&dir).unwrap();
        let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
        std::fs::write(&base, "base\n").unwrap();
        std::fs::write(&local, "ours\n").unwrap();
        std::fs::write(&remote, "theirs\n").unwrap();
        let merged = dir.join("MERGED");
        let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
        assert!(!app.close_allowed);
        assert_eq!(app.drop_exit_status_for_git(false), Some(1), "nothing saved yet");
        assert!(!resolved.load(Ordering::Relaxed));
        assert_eq!(app.drop_exit_status_for_git(true), None, "normal close exits from main");
        assert!(!resolved.load(Ordering::Relaxed));

        let result = app.result_panel().unwrap();
        app.panels[result].text = "merged\n".into();
        app.panels[result].dirty = true;
        assert!(app.save_result(false));
        assert_eq!(app.drop_exit_status_for_git(false), None);
        assert!(resolved.load(Ordering::Relaxed));

        // Rewritten by another program after the save, with no frame since.
        std::fs::write(&merged, "edited outside\n").unwrap();
        assert!(resolved.load(Ordering::Relaxed), "what the last frame published");
        assert_eq!(app.drop_exit_status_for_git(true), None, "returning path leaves exit to main");
        assert!(!resolved.load(Ordering::Relaxed), "and still refreshes the flag `main` reads");
        assert_eq!(app.drop_exit_status_for_git(false), Some(1));

        // Edited again in the window after a save that still stands.
        std::fs::write(&merged, "merged\n").unwrap();
        app.refresh_saved_result_from_disk();
        app.panels[result].text.push_str("more\n");
        app.panels[result].dirty = true;
        assert_eq!(app.drop_exit_status_for_git(false), Some(1));

        // Once a close request is allowed through, `close_allowed` is set so
        // `on_exit` lets `run_native` return to `main`.
        app.closing = true;
        assert!(!logic_only_close(&mut app, &egui::Context::default(), HIDDEN_WINDOWS[0])
            .contains(&egui::ViewportCommand::CancelClose));
        assert!(app.close_allowed);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn unavailable_global_capture_keeps_the_fallback_in_help_after_dismissal() {
        let message = crate::hotkey::unavailable_message("shortcut already in use");
        let mut app = test_app_with_launch(test_delta(), Settings::default(), Launch {
            hotkey: Some(Err(message.clone())), ..Default::default()
        });
        assert!(message.contains(keys::paste_panel_label()));
        let (ctx, screen) = modal_test_context();
        let mut first = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
        first.textures_delta.clear();
        let visible = |update: egui::accesskit::TreeUpdate| update.nodes.iter().any(|(_, node)| {
            node.label() == Some(message.as_str()) || node.value() == Some(message.as_str())
        });
        assert!(visible(first.platform_output.accesskit_update.unwrap()));
        app.notice = None;
        app.show_help = true;
        let mut output = ctx.run_ui(screen_input(screen), |_| app.help_modal(&ctx));
        output.textures_delta.clear();
        assert!(visible(output.platform_output.accesskit_update.unwrap()));
    }

    fn modal_test_context() -> (egui::Context, egui::Rect) {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, 20.0, 24.0);
        ctx.enable_accesskit();
        let screen =
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(720.0, 480.0));
        (ctx, screen)
    }

    fn screen_input(screen: egui::Rect) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        }
    }

    fn assert_inside_screen(screen: egui::Rect, bounds: egui::accesskit::Rect, what: &str) {
        assert!(
            bounds.x0 >= f64::from(screen.left())
                && bounds.x1 <= f64::from(screen.right())
                && bounds.y0 >= f64::from(screen.top())
                && bounds.y1 <= f64::from(screen.bottom()),
            "{what} {bounds:?} escaped {screen:?}",
        );
    }

    #[test]
    fn settings_drawer_stays_inside_its_supported_narrow_width() {
        for ui_pt in [13.0, 20.0] {
            let mut app = test_app();
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::fonts::test_definitions());
            crate::theme::install(&ctx, ui_pt, 12.5);
            ctx.enable_accesskit();
            let mut drawer_rect = egui::Rect::NOTHING;
            let mut left = 0.0;
            let mut output = ctx.run_ui(Default::default(), |ui| {
                ui.set_max_width(208.0);
                left = ui.cursor().left();
                ui.set_clip_rect(egui::Rect::from_min_size(
                    ui.cursor().left_top(),
                    egui::Vec2::new(208.0, ui.clip_rect().height()),
                ));
                app.settings_drawer(ui);
                drawer_rect = ui.min_rect();
            });
            // Unwrapped, not iterated: `as_ref().into_iter()` over a `None`
            // update is an empty scan, and an empty scan finds no offenders.
            // Every assertion below would then pass without having looked at
            // anything.
            let update = output
                .platform_output
                .accesskit_update
                .as_ref()
                .expect("AccessKit tree update");
            let past = |edge: &dyn Fn(&egui::accesskit::Rect) -> bool| {
                update
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| {
                        let bounds = node.bounds()?;
                        edge(&bounds)
                            .then(|| node.label().or(node.value()).unwrap_or("").to_owned())
                    })
                    .collect::<Vec<_>>()
            };
            let right_edge = f64::from(left + 208.0);
            let left_edge = f64::from(left);
            let offenders = past(&|b| b.x1 > right_edge);
            let clipped_left = past(&|b| b.x0 < left_edge);
            output.textures_delta.clear();
            assert!(drawer_rect.left() >= left);
            assert!(
                clipped_left.is_empty(),
                "{ui_pt} pt settings content was clipped on the left: {clipped_left:?}",
            );
            // At the default type scale, nothing overflows -- and this is the
            // assertion with teeth. `drawer_rect` has none: the drawer's scroll
            // area does not auto-shrink, so its `min_rect` is the width it was
            // given whatever it holds, which is why the widgets themselves have
            // to be asked where they ended up.
            //
            // At the largest UI font the drawer does not promise this, and
            // asserting it would be asserting against the design: a native
            // combo box or a checkbox with a long label has no narrower form to
            // take, which is why `settings_drawer` enables the horizontal axis
            // and calls it a last resort. Note egui widens a `Ui` to fit an
            // over-wide child (`Region::expand_to_include_rect`), so the first
            // control that overflows takes the wrapped prose after it along.
            if ui_pt == 13.0 {
                assert!(
                    offenders.is_empty(),
                    "{ui_pt} pt settings content overflowed {}: {offenders:?}",
                    left + 208.0,
                );
            }
            assert!(
                drawer_rect.right() <= left + 208.0,
                "{ui_pt} pt settings rect {drawer_rect:?} exceeded {}",
                left + 208.0,
            );
        }
    }

    #[test]
    fn help_is_a_named_scrollable_modal_with_a_visible_close_action() {
        let mut app = test_app();
        app.show_help = true;
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, 20.0, 24.0);
        ctx.enable_accesskit();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(720.0, 480.0));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |_ui| app.help_modal(&ctx));
        let update = output
            .platform_output
            .accesskit_update
            .take()
            .expect("AccessKit tree update");
        output.textures_delta.clear();

        let dialog = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Keyboard and gestures"))
            .expect("named help dialog");
        assert_eq!(dialog.1.role(), egui::accesskit::Role::Dialog);
        assert!(dialog.1.is_modal());

        let close = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|label| label == "Close" || label.starts_with("Close "))
            })
            .and_then(|(_, node)| node.bounds())
            .unwrap_or_else(|| {
                let available = update
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| {
                        node.label()
                            .or(node.value())
                            .map(|text| (node.role(), text.to_owned(), node.bounds()))
                    })
                    .collect::<Vec<_>>();
                panic!("bounded Close action; available: {available:?}")
            });
        assert!(
            close.x0 >= f64::from(screen.left())
                && close.x1 <= f64::from(screen.right())
                && close.y0 >= f64::from(screen.top())
                && close.y1 <= f64::from(screen.bottom()),
            "Close action {close:?} escaped the 720×480 viewport",
        );
        assert!(
            update
                .nodes
                .iter()
                .any(|(_, node)| node.role() == ui::scroll_region_role()),
            "long help contents have no accessible scroll region",
        );
        let safe = app.modal_focus.expect("help established a focus contract").2;
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(safe));
    }

    #[test]
    fn destructive_alert_keeps_actions_visible_with_long_names_at_max_font() {
        let mut app = test_app();
        while app.panels.len() < MAX_PANELS {
            app.add_panel();
        }
        for (i, panel) in app.panels.iter_mut().enumerate() {
            panel.path = Some(PathBuf::from(format!(
                "/root/{}/same.rs",
                format!("segment-{i}-").repeat(28),
            )));
            panel.text = "unsaved\n".into();
            panel.edited = true;
            panel.resniff();
        }
        app.request_destructive(DestructiveAction::LoadFiles(
            (0..MAX_PANELS)
                .map(|i| (i, PathBuf::from(format!("replacement-{i}"))))
                .collect(),
        ));

        let (ctx, screen) = modal_test_context();
        let mut output = ctx.run_ui(screen_input(screen), |_ui| app.destructive_modal(&ctx));
        let update = output
            .platform_output
            .accesskit_update
            .take()
            .expect("AccessKit tree update");
        output.textures_delta.clear();

        let dialog = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Replace unsaved panel contents?"))
            .expect("action-specific destructive alert");
        assert_eq!(dialog.1.role(), egui::accesskit::Role::AlertDialog);
        assert!(dialog.1.is_modal());
        assert_inside_screen(
            screen,
            dialog.1.bounds().expect("destructive alert bounds"),
            "destructive alert",
        );

        for label in ["Replace panels", "Cancel"] {
            let (id, node) = update
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label()
                        .is_some_and(|name| name == label || name.starts_with(&format!("{label} ")))
                })
                .unwrap_or_else(|| panic!("visible {label} action"));
            assert_inside_screen(
                screen,
                node.bounds().unwrap_or_else(|| panic!("{label} bounds")),
                label,
            );
            if label == "Cancel" {
                let safe = app.modal_focus.expect("destructive focus contract").2;
                assert_eq!(*id, safe.accesskit_id());
                assert_eq!(ctx.memory(|memory| memory.focused()), Some(safe));
            }
        }
        let details = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == ui::scroll_region_role()
                    && node.label() == Some("Destructive action details")
            })
            .expect("accessible destructive details");
        assert_inside_screen(
            screen,
            details.1.bounds().expect("destructive details bounds"),
            "destructive details",
        );
    }

    #[test]
    fn quit_alert_keeps_actions_visible_with_a_long_git_target_at_max_font() {
        let dir = temp_path("long-quit-modal");
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("base");
        let local = dir.join("local");
        let remote = dir.join("remote");
        for (path, text) in [(&base, "base\n"), (&local, "local\n"), (&remote, "remote\n")] {
            std::fs::write(path, text).unwrap();
        }
        let merged = PathBuf::from(format!(
            "/tmp/{}/MERGED",
            "very-long-segment/".repeat(70),
        ));
        let (mut app, _) = test_mergetool_app(&[base, local, remote], merged);
        let result = app.result_panel().unwrap();
        app.panels[result].text = "unwritten result\n".into();
        app.panels[result].dirty = true;
        app.quit_guard = true;

        let (ctx, screen) = modal_test_context();
        let mut output = ctx.run_ui(screen_input(screen), |_ui| app.quit_guard(&ctx));
        let update = output
            .platform_output
            .accesskit_update
            .take()
            .expect("AccessKit tree update");
        output.textures_delta.clear();

        let dialog = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Unresolved Git merge"))
            .expect("unresolved merge alert");
        assert_inside_screen(
            screen,
            dialog.1.bounds().expect("quit alert bounds"),
            "quit alert",
        );
        for label in [
            "Save to Git target and quit",
            "Quit unresolved",
            "Keep working",
        ] {
            let (id, node) = update
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label()
                        .is_some_and(|name| name == label || name.starts_with(&format!("{label} ")))
                })
                .unwrap_or_else(|| panic!("visible {label} action"));
            assert_inside_screen(
                screen,
                node.bounds().unwrap_or_else(|| panic!("{label} bounds")),
                label,
            );
            if label == "Keep working" {
                let safe = app.modal_focus.expect("quit focus contract").2;
                assert_eq!(*id, safe.accesskit_id());
                assert_eq!(ctx.memory(|memory| memory.focused()), Some(safe));
            }
        }
        let details = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == ui::scroll_region_role()
                    && node.label() == Some("Unsaved work details")
            })
            .expect("accessible unsaved-work details");
        assert_inside_screen(
            screen,
            details.1.bounds().expect("quit details bounds"),
            "quit details",
        );

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn quit_alert_honors_its_displayed_save_shortcut() {
        let dir = temp_path("quit-save-shortcut");
        std::fs::create_dir_all(&dir).unwrap();
        let base = dir.join("base");
        let local = dir.join("local");
        let remote = dir.join("remote");
        for (path, text) in [(&base, "base\n"), (&local, "local\n"), (&remote, "remote\n")] {
            std::fs::write(path, text).unwrap();
        }
        let merged = dir.join("MERGED");
        let (mut app, resolved) =
            test_mergetool_app(&[base, local, remote], merged.clone());
        let result = app.result_panel().unwrap();
        app.panels[result].text = "saved by shortcut\n".into();
        app.panels[result].dirty = true;
        app.quit_guard = true;

        let (ctx, screen) = modal_test_context();
        let mut first = ctx.run_ui(screen_input(screen), |_ui| app.quit_guard(&ctx));
        first.textures_delta.clear();

        let mut input = screen_input(screen);
        input
            .events
            .push(egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
        input.events.push(egui::Event::Key {
            key: Key::S,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        });
        let mut output = ctx.run_ui(input, |_ui| app.quit_guard(&ctx));
        assert_eq!(std::fs::read_to_string(&merged).unwrap(), "saved by shortcut\n");
        assert!(app.closing);
        assert!(!app.quit_guard);
        assert!(resolved.load(Ordering::Relaxed));
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::Close),
        );
        output.textures_delta.clear();

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn destructive_alert_restores_a_stable_editor_after_cancel() {
        let mut app = test_app();
        app.panels[0].text = "unsaved\n".into();
        app.panels[0].resniff();
        app.request_destructive(DestructiveAction::Clear(0));
        let stable = panel_edit_id(0);
        let transient = egui::Id::new("vanished-popup-item");

        let (ctx, screen) = modal_test_context();
        ctx.memory_mut(|memory| memory.request_focus(transient));
        let render = |ui: &mut egui::Ui, app: &mut App| {
            ui.interact(
                egui::Rect::from_min_size(egui::pos2(8.0, 8.0), egui::vec2(40.0, 24.0)),
                stable,
                egui::Sense::click(),
            );
            app.destructive_modal(&ctx);
        };

        let mut first = ctx.run_ui(screen_input(screen), |ui| render(ui, &mut app));
        let safe = app.modal_focus.expect("destructive focus contract").2;
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(safe));
        first.textures_delta.clear();

        let mut escape = screen_input(screen);
        escape.events.push(egui::Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let mut second = ctx.run_ui(escape, |ui| render(ui, &mut app));
        assert!(app.destructive.is_none());
        second.textures_delta.clear();

        let mut third = ctx.run_ui(screen_input(screen), |ui| render(ui, &mut app));
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(stable));
        third.textures_delta.clear();

        let mut fourth = ctx.run_ui(screen_input(screen), |ui| render(ui, &mut app));
        assert_eq!(
            ctx.memory(|memory| memory.focused()),
            Some(stable),
            "restored focus survived egui's dead-man pass",
        );
        fourth.textures_delta.clear();
    }

    /// The drawer's own default width has to be one the fields fit in side by
    /// side, or the measurement that decides it is doing nothing: a drawer that
    /// stacks at its default width stacks always, until the user drags it.
    #[test]
    fn the_settings_drawer_aligns_its_fields_at_its_default_width() {
        let mut app = test_app();
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, 12.5);
        ctx.enable_accesskit();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            // What `settings_drawer` is handed inside the panel: the default
            // width less the frame's symmetric margin.
            ui.set_max_width(SETTINGS_DRAWER_WIDTH - 32.0);
            app.settings_drawer(ui);
        });
        // Cleared before anything that can fail: dropping an unapplied
        // `TexturesDelta` panics in a destructor, which aborts the process and
        // hides whatever the real failure was.
        output.textures_delta.clear();
        let update = output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("AccessKit tree update");
        for name in ["Interface font", "Diff font", "Syntax theme", "Ignore lines matching regular expression"] {
            assert!(update.nodes.iter().any(|(_, node)| node.label() == Some(name)),
                "settings control {name:?} has no accessible name");
        }
        assert!(update.nodes.iter().any(|(_, node)| {
            node.role() == egui::accesskit::Role::RadioButton
                && node.label() == Some("Appearance theme: System")
                && node.toggled() == Some(egui::accesskit::Toggled::True)
        }));
        // A plain label's text is its node's *value*; a button's is its name.
        let first = |text: &str| {
            update
                .nodes
                .iter()
                .filter(|(_, node)| node.value() == Some(text) || node.label() == Some(text))
                .filter_map(|(_, node)| node.bounds())
                .min_by(|a, b| a.y0.total_cmp(&b.y0))
                .unwrap_or_else(|| panic!("no node saying {text:?}"))
        };
        // The first "Theme" is the appearance one; its control is the theme
        // choice, whose first button is `ThemeChoice::System`.
        let label = first("Theme");
        let control = first(&format!("Appearance theme: {}", ThemeChoice::ALL[0].label()));
        assert!(
            label.y0 < control.y1 && control.y0 < label.y1,
            "the label spans {}..{} and its control {}..{}: stacked, not aligned",
            label.y0,
            label.y1,
            control.y0,
            control.y1,
        );
    }

    fn test_mergetool_app(files: &[PathBuf], merged: PathBuf) -> (App, Arc<AtomicBool>) {
        let resolved = Arc::new(AtomicBool::new(false));
        let app = App::new_with_environment(
            Delta {
                path: PathBuf::from("delgui-test-delta-does-not-exist"),
                version: (0, 19, 0),
                version_string: "delta test".into(),
            },
            Settings::default(),
            Launch {
                files: files.to_vec(),
                mergetool: Some(MergeTool {
                    merged,
                    resolved: Arc::clone(&resolved),
                }),
                ..Launch::default()
            },
            Vec::new(),
            DeltaConfig::default(),
        );
        (app, resolved)
    }

    /// Git's three inputs go in by position, and an *empty* ancestor is an
    /// ordinary conflict -- both sides added the file. Filled by "first empty
    /// panel", as every other launch path does, "ours" would land in the
    /// ancestor's panel and every difference would be measured from the wrong
    /// side.
    #[test]
    fn git_s_files_keep_their_positions_even_when_the_ancestor_is_empty() {
        let dir = temp_path("mergetool-layout");
        std::fs::create_dir_all(&dir).unwrap();
        let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
        std::fs::write(&base, "").unwrap();
        std::fs::write(&local, "ours\n").unwrap();
        std::fs::write(&remote, "theirs\n").unwrap();
        let merged = dir.join("merged.txt");

        let (app, resolved) = test_mergetool_app(
            &[base.clone(), local.clone(), remote.clone()],
            merged.clone(),
        );

        assert_eq!(app.panels[0].path.as_ref(), Some(&base));
        assert_eq!(app.panels[1].path.as_ref(), Some(&local));
        assert_eq!(app.panels[2].path.as_ref(), Some(&remote));
        // The ancestor seeds the result, which is then the baseline: each side's
        // changes are differences to take, rather than a diff against git's own
        // half-merged file and its conflict markers.
        let result = app.result_panel().expect("a result to merge into");
        assert!(app.merge_status().unwrap().starts_with("Resolving "));
        assert_eq!(app.reference, result);
        assert!(app.merging());
        assert!(
            app.panels[result].text.is_empty(),
            "seeded from an empty base"
        );
        // Nothing has been written, so git is told nothing was resolved.
        assert!(!resolved.load(Ordering::Relaxed));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_git_input_cannot_seed_or_save_a_result() {
        let dir = temp_path("mergetool-missing-input");
        std::fs::create_dir_all(&dir).unwrap();
        let files = [dir.join("base"), dir.join("local"), dir.join("remote")];
        let merged = dir.join("MERGED");
        std::fs::write(&merged, "conflict markers\n").unwrap();
        for missing in 0..files.len() {
            for (index, path) in files.iter().enumerate() {
                if index == missing { let _ = std::fs::remove_file(path); }
                else { std::fs::write(path, format!("input {index}\n")).unwrap(); }
            }
            let (mut app, resolved) = test_mergetool_app(&files, merged.clone());
            assert!(app.mergetool_load_failed);
            assert!(app.startup_error.as_deref().is_some_and(|error| error.contains("Could not")));
            assert!(!app.compared, "a partial Git triple must not auto-render");
            assert!(app.result_panel().is_none(), "missing input {missing} seeded a result");
            assert!(!app.save_result(false));
            assert!(!resolved.load(Ordering::Relaxed));
            assert_eq!(std::fs::read_to_string(&merged).unwrap(), "conflict markers\n");
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn failed_positional_open_keeps_the_following_file_in_its_requested_panel() {
        let dir = temp_path("positional-open");
        std::fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("missing.txt");
        let second = dir.join("second.txt");
        std::fs::write(&second, "second\n").unwrap();
        let app = test_app_with_launch(test_delta(), Settings::default(), Launch {
            files: vec![missing, second.clone()], watch: true, ..Launch::default()
        });
        assert!(app.panels[0].path.is_none());
        assert!(!app.panels[0].watch, "a missing file cannot be followed");
        assert_eq!(app.panels[1].path.as_ref(), Some(&second));
        assert!(app.panels[1].watch, "the readable sibling should still be followed");
        assert!(app.startup_error.is_some());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn untouched_mergetool_save_requires_an_explicit_choice() {
        for seed in ["", "ancestor\n"] {
            let dir = temp_path("mergetool-seed-save");
            std::fs::create_dir_all(&dir).unwrap();
            let base = dir.join("base");
            let local = dir.join("local");
            let remote = dir.join("remote");
            let merged = dir.join("MERGED");
            std::fs::write(&base, seed).unwrap();
            std::fs::write(&local, "ours\n").unwrap();
            std::fs::write(&remote, "theirs\n").unwrap();
            std::fs::write(&merged, "conflict markers\n").unwrap();
            let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
            let result = app.result_panel().unwrap();
            assert!(app.result_identity_view(result).state.contains("Nothing taken yet"));
            assert!(app.save_result_to(result, dir.join("export.txt"), true));
            assert!(app.seed_save.is_none());
            assert!(!resolved.load(Ordering::Relaxed));
            assert!(!app.save_result(false));
            assert!(!resolved.load(Ordering::Relaxed));
            assert_eq!(std::fs::read_to_string(&merged).unwrap(), "conflict markers\n");
            let (ctx, screen) = modal_test_context();
            let mut output = ctx.run_ui(screen_input(screen), |_ui| app.seed_save_modal(&ctx));
            let update = output.platform_output.accesskit_update.take().unwrap();
            output.textures_delta.clear();
            let safe = app.modal_focus.unwrap().2;
            assert_eq!(ctx.memory(|memory| memory.focused()), Some(safe));
            let dialog = update.nodes.iter().find(|(_, node)| node.label() == Some("Save unchanged result?")).unwrap();
            assert_inside_screen(screen, dialog.1.bounds().unwrap(), "seed save confirmation");
            let mut cancel = screen_input(screen);
            cancel.events.push(egui::Event::Key { key: Key::Escape, physical_key: None,
                pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
            ctx.run_ui(cancel, |_ui| app.seed_save_modal(&ctx)).textures_delta.clear();
            assert!(app.seed_save.is_none());
            assert_eq!(std::fs::read_to_string(&merged).unwrap(), "conflict markers\n");
            assert!(!resolved.load(Ordering::Relaxed));

            assert!(!app.save_result(false));
            let mut output = ctx.run_ui(screen_input(screen), |_ui| app.seed_save_modal(&ctx));
            let update = output.platform_output.accesskit_update.take().unwrap();
            output.textures_delta.clear();
            let save_id = update.nodes.iter().find(|(_, node)| node.label() == Some("Save unchanged result")).unwrap().0;
            app.quit_guard = true;
            app.quit_after_seed_save = true;
            let mut confirm = screen_input(screen);
            confirm.events.push(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Click, target_tree: egui::accesskit::TreeId::ROOT,
                target_node: save_id, data: None,
            }));
            let mut saved = ctx.run_ui(confirm, |_ui| app.seed_save_modal(&ctx));
            assert!(saved.viewport_output[&egui::ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Close));
            saved.textures_delta.clear();
            assert!(app.closing);
            assert!(!app.quit_guard);
            assert_eq!(std::fs::read_to_string(&merged).unwrap(), seed);
            assert!(resolved.load(Ordering::Relaxed));
            assert!(app.seed_save.is_none());
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn a_native_close_during_seed_confirmation_keeps_unsaved_panels_open() {
        let mut app = test_app();
        app.panels[0].text = "unsaved source text\n".into();
        app.seed_save = Some((temp_path("seed-confirmation-close"), false));
        let (ctx, screen) = modal_test_context();
        let mut input = screen_input(screen);
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap()
            .events.push(egui::ViewportEvent::Close);
        let mut output = ctx.run_ui(input, |ui| eframe::App::ui(&mut app, ui, &mut eframe::Frame::_new_kittest()));
        assert!(output.viewport_output[&egui::ViewportId::ROOT].commands
            .contains(&egui::ViewportCommand::CancelClose));
        assert!(!app.closing);
        assert_eq!(app.panels[0].text, "unsaved source text\n");
        output.textures_delta.clear();
    }

    /// After the toolbar turned Side by side off -- which switches inheritance
    /// off -- ticking the gitconfig back on drew two columns under a toolbar
    /// still saying one, left the override notice up, and reset the presets.
    #[test]
    fn resuming_the_gitconfig_brings_the_toolbar_notice_and_presets_with_it() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.gitconfig = DeltaConfig::default();
        app.gitconfig.settings.insert("side-by-side".into(), "true".into());
        for preset in ["plain", "blue-additions"] {
            app.gitconfig.features.insert(preset.into(), Default::default());
        }
        app.gitconfig.active = vec!["plain".into()];
        app.opts.inherit_gitconfig = true;
        app.opts.side_by_side = true;
        // The user's own choice of presets, not the gitconfig's.
        app.features = ["blue-additions".to_string()].into_iter().collect();

        app.handle_keys(&ctx, vec![Action::ToggleSideBySide]);
        assert!(!app.opts.inherit_gitconfig && !app.opts.side_by_side);
        assert!(app.features.is_empty(), "no preset applies without the gitconfig");
        assert_eq!(app.notice.as_deref(), Some(VIEW_OVERRIDES_GITCONFIG));

        app.opts.inherit_gitconfig = true;
        app.resume_gitconfig();
        assert!(app.opts.side_by_side, "the toolbar must show the two columns delta will draw");
        assert!(app.effective_options().to_args().contains(&"--side-by-side".into()));
        assert_eq!(app.notice, None, "the override notice is no longer true");
        assert_eq!(app.features.iter().collect::<Vec<_>>(), ["blue-additions"]);

        // Some other notice is not this one's to clear, and a first switch-on
        // with nothing set aside still starts from the gitconfig's own list.
        app.features.clear();
        app.notice = Some("something else".into());
        app.resume_gitconfig();
        assert_eq!(app.notice.as_deref(), Some("something else"));
        assert_eq!(app.features.iter().collect::<Vec<_>>(), ["plain"]);
    }

    #[test]
    fn view_toggles_preserve_unrelated_gitconfig_settings() {
        let ctx = egui::Context::default();
        for action in [Action::ToggleSideBySide, Action::ToggleLineNumbers, Action::ToggleWrap] {
            let mut app = test_app();
            app.gitconfig = DeltaConfig::default();
            app.gitconfig.settings.insert("syntax-theme".into(), "GitHub".into());
            app.features.insert("decorations".into());
            app.handle_keys(&ctx, vec![action]);
            assert!(app.opts.inherit_gitconfig, "{action:?} dropped unrelated settings");
            assert!(app.features.contains("decorations"));
        }
        let mut app = test_app();
        app.gitconfig = DeltaConfig::default();
        app.gitconfig.settings.insert("side-by-side".into(), "true".into());
        app.opts.side_by_side = true;
        app.handle_keys(&ctx, vec![Action::ToggleSideBySide]);
        assert!(!app.opts.inherit_gitconfig, "delta cannot negate inherited side-by-side");

        let mut app = test_app();
        app.gitconfig = DeltaConfig::default();
        app.gitconfig.settings.insert("line-numbers".into(), "true".into());
        app.opts.line_numbers = true;
        app.opts.side_by_side = true;
        app.handle_keys(&ctx, vec![Action::ToggleLineNumbers]);
        assert!(app.opts.inherit_gitconfig, "empty side-by-side number formats suffice");
        app.opts.side_by_side = false;
        app.opts.line_numbers = true;
        app.handle_keys(&ctx, vec![Action::ToggleLineNumbers]);
        assert!(!app.opts.inherit_gitconfig, "unified numbers have no negative flag");

        let mut app = test_app();
        app.gitconfig = DeltaConfig::default();
        app.gitconfig.settings.insert("line-numbers".into(), "true".into());
        app.opts.side_by_side = true;
        app.opts.line_numbers = false;
        app.handle_keys(&ctx, vec![Action::ToggleSideBySide]);
        assert!(!app.opts.inherit_gitconfig, "unified mode must preserve Numbers off");

        for limit in ["0", "5"] {
            let mut app = test_app();
            app.gitconfig = DeltaConfig::default();
            app.gitconfig.settings.insert("wrap-max-lines".into(), limit.into());
            app.opts.wrap = false;
            let off = app.effective_options();
            assert!(off.to_args().contains(&"--wrap-max-lines=0".into()));
            app.handle_keys(&ctx, vec![Action::ToggleWrap]);
            assert!(app.opts.inherit_gitconfig);
            let on = app.effective_options();
            assert!(on.to_args().contains(&format!("--wrap-max-lines={}", delgui_core::delta::WRAP_MAX_LINES)));
            assert_ne!(on.fingerprint(), off.fingerprint());
            app.handle_keys(&ctx, vec![Action::ToggleWrap]);
            assert_eq!(app.effective_options().fingerprint(), off.fingerprint());
        }
    }

    #[test]
    fn a_saved_merge_requests_an_idle_repaint_and_reports_an_external_write() {
        let dir = tempfile::tempdir().unwrap();
        let (base, local, remote) = (dir.path().join("b"), dir.path().join("l"), dir.path().join("r"));
        std::fs::write(&base, "before\n").unwrap();
        std::fs::write(&local, "ours\n").unwrap();
        std::fs::write(&remote, "theirs\n").unwrap();
        let merged = dir.path().join("conflicted.txt");
        let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
        let result = app.result_panel().unwrap();
        app.panels[result].text = "resolved\n".into();
        app.panels[result].dirty = true;
        assert!(app.save_result(false));

        let ctx = egui::Context::default();
        let frame = |time| {
            let mut output = ctx.run_ui(egui::RawInput {
                time: Some(time), predicted_dt: 0.0, ..Default::default()
            },
                |ui| app.update_merge_status(ui.ctx()));
            output.textures_delta.clear();
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        // Clear egui's immediate startup repaint before inspecting the delay.
        for tick in 0..3 {
            frame(f64::from(tick) * 0.1);
        }
        assert_eq!(frame(0.3), MERGE_STATUS_REFRESH);
        assert!(resolved.load(Ordering::Relaxed));
        std::fs::write(&merged, "externally replaced\n").unwrap();
        frame(0.3 + MERGE_STATUS_REFRESH.as_secs_f64());
        assert!(!resolved.load(Ordering::Relaxed));
        assert!(app.merge_status().unwrap().contains("changed on disk"));
    }

    /// Git's destination is already the primary Save target on the first frame,
    /// and a successful save must reach the shared exit flag before another
    /// frame gets a chance to publish it.
    #[test]
    fn mergetool_first_save_uses_git_s_target_and_resolves_immediately() {
        let dir = temp_path("mergetool-first-save");
        std::fs::create_dir_all(&dir).unwrap();
        let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
        std::fs::write(&base, "before\n").unwrap();
        std::fs::write(&local, "ours\n").unwrap();
        std::fs::write(&remote, "theirs\n").unwrap();
        let merged = dir.join("conflicted.txt");

        let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
        let result = app.result_panel().expect("a result to merge into");
        app.panels[result].text = "resolved\n".into();
        app.panels[result].dirty = true;

        assert_eq!(
            app.result_save_target(result).as_deref(),
            Some(merged.as_path()),
            "the primary Save control must not ask for another path",
        );
        assert!(app.save_result(false));
        assert_eq!(std::fs::read_to_string(&merged).unwrap(), "resolved\n");
        assert!(
            resolved.load(Ordering::Relaxed),
            "save-and-quit can close before the next frame",
        );
        assert!(app.merge_status().unwrap().contains("Close this window to return to Git"));
        app.write_result(result, "another edit".into(), &egui::Context::default());
        assert!(app.merge_status().unwrap().starts_with("Unsaved changes"));
        app.publish_resolution();
        assert!(!resolved.load(Ordering::Relaxed));

        assert!(app.save_result(false));
        std::fs::remove_file(&merged).unwrap();
        // The banner uses the frame's published check. A missing target is
        // observed on the next check, without a second stat in the same frame.
        assert!(app.merge_status().unwrap().starts_with("Saved "));
        app.publish_resolution();
        assert!(app.merge_status().unwrap().contains("changed on disk"));
        for seed in [Some(1), Some(2), None] {
            app.start_result(seed);
            let status = app.merge_status().unwrap();
            assert!(status.starts_with("Resolving "));
            assert!(!status.contains("ancestor"));
        }

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn first_plain_mergetool_save_refuses_a_changed_or_newly_created_target() {
        for existed_at_launch in [true, false] {
            let dir = temp_path("mergetool-target-changed");
            std::fs::create_dir_all(&dir).unwrap();
            let files = [dir.join("base"), dir.join("local"), dir.join("remote")];
            for (index, path) in files.iter().enumerate() {
                std::fs::write(path, format!("input {index}\n")).unwrap();
            }
            let merged = dir.join("MERGED");
            if existed_at_launch { std::fs::write(&merged, "original\n").unwrap(); }
            let (mut app, resolved) = test_mergetool_app(&files, merged.clone());
            let result = app.result_panel().unwrap();
            app.panels[result].text = "my resolution\n".into();
            app.panels[result].dirty = true;
            std::fs::write(&merged, "external edit\n").unwrap();
            assert!(!app.save_result(false));
            assert!(app.error.as_deref().is_some_and(|error| error.contains("changed outside")));
            assert_eq!(std::fs::read_to_string(&merged).unwrap(), "external edit\n");
            assert!(!resolved.load(Ordering::Relaxed));
            // An explicit Save As selection can still replace Git's target.
            assert!(app.write_result_to(result, merged.clone(), true));
            assert_eq!(std::fs::read_to_string(&merged).unwrap(), "my resolution\n");
            std::fs::remove_dir_all(dir).ok();
        }
    }

    #[test]
    fn mergetool_export_does_not_retarget_plain_save_or_resolve_git() {
        let dir = temp_path("mergetool-export");
        std::fs::create_dir_all(&dir).unwrap();
        let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
        std::fs::write(&base, "base\n").unwrap();
        std::fs::write(&local, "ours\n").unwrap();
        std::fs::write(&remote, "theirs\n").unwrap();
        let merged = dir.join("MERGED");
        let exported = dir.join("copy.txt");

        let (mut app, resolved) =
            test_mergetool_app(&[base, local, remote], merged.clone());
        let result = app.result_panel().unwrap();
        assert_eq!(app.alternate_result_save_label(), "Export copy…");
        app.panels[result].text = "resolved text\n".into();
        app.panels[result].dirty = true;

        assert!(app.save_result_to(result, exported.clone(), true));
        assert_eq!(
            std::fs::read_to_string(&exported).unwrap(),
            "resolved text\n"
        );
        assert!(!merged.exists());
        assert_eq!(
            app.result_save_target(result).as_deref(),
            Some(merged.as_path())
        );
        assert!(app.panels[result].dirty);
        assert!(app.panels[result].saved_snapshot.is_none());
        assert!(app.unsaved_panels().contains(&result));
        assert!(!resolved.load(Ordering::Relaxed));

        assert!(app.save_result(false));
        assert_eq!(
            std::fs::read_to_string(&merged).unwrap(),
            "resolved text\n"
        );
        assert!(!app.panels[result].dirty);
        assert!(resolved.load(Ordering::Relaxed));

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_unwritten_empty_mergetool_result_cancels_close() {
        let dir = temp_path("mergetool-unresolved-close");
        std::fs::create_dir_all(&dir).unwrap();
        let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
        std::fs::write(&base, "").unwrap();
        std::fs::write(&local, "ours\n").unwrap();
        std::fs::write(&remote, "theirs\n").unwrap();
        let merged = dir.join("MERGED");

        let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged);
        let result = app.result_panel().unwrap();
        assert!(!app.panels[result].dirty);
        assert!(app.merge_unresolved());
        assert!(!resolved.load(Ordering::Relaxed));

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let mut output = ctx.run_ui(input, |ctx| app.quit_guard(ctx));

        assert!(app.quit_guard);
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::CancelClose)
        );
        let update = output
            .platform_output
            .accesskit_update
            .take()
            .expect("AccessKit tree update");
        let dialog = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Unresolved Git merge"))
            .expect("named unresolved-merge alert dialog");
        assert_eq!(dialog.1.role(), egui::accesskit::Role::AlertDialog);
        assert!(dialog.1.is_modal());
        output.textures_delta.clear();
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_unresolved_mergetool_without_a_result_offers_no_impossible_save() {
        let dir = temp_path("mergetool-no-result-close");
        std::fs::create_dir_all(&dir).unwrap();
        let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
        std::fs::write(&base, "base\n").unwrap();
        std::fs::write(&local, "ours\n").unwrap();
        std::fs::write(&remote, "theirs\n").unwrap();
        let merged = dir.join("MERGED");

        let (mut app, _) = test_mergetool_app(&[base, local, remote], merged);
        let result = app.result_panel().unwrap();
        app.remove_panel(result);
        assert!(app.result_panel().is_none());

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let mut output = ctx.run_ui(input, |ctx| app.quit_guard(ctx));
        let update = output
            .platform_output
            .accesskit_update
            .take()
            .expect("AccessKit tree update");

        assert!(app.quit_guard);
        assert!(
            !update.nodes.iter().any(|(_, node)| {
                node.label()
                    .is_some_and(|label| label.starts_with("Save to Git target"))
            }),
            "there is no result for the advertised Save action"
        );
        assert!(
            update
                .nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Quit unresolved"))
        );
        output.textures_delta.clear();

        let notice = app.notice.clone();
        let mut save_input = egui::RawInput::default();
        save_input
            .events
            .push(egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
        save_input.events.push(egui::Event::Key {
            key: Key::S,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        });
        let mut save_output = ctx.run_ui(save_input, |ctx| app.quit_guard(ctx));
        assert!(app.quit_guard);
        assert!(!app.closing);
        assert_eq!(app.notice, notice, "the hidden Save action was not dispatched");
        assert!(
            !save_output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::Close)
        );
        save_output.textures_delta.clear();

        std::fs::remove_dir_all(dir).ok();
    }

    /// The question git asks on exit is whether the file it handed over holds
    /// the merge *now* -- not whether a save ever happened. Saving and then
    /// typing more leaves it unresolved again.
    #[test]
    fn git_is_told_the_conflict_is_resolved_only_while_it_actually_is() {
        let dir = temp_path("mergetool-exit");
        std::fs::create_dir_all(&dir).unwrap();
        let (base, local) = (dir.join("b"), dir.join("l"));
        std::fs::write(&base, "one\n").unwrap();
        std::fs::write(&local, "two\n").unwrap();
        let merged = dir.join("conflicted.txt");

        let (mut app, resolved) = test_mergetool_app(&[base, local.clone(), local], merged.clone());
        let result = app.result_panel().expect("a result to merge into");

        app.publish_resolution();
        assert!(!resolved.load(Ordering::Relaxed), "nothing written yet");

        app.panels[result].text = "merged\n".into();
        app.panels[result].dirty = true;
        assert!(app.save_result(false));
        assert!(resolved.load(Ordering::Relaxed), "written where git asked");

        app.panels[result].dirty = true;
        app.publish_resolution();
        assert!(!resolved.load(Ordering::Relaxed), "edited since");

        // Saved, but somewhere else: git's file is still the conflicted one.
        app.panels[result].dirty = false;
        app.panels[result].saved_to = Some(dir.join("elsewhere.txt"));
        app.publish_resolution();
        assert!(!resolved.load(Ordering::Relaxed), "not git's file");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_external_git_target_replacement_withdraws_resolution_and_guards_close() {
        let dir = temp_path("mergetool-external-replacement");
        std::fs::create_dir_all(&dir).unwrap();
        let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
        std::fs::write(&base, "base\n").unwrap();
        std::fs::write(&local, "ours\n").unwrap();
        std::fs::write(&remote, "theirs\n").unwrap();
        let merged = dir.join("MERGED");
        let (mut app, resolved) =
            test_mergetool_app(&[base, local, remote], merged.clone());
        let result = app.result_panel().unwrap();
        app.panels[result].text = "resolved text\n".into();
        app.panels[result].dirty = true;
        assert!(app.save_result(false));
        assert!(resolved.load(Ordering::Relaxed));

        std::fs::write(&merged, "external replacement\n").unwrap();
        app.publish_resolution();
        assert!(app.merge_unresolved());
        assert!(app.merge_unresolved_on_disk());
        assert!(
            !resolved.load(Ordering::Relaxed),
            "an externally replaced MERGED file must not keep the success exit state",
        );

        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let mut output = ctx.run_ui(input, |ctx| app.quit_guard(ctx));
        assert!(app.quit_guard);
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::CancelClose)
        );
        output.textures_delta.clear();

        std::fs::remove_dir_all(dir).ok();
    }

    #[derive(Default)]
    struct TestStorage(std::collections::BTreeMap<String, String>);

    impl eframe::Storage for TestStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }

        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_owned(), value);
        }

        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }

        fn flush(&mut self) {}
    }

    #[test]
    fn disabled_gitconfig_never_reactivates_saved_features() {
        let app = test_app_with_settings(Settings {
            inherit_gitconfig: false,
            features: Some(vec!["private-preset".into()]),
            ..Settings::default()
        });
        assert!(app.features.is_empty());
        assert!(!app.opts.inherit_gitconfig);
        assert!(
            !app.effective_options()
                .to_args()
                .iter()
                .any(|arg| arg.contains("private-preset"))
        );
    }

    #[test]
    fn an_explicit_empty_feature_selection_survives_startup() {
        let app = test_app_with_settings(Settings {
            features: Some(Vec::new()),
            ..Settings::default()
        });
        assert!(app.features.is_empty());
    }

    #[test]
    fn a_saved_feature_removed_from_gitconfig_is_disabled() {
        let app = test_app_with_settings(Settings {
            features: Some(vec!["delgui-test-feature-that-does-not-exist".into()]),
            ..Settings::default()
        });
        assert!(app.features.is_empty());
        assert!(
            app.notice
                .as_deref()
                .is_some_and(|notice| notice.contains("no longer defined"))
        );
    }

    #[test]
    fn selected_features_are_persisted() {
        let mut app = test_app();
        app.features = ["chosen".to_string()].into_iter().collect();
        let mut storage = TestStorage::default();

        eframe::App::save(&mut app, &mut storage);
        let loaded: Settings = eframe::get_value(&storage, eframe::APP_KEY).unwrap();

        assert_eq!(loaded.features, Some(vec!["chosen".into()]));
    }

    #[test]
    fn app_starts_with_the_fonts_main_already_installed() {
        let settings = Settings {
            ui_pt: 15.0,
            mono_pt: 14.0,
            ..Settings::default()
        };
        let expected = (
            settings.ui_font.clone(),
            settings.ui_font_strong.clone(),
            settings.mono_font.clone(),
            15.0,
            14.0,
        );
        let app = test_app_with_settings(settings);
        assert_eq!(app.installed, expected);
    }

    #[test]
    fn panel_line_detail_is_updated_with_content_metadata() {
        let mut panel = Panel::empty();
        panel.text = "one\ntwo\nthree\n".into();
        panel.resniff();
        assert_eq!(panel.line_count, 3);
        assert_eq!(panel.detail().as_deref(), Some("3 lines"));
    }

    #[test]
    fn first_save_prefers_the_directory_shared_by_the_inputs() {
        let mut app = test_app();
        assert!(app.shared_input_directory().is_none());
        app.panels[0].path = Some("Cargo.toml".into());
        app.panels[1].path = Some("./proposal.conf".into());
        app.start_result(Some(0));
        assert_eq!(app.shared_input_directory(), std::env::current_dir().ok());
        assert_eq!(app.suggested_file_name(), "proposal.merged.conf");
        app.panels[1].path = Some("../proposal.conf".into());
        assert!(app.shared_input_directory().is_none());
    }

    #[test]
    fn git_diff_labels_describe_the_source_without_exposing_temporary_paths() {
        let mut app = test_app();
        let dir = temp_path("git-blob-abcdefgh");
        std::fs::create_dir_all(&dir).unwrap();
        let before = dir.join("client.toml");
        std::fs::write(&before, "old").unwrap();
        app.panels[0].bind_git_diff_input(before.clone(), 0, &before).unwrap();
        app.panels[1].bind_git_diff_input(before.clone(), 1, &before).unwrap();
        assert_eq!(app.panel_label(0), "Before · client.toml");
        assert_eq!(app.panel_label(1), "After · client.toml");
        assert!(app.window_title().contains("Before · client.toml vs After · client.toml"));
        assert_eq!(app.panels[0].path, Some(before.clone()));
        assert_eq!(app.panels[0].header_tooltip(&app.panel_label(0)), before.display().to_string());

        let binary = dir.join("logo.png");
        std::fs::write(&binary, [0x89, 0xff]).unwrap();
        app.panels[0].bind_git_diff_input(binary.clone(), 0, &before).unwrap();
        assert!(app.panels[0].path.is_none());
        assert_eq!(app.panels[0].header_tooltip(&app.panel_label(0)), binary.display().to_string());

        for (i, label) in [(0, "Absent before"), (1, "Absent after")] {
            app.panels[i].bind_git_diff_input("/dev/null".into(), i, &before).unwrap();
            assert_eq!(app.panel_label(i), format!("{label} · client.toml"));
            assert!(app.panels[i].path.is_none());
            assert_eq!(app.panels[i].header_tooltip(&app.panel_label(i)), "/dev/null");
            assert!(!app.panels[i].is_empty(), "a missing Git version occupies its input slot");
            assert!(matches!(app.panels[i].to_input(true), Input::Buffer(bytes) if bytes.is_empty()));
            app.panels[i].bind(before.clone()).unwrap();
            assert_eq!(app.panels[i].git_diff_label, None);
            assert!(app.panels[i].git_diff_source.is_none());
        }
        app.panels[1].path = Some("client.toml".into());
        assert_eq!(app.panel_label(1), "client.toml");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn window_title_identifies_the_pair_and_unsaved_result() {
        let mut app = test_app();
        assert_eq!(app.window_title(), "delgui");
        app.panels[0].text = "left".into();
        app.panels[1].text = "right".into();
        let comparison = app.window_title();
        assert!(comparison.contains("vs") && comparison.ends_with("delgui"));
        app.start_result(None);
        let result = app.result_panel().unwrap();
        app.panels[result].dirty = true;
        assert!(app.window_title().starts_with("Unsaved Result"));
        app.panels[result].dirty = false;
        assert!(app.window_title().starts_with("Unsaved Result"), "an empty result has not been saved");
        let saved = temp_path("window-title-result");
        std::fs::write(&saved, "").unwrap();
        app.panels[result].saved_to = Some(saved.clone());
        app.panels[result].saved_snapshot = Some(String::new());
        app.panels[result].saved_stamp = saved_file_stamp(&saved);
        assert!(app.window_title().starts_with("Result"));
        std::fs::write(&saved, "external edit").unwrap();
        assert!(app.window_title().starts_with("Unsaved Result"));
        std::fs::remove_file(saved).ok();
    }

    #[test]
    fn an_oversized_file_drop_is_rejected_as_one_batch() {
        #[derive(Debug)]
        struct TestDroppedFile(PathBuf);
        impl egui::DroppedFile for TestDroppedFile {
            fn path(&self) -> &Path { &self.0 }
            fn bytes(&self) -> Result<Vec<u8>, String> { Ok(Vec::new()) }
        }
        let mut app = test_app();
        app.panel_rects = vec![
            egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 100.0)),
            egui::Rect::from_min_size(egui::pos2(100.0, 0.0), egui::vec2(100.0, 100.0)),
        ];
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![egui::Event::PointerMoved(egui::pos2(150.0, 50.0))],
            dropped_files: (0..6).map(|n| Arc::new(TestDroppedFile(PathBuf::from(format!("file-{n}")))) as egui::DroppedFileHandle).collect(),
            ..Default::default()
        };
        ctx.run_ui(input, |_ui| app.accept_drops(&ctx)).textures_delta.clear();
        assert!(app.destructive.is_none(), "a partial batch was queued");
        assert!(app.notice.as_deref().is_some_and(|text| text.contains("Nothing was loaded")));
    }

    #[test]
    fn navigation_clamps_a_cursor_left_over_from_a_longer_render() {
        assert_eq!(moved_cursor(99, 2, -1), 0);
        assert_eq!(moved_cursor(99, 2, 1), 0);
    }

    fn find_test_pass(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
        let mut input = screen_input(screen);
        input.events = events;
        let mut output = ctx.run_ui(input, |ui| app.diff_area(ui, ctx, 8.0));
        output.textures_delta.clear();
    }

    fn render_test_pair(app: &mut App, delta: &Delta) {
        let cached = render_job(
            delta, &app.panels[app.reference].to_input(true), &app.panels[app.shown].to_input(true),
            &app.effective_options(), app.current_key(), app.merging(), &Cancel::default(),
        ).unwrap();
        app.cache.insert(app.shown, cached);
    }

    #[test]
    fn clipboard_diff_labels_the_pair_and_preserves_the_filtered_signed_hunks() {
        let mut app = test_app();
        let delta = Delta::discover().expect("the test suite needs delta");
        app.opts.inherit_gitconfig = false;
        app.settings.context = Context::Tight;
        app.opts.whitespace = Whitespace::All;
        app.reference = 1;
        app.shown = 0;
        app.panels[1].text = "x = 1\nunchanged\nMeet Tuesday".into();
        app.panels[0].text = "x=1\nunchanged\nMeet Thursday".into();
        render_test_pair(&mut app, &delta);
        let text = app.clipboard_diff().unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 7);
        assert_eq!(lines[0], "--- B (baseline) · Pasted text");
        assert_eq!(lines[1], "+++ A (candidate) · Pasted text");
        assert!(lines[2].starts_with("@@ -3 +3 @@"));
        assert_eq!(lines[3], "-Meet Tuesday");
        assert_eq!(lines[5], "+Meet Thursday");
        // Git localizes the explanation after the missing-final-newline marker.
        assert!(lines[4].starts_with("\\ ") && lines[6] == lines[4]);
        app.touch_edit(0);
        assert_eq!(app.clipboard_diff(), None);
    }

    #[test]
    fn find_can_expand_a_miss_to_whole_file_without_retyping() {
        let mut app = test_app();
        app.opts.inherit_gitconfig = false;
        app.opts.side_by_side = true;
        app.settings.context = Context::Tight;
        app.panels[0].text = "retry_delay=20\nretry_limit=3\n".into();
        app.panels[1].text = "retry_delay=20\nretry_limit=5\n".into();
        app.show_find = true;
        app.find_query = "retry_delay".into();
        let ctx = diff_test_context(&app);
        ctx.enable_accesskit();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 480.0));
        let pass = |app: &mut App, input| {
            let mut output = ctx.run_ui(input, |ui| app.diff_area(ui, &ctx, 8.0));
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        pass(&mut app, screen_input(screen)); // establish the viewport's render width
        let delta = Delta::discover().expect("the test suite needs delta");
        render_test_pair(&mut app, &delta);
        let tree = pass(&mut app, screen_input(screen));
        assert!(tree.nodes.iter().any(|(_, n)| n.label() == Some("No matches · Changes only")));
        let button = tree.nodes.iter().find(|(_, n)| n.label() == Some("Search whole file")).unwrap().0;
        let mut input = screen_input(screen);
        input.events.push(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click, target_tree: egui::accesskit::TreeId::ROOT,
            target_node: button, data: None,
        }));
        pass(&mut app, input);
        assert!(app.requested);
        assert_eq!(app.settings.context, Context::Whole);
        let waiting = pass(&mut app, screen_input(screen));
        assert!(waiting.nodes.iter().any(|(_, n)| n.label() == Some("No matches · Changes only")));
        render_test_pair(&mut app, &delta);
        let whole = pass(&mut app, screen_input(screen));
        assert_eq!(app.find_query, "retry_delay");
        assert!(whole.nodes.iter().any(|(_, n)| n.label() == Some("1 of 2 · Whole file")));

        // The stored Whole file preference cannot expand a take's zero-context diff.
        app.panels[app.reference].result = true;
        app.building_result = true;
        render_test_pair(&mut app, &delta);
        let merge = pass(&mut app, screen_input(screen));
        assert!(merge.nodes.iter().any(|(_, n)| n.label() == Some("No matches · Changes only")));
        assert!(!merge.nodes.iter().any(|(_, n)| n.label() == Some("Search whole file")));
    }

    #[test]
    fn refining_find_targets_the_current_query_and_keeps_navigation_working() {
        let mut app = test_app();
        let text = (0..160)
            .map(|i| match i {
                0 => "a\n".to_string(),
                80 | 120 => "ab\n".to_string(),
                _ => format!("row {i}\n"),
            })
            .collect::<String>();
        app.cache.insert(app.shown, Cached {
            patch: Box::default(),
            key: app.current_key(),
            lines: ansi::parse(text.as_bytes()).into(),
            columns: app.columns,
            hunks: Vec::new(),
            problem: None,
            warnings: Vec::new(),
            changes: 0,
        });
        app.show_find = true;
        app.find_query = "a".into();
        app.focus_find = true;
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.settings.mono_pt);
        for _ in 0..3 {
            find_test_pass(&mut app, &ctx, Vec::new());
        }

        // Exercise TextEdit's mutation in the same frame as searching. Setting
        // find_query before the frame would miss the original ordering defect.
        // The arrow first: opening the bar selects the query, and refining it
        // starts by putting the caret at its end.
        find_test_pass(&mut app, &ctx, vec![
            egui::Event::Key {
                key: Key::ArrowRight, physical_key: None, pressed: true, repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Text("b".into()),
        ]);
        assert_eq!(app.find_query, "ab");
        let row_height = app.settings.mono_pt * 1.36;
        assert_eq!(app.restore_offset, Some(80.0 * row_height));
        for _ in 0..3 {
            find_test_pass(&mut app, &ctx, Vec::new());
        }
        assert_eq!(app.diff_offset, 80.0 * row_height);

        app.pending_find_move = -1;
        find_test_pass(&mut app, &ctx, Vec::new());
        assert_eq!(app.find_cursor, 1);
        assert_eq!(app.restore_offset, Some(120.0 * row_height));
        app.pending_find_move = 1;
        find_test_pass(&mut app, &ctx, Vec::new());
        assert_eq!(app.find_cursor, 0);
        assert_eq!(app.restore_offset, Some(80.0 * row_height));
    }

    #[test]
    fn find_reuses_matches_until_the_layout_or_query_changes() {
        let mut app = test_app();
        app.show_find = true;
        app.find_query = "target".into();
        let key = app.current_key();
        app.cache.insert(app.shown, Cached {
            patch: Box::default(),
            key, lines: ansi::parse(b"target\nother\ntarget\n").into(),
            columns: app.columns, hunks: Vec::new(), problem: None, warnings: Vec::new(), changes: 0,
        });
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.settings.mono_pt);
        find_test_pass(&mut app, &ctx, Vec::new());
        let first = app.find_matches.as_ref().unwrap().1.as_ptr();
        assert_eq!(app.find_matches.as_ref().unwrap().1.len(), 2);
        find_test_pass(&mut app, &ctx, Vec::new());
        assert_eq!(app.find_matches.as_ref().unwrap().1.as_ptr(), first);
        app.find_query = "other".into();
        find_test_pass(&mut app, &ctx, Vec::new());
        assert_eq!(app.find_matches.as_ref().unwrap().1.len(), 1);
        app.cache.remove(&app.shown);
        find_test_pass(&mut app, &ctx, Vec::new());
        assert!(app.find_matches.is_none());
    }

    #[test]
    fn find_feedback_is_a_polite_accessibility_status() {
        let mut app = test_app();
        app.show_find = true;
        app.find_query = "absent".into();
        app.cache.insert(app.shown, Cached {
            patch: Box::default(),
            key: app.current_key(), lines: ansi::parse(b"present\n").into(),
            columns: app.columns, hunks: Vec::new(), problem: None, warnings: Vec::new(), changes: 0,
        });
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.settings.mono_pt);
        ctx.enable_accesskit();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
        let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
        let update = output.platform_output.accesskit_update.take().unwrap();
        output.textures_delta.clear();
        assert!(update.nodes.iter().any(|(_, node)| {
            node.role() == egui::accesskit::Role::Status
                && node.label() == Some("No matches · Some context")
                && node.live() == Some(egui::accesskit::Live::Polite)
        }));
    }

    #[test]
    fn find_in_a_result_uses_the_drawn_body_after_hunk_controls() {
        for (ui_pt, mono_pt) in [(13.0, 12.5), (20.0, 24.0)] {
            let hunks = (0..60)
                .map(|i| (hunk(i..i + 1, i..i + 1), 2 * i..2 * i + 2))
                .collect();
            let mut app = merging_app("base\n", "candidate\n", hunks);
            app.settings.mono_pt = mono_pt;
            let text = (0..60)
                .map(|i| {
                    if i == 40 {
                        "-TARGET\n+new\n".to_string()
                    } else {
                        format!("-old {i}\n+new {i}\n")
                    }
                })
                .collect::<String>();
            app.cache.get_mut(&1).unwrap().lines = ansi::parse(text.as_bytes()).into();
            app.show_find = true;
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::fonts::test_definitions());
            crate::theme::install(&ctx, ui_pt, mono_pt);
            for _ in 0..3 {
                find_test_pass(&mut app, &ctx, Vec::new());
            }

            app.find_query = "TARGET".into();
            app.find_jump = true;
            find_test_pass(&mut app, &ctx, Vec::new());
            let (top, total) = app.hunk_boxes[40];
            let body_height = 2.0 * mono_pt * 1.36;
            let expected = top + total - body_height;
            assert!((app.restore_offset.unwrap() - expected).abs() < 1.0);
            for _ in 0..3 {
                find_test_pass(&mut app, &ctx, Vec::new());
            }
            assert!((app.diff_offset - expected).abs() < 1.0);
        }
    }

    /// `rows` numbered rows, rendered and cached for the shown pair.
    fn cache_long_diff(app: &mut App, rows: usize, hunks: Vec<(Hunk, Range<usize>)>) {
        let text = (0..rows).map(|i| format!("row {i}\n")).collect::<String>();
        app.cache.insert(app.shown, Cached {
            patch: Box::default(),
            key: app.current_key(),
            lines: ansi::parse(text.as_bytes()).into(),
            columns: app.columns,
            hunks,
            problem: None,
            warnings: Vec::new(),
            changes: 0,
        });
    }

    fn diff_test_context(app: &App) -> egui::Context {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.settings.mono_pt);
        ctx
    }

    fn shaped_chunks(app: &App) -> Vec<Range<usize>> {
        app.prepared.as_ref().expect("a prepared diff").layout.shaped_chunks()
    }

    /// The first frame of a long diff shapes the rows on screen and a viewport
    /// either side -- where it used to shape all of them, 0.9 s and 1.4 GB for
    /// 41,200 rows -- and jumping to the end shapes the end and lets the start
    /// go, so memory follows the viewport rather than the diff.
    #[test]
    fn a_long_diff_is_shaped_only_where_it_is_looked_at() {
        let mut app = test_app();
        cache_long_diff(&mut app, 20_000, Vec::new());
        let ctx = diff_test_context(&app);
        find_test_pass(&mut app, &ctx, Vec::new());
        assert_eq!(shaped_chunks(&app), vec![0..192], "one chunk covers a 480 px window");
        assert_eq!(app.prepared.as_ref().unwrap().layout.shapes(), 1);

        app.restore_offset = Some(app.prepared.as_ref().unwrap().layout.height());
        for _ in 0..3 {
            find_test_pass(&mut app, &ctx, Vec::new());
        }
        let shaped = shaped_chunks(&app);
        assert_eq!(shaped.last().map(|rows| rows.end), Some(20_000), "the end is shaped");
        assert!(!shaped.contains(&(0..192)), "the start was let go: {shaped:?}");
        assert!(
            shaped.iter().map(Range::len).sum::<usize>() <= 2 * 192,
            "{shaped:?} is more than the viewport needs"
        );
    }

    /// Both jumps are arithmetic on rows that have never been shaped, and the
    /// row they land on is shaped by the frame that draws it.
    #[test]
    fn find_and_next_change_land_on_rows_that_were_never_shaped() {
        let mut app = test_app();
        cache_long_diff(
            &mut app,
            20_000,
            vec![
                (hunk(10..12, 10..12), 10..14),
                (hunk(14_990..14_992, 14_990..14_992), 15_000..15_004),
            ],
        );
        let ctx = diff_test_context(&app);
        let line_height = render::row_height(app.settings.mono_pt * 1.36, 1.0);
        find_test_pass(&mut app, &ctx, Vec::new());
        assert_eq!(app.hunk_boxes, vec![(10.0 * line_height, 4.0 * line_height), (15_000.0 * line_height, 4.0 * line_height)]);

        app.pending_hunk_move = 1;
        find_test_pass(&mut app, &ctx, Vec::new());
        assert_eq!(app.hunk_cursor, 1);
        assert_eq!(app.restore_offset, Some(15_000.0 * line_height));
        for _ in 0..3 {
            find_test_pass(&mut app, &ctx, Vec::new());
        }
        assert_eq!(app.diff_offset, 15_000.0 * line_height);
        assert!(shaped_chunks(&app).contains(&(14_976..15_168)));

        app.show_find = true;
        app.find_query = "row 12345".into();
        app.find_jump = true;
        find_test_pass(&mut app, &ctx, Vec::new());
        assert_eq!(app.restore_offset, Some(12_345.0 * line_height));
        for _ in 0..3 {
            find_test_pass(&mut app, &ctx, Vec::new());
        }
        assert_eq!(app.diff_offset, 12_345.0 * line_height);
        assert!(shaped_chunks(&app).contains(&(12_288..12_480)));
    }

    /// A result being built from `count` one-line differences, rendered as two
    /// rows each with nothing between them.
    fn merging_many(count: usize) -> App {
        let base = (0..count).map(|i| format!("old {i}\n")).collect::<String>();
        let cand = (0..count).map(|i| format!("new {i}\n")).collect::<String>();
        let hunks = (0..count)
            .map(|i| (hunk(i..i + 1, i..i + 1), 2 * i..2 * i + 2))
            .collect();
        let mut app = merging_app(&base, &cand, hunks);
        let text = (0..count)
            .map(|i| format!("-old {i}\n+new {i}\n"))
            .collect::<String>();
        app.cache.get_mut(&1).unwrap().lines = ansi::parse(text.as_bytes()).into();
        app
    }

    fn take_controls(update: &egui::accesskit::TreeUpdate) -> Vec<String> {
        update
            .nodes
            .iter()
            .filter_map(|(_, node)| node.label())
            .filter(|label| label.starts_with("Use B's version"))
            .map(str::to_owned)
            .collect()
    }

    /// Only the take controls near the viewport are drawn, however many
    /// differences there are -- drawing every one every frame is what made
    /// merge mode's frame time grow with them -- while the counter, the walk
    /// and the hunk geometry still cover every difference.
    #[test]
    fn merge_mode_draws_only_the_controls_near_the_viewport() {
        let count = 300;
        let mut app = merging_many(count);
        let ctx = diff_test_context(&app);
        ctx.enable_accesskit();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
        let pass = |app: &mut App| {
            let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
            output.textures_delta.clear();
            output.platform_output.accesskit_update.take().expect("AccessKit tree update")
        };
        // The first pass measures a control row; the second is laid out with it.
        pass(&mut app);
        let update = pass(&mut app);
        let drawn = take_controls(&update);
        assert!(
            !drawn.is_empty() && drawn.len() < 30,
            "{} of {count} take controls were drawn",
            drawn.len()
        );
        assert!(update.nodes.iter().any(|(_, node)| {
            node.role() == egui::accesskit::Role::Status
                && node.label().is_some_and(|label| label.starts_with("Difference 1 of 300:"))
        }));

        // Every difference is placed, and the control row each is placed with
        // is the one that was measured.
        let line_height = render::row_height(app.settings.mono_pt * 1.36, 1.0);
        let gap = app.hunk_control_height.expect("a control row was measured");
        assert_eq!(app.hunk_boxes.len(), count);
        for (n, &(top, height)) in app.hunk_boxes.iter().enumerate() {
            assert!((height - (gap + 2.0 * line_height)).abs() < 0.01);
            assert!((top - n as f32 * height).abs() < 0.5, "hunk {n} is at {top}");
        }

        // Walking to a difference far below brings its control into being.
        let target = 200;
        let location = location(&app.cache[&1].hunks[target].0);
        assert!(!drawn.iter().any(|label| label.contains(&format!("at {location} —"))));
        app.hunk_cursor = target - 1;
        app.pending_hunk_move = 1;
        let mut update = pass(&mut app);
        for _ in 0..3 {
            update = pass(&mut app);
        }
        assert_eq!(app.hunk_cursor, target);
        assert!((app.diff_offset - app.hunk_boxes[target].0).abs() < 0.5);
        assert!(
            take_controls(&update)
                .iter()
                .any(|label| label.contains(&format!("at {location} —"))),
            "the control for difference {target} is not drawn where Next change went"
        );
    }

    /// The geometry a take restores the viewport with is arithmetic, so it
    /// exists for a difference whose control is culled -- the usual case, since
    /// a take that moves the viewport is one made above it.
    #[test]
    fn a_take_above_the_viewport_keeps_the_rows_on_screen_in_place() {
        let mut app = merging_many(300);
        let ctx = diff_test_context(&app);
        find_test_pass(&mut app, &ctx, Vec::new());
        app.restore_offset = Some(app.hunk_boxes[150].0);
        for _ in 0..3 {
            find_test_pass(&mut app, &ctx, Vec::new());
        }
        let offset = app.diff_offset;
        assert!(offset > 0.0);
        let (top, height) = app.hunk_boxes[100];
        app.take_hunk(100, &ctx);
        assert_eq!(app.pending_offset, Some((offset - height).max(top)));
    }

    fn temp_path(label: &str) -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time went backwards")
            .as_nanos();
        std::env::temp_dir().join(format!("delgui-{label}-{}-{nonce}", std::process::id()))
    }

    fn file_panel(text: &str) -> Panel {
        let mut p = Panel::empty();
        p.text = text.to_string();
        p.path = Some(PathBuf::from("/tmp/thing.rs"));
        p.resniff();
        p
    }

    #[test]
    fn opening_a_candidate_selects_its_diff_only_after_a_successful_read() {
        let path = temp_path("choose-candidate");
        std::fs::write(&path, "proposal\n").unwrap();
        let mut app = test_app();
        app.add_panel();
        app.request_destructive(DestructiveAction::LoadFiles(vec![(2, path.clone())]));
        assert_eq!((app.reference, app.shown, app.focused), (0, 2, 2));
        assert_eq!((app.reveal_panel, app.reveal_pair), (Some(2), Some(2)));
        app.open_into(0, path.clone());
        assert_eq!((app.reference, app.shown, app.focused), (0, 2, 0));
        std::fs::remove_file(&path).unwrap();
        app.open_into(1, path);
        assert!(app.error.is_some());
        assert_eq!((app.reference, app.shown, app.focused), (0, 2, 0));
    }

    #[test]
    fn opening_a_selected_result_preserves_contents_and_save_identity() {
        let dir = temp_path("open-selected-result");
        std::fs::create_dir_all(&dir).unwrap();
        let opened = dir.join("new-input.txt");
        std::fs::write(&opened, "replacement input\n").unwrap();

        for mergetool in [false, true] {
            for dirty in [false, true] {
                let saved = dir.join(format!("result-{mergetool}-{dirty}.txt"));
                let resolved = Arc::new(AtomicBool::new(false));
                let mut app = test_app();
                app.panels[0].text = "seed\n".into();
                app.panels[1].text = "candidate\n".into();
                app.start_result(Some(0));
                let result = app.result_panel().unwrap();
                if mergetool {
                    app.mergetool = Some(MergeTool {
                        merged: saved.clone(),
                        resolved: resolved.clone(),
                    });
                }
                assert!(app.save_result_to(result, saved.clone(), true));
                if dirty {
                    app.panels[result].text.push_str("manual edit\n");
                    app.result_edited(result);
                }
                app.stop_building();
                app.set_reference(0);
                app.shown = result;
                app.publish_resolution();
                let before = (
                    app.panels[result].text.clone(),
                    app.panels[result].saved_snapshot.clone(),
                    app.panels[result].saved_stamp,
                    app.panels[result].revision,
                    app.result_identity_view(result).state,
                );

                // This is the native Open shortcut route. The result guard
                // must return before a file dialog is created.
                let ctx = egui::Context::default();
                let mut input = egui::RawInput::default();
                input.events.push(egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
                input.events.push(egui::Event::Key {
                    key: Key::O,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                });
                let mut output = ctx.run_ui(input, |_ui| {
                    let actions = app.capture_keys(&ctx);
                    app.handle_keys(&ctx, actions);
                });
                output.textures_delta.clear();
                assert!(app.notice.as_deref().is_some_and(|text| text.contains("input panel")));
                assert!(app.destructive.is_none());

                // A caller bypassing the dialog still cannot bind a result to
                // an input path or leave unrelated text claiming to be saved.
                app.open_into(result, opened.clone());
                app.publish_resolution();
                assert_eq!(app.panels[result].text, before.0);
                assert_eq!(app.panels[result].saved_snapshot, before.1);
                assert!(app.panels[result].saved_stamp == before.2);
                assert_eq!(app.panels[result].revision, before.3);
                assert_eq!(app.result_identity_view(result).state, before.4);
                assert_eq!(app.panels[result].saved_to.as_ref(), Some(&saved));
                assert_eq!(app.result_save_target(result).as_ref(), Some(&saved));
                assert!(app.panels[result].path.is_none());
                assert!(app.panels[result].result);
                assert_eq!(app.panels[result].dirty, dirty);
                assert_eq!(app.panel_has_unsaved_content(result), dirty);
                assert_eq!(resolved.load(Ordering::Relaxed), mergetool && !dirty);
                assert_eq!(std::fs::read_to_string(&saved).unwrap(), "seed\n");
            }
        }

        let mut app = test_app();
        app.open_into(1, opened.clone());
        assert_eq!(app.panels[1].text, "replacement input\n");
        assert_eq!(app.panels[1].path.as_ref(), Some(&opened));
        assert_eq!(app.focus_panel, Some(1));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn explicit_file_pairs_compare_even_when_one_or_both_files_are_empty() {
        let dir = temp_path("empty-file-comparison");
        std::fs::create_dir_all(&dir).unwrap();
        let left = dir.join("left.txt");
        let right = dir.join("right.txt");
        let delta = Delta::discover().expect("the test suite needs delta");
        for (a, b) in [("", "added\n"), ("deleted\n", ""), ("", "")] {
            std::fs::write(&left, a).unwrap();
            std::fs::write(&right, b).unwrap();
            let mut app = test_app_with_launch(
                delta.clone(),
                Settings { inherit_gitconfig: false, ..Settings::default() },
                Launch { files: vec![left.clone(), right.clone()], ..Launch::default() },
            );
            assert!(app.compared, "explicit file pair {a:?} / {b:?} waits for Compare");
            assert_eq!(app.panels[0].path.as_ref(), Some(&left));
            assert_eq!(app.panels[1].path.as_ref(), Some(&right));
            let cached = render_job(
                &delta,
                &app.panels[0].to_input(true),
                &app.panels[1].to_input(true),
                &app.effective_options(),
                app.current_key(),
                false,
                &Cancel::default(),
            ).unwrap();
            assert_eq!(render::is_empty(&cached.lines), a == b);
            if a != b {
                let change = &cached.hunks[0].0;
                assert_eq!(change.old.len(), usize::from(!a.is_empty()));
                assert_eq!(change.new.len(), usize::from(!b.is_empty()));
            }

            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut output = ctx.run_ui(Default::default(), |ui| app.toolbar(ui, &ctx));
            output.textures_delta.clear();
            let update = output.platform_output.accesskit_update.unwrap();
            let compare = update.nodes.iter().find(|(_, node)| {
                node.label().is_some_and(|label| label.starts_with("Compare"))
            }).expect("Compare action");
            assert!(!compare.1.is_disabled(), "empty files must remain retryable");
        }

        let startup = |files, preload| test_app_with_launch(
            delta.clone(), Settings::default(),
            Launch { files, preload, ..Launch::default() },
        );
        assert!(!startup(Vec::new(), None).compared);
        assert!(!startup(vec![left], None).compared);
        assert!(!startup(Vec::new(), Some("clipboard only".into())).compared);
        assert!(startup(vec![right], Some("clipboard content".into())).compared);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn toolbar_controls_share_a_center_at_normal_and_large_font_sizes() {
        for width in [1_240.0, 720.0] {
            for ui_pt in [13.0, 20.0] {
                for state in ["empty", "ready", "rendering"] {
                    let mut app = test_app();
                    if state != "empty" {
                        app.panels[0].text = "left".into();
                        app.panels[1].text = "right".into();
                    }
                    if state == "rendering" {
                        app.in_flight = Some(app.current_key());
                    }
                    let ctx = egui::Context::default();
                    ctx.set_fonts(crate::fonts::test_definitions());
                    crate::theme::install(&ctx, ui_pt, 12.5);
                    ctx.enable_accesskit();
                    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 480.0));
                    let mut output = ctx.run_ui(screen_input(screen), |ui| app.toolbar(ui, &ctx));
                    output.textures_delta.clear();
                    let update = output.platform_output.accesskit_update.unwrap();
                    let bounds = |name: &str| {
                        update.nodes.iter().find_map(|(_, node)| {
                            node.label().filter(|label| label.starts_with(name))
                                .and_then(|_| node.bounds())
                        }).unwrap_or_else(|| panic!("missing toolbar action {name}"))
                    };
                    let compare = bounds(if state == "rendering" { "Rendering…" } else { "Compare" });
                    let center = (compare.y0 + compare.y1) / 2.0;
                    for name in ["Side by side", "Numbers", "Wrap", "Settings", "+ Panel", "Help"] {
                        let other = bounds(name);
                        let difference = ((other.y0 + other.y1) / 2.0 - center).abs();
                        assert!(
                            difference <= 1.0,
                            "{width}pt / {ui_pt}pt / {state}: {name} is {difference}pt off Compare's center",
                        );
                    }
                    assert_inside_screen(screen, compare, "Compare");
                    for name in ["Settings", "+ Panel", "Help"] {
                        assert_inside_screen(screen, bounds(name), name);
                    }
                    assert!(bounds("+ Panel").x1 <= bounds("Settings").x0);
                    assert!(bounds("Settings").x1 <= bounds("Help").x0);
                    assert!(compare.x1 <= bounds("+ Panel").x0);
                }
            }
        }
    }

    #[test]
    fn toolbar_tab_order_follows_its_visual_order() {
        let mut app = test_app();
        app.panels[0].text = "left".into();
        app.panels[1].text = "right".into();
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, 20.0, 12.5);
        ctx.enable_accesskit();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 480.0));
        let expected = ["Compare", "Side by side", "Numbers", "Wrap", "+ Panel", "Settings", "Help"];
        for name in expected {
            let mut input = screen_input(screen);
            input.events.push(egui::Event::Key {
                key: Key::Tab, physical_key: None, pressed: true, repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            let mut output = ctx.run_ui(input, |ui| app.toolbar(ui, &ctx));
            let update = output.platform_output.accesskit_update.take().expect("AccessKit tree");
            output.textures_delta.clear();
            let focused = ctx.memory(|memory| memory.focused()).expect("Tab focused a control");
            let label = update.nodes.iter().find(|(id, _)| *id == focused.accesskit_id())
                .and_then(|(_, node)| node.label())
                .unwrap_or("<unlabelled>");
            assert!(label.starts_with(name), "expected {name:?}, Tab reached {label:?}");
        }
    }

    #[test]
    fn enter_shortcuts_do_not_activate_a_focused_toolbar_button() {
        for focused in ["Help", "Compare"] {
            for taking in [false, true] {
                let mut app = merging_app("a\n", "b\n", vec![(hunk(0..1, 0..1), 0..2)]);
                app.cache.get_mut(&1).unwrap().lines = ansi::parse(b"-a\n+b\n").into();
                let ctx = egui::Context::default();
                ctx.set_fonts(crate::fonts::test_definitions());
                crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.settings.mono_pt);
                ctx.enable_accesskit();
                // Let real panel sizing establish columns before making this
                // fixture fresh. No test subprocess is needed during warmup.
                app.in_flight = Some(app.current_key());
                for _ in 0..3 {
                    app_ui_test_pass(&mut app, &ctx, Vec::new());
                }
                app.in_flight = None;
                let key = app.current_key();
                app.cache.get_mut(&app.shown).unwrap().key = key;
                let initial = app_ui_test_pass(&mut app, &ctx, Vec::new());
                let target = initial.nodes.iter().find(|(_, node)| {
                    node.label().is_some_and(|label| label.starts_with(focused))
                }).unwrap().0;
                app_ui_test_pass(&mut app, &ctx, vec![egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Focus,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: target,
                    data: None,
                })]);
                let modifiers = if taking {
                    egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT)
                } else {
                    egui::Modifiers::COMMAND
                };
                app_ui_test_pass(&mut app, &ctx, vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::Key {
                        key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers,
                    },
                ]);
                assert_eq!(app.panels[app.reference].text, if taking { "b\n" } else { "a\n" });
                assert!(!app.show_help, "Enter shortcut also activated {focused}");
                assert!(!ctx.input(|input| input.key_pressed(Key::Enter)));
                if taking {
                    // No release: egui derives repeat=true for a held chord.
                    app_ui_test_pass(&mut app, &ctx, vec![
                        egui::Event::ModifiersChanged(modifiers),
                        egui::Event::Key {
                            key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers,
                        },
                    ]);
                    assert!(!app.show_help, "held Take activated {focused}");
                    assert!(!ctx.input(|input| input.key_pressed(Key::Enter)));
                }
            }
        }
    }

    fn app_ui_test_pass(
        app: &mut App,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> egui::accesskit::TreeUpdate {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1_240.0, 860.0));
        let mut input = screen_input(screen);
        input.events = events;
        // Separate TextEdit undo snapshots without sleeps.
        input.time = Some(ctx.cumulative_frame_nr() as f64 * 1.1);
        let mut frame = eframe::Frame::_new_kittest();
        app.quit_menu_guarded = true;
        eframe::App::raw_input_hook(app, ctx, &mut input);
        let mut output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
        output.textures_delta.clear();
        output.platform_output.accesskit_update.unwrap()
    }

    #[test]
    fn full_shortcut_chords_undo_and_redo_takes_from_the_diff() {
        let mut app = merging_app("a\n", "b\n", vec![(hunk(0..1, 0..1), 0..2)]);
        app.cache.get_mut(&1).unwrap().lines = ansi::parse(b"-a\n+b\n").into();
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.settings.mono_pt);
        ctx.enable_accesskit();
        app.in_flight = Some(app.current_key());
        for _ in 0..3 {
            app_ui_test_pass(&mut app, &ctx, Vec::new());
        }
        app.take_hunk(0, &ctx);
        let result = app.result_panel().unwrap();
        assert_eq!(app.panels[result].text, "b\n");
        ctx.memory_mut(|memory| memory.request_focus(render::diff_region_id()));
        for (shift, expected) in [(false, "a\n"), (true, "b\n")] {
            let modifiers = egui::Modifiers { shift, ..egui::Modifiers::COMMAND };
            app_ui_test_pass(&mut app, &ctx, vec![
                egui::Event::ModifiersChanged(modifiers),
                egui::Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers },
                egui::Event::Key { key: Key::Z, physical_key: None, pressed: false, repeat: false, modifiers },
                egui::Event::ModifiersChanged(egui::Modifiers::NONE),
            ]);
            assert!(!ctx.text_edit_focused());
            assert_eq!(app.panels[result].text, expected, "take history shortcut was lost after modifier release");
            assert!(!ctx.input(|input| input.key_pressed(Key::Z)));
        }
    }

    #[test]
    fn loaded_large_inputs_explain_compare_without_starting_an_automatic_render() {
        let dir = temp_path("large-ready-state");
        std::fs::create_dir_all(&dir).unwrap();
        let left = dir.join("left.txt");
        let right = dir.join("right.txt");
        let line = format!("{}\n", "a line of text to compare; ".repeat(10));
        let content = line.repeat(AUTO_RENDER_BYTES / (2 * line.len()) + 1);
        std::fs::write(&left, &content).unwrap();
        std::fs::write(&right, &content).unwrap();
        let large = test_app_with_launch(
            test_delta(),
            Settings::default(),
            Launch { files: vec![left, right], ..Launch::default() },
        );
        assert!(large.compared);
        assert!(large.pair_bytes() > AUTO_RENDER_BYTES);
        let mut paste = test_app();
        paste.panels[0].text = "left\n".into();
        paste.panels[1].text = "right\n".into();
        let mut rendering = test_app();
        rendering.panels[0].text = "left\n".into();
        rendering.in_flight = Some(rendering.current_key());
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        ctx.enable_accesskit();
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        for (mut app, title, explanation, pending) in [
            (test_app(), "Nothing to compare yet", "Put text in two panels", false),
            (paste, "Ready to compare", "Choose Compare", false),
            (large, "Ready to compare", "Automatic comparison is paused for large inputs", false),
            (rendering, "Comparing…", "Preparing the differences", true),
        ] {
            ctx.memory_mut(|m| *m = Default::default());
            crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.settings.mono_pt);
            for _ in 0..2 {
                let tree = app_ui_test_pass(&mut app, &ctx, Vec::new());
                let contains = |expected: &str| tree.nodes.iter().any(|(_, node)| {
                    node.label().or(node.value()).is_some_and(|text| text.contains(expected))
                });
                assert!(contains(title), "missing state: {title}");
                assert!(contains(explanation), "missing next step: {explanation}");
                if title == "Ready to compare" {
                    assert!(contains(keys::compare_label()));
                    assert!(!contains("Nothing to compare yet"));
                }
                assert_eq!(app.in_flight.is_some(), pending, "empty-state copy changed rendering policy");
                assert!(!app.requested);
            }
        }
        std::fs::remove_dir_all(dir).ok();
    }

    /// The first screen names the shortcuts overlay, so it has to open it: as
    /// text, that row told a newcomer about a list they could only reach by
    /// already knowing its chord or spotting the `?`.
    #[test]
    fn the_empty_screen_opens_the_shortcuts_overlay_and_explains_the_baseline() {
        let mut app = test_app();
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.settings.mono_pt);
        ctx.enable_accesskit();
        let tree = app_ui_test_pass(&mut app, &ctx, Vec::new());
        assert!(tree.nodes.iter().any(|(_, node)| {
            node.label().or(node.value()).is_some_and(|text| text.starts_with("Click a panel's letter"))
        }), "the baseline tip is missing");
        let link = tree.nodes.iter().find(|(_, node)| {
            node.role() == egui::accesskit::Role::Link && node.label() == Some("keyboard shortcuts")
        }).expect("the shortcuts row is a link").0;
        assert!(!app.show_help);
        app_ui_test_pass(&mut app, &ctx, vec![egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: link,
            data: None,
        })]);
        assert!(app.show_help, "clicking the shortcuts row did not open the overlay");
    }

    #[test]
    fn native_panel_paste_preserves_selected_text_and_opens_each_candidate() {
        use egui::{Event, Modifiers};
        for platform in [Modifiers::MAC_CMD, Modifiers::CTRL] {
            let mut app = test_app();
            let (ctx, _) = modal_test_context();
            let command = Modifiers::COMMAND.plus(platform);
            let shifted = command.plus(Modifiers::SHIFT);
            app_ui_test_pass(&mut app, &ctx, Vec::new());
            assert!(ctx.memory(|memory| memory.has_focus(panel_edit_id(0))));
            app_ui_test_pass(&mut app, &ctx, vec![
                Event::ModifiersChanged(command),
                Event::Paste("original query".into()),
                Event::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: command },
                Event::Key { key: Key::A, physical_key: None, pressed: false, repeat: false, modifiers: command },
                Event::ModifiersChanged(shifted),
            ]);
            let selection = || egui::TextEdit::load_state(&ctx, panel_edit_id(0)).unwrap()
                .cursor.char_range().unwrap();
            let selected = selection();
            assert!(!selected.is_empty());
            // winit consulted the clipboard on V-down. Only the V-up survives
            // as a key event, and here both modifiers were held last frame.
            app_ui_test_pass(&mut app, &ctx, vec![
                Event::Paste("second query".into()),
                Event::Key { key: Key::V, physical_key: None, pressed: false, repeat: false, modifiers: shifted },
                Event::ModifiersChanged(Modifiers::NONE),
            ]);
            assert_eq!(app.pair(), (0, 1));
            assert_eq!(app.panels[0].text, "original query");
            assert_eq!(selection(), selected);
            assert_eq!(app.panels[1].text, "second query");
            app_ui_test_pass(&mut app, &ctx, Vec::new());
            assert!(ctx.memory(|memory| memory.has_focus(panel_edit_id(1))));
            // Both paste forms can arrive together. The editor handles its own
            // paste before focus moves to the new candidate.
            app_ui_test_pass(&mut app, &ctx, vec![
                Event::ModifiersChanged(command), Event::Paste("!".into()),
                Event::ModifiersChanged(shifted), Event::Paste("third query".into()),
                Event::ModifiersChanged(Modifiers::NONE),
            ]);
            assert_eq!(app.pair(), (0, 2));
            assert_eq!(app.panels[0].text, "original query");
            assert!(app.panels[1].text.contains("second query") && app.panels[1].text.contains('!'));
            assert_eq!(app.panels[2].text, "third query");
        }
    }

    #[test]
    fn native_panel_paste_leaves_modal_and_focus_loss_events_alone() {
        use egui::{Event, Modifiers};
        let mut app = test_app();
        let ctx = egui::Context::default();
        let shifted = Modifiers::COMMAND.plus(Modifiers::SHIFT);
        for (modal, events) in [
            (true, vec![Event::ModifiersChanged(shifted), Event::Paste("in dialog".into())]),
            (false, vec![Event::ModifiersChanged(shifted), Event::WindowFocused(false),
                         Event::WindowFocused(true), Event::Paste("regular paste".into())]),
        ] {
            app.show_help = modal;
            let mut input = egui::RawInput { events: events.clone(), ..Default::default() };
            eframe::App::raw_input_hook(&mut app, &ctx, &mut input);
            assert_eq!(input.events, events);
            assert!(app.pending_panel_pastes.is_empty());
        }
    }

    #[test]
    fn editor_shortcuts_keep_newlines_undo_and_same_frame_save_correct() {
        let dir = temp_path("editor-shortcuts");
        std::fs::create_dir_all(&dir).unwrap();
        let saved = dir.join("result.txt");
        let mut app = merging_app("result\n", "candidate\n", vec![(hunk(0..1, 0..1), 0..2)]);
        app.cache.get_mut(&1).unwrap().lines = ansi::parse(b"-result\n+candidate\n").into();
        app.panels[0].text = "source\n".into();
        let result = app.result_panel().unwrap();
        assert!(app.save_result_to(result, saved.clone(), true));
        app.in_flight = Some(app.current_key());
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.settings.mono_pt);
        ctx.enable_accesskit();
        for _ in 0..3 {
            app_ui_test_pass(&mut app, &ctx, Vec::new());
        }
        let focus = |app: &mut App, prefix: &str| {
            let tree = app_ui_test_pass(app, &ctx, Vec::new());
            let target = tree.nodes.iter().find(|(_, node)| {
                node.label().is_some_and(|label| label.starts_with(prefix))
            }).unwrap().0;
            app_ui_test_pass(app, &ctx, vec![egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Focus,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: target,
                data: None,
            })]);
        };
        let chord = |key, shift| {
            let modifiers = egui::Modifiers { shift, ..egui::Modifiers::COMMAND };
            vec![
                egui::Event::ModifiersChanged(modifiers),
                egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
                egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
                egui::Event::ModifiersChanged(egui::Modifiers::NONE),
            ]
        };

        for (label, panel) in [("Panel A editor", 0), ("Result editor", result)] {
            focus(&mut app, label);
            let before = app.panels[panel].text.clone();
            app_ui_test_pass(&mut app, &ctx, chord(Key::Enter, false));
            assert_eq!(app.panels[panel].text, before, "Compare inserted a newline in {label}");
        }

        focus(&mut app, "Result editor");
        app_ui_test_pass(&mut app, &ctx, vec![egui::Event::Text("typed".into())]);
        let before_save = app.panels[result].text.clone();
        let mut edit_and_save = vec![egui::Event::Text(" and saved".into())];
        edit_and_save.extend(chord(Key::S, false));
        app_ui_test_pass(&mut app, &ctx, edit_and_save);
        let after_save = app.panels[result].text.clone();
        assert_ne!(after_save, before_save);
        assert_eq!(std::fs::read_to_string(&saved).unwrap(), after_save);
        assert!(!app.panels[result].dirty);

        app_ui_test_pass(&mut app, &ctx, chord(Key::Z, false));
        assert_eq!(app.panels[result].text, before_save, "TextEdit lost its undo chord");
        app_ui_test_pass(&mut app, &ctx, Vec::new());
        app_ui_test_pass(&mut app, &ctx, chord(Key::Z, true));
        assert_eq!(app.panels[result].text, after_save, "TextEdit lost its redo chord");

        // Take while the result editor retains focus; it must not also insert
        // Enter before deciding whether the cached hunk is still applicable.
        app.panels[result].text = "result\n".into();
        let key = app.current_key();
        app.cache.get_mut(&app.shown).unwrap().key = key;
        app_ui_test_pass(&mut app, &ctx, chord(Key::Enter, true));
        assert_eq!(app.panels[result].text, "candidate\n");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn source_panel_height_stays_bounded_across_frames_and_candidate_changes() {
        let mut app = test_app();
        while app.panels.len() < 6 {
            app.add_panel();
        }
        for (i, panel) in app.panels.iter_mut().enumerate() {
            panel.text = format!("panel {i}\n").repeat(20);
            panel.resniff();
        }
        app.in_flight = Some(app.current_key());
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.settings.mono_pt);
        ctx.enable_accesskit();
        for frame in 0..12 {
            if frame == 5 {
                app.shown = 5;
                app.reveal_panel = Some(5);
            }
            app_ui_test_pass(&mut app, &ctx, Vec::new());
            let height = app.panel_rects.iter().map(|rect| rect.height()).fold(0.0, f32::max);
            assert!(height <= 270.0, "frame {frame}: source card grew to {height}pt");
        }
    }

    #[test]
    fn stale_status_stays_inside_even_a_short_diff_region() {
        for height in [20.0, 50.0, 120.0] {
            let app = test_app();
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::fonts::test_definitions());
            crate::theme::install(&ctx, 20.0, 24.0);
            ctx.enable_accesskit();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, height));
            for _ in 0..3 {
                let mut output = ctx.run_ui(screen_input(screen), |ui| {
                    ui.set_min_size(screen.size());
                    app.stale_pill(ui, &ui::tokens(ui));
                });
                output.textures_delta.clear();
                let update = output.platform_output.accesskit_update.unwrap();
                for (_, node) in update.nodes.iter().filter(|(_, node)| {
                    node.value().is_some_and(|text| text.starts_with("Out of date"))
                }) {
                    assert_inside_screen(screen, node.bounds().unwrap(), "stale diff status");
                }
                if height >= 50.0 {
                    assert!(update.nodes.iter().any(|(_, node)| {
                        node.value().is_some_and(|text| text.starts_with("Out of date"))
                    }), "stale state should remain visible when it fits");
                }
            }
        }
    }

    /// The panel is an editor, so what it shows has to be what gets compared.
    /// Handing delta the path instead means it re-reads the file and renders
    /// something the user cannot see -- which looked exactly like the app
    /// ignoring every keystroke.
    #[test]
    fn editing_a_file_panel_compares_the_buffer_and_not_the_file() {
        let mut p = file_panel("fn main() {}\n");
        assert!(
            matches!(p.to_input(false), Input::Path(_)),
            "an untouched file goes as a path"
        );
        p.edited = true;
        match p.to_input(false) {
            Input::Buffer(b) => assert_eq!(b, p.text.as_bytes()),
            Input::Path(_) => panic!("an edited panel handed delta the file on disk"),
        }
    }

    /// Merge mode splices `panel.text`, so the diff it splices from has to have
    /// been made of `panel.text` too. Handing git the path instead lets the file
    /// change between the diff and the take.
    #[test]
    fn merge_mode_sends_both_sides_as_buffers() {
        let p = file_panel("fn main() {}\n");
        assert!(matches!(p.to_input(true), Input::Buffer(_)));
    }

    /// Once the bytes travel as a pipe, delta has no filename to infer from, so
    /// the extension has to survive as `--default-language`.
    #[test]
    fn an_edited_file_panel_still_knows_its_language() {
        let mut p = file_panel("fn main() {}\n");
        p.edited = true;
        assert_eq!(p.language_hint().as_deref(), Some("rs"));
    }

    #[test]
    fn an_explicit_language_beats_both_the_extension_and_the_sniffer() {
        let mut p = file_panel("fn main() {}\n");
        p.language = Some("py".into());
        assert_eq!(p.language_hint().as_deref(), Some("py"));
        p.language = Some("   ".into());
        assert_eq!(
            p.language_hint().as_deref(),
            Some("rs"),
            "blank is not a choice"
        );
    }

    #[test]
    fn an_explicit_language_override_uses_a_buffer_snapshot() {
        let mut panel = file_panel("fn main() {}\n");
        panel.language = Some("py".into());
        match panel.to_input(true) {
            Input::Buffer(bytes) => assert_eq!(bytes, panel.text.as_bytes()),
            Input::Path(_) => panic!("a real extension would override the explicit language"),
        }
    }

    /// Prose is a normal thing to paste and delta renders it fine unhighlighted.
    #[test]
    fn a_pasted_prose_panel_claims_no_language() {
        let mut p = Panel::empty();
        p.text = "The quick brown fox jumps over the lazy dog.\nIt did so twice.\n".into();
        p.resniff();
        assert_eq!(p.language_hint(), None);
    }

    /// Clearing a panel has to drop the watch with the path, or the watcher
    /// keeps waking the UI for a file nothing is looking at.
    #[test]
    fn clearing_a_panel_stops_it_following_anything() {
        let mut p = file_panel("x\n");
        p.watch = true;
        p.clear();
        assert!(p.path.is_none() && !p.watch);
    }

    #[test]
    fn oversized_files_are_refused_before_binding() {
        let path = temp_path("oversized");
        let file = File::create(&path).unwrap();
        file.set_len(MAX_PANEL_BYTES as u64 + 1).unwrap();
        let mut panel = Panel::empty();
        panel.text = "keep me\n".into();

        let error = panel.bind(path.clone()).unwrap_err();

        assert!(error.contains("stops at"));
        assert_eq!(panel.text, "keep me\n");
        assert!(panel.path.is_none());
        let _ = std::fs::remove_file(path);
    }

    /// A folder is named as one, with the reason it cannot be a panel. It used
    /// to be "could not read … as text: it is not a regular file", which is
    /// true and says nothing about what delgui does take.
    #[test]
    fn a_folder_is_refused_without_opening_it_and_says_what_is_compared() {
        let dir = temp_path("directory-input");
        std::fs::create_dir_all(&dir).unwrap();

        let error = String::from(read_panel_text(&dir).unwrap_err());

        assert_eq!(
            error,
            format!("{} is a folder. delgui compares one pair of files at a time.", dir.display()),
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Previous/Next change and the "n of m" counter are driven by
    /// `Cached::hunks`, which used to be filled only while merging -- so in a
    /// plain comparison, which is what the app mostly is, the controls never
    /// appeared and nothing said how many differences there were.
    #[test]
    fn a_plain_render_knows_where_its_differences_are() {
        let delta = Delta::discover().expect("these tests require `delta` on PATH");
        let mut lines: Vec<String> = (0..20).map(|i| format!("line {i}\n")).collect();
        let before: String = lines.concat();
        // Far enough apart that three lines of context cannot join them.
        lines[2] = "line two, changed\n".into();
        lines[17] = "line seventeen, changed\n".into();
        let after: String = lines.concat();

        for hunk_headers in [false, true] {
            let mut app = test_app();
            app.opts.hunk_headers = hunk_headers;
            app.panels[0].text = before.clone();
            app.panels[1].text = after.clone();
            assert!(!app.merging());

            let cached = render_job(
                &delta,
                &Input::Buffer(before.clone().into_bytes()),
                &Input::Buffer(after.clone().into_bytes()),
                &app.effective_options(),
                app.current_key(),
                false,
                &Cancel::default(),
            )
            .expect("render");

            assert_eq!(
                cached.hunks.len(),
                2,
                "two changes three lines apart are two differences (headers={hunk_headers})",
            );
            for (_, span) in &cached.hunks {
                assert!(
                    span.start < span.end && span.end <= cached.lines.len(),
                    "a difference points outside the rows that get drawn",
                );
            }
            assert!(
                !cached.lines.iter().any(|line| line
                    .spans
                    .iter()
                    .any(|span| span.text.contains(merge::HUNK_LABEL))),
                "the mark delta was asked for is still on screen (headers={hunk_headers})",
            );
        }
    }

    /// Which side a panel is on is the whole meaning of red and green, so
    /// swapping has to be exact: the same two panels, the other way round.
    #[test]
    fn swapping_sides_exchanges_the_two_panels_and_nothing_else() {
        let mut app = test_app();
        app.add_panel();
        app.reference = 0;
        app.shown = 2;
        app.swap_sides();
        assert_eq!((app.reference, app.shown), (2, 0));

        // The difference from `MakeReference`, which promotes the shown panel
        // and lets `normalize` pick whatever is left: the *first* other panel,
        // which past two panels is not the one that was the baseline.
        app.reference = 1;
        app.shown = 2;
        app.swap_sides();
        assert_eq!((app.reference, app.shown), (2, 1));
        app.reference = 1;
        app.shown = 2;
        let shown = app.shown;
        app.set_reference(shown);
        assert_eq!((app.reference, app.shown), (2, 0));

        // And back again, which is what makes it a toggle rather than a walk.
        app.reference = 0;
        app.shown = 1;
        app.swap_sides();
        app.swap_sides();
        assert_eq!((app.reference, app.shown), (0, 1));
    }

    /// The baseline is the result being built and its candidates are what it is
    /// built from; there is no other way round for that to be. The button is
    /// drawn only in the same branch, so this is the keyboard's guard.
    #[test]
    fn swapping_sides_is_refused_while_a_result_is_being_built() {
        let mut app = test_app();
        app.panels[0].result = true;
        app.reference = 0;
        app.shown = 1;
        app.building_result = true;
        assert!(app.merging());
        app.swap_sides();
        assert_eq!((app.reference, app.shown), (0, 1));
    }

    /// Ignoring differences is a way of *reading* a diff, and building a result
    /// is not reading: a take copies a difference's lines exactly, and
    /// `merge::verify` requires everything between the differences to be
    /// identical on both sides -- which is precisely what an ignore makes false.
    /// Left on, building a result would silently hide its own controls.
    #[test]
    fn building_a_result_ignores_nothing_and_keeps_the_settings() {
        let mut app = test_app();
        app.opts.whitespace = Whitespace::All;
        app.opts.ignore_blank_lines = true;
        app.opts.ignore_cr_at_eol = true;
        app.settings.ignore_matching = "  ^build   ".into();
        app.settings.context = Context::Whole;

        let reading = app.effective_options();
        assert_eq!(reading.whitespace, Whitespace::All);
        assert_eq!(reading.context, Context::Whole.lines());
        // Trimmed, because a pattern typed with a stray space is not a pattern
        // for a line that begins with one.
        assert_eq!(reading.ignore_matching.as_deref(), Some("^build"));
        assert!(reading.ignoring().is_some());

        app.panels[0].result = true;
        app.reference = 0;
        app.building_result = true;
        assert!(app.merging());
        let building = app.effective_options();
        assert_eq!(building.whitespace, Whitespace::Exact);
        assert!(!building.ignore_blank_lines);
        assert!(!building.ignore_cr_at_eol);
        assert_eq!(building.ignore_matching, None);
        assert_eq!(building.context, 0, "each change has to be takeable alone");
        assert_eq!(building.ignoring(), None);

        // Forced in `effective_options`, never on `opts`: `save` persists `opts`
        // verbatim, so building a result once would otherwise rewrite the
        // user's own settings for good.
        assert_eq!(app.opts.whitespace, Whitespace::All);
        assert!(app.opts.ignore_blank_lines);
        assert_eq!(app.settings.context, Context::Whole);
    }

    /// An empty pattern is not "match everything"; it is a field nobody filled
    /// in. Git would take it literally.
    #[test]
    fn an_empty_ignore_pattern_is_not_passed_to_git() {
        let mut app = test_app();
        app.settings.ignore_matching = "   ".into();
        assert_eq!(app.effective_options().ignore_matching, None);
        assert_eq!(app.effective_options().ignoring(), None);
    }

    /// An empty delta render means equality only for the exact revision that
    /// produced it. Editing either side must immediately withdraw that claim.
    #[test]
    fn identical_then_edit_does_not_report_no_differences_from_stale_cache() {
        let mut app = test_app();
        app.panels[0].text = "same\n".into();
        app.panels[1].text = "same\n".into();
        app.compared = true;
        app.cache.insert(
            app.shown,
            Cached {
                patch: Box::default(),
                key: app.current_key(),
                lines: Vec::new().into(),
                columns: app.columns,
                hunks: Vec::new(),
                problem: None,
                warnings: Vec::new(),
                changes: 0,
            },
        );
        assert!(app.reports_no_differences());

        app.panels[1].text.push_str("different\n");
        app.touch_edit(1);

        assert!(!app.reports_no_differences());
    }

    #[test]
    fn changing_an_unrelated_panel_keeps_the_active_pair_key_stable() {
        let mut app = test_app();
        app.panels.push(Panel::empty());
        let before = app.current_key();

        app.panels[2].text = "unrelated\n".into();
        app.touch_panel(2);

        assert_eq!(before, app.current_key());
    }

    #[test]
    fn compare_does_not_reload_an_unrelated_missing_panel() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.panels.push(Panel::empty());
        app.panels[0].text = "a\n".into();
        app.panels[1].text = "b\n".into();
        app.panels[2].path = Some(temp_path("missing-unrelated"));
        app.in_flight = Some(app.current_key()); // keep this test from spawning delta

        app.compare_now(&ctx);

        assert!(app.error.is_none());
    }

    #[test]
    fn explicit_compare_retries_an_exact_failed_render_once() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.panels[0].text = "left\n".into();
        app.panels[1].text = "right\n".into();
        app.compared = true;
        let key = app.current_key();
        app.failed = Some(key.clone());

        app.schedule(&ctx);
        assert!(app.in_flight.is_none(), "automatic retries stay suppressed");
        assert_eq!(app.failed.as_ref(), Some(&key));

        app.compare_now(&ctx);
        assert_eq!(app.in_flight.as_ref(), Some(&key));
        assert!(app.failed.is_none());
    }

    fn rendered_for(key: RenderKey) -> Cached {
        Cached {
            patch: Box::default(),
            key,
            lines: ansi::parse(b"-left\n+right\n").into(),
            hunks: Vec::new(),
            problem: None,
            warnings: Vec::new(),
            changes: 0,
            columns: 120,
        }
    }

    /// A render that lands after the panels moved on is about to be replaced,
    /// so it must not be laid out first -- that freeze, 0.7 s at 4 MB, landed
    /// on every keystroke that outran a render. Nor may its failure reach the
    /// banner or `failed`: it is about inputs nobody is looking at, and
    /// remembering it must not stop the current panels from rendering.
    #[test]
    fn a_result_overtaken_by_an_edit_is_dropped_before_it_is_drawn() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.panels[0].text = "left\n".into();
        app.panels[1].text = "right\n".into();
        app.compared = true;
        let overtaken = app.current_key();
        app.in_flight = Some(overtaken.clone());
        app.panels[1].text = "right, edited\n".into();
        app.touch_edit(1);
        assert!(app.auto_renders(), "a render of the edit follows by itself");

        let shown = app.shown;
        app.tx.send(Job::Done(shown, rendered_for(overtaken.clone()), Duration::ZERO)).unwrap();
        app.tx.send(Job::Failed(overtaken, "delta exited with status 2".into(), Duration::ZERO)).unwrap();
        app.poll();

        assert!(app.in_flight.is_none(), "the slot stayed taken");
        assert!(app.shown_diff().is_none(), "an overtaken result reached the cache");
        assert!(app.error.is_none(), "an overtaken failure reached the banner");
        assert!(app.failed.is_none(), "an overtaken failure was remembered");
        app.schedule(&ctx);
        assert_eq!(app.in_flight, Some(app.current_key()), "the edit was not rendered");
    }

    /// The other half of attribution: a failure of the panels as they are is
    /// remembered, so the next frame does not spawn the same render again --
    /// the loop that once ran at ~7,500 subprocesses a second.
    #[test]
    fn a_failure_of_the_current_panels_is_still_attributed() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.panels[0].text = "left\n".into();
        app.panels[1].text = "right\n".into();
        app.compared = true;
        let current = app.current_key();
        app.in_flight = Some(current.clone());
        app.tx.send(Job::Failed(current.clone(), "delta exited with status 2".into(), Duration::ZERO)).unwrap();
        app.poll();

        assert_eq!(app.failed.as_ref(), Some(&current));
        assert!(app.error.is_some());
        app.schedule(&ctx);
        assert!(app.in_flight.is_none(), "a failed render was started again unasked");
    }

    /// Over the auto-render ceiling nothing replaces an overtaken result until
    /// Compare, so it is the newest diff there will be: dropping it would make
    /// the Compare that started it look as if it had done nothing. Once a newer
    /// render has been asked for, it is overtaken after all.
    #[test]
    fn an_overtaken_result_is_kept_when_nothing_will_replace_it() {
        let mut app = test_app();
        let line = "a line of text to compare\n";
        app.panels[0].text = line.repeat(AUTO_RENDER_BYTES / (2 * line.len()) + 1);
        app.panels[1].text = format!("{}tail\n", app.panels[0].text);
        app.compared = true;
        assert!(!app.auto_renders());
        let asked_for = app.current_key();
        app.in_flight = Some(asked_for.clone());
        app.panels[1].text.push_str("typed\n");
        app.touch_edit(1);
        let shown = app.shown;
        app.tx.send(Job::Done(shown, rendered_for(asked_for.clone()), Duration::ZERO)).unwrap();
        app.poll();
        assert_eq!(app.shown_diff().map(|c| &c.key), Some(&asked_for));
        assert!(!app.is_fresh(), "and it is still marked out of date");

        let typed = app.current_key();
        app.panels[1].text.push_str("more\n");
        app.touch_edit(1);
        app.requested = true;
        app.tx.send(Job::Done(shown, rendered_for(typed), Duration::ZERO)).unwrap();
        app.poll();
        assert_eq!(app.shown_diff().map(|c| &c.key), Some(&asked_for), "kept a result Compare will replace");
    }

    /// The render running when the panels change is of no further use, so
    /// waiting it out only delays the one that is wanted -- by seconds, on a
    /// dense pair. Once it has run `ABANDON_AFTER` the next render to be due
    /// cancels it and takes the slot; before that it is left alone, which is
    /// what stops a held key restarting delta at key-repeat rate.
    #[test]
    fn a_render_overtaken_by_an_edit_is_abandoned_for_the_current_one() {
        let ctx = egui::Context::default();
        let mut app = test_app();
        app.panels[0].text = "left\n".into();
        app.panels[1].text = "right\n".into();
        app.compared = true;
        let running = Cancel::default();
        app.in_flight = Some(app.current_key());
        app.in_flight_cancel = Some((running.clone(), Instant::now()));
        app.panels[1].text = "right, edited\n".into();
        app.touch_panel(1);
        let wanted = app.current_key();

        app.schedule(&ctx);
        assert!(!running.is_cancelled(), "abandoned before it had run ABANDON_AFTER");
        assert_ne!(app.in_flight.as_ref(), Some(&wanted));

        app.in_flight_cancel = Some((running.clone(), Instant::now() - ABANDON_AFTER));
        app.schedule(&ctx);
        assert!(running.is_cancelled(), "the overtaken render was left running");
        assert_eq!(app.in_flight.as_ref(), Some(&wanted));
        let (replacement, _) = app.in_flight_cancel.clone().expect("the new render can be abandoned too");
        assert!(!replacement.is_cancelled());

        // Already rendering exactly this: nothing is abandoned or restarted.
        app.schedule(&ctx);
        assert!(!replacement.is_cancelled());
        assert_eq!(app.in_flight.as_ref(), Some(&wanted));
    }

    #[test]
    fn small_pairs_wait_less_after_typing() {
        assert_eq!(edit_debounce(0), SMALL_PAIR_EDIT_DEBOUNCE);
        assert_eq!(edit_debounce(SMALL_PAIR_BYTES - 1), SMALL_PAIR_EDIT_DEBOUNCE);
        assert_eq!(edit_debounce(SMALL_PAIR_BYTES), EDIT_DEBOUNCE);
        assert!(SMALL_PAIR_EDIT_DEBOUNCE < EDIT_DEBOUNCE);
        const { assert!(SMALL_PAIR_BYTES < AUTO_RENDER_BYTES) };
    }

    /// A timeout is the one failure with a remedy inside the app, so the banner
    /// names it; every other failure reads exactly as delta or git put it.
    #[test]
    fn a_timeout_says_what_to_try_instead() {
        let timeout = DeltaError::TimedOut { program: "delta", after: Duration::from_secs(71) };
        let message = describe_render_failure(&timeout);
        assert!(message.starts_with("delta did not finish within 71 seconds"), "{message}");
        assert!(message.contains(Context::Tight.label()), "{message}");
        assert!(message.contains("smaller inputs"), "{message}");
        let refused = DeltaError::Refused { code: Some(2), message: "unexpected argument".into() };
        assert_eq!(describe_render_failure(&refused), refused.to_string());
    }

    /// A panel with hunks in the cache, as if a merge-mode render had landed.
    fn merging_app(base: &str, cand: &str, hunks: Vec<(Hunk, Range<usize>)>) -> App {
        let mut app = test_app();
        app.panels.push(Panel::empty());
        app.panels[2].result = true;
        app.panels[2].text = base.into();
        app.panels[1].text = cand.into();
        app.reference = 2;
        app.shown = 1;
        app.building_result = true;
        app.result_generation = 1;
        app.compared = true;
        let key = app.current_key();
        app.cache.insert(
            1,
            Cached {
                patch: Box::default(),
                key,
                lines: Vec::new().into(),
                columns: app.columns,
                hunks,
                problem: None,
                warnings: Vec::new(),
                changes: 0,
            },
        );
        app
    }

    fn hunk(old: Range<usize>, new: Range<usize>) -> Hunk {
        Hunk {
            old,
            new,
            context: String::new(),
        }
    }

    #[test]
    fn merge_hunk_controls_belong_to_the_diff_scroll_view() {
        let mut app = merging_app("a\n", "b\n", vec![(hunk(0..1, 0..1), 0..2)]);
        app.cache.get_mut(&1).unwrap().lines = ansi::parse(b"-a\n+b\n").into();

        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, 12.5);
        ctx.enable_accesskit();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(720.0, 480.0),
                )),
                ..Default::default()
            },
            |ui| app.diff_area(ui, &ctx, 8.0),
        );
        let update = output
            .platform_output
            .accesskit_update
            .take()
            .expect("AccessKit tree update");
        output.textures_delta.clear();

        let control = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|label| label.starts_with("Use B's version"))
            })
            .map(|(id, _)| *id)
            .expect("merge hunk control");
        assert!(update.nodes.iter().any(|(_, node)| {
            node.role() == egui::accesskit::Role::Status
                && node.label().is_some_and(|label| label.contains("Difference 1 of 1: line 1"))
        }));
        let (scroll_id, scroll) = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Diff scroll region"))
            .expect("diff ScrollView");
        assert_eq!(scroll.role(), ui::scroll_region_role());
        let mut pending = scroll.children().to_vec();
        let mut found = false;
        while let Some(id) = pending.pop() {
            if id == control {
                found = true;
                break;
            }
            if let Some((_, node)) = update.nodes.iter().find(|(candidate, _)| *candidate == id) {
                pending.extend_from_slice(node.children());
            }
        }
        assert!(
            found,
            "merge control is outside the diff ScrollView {scroll_id:?} accessibility subtree",
        );
    }

    /// A take writes the candidate's lines into the result, and says so: without
    /// `edited`, `compare_now` re-reads a saved result from disk and the take is
    /// silently undone by the next ⌘Enter.
    #[test]
    fn taking_a_difference_rewrites_the_result_and_marks_it_unsaved() {
        let ctx = egui::Context::default();
        let mut app = merging_app("a\nb\nc\n", "a\nB\nc\n", vec![(hunk(1..2, 1..2), 0..1)]);
        app.panels[2].saved_to = Some(PathBuf::from("/tmp/result.rs"));
        app.panels[2].path = Some(PathBuf::from("/tmp/result.rs"));
        app.take_hunk(0, &ctx);
        assert_eq!(app.panels[2].text, "a\nB\nc\n");
        assert!(app.panels[2].dirty, "a take leaves unsaved work");
        assert!(
            app.panels[2].edited,
            "…and detaches the buffer from the file"
        );
    }

    /// The ranges describe the panels as they were rendered. If they no longer
    /// fit, splicing something plausible into a buffer the user is about to save
    /// is the one outcome worth refusing.
    #[test]
    fn a_take_that_no_longer_fits_is_refused_rather_than_guessed() {
        let ctx = egui::Context::default();
        let mut app = merging_app("a\n", "b\n", vec![(hunk(4..6, 0..1), 0..1)]);
        app.take_hunk(0, &ctx);
        assert_eq!(app.panels[2].text, "a\n");
        assert!(app.notice.is_some(), "and says so");
    }

    #[test]
    fn undo_puts_the_result_back_as_it_was() {
        let ctx = egui::Context::default();
        let mut app = merging_app("a\nb\nc\n", "a\nB\nc\n", vec![(hunk(1..2, 1..2), 0..1)]);
        app.take_hunk(0, &ctx);
        app.undo_take(&ctx);
        assert_eq!(app.panels[2].text, "a\nb\nc\n");
        assert!(app.undo.is_empty(), "and the history is spent");
    }

    #[test]
    fn undo_never_replaces_manual_result_edits() {
        let ctx = egui::Context::default();
        let mut app = merging_app("a\nb\n", "a\nB\n", vec![(hunk(1..2, 1..2), 0..1)]);
        app.take_hunk(0, &ctx);
        app.panels[2].text.push_str("manual\n");
        app.result_edited(2);

        app.undo_take(&ctx);

        assert_eq!(app.panels[2].text, "a\nB\nmanual\n");
        assert!(app.undo.is_empty());
    }

    #[test]
    fn a_first_take_from_an_empty_result_can_be_undone_and_redone() {
        let ctx = egui::Context::default();
        let mut app = merging_app("", "candidate\n", vec![(hunk(0..0, 0..1), 0..1)]);

        app.take_hunk(0, &ctx);
        assert_eq!(app.panels[2].text, "candidate\n");
        app.undo_take(&ctx);
        assert_eq!(app.panels[2].text, "");
        app.redo_take(&ctx);
        assert_eq!(app.panels[2].text, "candidate\n");
    }

    #[test]
    fn a_diverged_undo_entry_preserves_newer_text() {
        let ctx = egui::Context::default();
        let mut app = merging_app("a\n", "b\n", vec![(hunk(0..1, 0..1), 0..1)]);
        app.take_hunk(0, &ctx);
        app.panels[2].text = "newer\n".into();

        app.undo_take(&ctx);

        assert_eq!(app.panels[2].text, "newer\n");
        assert!(app.undo.is_empty() && app.redo.is_empty());
        assert!(
            app.notice
                .as_deref()
                .is_some_and(|n| n.contains("newer edits"))
        );
    }

    /// `--paste`, the global hotkey and dropped files all fill the first empty
    /// panel. The hotkey fires from other applications, so an empty result would
    /// be claimed out of sight -- which is exactly what must not happen to it.
    #[test]
    fn an_empty_result_is_not_an_empty_slot() {
        let mut p = Panel::empty();
        assert!(p.is_empty());
        p.result = true;
        assert!(!p.is_empty());
    }

    #[test]
    fn stopping_build_mode_keeps_the_result_identity_and_unsaved_state() {
        let mut app = test_app();
        app.panels[0].text = "left\n".into();
        app.panels[1].text = "right\n".into();
        app.start_result(Some(0));
        let result = app.result_panel().unwrap();
        app.panels[result].dirty = true;

        app.stop_building();

        assert_eq!(app.result_panel(), Some(result));
        assert!(!app.merging());
        assert!(app.panel_has_unsaved_content(result));
    }

    #[test]
    fn a_dirty_empty_result_is_still_unsaved() {
        let mut app = test_app();
        app.start_result(None);
        let result = app.result_panel().unwrap();
        app.panels[result].dirty = true;
        assert!(app.panels[result].text.is_empty());
        assert!(app.unsaved_panels().contains(&result));
    }

    #[test]
    fn destructive_requests_leave_unsaved_text_in_place_until_confirmed() {
        let mut app = test_app();
        app.panels.push(Panel::empty());
        app.panels[2].text = "pasted work\n".into();

        app.request_destructive(DestructiveAction::Clear(2));

        assert_eq!(app.panels[2].text, "pasted work\n");
        assert!(matches!(app.destructive, Some(DestructiveAction::Clear(2))));
        let action = app.destructive.take().unwrap();
        app.apply_destructive(action);
        assert!(app.panels[2].text.is_empty());
    }

    /// Clearing a result is the "start from nothing" case, not a way out of
    /// building one -- and `clear` is `*self = empty()`, which would drop the
    /// role along with everything else.
    #[test]
    fn clearing_a_result_leaves_it_a_result() {
        let mut p = Panel::empty();
        p.result = true;
        p.text = "x\n".into();
        p.clear();
        assert!(p.result && p.text.is_empty());
    }

    /// `reference > i` left the baseline pointing at whatever slid into that
    /// slot, so removing the baseline silently promoted an unrelated panel.
    #[test]
    fn removing_the_baseline_does_not_promote_a_stranger() {
        let mut app = test_app();
        app.panels.push(Panel::empty());
        for (i, p) in app.panels.iter_mut().enumerate() {
            p.text = format!("panel {i}\n");
        }
        app.reference = 1;
        app.shown = 2;
        app.remove_panel(1);
        assert_eq!(app.panels[app.reference].text, "panel 0\n");
        assert_ne!(app.shown, app.reference);
    }

    /// Saving over an input would leave that panel showing text the file no
    /// longer holds, and take the difference it was there to show with it.
    #[test]
    fn saving_over_an_input_panel_is_refused() {
        let path = temp_path("merge-input");
        std::fs::write(&path, "input\n").expect("write");
        let mut app = merging_app("result\n", "input\n", Vec::new());
        app.panels[1].path = Some(path.clone());
        app.panels[2].saved_to = Some(path.clone());
        app.save_result(false);
        assert!(app.error.is_some());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "input\n");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_plain_save_refuses_to_overwrite_an_external_change() {
        let dir = temp_path("result-external-change");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("result.txt");

        let mut app = test_app();
        assert_eq!(app.alternate_result_save_label(), "Save as…");
        app.start_result(None);
        let result = app.result_panel().unwrap();
        app.panels[result].saved_to = Some(path.clone());
        app.panels[result].text = "first save\n".into();
        app.panels[result].dirty = true;

        assert!(app.save_result(false));
        assert_eq!(
            app.panels[result].saved_snapshot.as_deref(),
            Some("first save\n")
        );

        std::fs::write(&path, "external change\n").unwrap();
        app.panels[result].text = "later delgui edit\n".into();
        app.panels[result].dirty = true;

        assert!(!app.save_result(false));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "external change\n"
        );
        assert!(app.panels[result].dirty);
        assert_eq!(
            app.panels[result].saved_snapshot.as_deref(),
            Some("first save\n")
        );
        let error = app.error.as_deref().expect("conflict explanation");
        assert!(error.contains(&path.display().to_string()));
        assert!(error.contains("changed outside delgui"));

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_externally_replaced_result_is_not_reported_saved_and_guards_close() {
        let dir = temp_path("result-external-replacement-close");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("result.txt");

        let mut app = test_app();
        app.start_result(None);
        let result = app.result_panel().unwrap();
        app.panels[result].saved_to = Some(path.clone());
        app.panels[result].text = "delgui result\n".into();
        app.panels[result].dirty = true;
        assert!(app.save_result(false));

        std::fs::write(&path, "external replacement\n").unwrap();

        assert!(app.panel_has_unsaved_content(result));
        assert_eq!(
            app.result_identity_view(result).state,
            "saved file missing or changed"
        );
        assert!(!app.save_result(false));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "external replacement\n"
        );
        assert_eq!(app.panels[result].text, "delgui result\n");

        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let mut output = ctx.run_ui(input, |ctx| app.quit_guard(ctx));
        assert!(app.quit_guard);
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::CancelClose)
        );
        output.textures_delta.clear();

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_deleted_result_destination_is_unsaved_and_guards_close() {
        let dir = temp_path("result-deleted-destination-close");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("result.txt");

        let mut app = test_app();
        app.start_result(None);
        let result = app.result_panel().unwrap();
        app.panels[result].saved_to = Some(path.clone());
        app.panels[result].text = "only in delgui now\n".into();
        app.panels[result].dirty = true;
        assert!(app.save_result(false));

        std::fs::remove_file(&path).unwrap();

        assert!(app.panel_has_unsaved_content(result));
        assert_eq!(
            app.result_identity_view(result).state,
            "saved file missing or changed"
        );

        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let mut output = ctx.run_ui(input, |ctx| app.quit_guard(ctx));
        assert!(app.quit_guard);
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::CancelClose)
        );
        assert_eq!(app.panels[result].text, "only in delgui now\n");
        output.textures_delta.clear();

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn saving_over_an_input_is_refused_through_a_path_alias() {
        let dir = temp_path("merge-input-alias");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("input.txt");
        std::fs::write(&path, "input\n").unwrap();
        let alias = dir.join(".").join("input.txt");
        let mut app = merging_app("result\n", "input\n", Vec::new());
        app.panels[1].path = Some(alias);
        app.panels[2].saved_to = Some(path.clone());

        assert!(!app.save_result(false));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "input\n");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn saving_over_a_hard_link_to_an_input_is_refused() {
        let dir = temp_path("merge-input-hardlink");
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("input.txt");
        let alias = dir.join("alias.txt");
        std::fs::write(&input, "input\n").unwrap();
        std::fs::hard_link(&input, &alias).unwrap();
        let mut app = merging_app("result\n", "input\n", Vec::new());
        app.panels[1].path = Some(input.clone());
        app.panels[2].saved_to = Some(alias);

        assert!(!app.save_result(false));
        assert_eq!(std::fs::read_to_string(&input).unwrap(), "input\n");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_empty_result_can_be_saved_atomically() {
        let path = temp_path("empty-result");
        std::fs::write(&path, "old contents\n").unwrap();
        let mut app = test_app();
        app.start_result(None);
        let result = app.result_panel().unwrap();
        app.panels[result].dirty = true;
        app.panels[result].saved_to = Some(path.clone());

        assert!(app.save_result(false));
        assert_eq!(std::fs::read(&path).unwrap(), b"");
        assert!(!app.panels[result].dirty);
        let parent = path.parent().unwrap();
        let stem = path.file_name().unwrap().to_string_lossy();
        assert!(std::fs::read_dir(parent).unwrap().flatten().all(|entry| {
            !entry
                .file_name()
                .to_string_lossy()
                .starts_with(&format!(".{stem}.delgui-"))
        }));
        let _ = std::fs::remove_file(path);
    }

    /// Seeding from a panel makes the result the baseline, and lands on a tab
    /// with something to take -- which is decided by comparing the text, since
    /// nothing has been rendered against it yet.
    #[test]
    fn starting_a_result_lands_on_a_candidate_that_differs() {
        let mut app = test_app();
        app.panels[0].text = "one\n".into();
        app.panels[1].text = "two\n".into();
        app.start_result(Some(0));
        let result = app.result_panel().expect("a result panel");
        assert_eq!(app.reference, result);
        assert!(app.merging());
        assert_eq!(app.panels[result].text, "one\n");
        assert_eq!(app.shown, 1, "panel A is identical to the seed");
    }

    /// Merge mode is the baseline being a result panel, and nothing else: there
    /// is no second flag to get out of step with it.
    #[test]
    fn merge_mode_follows_the_baseline() {
        let mut app = test_app();
        app.panels[0].text = "one\n".into();
        app.panels[1].text = "two\n".into();
        app.start_result(Some(0));
        assert!(app.merging());
        app.set_reference(0);
        assert!(!app.merging(), "another baseline puts the controls away");
        let result = app.result_panel().expect("still there");
        app.set_reference(result);
        assert!(app.merging(), "and clicking back brings them out");
    }

    /// Merge mode has to reach delta and git as flags, not as a mode the cache
    /// cannot see: `to_args` alone never mentions the diff's context width.
    #[test]
    fn the_render_key_notices_merge_mode() {
        let mut app = test_app();
        app.panels[0].text = "one\n".into();
        app.panels[1].text = "two\n".into();
        let plain = app.current_key();
        app.start_result(Some(0));
        assert_ne!(plain.args, app.current_key().args);
        assert!(
            app.current_key().args.iter().any(|a| a == "--unified=0"),
            "the take unit has to be the fine one"
        );
    }

    /// End to end over the real binaries: render in merge mode, take the only
    /// difference, and check the result now says what the candidate says.
    ///
    /// Everything between the two -- our own `git diff`, delta over it, locating
    /// the marked rows, verifying the ranges against the buffers, splicing -- is
    /// exercised here in one go, which is the only place the whole chain is.
    #[test]
    fn a_take_over_a_real_render_lands_on_the_candidates_lines() {
        let delta = Delta::discover().expect("this test requires `delta` on PATH");
        let ctx = egui::Context::default();
        let mut app = test_app_with_launch(delta, Settings::default(), Launch::default());
        app.opts.inherit_gitconfig = false;
        app.panels[0].text = "fn one() {}\nfn two() {}\nfn three() {}\n".into();
        app.panels[1].text = "fn one() {}\nfn TWO() {}\nfn three() {}\n".into();
        app.start_result(Some(0));

        // Rendered on this thread, by exactly the function the worker calls.
        let opts = app.effective_options();
        let (left, right) = (
            app.panels[app.reference].to_input(true),
            app.panels[app.shown].to_input(true),
        );
        let cached = render_job(
            &app.delta,
            &left,
            &right,
            &opts,
            app.current_key(),
            true,
            &Cancel::default(),
        )
        .expect("merge-mode render");
        assert_eq!(
            cached.problem, None,
            "the hunks and the rendering must line up"
        );
        assert_eq!(cached.hunks.len(), 1, "one changed line is one difference");
        let shown = app.shown;
        app.cache.insert(shown, cached);

        app.take_hunk(0, &ctx);
        assert_eq!(app.panels[app.reference].text, app.panels[shown].text);
    }

    #[test]
    fn auto_render_waits_for_both_debounces_and_respects_the_size_limit() {
        let small = AUTO_RENDER_BYTES - 1;
        let large = AUTO_RENDER_BYTES + 1;

        assert!(
            !should_auto_render(true, false, small),
            "typing had not settled"
        );
        assert!(
            !should_auto_render(false, true, small),
            "resizing had not settled"
        );
        assert!(
            should_auto_render(true, true, small),
            "a settled small edit should render"
        );
        assert!(
            !should_auto_render(true, true, large),
            "large inputs require Compare"
        );
    }

    /// Test against actual `TextEdit` galleys, including physical-pixel rounding.
    #[test]
    fn an_editor_viewport_ends_on_a_row_boundary() {
        for size in [10.0, 12.5, 16.0, 24.0] {
            for scale in [1.0, 1.5, 2.0] {
                let ctx = egui::Context::default();
                ctx.set_pixels_per_point(scale);
                ctx.set_fonts(crate::fonts::test_definitions());
                crate::theme::install(&ctx, 13.0, size);
                let mut text = "a row\n".repeat(40);
                let mut output = ctx.run_ui(Default::default(), |ui| {
                    ui.set_max_height(203.0);
                    let height = whole_rows(ui, EDITOR_PAD);
                    let edit = egui::TextEdit::multiline(&mut text)
                        .font(TextStyle::Monospace).show(ui);
                    let row = edit.galley.rows[1].pos.y - edit.galley.rows[0].pos.y;
                    let rows = (height - EDITOR_PAD) / row;
                    assert!((rows - rows.round()).abs() < 0.001,
                        "{size} pt at {scale}x: {height} clips row {rows} (pitch {row})");
                });
                output.textures_delta.clear();
            }
        }
    }

    #[test]
    fn compact_source_cards_share_a_top_and_fit_their_row() {
        for (ui_pt, mono_pt) in [(13.0, 12.5), (20.0, 24.0)] {
            let mut app = test_app();
            for (i, panel) in app.panels.iter_mut().enumerate() {
                panel.text = "line of content\n".repeat(40);
                panel.path = Some(PathBuf::from(format!("input-{i}.rs")));
                panel.resniff();
            }
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::fonts::test_definitions());
            crate::theme::install(&ctx, ui_pt, mono_pt);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(720.0, 480.0));
            let mut bounds = egui::Rect::NOTHING;
            let mut output = ctx.run_ui(screen_input(screen), |ui| {
                ui.set_max_height(106.0);
                bounds = ui.available_rect_before_wrap();
                app.panel_row(ui, &ctx);
            });
            output.textures_delta.clear();
            let [a, b] = app.panel_rects.as_slice() else { panic!("two cards") };
            assert!((a.top() - b.top()).abs() < 0.1, "cards are staggered: {a:?}, {b:?}");
            assert!(a.bottom() <= bounds.bottom() + 0.1, "first card clips: {a:?}, {bounds:?}");
            assert!(b.bottom() <= bounds.bottom() + 0.1, "second card clips: {b:?}, {bounds:?}");
        }
    }

    #[test]
    fn panel_width_policy_scrolls_instead_of_crushing_dense_rows() {
        assert_eq!(panel_card_width(600.0, 2), 296.0);
        assert_eq!(panel_card_width(600.0, 6), 280.0);
        assert!(panel_card_width(1_440.0, 2) > 600.0);
    }

    #[test]
    fn a_newly_added_panel_scrolls_into_the_minimum_width_viewport() {
        let mut app = test_app();
        while app.panels.len() < MAX_PANELS {
            app.add_panel();
        }
        let added = MAX_PANELS - 1;
        assert_eq!(app.focus_panel, Some(added));
        assert_eq!(app.reveal_panel, Some(added));

        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, 20.0, 24.0);
        ctx.enable_accesskit();
        let screen =
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(720.0, 480.0));
        let mut last_update = None;
        // `scroll_to_me` is resolved when the ScrollArea ends and its offset is
        // visible on the following pass. A third pass proves the landed state is
        // stable rather than only protected by egui's newly-focused grace pass.
        for _ in 0..3 {
            let mut output = ctx.run_ui(screen_input(screen), |ui| app.panel_row(ui, &ctx));
            last_update = output.platform_output.accesskit_update.take();
            output.textures_delta.clear();
        }

        assert_eq!(ctx.memory(|memory| memory.focused()), Some(panel_edit_id(added)));
        assert!(app.reveal_panel.is_none());
        let card = app.panel_rects[added];
        assert!(
            card.left() >= screen.left() && card.right() <= screen.right(),
            "new Panel F card {card:?} stayed outside the 720-point viewport {screen:?}",
        );
        let update = last_update.expect("AccessKit tree update");
        let editor = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|label| label.starts_with("Panel F editor"))
            })
            .and_then(|(_, node)| node.bounds())
            .expect("bounded Panel F editor");
        assert!(
            editor.x0 >= f64::from(screen.left()) && editor.x1 <= f64::from(screen.right()),
            "focused Panel F editor {editor:?} stayed outside the 720-point viewport",
        );
    }

    #[test]
    fn a_long_panel_name_leaves_every_header_item_inside_the_card() {
        let mut app = test_app();
        let long_name = format!("{}-implementation.rs", "very-long-component-name".repeat(8));
        let path = PathBuf::from("/tmp").join(&long_name);
        let panel = &mut app.panels[0];
        panel.path = Some(path);
        panel.text = "fn main() {}\n".into();
        panel.edited = true;
        panel.language = Some("rs".into());
        panel.resniff();

        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, 12.5);
        ctx.enable_accesskit();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::Vec2::new(600.0, 360.0),
            )),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.panel_row(ui, &ctx));
        let update = output
            .platform_output
            .accesskit_update
            .take()
            .expect("AccessKit tree update");
        output.textures_delta.clear();
        let card = app.panel_rects[0];
        assert!(card.is_positive(), "the first panel card was not laid out");

        let bounds = |text: &str| {
            update
                .nodes
                .iter()
                .find_map(|(_, node)| {
                    (node.role() != egui::accesskit::Role::TextRun
                        && (node.label() == Some(text) || node.value() == Some(text)))
                    .then(|| node.bounds())
                    .flatten()
                })
                .unwrap_or_else(|| {
                    let available = update
                        .nodes
                        .iter()
                        .filter_map(|(_, node)| node.label().or(node.value()))
                        .collect::<Vec<_>>();
                    panic!("no bounded header node saying {text:?}; available: {available:?}")
                })
        };
        let metadata = [
            "BASELINE",
            "EDITED",
            "1 line",
            "Panel A language: rs",
            "Panel A options",
        ];
        for text in metadata {
            let item = bounds(text);
            assert!(
                item.x0 + 0.5 >= f64::from(card.left()) && item.x1 <= f64::from(card.right()) + 0.5,
                "{text:?} at {}..{} escaped card {}..{}",
                item.x0,
                item.x1,
                card.left(),
                card.right(),
            );
        }
        let name = bounds(&long_name);
        let baseline = bounds("BASELINE");
        assert!(
            name.x0 + 0.5 >= f64::from(card.left()) && name.x1 <= baseline.x0 + 0.5,
            "name {}..{} did not truncate before baseline {}..{}",
            name.x0,
            name.x1,
            baseline.x0,
            baseline.x1,
        );
    }

    #[test]
    fn panel_header_distinguishes_active_paused_and_failed_follow() {
        for (watch, edited, disk_stale, label) in [
            (false, false, false, None),
            (true, false, false, Some("FOLLOWING")),
            (true, true, false, Some("FOLLOW PAUSED")),
            (true, false, true, Some("RELOAD FAILED")),
        ] {
            let mut app = test_app();
            app.panels[1] = file_panel("saved text");
            app.panels[1].watch = watch;
            app.panels[1].edited = edited;
            app.panels[1].disk_stale = disk_stale;
            let (ctx, screen) = modal_test_context();
            let mut output = ctx.run_ui(screen_input(screen), |ui| app.panel_row(ui, &ctx));
            output.textures_delta.clear();
            let update = output.platform_output.accesskit_update.unwrap();
            for state in ["FOLLOWING", "FOLLOW PAUSED", "RELOAD FAILED"] {
                let visible = update.nodes.iter().any(|(_, node)| {
                    node.label() == Some(state) || node.value() == Some(state)
                });
                assert_eq!(visible, label == Some(state), "expected {label:?}, checking {state}");
            }
        }
    }

    #[test]
    fn combine_stays_reachable_for_an_empty_pair() {
        let mut app = test_app();
        app.add_panel();
        app.panels[2].text = "seed from panel C\n".into();
        app.panels[2].resniff();
        assert!(app.panels[app.reference].text.is_empty());
        assert!(app.panels[app.shown].text.is_empty());
        assert_eq!(app.result_seed_indices().collect::<Vec<_>>(), vec![2]);

        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, 12.5);
        ctx.enable_accesskit();
        let mut output = ctx.run_ui(Default::default(), |ui| app.pair_strip(ui, &ctx));
        let update = output
            .platform_output
            .accesskit_update
            .take()
            .expect("AccessKit tree update");
        output.textures_delta.clear();
        let combine = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some("Combine…"))
            .expect("the Combine menu button");
        assert!(
            !combine.1.is_disabled(),
            "Start empty and panel C were hidden behind a disabled menu"
        );
        assert!(
            update.nodes.iter().any(|(_, node)| {
                node.role() == egui::accesskit::Role::TabList
                    && node.label() == Some("Comparison candidates")
            }),
            "the candidate selector has no tab-list semantics",
        );
        assert_eq!(
            update
                .nodes
                .iter()
                .filter(|(_, node)| node.role() == egui::accesskit::Role::Tab)
                .count(),
            2,
            "every non-baseline candidate should be an accessible tab",
        );
        let tabs = update
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == egui::accesskit::Role::Tab)
            .map(|(_, node)| node)
            .collect::<Vec<_>>();
        assert!(
            tabs.iter().all(|node| node.is_selected().is_some()),
            "every accessible tab must publish selected or not-selected state",
        );
        assert_eq!(
            tabs.iter()
                .filter(|node| node.is_selected() == Some(true))
                .count(),
            1,
            "exactly one comparison candidate is selected",
        );
        assert!(
            tabs.iter().all(|node| node.toggled().is_none()),
            "Tab nodes must not retain Button::selectable's toggled state",
        );

        app.start_result(None);
        let result = app.result_panel().expect("Start empty created a result");
        assert!(app.panels[result].text.is_empty());
        app.start_result(Some(2));
        assert_eq!(app.panels[result].text, "seed from panel C\n");
    }

    #[test]
    fn candidate_arrows_move_exactly_once_and_wrap() {
        fn pass(
            app: &mut App,
            ctx: &egui::Context,
            input: egui::RawInput,
        ) -> egui::accesskit::TreeUpdate {
            let mut output = ctx.run_ui(input, |ui| app.pair_strip(ui, ctx));
            let update = output
                .platform_output
                .accesskit_update
                .take()
                .expect("AccessKit tree update");
            output.textures_delta.clear();
            update
        }

        let mut app = test_app();
        while app.panels.len() < 5 {
            app.add_panel();
        }
        for (i, panel) in app.panels.iter_mut().enumerate() {
            panel.text = format!("panel {i}\n");
            panel.resniff();
        }
        app.reference = 0;
        app.shown = 1;

        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, 20.0, 24.0);
        ctx.enable_accesskit();
        let screen =
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(720.0, 480.0));
        let initial = pass(&mut app, &ctx, screen_input(screen));
        let tab = |prefix: &str| {
            initial
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.role() == egui::accesskit::Role::Tab
                        && node
                            .label()
                            .is_some_and(|label| label.starts_with(prefix))
                })
                .map(|(id, _)| *id)
                .unwrap_or_else(|| panic!("candidate tab {prefix}"))
        };
        let first = tab("B ·");
        let second = tab("C ·");
        let last = tab("E ·");

        let focus = |target| {
            let mut input = screen_input(screen);
            input
                .events
                .push(egui::Event::AccessKitActionRequest(
                    egui::accesskit::ActionRequest {
                        action: egui::accesskit::Action::Focus,
                        target_tree: egui::accesskit::TreeId::ROOT,
                        target_node: target,
                        data: None,
                    },
                ));
            input
        };
        assert_eq!(pass(&mut app, &ctx, focus(first)).focus, first);

        let arrow_right = || {
            let mut input = screen_input(screen);
            input.events.push(egui::Event::Key {
                key: Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            input
        };
        let moved = pass(&mut app, &ctx, arrow_right());
        assert_eq!(app.shown, 2, "one Right arrow selects the next candidate");
        assert_eq!(moved.focus, second, "focus must not skip a second tab");

        assert_eq!(pass(&mut app, &ctx, focus(last)).focus, last);
        let wrapped = pass(&mut app, &ctx, arrow_right());
        assert_eq!(app.shown, 1, "Right from the last candidate wraps first");
        assert_eq!(wrapped.focus, first);
    }

    #[test]
    fn a_two_panel_pair_consumes_an_unneeded_reveal_request() {
        let mut app = test_app();
        app.reveal_pair = Some(app.shown);
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, 12.5);
        let mut output = ctx.run_ui(Default::default(), |ui| app.pair_strip(ui, &ctx));
        output.textures_delta.clear();
        assert!(app.reveal_pair.is_none());
    }

    #[test]
    fn compact_windows_keep_source_and_result_editors_visible() {
        assert_eq!(source_panel_sizes(600.0), (130.0, 96.0, 130.0));
        assert_eq!(
            source_panel_sizes(900.0),
            (270.0, 160.0, f32::INFINITY)
        );
        assert_eq!(
            effective_result_placement(700.0, ResultPlacement::Right),
            ResultPlacement::Bottom
        );
        assert_eq!(
            effective_result_placement(1_200.0, ResultPlacement::Right),
            ResultPlacement::Right
        );
        // Both of these are given the space *left* at their call site, not the
        // window height -- 504 under the pair strip on a default 860 window.
        assert_eq!(
            result_panel_sizes(280.0, ResultPlacement::Bottom),
            (128.0, 128.0, 152.0)
        );
        let (default, min, max) = result_panel_sizes(504.0, ResultPlacement::Bottom);
        assert!((default - 226.8).abs() < 0.01, "{default}");
        assert_eq!(min, 150.0);
        assert_eq!(max, 376.0);
    }

    #[test]
    fn compact_maximum_font_result_keeps_actions_and_one_editor_row_visible() {
        let mut app = test_app();
        app.panels[0].text = "result\n".into();
        app.panels[1].text = "candidate\n".into();
        app.start_result(Some(0));

        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, 20.0, 24.0);
        ctx.enable_accesskit();
        // A 128-point outer bottom panel leaves 104 points after its symmetric
        // 12-point frame margins. This is the exact compact floor.
        let screen = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::Vec2::new(696.0, MIN_RESULT_OUTER_HEIGHT - 24.0),
        );
        let mut output = ctx.run_ui(screen_input(screen), |ui| app.result_band(ui, &ctx));
        let update = output
            .platform_output
            .accesskit_update
            .take()
            .expect("AccessKit tree update");
        output.textures_delta.clear();

        for name in ["Save", "Result status and destination"] {
            let node = update
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label()
                        .is_some_and(|label| label == name || label.starts_with(name))
                })
                .unwrap_or_else(|| panic!("visible {name}"));
            let bounds = node.1.bounds().unwrap_or_else(|| panic!("{name} bounds"));
            assert_inside_screen(screen, bounds, name);
            assert!(bounds.y1 > bounds.y0, "{name} has no visible height");
        }
        let editor = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|label| label.starts_with("Result editor"))
            })
            .expect("visible Result editor")
            .1
            .bounds()
            .expect("Result editor bounds");
        // TextEdit advertises its full six-row content rectangle inside a
        // scroll viewport. Only the intersection must be on-screen, and it
        // must contain at least one complete maximum-scale row.
        let visible_height = editor.y1.min(f64::from(screen.bottom()))
            - editor.y0.max(f64::from(screen.top()));
        assert!(visible_height >= 32.0, "only {visible_height} pt of the result editor is visible");
    }

    /// The regression the shares replaced: both defaults used to be constants,
    /// so every pixel a taller window added went to the diff. At 1130 that left
    /// the panels showing seven lines of a thirteen-line file above 230 of empty
    /// card, and the result band -- the buffer actually being authored -- at
    /// four or five visible lines whatever the screen.
    #[test]
    fn a_taller_window_gives_the_editors_more_room() {
        let panels = |h: f32| source_panel_sizes(h).0;
        let result = |h: f32| result_panel_sizes(h, ResultPlacement::Bottom).0;
        assert!(panels(1_300.0) > panels(900.0));
        assert!(result(1_300.0) > result(900.0));
        // Bounded at both ends: never below what the old constants gave, and
        // never so far that the diff becomes the smaller half of the window.
        assert_eq!(panels(700.0), 260.0);
        assert_eq!(panels(5_000.0), 420.0);
        assert_eq!(result(700.0), 315.0);
        assert_eq!(result(5_000.0), 520.0);
        // The floor is the old compact size, and the minimum never exceeds the
        // default: a band that cannot be shrunk to fit is how a short window
        // loses the diff entirely.
        let (default, min, max) = result_panel_sizes(200.0, ResultPlacement::Bottom);
        assert_eq!((default, min, max), (128.0, 128.0, 128.0));
        // A side placement is not a share: it already shows the whole result,
        // and its width comes straight out of the column count delta lays the
        // diff out against.
        assert_eq!(
            result_panel_sizes(5_000.0, ResultPlacement::Right),
            (440.0, 260.0, f32::INFINITY)
        );
    }

    #[test]
    fn failed_discard_preserves_the_edit_and_surfaces_the_read_error() {
        let dir = temp_path("reload-error");
        let path = dir.join("panel.txt");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "on disk\n").unwrap();

        let mut app = test_app();
        app.panels[0].bind(path.clone()).unwrap();
        app.panels[0].text = "my edit\n".into();
        app.panels[0].edited = true;
        let revision = app.revision;
        std::fs::write(&path, [0xff, 0xfe]).unwrap();

        app.reload_panel(0);

        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(app.panels[0].text, "my edit\n");
        assert!(app.panels[0].edited);
        assert_eq!(
            app.revision, revision,
            "a failed reload must not invalidate the render"
        );
        assert!(
            app.error
                .as_deref()
                .is_some_and(|e| e.contains("Could not read"))
        );
    }

    #[test]
    fn a_failed_watched_reload_preserves_the_buffer_but_marks_the_diff_stale() {
        let dir = temp_path("watch-reload-stale");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("watched.txt");
        std::fs::write(&path, "before\n").unwrap();

        let mut app = test_app();
        app.panels[0].text = "reference\n".into();
        app.panels[1].bind(path.clone()).unwrap();
        app.panels[1].watch = true;
        app.compared = true;
        app.cache.insert(
            app.shown,
            Cached {
                patch: Box::default(),
                key: app.current_key(),
                lines: Vec::new().into(),
                columns: app.columns,
                hunks: Vec::new(),
                problem: None,
                warnings: Vec::new(),
                changes: 0,
            },
        );
        assert!(app.is_fresh());
        assert!(app.reports_no_differences());

        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        app.pending_reload = Some(Instant::now() - WATCH_DEBOUNCE);
        let ctx = egui::Context::default();
        // Retire startup repaints so only the reload can request this frame.
        for _ in 0..3 {
            ctx.run_ui(Default::default(), |_ui| {}).textures_delta.clear();
        }
        ctx.run_ui(Default::default(), |_ui| {
            assert!(!ctx.has_requested_repaint());
            app.tick(&ctx);
            assert!(ctx.has_requested_repaint(), "the failure banner needs a new frame");
        }).textures_delta.clear();

        assert_eq!(app.panels[1].text, "before\n");
        assert!(app.panels[1].disk_stale);
        assert!(app.shown_diff().is_some(), "keep the last readable fallback");
        assert!(!app.is_fresh());
        assert!(!app.reports_no_differences());
        assert!(
            app.error
                .as_deref()
                .is_some_and(|error| error.contains("Could not read"))
        );

        let error = app.error.clone();
        app.touch_panel(0);
        app.tick(&egui::Context::default());
        assert_eq!(app.error, error, "an unrelated change cleared the reload failure");
        assert!(app.in_flight.is_none(), "stale disk input cannot be repaired by rendering");

        std::fs::write(&path, "after\n").unwrap();
        app.reload_panel(1);
        assert!(!app.panels[1].disk_stale);
        assert_eq!(app.panels[1].text, "after\n");

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_watcher_backend_error_marks_only_affected_followed_snapshots_stale() {
        let first_dir = temp_path("watch-backend-error-first");
        let second_dir = temp_path("watch-backend-error-second");
        std::fs::create_dir_all(&first_dir).unwrap();
        std::fs::create_dir_all(&second_dir).unwrap();
        let first = first_dir.join("first.txt");
        let second = second_dir.join("second.txt");
        std::fs::write(&first, "first\n").unwrap();
        std::fs::write(&second, "second\n").unwrap();

        let mut app = test_app();
        app.panels[0].bind(first).unwrap();
        app.panels[0].watch = true;
        app.panels[1].bind(second).unwrap();
        app.panels[1].watch = true;

        app.handle_watch_backend_error("backend failed", std::slice::from_ref(&first_dir));

        assert!(app.panels[0].disk_stale);
        assert!(!app.panels[1].disk_stale, "an unrelated watch stayed usable");
        assert!(
            app.error
                .as_deref()
                .is_some_and(|error| error.contains("1 followed panel snapshot"))
        );

        app.handle_watch_backend_error("global backend failure", &[]);
        assert!(app.panels[1].disk_stale, "a pathless backend error is global");

        std::fs::remove_dir_all(first_dir).ok();
        std::fs::remove_dir_all(second_dir).ok();
    }

    #[test]
    fn a_failed_watch_is_not_retried_after_the_notice_is_dismissed() {
        let mut app = test_app();
        let path = temp_path("missing-watch-parent").join("panel.txt");
        app.panels[0].path = Some(path);
        app.panels[0].watch = true;
        let ctx = egui::Context::default();

        app.sync_watches(&ctx);

        assert!(!app.panels[0].watch, "the failed request remained armed");
        assert!(app.error.as_deref().is_some_and(|e| e.contains("no longer followed")));
        app.error = None;
        app.sync_watches(&ctx);
        assert!(
            app.error.is_none() && app.notice.is_none(),
            "the failed watch was retried on the next repaint"
        );
    }

    /// Deleting the file got RELOAD FAILED, a stale mark and Copy diff off.
    /// Removing its whole folder got a raw notify message -- "No path was
    /// found. about [...]" -- and a diff that went on saying "identical".
    #[test]
    fn a_followed_file_whose_folder_is_removed_ends_like_a_deleted_one() {
        let dir = temp_path("watch-folder-removed");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("actual.txt");
        std::fs::write(&path, "total=3\n").unwrap();
        let mut app = test_app();
        app.panels[0].text = "total=3\n".into();
        app.panels[1].bind(path).unwrap();
        app.panels[1].watch = true;
        app.compared = true;
        app.cache.insert(app.shown, Cached {
            patch: Box::default(),
            key: app.current_key(),
            lines: Vec::new().into(),
            columns: app.columns,
            hunks: Vec::new(),
            problem: None,
            warnings: Vec::new(),
            changes: 0,
        });
        assert!(app.is_fresh() && app.reports_no_differences());

        std::fs::remove_dir_all(&dir).unwrap();
        app.sync_watches(&egui::Context::default());

        assert!(app.panels[1].disk_stale, "the header must say RELOAD FAILED");
        assert_eq!(app.panels[1].text, "total=3\n", "the last readable version stays");
        assert!(!app.is_fresh() && !app.reports_no_differences());
        assert_eq!(app.clipboard_diff(), None);
        let error = app.error.as_deref().expect("a sentence about it");
        assert!(error.starts_with("actual.txt and its folder are gone"), "{error}");
        assert!(!error.contains("No path was found") && !error.contains("about ["), "{error}");
    }

    /// No event reaches a followed file when a folder above its own is removed
    /// (see `WATCH_LIVENESS`), so the panel has to notice by looking.
    #[test]
    fn a_followed_file_whose_folder_vanished_without_an_event_is_noticed() {
        let root = temp_path("watch-ancestor-removed");
        let dir = root.join("build").join("out");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("report.txt");
        std::fs::write(&path, "total=3\n").unwrap();
        let mut app = test_app();
        app.panels[0].text = "total=3\n".into();
        app.panels[1].bind(path).unwrap();
        app.panels[1].watch = true;
        let ctx = egui::Context::default();

        // Present, and due for a check: nothing to do.
        app.folders_checked = Instant::now() - WATCH_LIVENESS;
        app.tick(&ctx);
        assert!(app.pending_reload.is_none() && !app.panels[1].disk_stale);

        // Gone, but checked a moment ago: not asked again yet.
        std::fs::remove_dir_all(root.join("build")).unwrap();
        app.tick(&ctx);
        assert!(app.pending_reload.is_none());

        app.folders_checked = Instant::now() - WATCH_LIVENESS;
        app.tick(&ctx);
        assert!(app.pending_reload.is_some(), "the missing folder went unnoticed");
        app.pending_reload = Some(Instant::now() - WATCH_DEBOUNCE);
        app.tick(&ctx);
        assert!(app.panels[1].disk_stale, "the header must say RELOAD FAILED");
        assert_eq!(app.panels[1].text, "total=3\n");
        assert!(app.error.as_deref().is_some_and(|e| e.contains("could not reload")));

        // Reported once: a panel whose reload failed is not asked about again.
        app.folders_checked = Instant::now() - WATCH_LIVENESS;
        app.tick(&ctx);
        assert!(app.pending_reload.is_none());
        std::fs::remove_dir_all(root).ok();
    }

    /// Typing into a file panel and undoing it left EDITED on the header and
    /// the panel in the unsaved-content prompt, with nothing unsaved in it.
    #[test]
    fn a_buffer_typed_back_to_its_file_is_not_edited() {
        let dir = temp_path("typed-back");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config_after.rs");
        std::fs::write(&path, "let greeting = \"hello\";\n").unwrap();
        let mut app = test_app();
        app.panels[1].bind(path.clone()).unwrap();
        app.panels[1].watch = true;

        app.panels[1].text.push('x');
        app.panels[1].edited_by_hand();
        assert!(app.panels[1].edited);
        assert_eq!(app.unsaved_panels(), vec![1]);
        app.panels[1].text.pop();
        app.panels[1].edited_by_hand();
        assert!(!app.panels[1].edited, "the buffer is the file again");
        assert!(app.unsaved_panels().is_empty());

        // The same length is not the same text.
        app.panels[1].text = "let greeting = \"HELLO\";\n".into();
        app.panels[1].edited_by_hand();
        assert!(app.panels[1].edited);

        // And what counts is the file as it is now: put back to what was
        // loaded after the file was rewritten, the text exists only here.
        std::fs::write(&path, "let greeting = \"adieu\";\n").unwrap();
        app.panels[1].text = "let greeting = \"hello\";\n".into();
        app.panels[1].edited_by_hand();
        assert!(app.panels[1].edited);

        let new_contents = "let greeting = \"goodbye for now\";\n";
        let old_stamp = app.panels[1].loaded.unwrap();
        std::fs::write(&path, new_contents).unwrap();
        app.panels[1].changed_on_disk = true;
        app.panels[1].text = new_contents.into();
        app.panels[1].edited_by_hand();
        assert_ne!(old_stamp.len, app.panels[1].loaded.unwrap().len);
        assert!(app.panels[1].loaded == saved_file_stamp(&path));
        assert!(!app.panels[1].edited && !app.panels[1].changed_on_disk);
        assert!(app.unsaved_panels().is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    /// A paused panel kept its edit through a rewrite of the file, which is
    /// right, and said nothing about the rewrite, which is not.
    #[test]
    fn a_paused_panel_says_when_its_file_changed_underneath() {
        let dir = temp_path("paused-changed");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("actual.txt");
        std::fs::write(&path, "failed=1\n").unwrap();
        let mut app = test_app();
        app.panels[1].bind(path.clone()).unwrap();
        app.panels[1].watch = true;
        app.panels[1].text.push_str("typed\n");
        app.panels[1].edited_by_hand();
        let ctx = egui::Context::default();
        let chips = |app: &mut App| {
            let (ctx, screen) = modal_test_context();
            let mut output = ctx.run_ui(screen_input(screen), |ui| app.panel_row(ui, &ctx));
            output.textures_delta.clear();
            node_texts(&output.platform_output.accesskit_update.unwrap())
        };

        // A wake-up for some other reason is not a change.
        app.pending_reload = Some(Instant::now() - WATCH_DEBOUNCE);
        app.tick(&ctx);
        assert!(!app.panels[1].changed_on_disk);
        assert!(!chips(&mut app).iter().any(|text| text == "CHANGED ON DISK"));

        std::fs::write(&path, "failed=2\nstatus=red\n").unwrap();
        app.pending_reload = Some(Instant::now() - WATCH_DEBOUNCE);
        app.tick(&ctx);
        assert_eq!(app.panels[1].text, "failed=1\ntyped\n", "the edit is kept");
        assert!(app.panels[1].changed_on_disk);
        let shown = chips(&mut app);
        for chip in ["FOLLOW PAUSED", "CHANGED ON DISK"] {
            assert!(shown.iter().any(|text| text == chip), "missing {chip}: {shown:?}");
        }

        app.reload_panel(1);
        assert!(!app.panels[1].changed_on_disk && !app.panels[1].edited);
        assert_eq!(app.panels[1].text, "failed=2\nstatus=red\n");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn copied_command_words_are_always_shell_quoted() {
        assert_eq!(shell_quote("plain"), "'plain'");
        assert_eq!(shell_quote("a path/file"), "'a path/file'");
        assert_eq!(
            shell_quote("it's;$HOME$(touch nope)"),
            "'it'\\''s;$HOME$(touch nope)'"
        );
    }

    /// Positional labels, so removing a panel does not rename the others'
    /// identity out from under a tab the user was on.
    #[test]
    fn panels_are_labelled_by_position() {
        assert_eq!((title(0), title(1), title(5)), ('A', 'B', 'F'));
    }

    /// In Whole file view git reports one hunk, so the strip read "1 of 1" over
    /// a pair with hundreds of changes.
    #[test]
    fn whole_file_view_says_how_many_changes_its_one_block_holds() {
        let delta = Delta::discover().expect("these tests require `delta` on PATH");
        let lines: Vec<String> = (0..40).map(|i| format!("line {i}\n")).collect();
        let mut changed = lines.clone();
        for i in [2, 17, 33] {
            changed[i] = format!("changed {i}\n");
        }
        let mut app = test_app();
        app.opts.inherit_gitconfig = false;
        app.panels[0].text = lines.concat();
        app.panels[1].text = changed.concat();
        app.compared = true;
        let (ctx, _) = modal_test_context();
        let strip = |app: &mut App, context: Context| {
            app.settings.context = context;
            render_test_pair(app, &delta);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1_240.0, 860.0));
            let mut texts = Vec::new();
            for _ in 0..2 {
                let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
                output.textures_delta.clear();
                texts = node_texts(&output.platform_output.accesskit_update.unwrap());
            }
            texts
        };

        let whole = strip(&mut app, Context::Whole);
        let cached = app.shown_diff().unwrap();
        assert_eq!((cached.hunks.len(), cached.changes), (1, 3));
        assert!(whole.iter().any(|text| text == "3 changes in 1 block"), "{whole:?}");

        let tight = strip(&mut app, Context::Tight);
        let cached = app.shown_diff().unwrap();
        assert_eq!((cached.hunks.len(), cached.changes), (3, 3));
        assert!(!tight.iter().any(|text| text.contains("changes in")), "{tight:?}");
    }

    /// In a panel opened from a file, the override field kept the first
    /// character typed and dropped the rest: "klingon" arrived as "k". The
    /// sentence above the field is drawn only until an override exists, and
    /// the field's id used to be counted from the widgets before it.
    #[test]
    fn the_language_field_of_a_file_panel_takes_more_than_one_character() {
        let mut app = test_app();
        app.panels[1] = file_panel("fn main() {}\n");
        let (ctx, screen) = modal_test_context();
        let pass = |app: &mut App, events: Vec<egui::Event>| {
            let mut input = screen_input(screen);
            input.events = events;
            let mut output = ctx.run_ui(input, |ui| app.panel_row(ui, &ctx));
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        let click = |at: egui::Pos2| {
            [true, false].map(|pressed| egui::Event::PointerButton {
                pos: at, button: egui::PointerButton::Primary, pressed,
                modifiers: egui::Modifiers::NONE,
            })
        };
        let click_on = |app: &mut App, label: &str| {
            let mut update = pass(app, Vec::new());
            for _ in 0..3 {
                update = pass(app, Vec::new());
            }
            let at = labelled_bounds(&update, label)
                .unwrap_or_else(|| panic!("{label:?} is on screen: {:?}", node_texts(&update)))
                .center();
            let [press, release] = click(at);
            pass(app, vec![egui::Event::PointerMoved(at), press]);
            pass(app, vec![release]);
        };

        click_on(&mut app, "Panel B language: rs");
        click_on(&mut app, "Panel B language override");
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(language_edit_id(1)));

        // The click that focused the field must not have closed the menu
        // around it, which is what a menu does with a click by default.
        let open = pass(&mut app, Vec::new());
        assert!(
            labelled_bounds(&open, "Panel B language override").is_some(),
            "clicking into the field closed its menu",
        );
        pass(&mut app, vec![egui::Event::Text("k".into())]);
        assert_eq!(app.panels[1].language.as_deref(), Some("k"));
        pass(&mut app, vec![egui::Event::Text("l".into())]);
        assert_eq!(app.panels[1].language.as_deref(), Some("kl"), "the second character was lost");
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(language_edit_id(1)));

        // The menu's one button still closes it.
        click_on(&mut app, "Detect automatically");
        let closed = pass(&mut app, Vec::new());
        assert_eq!(app.panels[1].language, None);
        assert!(labelled_bounds(&closed, "Panel B language override").is_none());
    }

    /// `xtt` for `txt` took the colours away exactly as `txt` would have, and
    /// nothing said it was not a language.
    #[test]
    fn a_language_delta_does_not_know_is_marked_and_still_accepted() {
        let mut app = test_app();
        app.delta = Delta::discover().expect("these tests require `delta` on PATH");
        app.panels[1].text = "fn main() {}\n".into();
        assert_eq!(app.unknown_language_note(1), None, "no override, nothing to mark");
        assert!(app.known_languages.is_none(), "delta is asked only when there is a name to check");

        app.panels[1].language = Some("xtt".into());
        let note = app.unknown_language_note(1).expect("a note about xtt");
        assert!(note.contains("“xtt”") && note.contains("does not know"), "{note}");
        assert_eq!(app.panels[1].language_hint().as_deref(), Some("xtt"), "it is not blocked");

        for known in ["txt", "rs", "RS", "ipynb"] {
            app.panels[1].language = Some(known.into());
            assert_eq!(app.unknown_language_note(1), None, "{known} is a language");
        }
        app.panels[1].language = Some(" Rust ".into());
        assert!(app.unknown_language_note(1).unwrap().contains("Use a file extension"));

        // A delta that cannot list its languages is not grounds to mark any.
        let mut app = test_app();
        app.panels[1].language = Some("xtt".into());
        assert_eq!(app.unknown_language_note(1), None);
    }

    /// A gitconfig `syntax-theme` delta does not know drew the diff in delta's
    /// default theme -- a dark one, in a light window -- with no word about it:
    /// delta exits 0 and the only trace is a line on its stderr.
    #[test]
    fn a_warning_from_a_successful_render_is_shown_once() {
        let delta = Delta::discover().expect("these tests require `delta` on PATH");
        let mut app = test_app();
        app.opts.inherit_gitconfig = false;
        app.opts.syntax_theme = Some("no-such-theme".into());
        app.panels[0].text = "let greeting = \"hi\";\n".into();
        app.panels[1].text = "let greeting = \"hello\";\n".into();
        app.compared = true;
        let render = |app: &App| render_job(
            &delta, &app.panels[0].to_input(true), &app.panels[1].to_input(true),
            &app.effective_options(), app.current_key(), false, &Cancel::default(),
        ).expect("delta succeeds and falls back to its default theme");

        let cached = render(&app);
        assert!(
            cached.warnings.iter().any(|w| w.contains("no-such-theme")),
            "delta's stderr was dropped: {:?}", cached.warnings,
        );
        assert!(!render::is_empty(&cached.lines), "the diff is still drawn");
        app.tx.send(Job::Done(app.shown, cached, Duration::ZERO)).unwrap();
        app.poll();
        let notice = app.notice.take().expect("a notice");
        assert!(notice.starts_with("delta rendered this with a warning: "), "{notice}");
        assert!(notice.contains("no-such-theme"), "{notice}");

        // Dismissed, and the next render -- the next keystroke -- says it again.
        app.panels[1].text.push_str("// more\n");
        app.touch_edit(1);
        let cached = render(&app);
        assert!(!cached.warnings.is_empty());
        app.tx.send(Job::Done(app.shown, cached, Duration::ZERO)).unwrap();
        app.poll();
        assert_eq!(app.notice, None, "a dismissed warning came straight back");
    }

    /// Replacing the font set discards the glyph atlas one pass later. Rows
    /// shaped before then point into the old one -- changing only the interface
    /// font turned the diff into wrong glyphs -- and a probe taken before then
    /// measures the outgoing font, so the warning ran one change behind.
    #[test]
    fn replaced_fonts_drop_shaped_rows_and_measurements_once_they_are_live() {
        let mut app = test_app();
        cache_long_diff(&mut app, 40, Vec::new());
        app.compared = true;
        let ctx = diff_test_context(&app);
        ctx.enable_accesskit();
        for _ in 0..3 {
            app_ui_test_pass(&mut app, &ctx, Vec::new());
        }
        assert!(!shaped_chunks(&app).is_empty());
        // Two things only a rebuilt layout and a fresh measurement replace.
        let stale = Probe { space: -1.0, fixed_pitch: false, cjk_ratio: None };
        app.probe = Some(stale);
        app.find_matches = Some(("marks the layout".into(), Vec::new()));

        app.installed.0 = Some(Face {
            family: "the face before".into(), path: "/nonexistent/before.ttf".into(), index: 0,
        });
        app_ui_test_pass(&mut app, &ctx, Vec::new());
        assert!(app.fonts_replaced.is_some());
        assert_eq!(app.probe, Some(stale), "measured before the new faces were live");
        assert!(app.find_matches.is_some(), "reshaped with the faces on their way out");

        app_ui_test_pass(&mut app, &ctx, Vec::new());
        assert!(app.fonts_replaced.is_none());
        assert!(app.find_matches.is_none(), "the rows shaped by the old faces were kept");
        assert!(!shaped_chunks(&app).is_empty());
        assert!(app.probe.is_some_and(|probe| probe.space > 0.0));
    }

    /// ⌘F on a bar that already held a query left the caret at its end, so
    /// the next query was appended to the last one and matched nothing.
    #[test]
    fn opening_find_again_selects_the_query_so_typing_replaces_it() {
        let mut app = test_app();
        app.cache.insert(app.shown, Cached {
            patch: Box::default(),
            key: app.current_key(),
            lines: ansi::parse(b"region=ap-south\nstatus=retry\n").into(),
            columns: app.columns,
            hunks: Vec::new(),
            problem: None,
            warnings: Vec::new(),
            changes: 0,
        });
        app.find_query = "ap-south".into();
        app.open_find();
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.settings.mono_pt);
        for _ in 0..3 {
            find_test_pass(&mut app, &ctx, Vec::new());
        }
        find_test_pass(&mut app, &ctx, vec![egui::Event::Text("status=retry".into())]);
        assert_eq!(app.find_query, "status=retry");

        // The same again while the bar is open and the field has lost its selection.
        app.open_find();
        find_test_pass(&mut app, &ctx, Vec::new());
        find_test_pass(&mut app, &ctx, vec![egui::Event::Text("region".into())]);
        assert_eq!(app.find_query, "region");
    }

    fn close_request(screen: egui::Rect) -> egui::RawInput {
        let mut input = screen_input(screen);
        input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap()
            .events.push(egui::ViewportEvent::Close);
        input
    }

    fn labelled_bounds(update: &egui::accesskit::TreeUpdate, label: &str) -> Option<egui::Rect> {
        update.nodes.iter().find_map(|(_, node)| {
            let name = node.label().or(node.value())?;
            let bounds = (name == label || name.starts_with(&format!("{label} "))).then(|| node.bounds())??;
            Some(egui::Rect::from_min_max(
                egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
            ))
        })
    }

    /// Reported from a background-driven session: after a click on Keep
    /// working, a close request in the very next frame showed no prompt.
    #[test]
    fn a_close_request_right_after_keep_working_is_guarded_again() {
        let mut app = test_app();
        app.panels[0].text = "unsaved note\n".into();
        app.quit_menu_guarded = true;
        let (ctx, screen) = modal_test_context();
        let pass = |app: &mut App, input: egui::RawInput| {
            let mut frame = eframe::Frame::_new_kittest();
            let mut output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
            output.textures_delta.clear();
            output
        };
        pass(&mut app, screen_input(screen));
        let opened = pass(&mut app, close_request(screen));
        assert!(app.quit_guard, "the first close request is held");
        assert!(opened.viewport_output[&egui::ViewportId::ROOT].commands
            .contains(&egui::ViewportCommand::CancelClose));
        let settled = pass(&mut app, screen_input(screen));
        let keep = labelled_bounds(&settled.platform_output.accesskit_update.unwrap(), "Keep working")
            .expect("Keep working is drawn")
            .center();

        let mut click = screen_input(screen);
        click.events = vec![
            egui::Event::PointerMoved(keep),
            egui::Event::PointerButton {
                pos: keep, button: egui::PointerButton::Primary, pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: keep, button: egui::PointerButton::Primary, pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        pass(&mut app, click);
        assert!(!app.quit_guard, "Keep working dismisses the prompt");

        // No pointer event, key or idle frame in between.
        let again = pass(&mut app, close_request(screen));
        assert!(app.quit_guard, "the next close request must be held too");
        assert!(again.viewport_output[&egui::ViewportId::ROOT].commands
            .contains(&egui::ViewportCommand::CancelClose));
        let after = pass(&mut app, screen_input(screen));
        assert!(app.quit_guard, "and the prompt must stay up");
        assert!(labelled_bounds(&after.platform_output.accesskit_update.unwrap(), "Keep working").is_some());
        assert_eq!(app.panels[0].text, "unsaved note\n");
    }

    /// The one way found to make a close request vanish: the click that
    /// answers the prompt and the next close request reach the same frame. A
    /// window that draws only when an event arrives can hold the button
    /// release until the close request wakes it, and the two then cancel out --
    /// the request reopens a prompt the click closes in the same pass.
    #[test]
    fn a_close_request_sharing_a_frame_with_keep_working_keeps_the_prompt() {
        let mut app = test_app();
        app.panels[0].text = "unsaved note\n".into();
        app.quit_menu_guarded = true;
        let (ctx, screen) = modal_test_context();
        let pass = |app: &mut App, input: egui::RawInput| {
            let mut frame = eframe::Frame::_new_kittest();
            let mut output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
            output.textures_delta.clear();
            output
        };
        pass(&mut app, screen_input(screen));
        pass(&mut app, close_request(screen));
        let settled = pass(&mut app, screen_input(screen));
        let keep = labelled_bounds(&settled.platform_output.accesskit_update.unwrap(), "Keep working")
            .expect("Keep working is drawn")
            .center();
        let button = |pressed| egui::Event::PointerButton {
            pos: keep, button: egui::PointerButton::Primary, pressed,
            modifiers: egui::Modifiers::NONE,
        };

        let mut press = screen_input(screen);
        press.events = vec![egui::Event::PointerMoved(keep), button(true)];
        pass(&mut app, press);
        assert!(app.quit_guard);
        let mut release_and_close = close_request(screen);
        release_and_close.events = vec![button(false)];
        let output = pass(&mut app, release_and_close);

        assert!(app.quit_guard, "the close request must not be swallowed by the click");
        assert!(output.viewport_output[&egui::ViewportId::ROOT].commands
            .contains(&egui::ViewportCommand::CancelClose));
        let after = pass(&mut app, screen_input(screen));
        assert!(labelled_bounds(&after.platform_output.accesskit_update.unwrap(), "Keep working").is_some());
    }

    fn node_texts(update: &egui::accesskit::TreeUpdate) -> Vec<String> {
        update.nodes.iter()
            .filter_map(|(_, node)| node.label().or(node.value()).map(str::to_owned))
            .collect()
    }

    #[test]
    fn a_drop_with_one_free_slot_counts_it_in_the_singular() {
        assert!(drop_too_large_notice(2, 1).contains("only 1 available panel slot. "));
        assert!(drop_too_large_notice(4, 2).contains("only 2 available panel slots. "));
    }

    /// "Nothing taken yet" was the fixed tooltip, and false at the one moment
    /// someone hovers a disabled Undo to ask where their takes went.
    #[test]
    fn disabled_undo_says_when_an_edit_cleared_the_take_history() {
        let ctx = egui::Context::default();
        let mut app = merging_app("a\nb\n", "a\nB\n", vec![(hunk(1..2, 1..2), 0..1)]);
        assert_eq!(app.undo_unavailable_reason(), "Nothing taken yet");
        app.panels[2].text.push_str("typed first\n");
        app.result_edited(2);
        assert_eq!(app.undo_unavailable_reason(), "Nothing taken yet", "no take was lost");

        let mut app = merging_app("a\nb\n", "a\nB\n", vec![(hunk(1..2, 1..2), 0..1)]);
        app.take_hunk(0, &ctx);
        app.panels[2].text.push_str("manual\n");
        app.result_edited(2);
        assert!(app.undo.is_empty());
        assert_eq!(app.undo_unavailable_reason(), "Editing the result cleared the take history");
        // More typing does not change the reason; starting over does.
        app.result_edited(2);
        assert_eq!(app.undo_unavailable_reason(), "Editing the result cleared the take history");
        app.start_result(None);
        assert_eq!(app.undo_unavailable_reason(), "Nothing taken yet");
    }

    /// Both ran off the overlay's right edge: the capture notice lost the end
    /// of its first line and the baseline row ended in "compared ag".
    #[test]
    fn long_help_rows_and_the_capture_notice_wrap_inside_the_overlay() {
        let message = crate::hotkey::unavailable_message(
            "⌘⇧D is already in use, possibly by another delgui window",
        );
        let baseline_row = keys::help_rows().into_iter()
            .find(|row| row.describe.contains("baseline"))
            .expect("the baseline row")
            .describe;
        for (ui_pt, size) in [
            (crate::settings::DEFAULT_UI_PT, egui::vec2(1_240.0, 860.0)),
            (20.0, egui::vec2(720.0, 480.0)),
        ] {
            let mut app = test_app_with_launch(test_delta(), Settings::default(), Launch {
                hotkey: Some(Err(message.clone())), ..Default::default()
            });
            app.show_help = true;
            let ctx = egui::Context::default();
            ctx.set_fonts(crate::fonts::test_definitions());
            crate::theme::install(&ctx, ui_pt, 12.5);
            ctx.enable_accesskit();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let mut update = None;
            for _ in 0..3 {
                let mut output = ctx.run_ui(screen_input(screen), |_| app.help_modal(&ctx));
                output.textures_delta.clear();
                update = output.platform_output.accesskit_update;
            }
            let update = update.expect("AccessKit tree update");
            let dialog = labelled_bounds(&update, "Keyboard and gestures").expect("help dialog");
            for text in [baseline_row, message.as_str()] {
                let row = labelled_bounds(&update, text)
                    .unwrap_or_else(|| panic!("{text:?} is in the overlay"));
                assert!(
                    row.left() >= dialog.left() && row.right() <= dialog.right(),
                    "at {ui_pt} pt {text:?} spans {:?}, outside the overlay's {:?}",
                    row.x_range(), dialog.x_range(),
                );
            }
            // A description that wraps takes its own height, below the row
            // above it and above the row below.
            let rows: Vec<egui::Rect> = keys::help_rows().iter()
                .map(|row| labelled_bounds(&update, row.describe).expect("every row is laid out"))
                .collect();
            let shortest = rows.iter().map(|row| row.height()).fold(f32::INFINITY, f32::min);
            if ui_pt == 20.0 {
                assert!(rows.iter().any(|row| row.height() > 1.5 * shortest), "nothing wrapped");
            }
            for pair in rows.windows(2) {
                assert!(
                    pair[1].top() >= pair[0].bottom(),
                    "at {ui_pt} pt a row at {:?} overlaps the one above at {:?}",
                    pair[1].y_range(), pair[0].y_range(),
                );
            }
        }
    }

    /// Save was the highlighted choice here and did nothing: the refusal went
    /// to a banner behind the prompt.
    #[test]
    fn the_quit_prompt_offers_no_save_after_gits_target_changed_on_disk() {
        let dir = temp_path("mergetool-quit-after-outside-edit");
        std::fs::create_dir_all(&dir).unwrap();
        let (base, local, remote) = (dir.join("b"), dir.join("l"), dir.join("r"));
        std::fs::write(&base, "base\n").unwrap();
        std::fs::write(&local, "ours\n").unwrap();
        std::fs::write(&remote, "theirs\n").unwrap();
        let merged = dir.join("rollout.conf");
        let (mut app, resolved) = test_mergetool_app(&[base, local, remote], merged.clone());
        let result = app.result_panel().unwrap();
        app.panels[result].text = "resolved text\n".into();
        app.panels[result].dirty = true;
        assert!(app.save_result(false));
        std::fs::write(&merged, "resolved text\n# edited elsewhere\n").unwrap();

        let (ctx, screen) = modal_test_context();
        let mut output = ctx.run_ui(close_request(screen), |_| app.quit_guard(&ctx));
        output.textures_delta.clear();
        assert!(app.quit_guard && app.quit_target_changed);
        assert!(!resolved.load(Ordering::Relaxed));
        let update = output.platform_output.accesskit_update.expect("AccessKit tree update");
        let texts = node_texts(&update);
        assert!(
            !texts.iter().any(|text| text.starts_with("Save to Git target")),
            "a save that would be refused is still offered: {texts:?}",
        );
        assert!(
            texts.iter().any(|text| text.contains("changed on disk") && text.contains("Export copy…")),
            "the prompt does not say why or what to do instead: {texts:?}",
        );
        for way_out in ["Quit unresolved", "Keep working"] {
            assert!(labelled_bounds(&update, way_out).is_some(), "missing {way_out}");
        }

        // The shortcut the Save button advertised is refused as quietly.
        let mut input = screen_input(screen);
        input.events.push(egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
        input.events.push(egui::Event::Key {
            key: Key::S, physical_key: None, pressed: true, repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        });
        let mut output = ctx.run_ui(input, |_| app.quit_guard(&ctx));
        output.textures_delta.clear();
        assert!(app.quit_guard && !app.closing);
        assert!(app.error.is_none(), "nothing was attempted, so nothing is reported behind the prompt");
        assert_eq!(std::fs::read_to_string(&merged).unwrap(), "resolved text\n# edited elsewhere\n");
        std::fs::remove_dir_all(dir).ok();
    }

    /// "Save as…" suggested `<candidate>.merged.<ext>` again for a result that
    /// already had a file, and "Export copy…" was named after whichever of
    /// Git's temporary side files happened to be shown.
    #[test]
    fn a_save_dialog_starts_from_what_the_result_is_already_tied_to() {
        let dir = temp_path("save-dialog-start");
        let (drafts, out, repo) = (dir.join("drafts"), dir.join("out"), dir.join("repo"));
        for folder in [&drafts, &out, &repo] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let mut app = test_app();
        app.panels[0].path = Some(drafts.join("base.md"));
        app.panels[1].path = Some(drafts.join("sam.md"));
        app.start_result(Some(0));
        let result = app.result_panel().unwrap();
        assert_eq!(
            app.save_dialog_start(result),
            ("sam.merged.md".to_owned(), drafts.canonicalize().ok()),
            "a first save is named after the shown candidate, beside the inputs",
        );
        app.panels[result].saved_to = Some(out.join("final.md"));
        assert_eq!(
            app.save_dialog_start(result),
            ("final.md".to_owned(), out.canonicalize().ok()),
        );

        let sides = ["notes_BASE_15745.txt", "notes_LOCAL_15745.txt", "notes_REMOTE_15745.txt"]
            .map(|name| dir.join(name));
        for side in &sides {
            std::fs::write(side, format!("{}\n", side.display())).unwrap();
        }
        let (app, _) = test_mergetool_app(&sides, repo.join("notes.txt"));
        let result = app.result_panel().unwrap();
        assert_eq!(
            app.save_dialog_start(result),
            ("notes.copy.txt".to_owned(), repo.canonicalize().ok()),
        );
        std::fs::remove_dir_all(dir).ok();
    }

    /// With A, B and C open, removing the result left C as the baseline -- the
    /// result's neighbour -- so the plain comparison came back the other way
    /// round from the one the result had been started in.
    #[test]
    fn removing_the_result_restores_the_baseline_it_displaced() {
        let drafts = || {
            let mut app = test_app();
            app.panels.push(Panel::empty());
            for (i, p) in app.panels.iter_mut().enumerate() {
                p.text = format!("draft {i}\n");
            }
            app
        };
        let mut app = drafts();
        app.start_result(Some(0));
        let result = app.result_panel().unwrap();
        assert_eq!(app.reference, result);
        app.shown = 2;
        app.remove_panel(result);
        assert_eq!(app.panels[app.reference].text, "draft 0\n");
        assert_eq!(app.panels[app.shown].text, "draft 2\n");

        // A baseline chosen by hand while the result existed is the user's.
        let mut app = drafts();
        app.start_result(Some(0));
        let result = app.result_panel().unwrap();
        app.set_reference(1);
        app.remove_panel(result);
        assert_eq!(app.panels[app.reference].text, "draft 1\n");

        // The remembered baseline moves with its panel when an earlier one goes.
        let mut app = drafts();
        app.set_reference(1);
        app.start_result(Some(1));
        app.remove_panel(0);
        let result = app.result_panel().unwrap();
        app.remove_panel(result);
        assert_eq!(app.panels[app.reference].text, "draft 1\n");
    }

    /// A changed image opened as two panels reading "Empty" under the first-run
    /// text, which in a run of difftool windows reads as a glitch or as an
    /// empty file.
    #[test]
    fn a_binary_difftool_pair_keeps_its_labels_and_says_it_is_not_text() {
        let dir = temp_path("git-blob-binary");
        let worktree = dir.join("worktree");
        std::fs::create_dir_all(&worktree).unwrap();
        let (before, after) = (dir.join("logo.png"), worktree.join("logo.png"));
        std::fs::write(&before, [0x89, b'P', b'N', b'G', 0xff, 0x00]).unwrap();
        std::fs::write(&after, [0x89, b'P', b'N', b'G', 0xfe, 0x01]).unwrap();
        let mut app = test_app();
        app.panels[0].bind_git_diff_input(before.clone(), 0, &after).unwrap();
        app.panels[1].bind_git_diff_input(after.clone(), 1, &before).unwrap();

        assert_eq!(app.panel_label(0), "Before · logo.png");
        assert_eq!(app.panel_label(1), "After · logo.png");
        assert!(app.window_title().contains("Before · logo.png vs After · logo.png"));
        assert!(app.panels.iter().all(|p| p.text.is_empty() && p.path.is_none()));
        assert_eq!(app.pair_not_text(), Some("logo.png"));

        // An empty buffer standing in for an image must never be diffed: the
        // answer would be "identical", or "deleted" against a text side.
        let ctx = egui::Context::default();
        app.compare_now(&ctx);
        assert!(app.in_flight.is_none(), "a render was started over a file that is not text");
        assert!(!app.is_fresh() && !app.reports_no_differences());

        let (ctx, screen) = modal_test_context();
        let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
        output.textures_delta.clear();
        let texts = node_texts(&output.platform_output.accesskit_update.unwrap());
        assert!(
            texts.iter().any(|text| text.contains("logo.png is not text")),
            "nothing says why there is no diff: {texts:?}",
        );
        assert!(!texts.iter().any(|text| {
            text.contains("Nothing to compare yet") || text.contains("identical")
        }));

        // One readable side changes nothing: there is still no text to diff it with.
        std::fs::write(&before, "was text\n").unwrap();
        app.panels[0].bind_git_diff_input(before, 0, &after).unwrap();
        assert_eq!(app.panels[0].text, "was text\n");
        assert_eq!(app.pair_not_text(), Some("logo.png"));
        std::fs::remove_dir_all(dir).ok();
    }

    /// A file that is not text outside a Git pair is still an error about that
    /// file, and one that is missing is an error about the path -- it used to
    /// be told "could not read … as text … delgui compares text".
    #[test]
    fn a_read_failure_names_its_cause_and_mentions_text_only_for_encoding() {
        let dir = temp_path("read-failures");
        std::fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("missing.txt");
        let error = String::from(read_panel_text(&missing).unwrap_err());
        assert!(error.starts_with(&format!("Could not read {}: ", missing.display())), "{error}");
        assert!(!error.contains("as text") && !error.contains("compares text"), "{error}");

        let binary = dir.join("image.bin");
        std::fs::write(&binary, [0xff, 0xfe, 0x00]).unwrap();
        let failure = read_panel_text(&binary).unwrap_err();
        assert!(matches!(failure, ReadFailure::NotText(_)));
        let error = String::from(failure);
        assert!(error.contains("as text") && error.ends_with("delgui compares text."), "{error}");
        std::fs::remove_dir_all(dir).ok();
    }

    /// What `git difftool --dir-diff` hands over.
    #[test]
    fn two_folders_are_reported_as_a_pair_with_the_way_out() {
        let dir = temp_path("dir-diff");
        let (left, right) = (dir.join("left"), dir.join("right"));
        std::fs::create_dir_all(&left).unwrap();
        std::fs::create_dir_all(&right).unwrap();
        let app = test_app_with_launch(test_delta(), Settings::default(), Launch {
            files: vec![left.clone(), right], ..Launch::default()
        });
        let error = app.startup_error.as_deref().expect("a startup error");
        assert!(error.contains("folders") && error.contains("one pair of files at a time"), "{error}");
        assert!(error.contains("git difftool without --dir-diff"), "{error}");
        assert!(!app.compared);

        // One folder beside a file is named alone, and git is not blamed.
        let file = dir.join("v1.txt");
        std::fs::write(&file, "version 1\n").unwrap();
        let app = test_app_with_launch(test_delta(), Settings::default(), Launch {
            files: vec![file, left.clone()], ..Launch::default()
        });
        assert_eq!(
            app.startup_error.as_deref(),
            Some(format!("{} is a folder. delgui compares one pair of files at a time.", left.display()).as_str()),
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn files_beyond_the_sixth_panel_are_named() {
        let dir = temp_path("seven-files");
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = (1..=8).map(|n| dir.join(format!("quote{n}.txt"))).collect();
        for file in &files {
            std::fs::write(file, "quote\n").unwrap();
        }
        let app = test_app_with_launch(test_delta(), Settings::default(), Launch {
            files: files.clone(), ..Launch::default()
        });
        assert_eq!(app.panels.len(), MAX_PANELS);
        let error = app.startup_error.as_deref().expect("a startup error");
        assert!(error.starts_with("Only 6 panels can be opened. Not loaded: "), "{error}");
        for skipped in &files[MAX_PANELS..] {
            assert!(error.contains(&skipped.display().to_string()), "{error}");
        }
        assert!(!error.contains(&files[5].display().to_string()), "{error}");

        let many: Vec<PathBuf> = (0..9).map(|n| PathBuf::from(format!("f{n}"))).collect();
        assert!(not_loaded_notice(&many).ends_with("Not loaded: f0, f1, f2, f3 and 5 more."));
        std::fs::remove_dir_all(dir).ok();
    }

    /// Combine… offered every starting point with all six panels in use, and
    /// only said there was no room after one had been chosen.
    #[test]
    fn combine_is_disabled_with_the_add_panel_reason_when_no_slot_is_free() {
        let mut app = test_app();
        assert_eq!(app.combine_unavailable_reason(), None);
        while app.panels.len() < MAX_PANELS {
            app.add_panel();
        }
        for (i, p) in app.panels.iter_mut().enumerate() {
            p.text = format!("quote {i}\n");
        }
        assert_eq!(app.combine_unavailable_reason(), Some(PANELS_FULL));

        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, 12.5);
        ctx.enable_accesskit();
        let mut output = ctx.run_ui(Default::default(), |ui| app.pair_strip(ui, &ctx));
        output.textures_delta.clear();
        let update = output.platform_output.accesskit_update.expect("AccessKit tree update");
        let combine = update.nodes.iter()
            .find(|(_, node)| node.label() == Some("Combine…"))
            .expect("the Combine button");
        assert!(combine.1.is_disabled());

        // A result that already exists needs no new slot.
        app.remove_panel(5);
        app.start_result(Some(0));
        assert_eq!(app.panels.len(), MAX_PANELS);
        assert_eq!(app.combine_unavailable_reason(), None);
    }

    /// The window says to close it and retry; closing it then asked whether to
    /// quit unresolved, a question with one answer. Git still gets its failure.
    #[test]
    fn an_unusable_merge_window_closes_without_asking() {
        let dir = temp_path("mergetool-unusable-close");
        std::fs::create_dir_all(&dir).unwrap();
        let (local, remote) = (dir.join("local"), dir.join("remote"));
        std::fs::write(&local, "ours\n").unwrap();
        std::fs::write(&remote, "theirs\n").unwrap();
        let (mut app, resolved) =
            test_mergetool_app(&[dir.join("no-such-base"), local, remote], dir.join("MERGED"));
        assert!(app.mergetool_load_failed);
        resolved.store(true, Ordering::Relaxed);

        let (ctx, screen) = modal_test_context();
        let mut output = ctx.run_ui(close_request(screen), |_| app.quit_guard(&ctx));
        output.textures_delta.clear();
        assert!(!app.quit_guard, "nothing can be saved here, so there is nothing to ask");
        assert!(!output.viewport_output[&egui::ViewportId::ROOT].commands
            .contains(&egui::ViewportCommand::CancelClose));
        assert!(!resolved.load(Ordering::Relaxed), "the exit status must still say unresolved");

        // Typed text is still asked about, as in any other window.
        app.panels[1].text.push_str("typed\n");
        app.panels[1].edited = true;
        let mut output = ctx.run_ui(close_request(screen), |_| app.quit_guard(&ctx));
        output.textures_delta.clear();
        assert!(app.quit_guard);
        let texts = node_texts(&output.platform_output.accesskit_update.unwrap());
        assert!(texts.iter().any(|text| text == "Unsaved panel contents"), "{texts:?}");
        assert!(!texts.iter().any(|text| text.contains("Git merge is not saved")), "{texts:?}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_removed_saved_feature_is_named() {
        let (quiet, loud) = ("quiet".to_string(), "loud".to_string());
        assert_eq!(features_gone_notice(&[]), None);
        assert_eq!(
            features_gone_notice(&[&quiet]).as_deref(),
            Some("The saved delta feature “quiet” is no longer defined by your gitconfig, so it was disabled."),
        );
        let both = features_gone_notice(&[&quiet, &loud]).unwrap();
        assert!(both.contains("“quiet”, “loud” are no longer defined"), "{both}");
    }

    /// Autosave and close both write through delgui's profile transaction.
    #[test]
    fn saving_rereads_the_preferences_file_another_window_wrote() {
        let dir = temp_path("two-windows");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("app.ron");
        let mut app = test_app_with_launch(test_delta(), Settings::default(), Launch {
            settings_file: Some(file.clone()), ..Launch::default()
        });
        let other_window = Settings { theme: ThemeChoice::Light, ..Settings::default() };
        let stored = HashMap::from([(
            eframe::APP_KEY.to_owned(), ron::ser::to_string(&other_window).unwrap(),
        )]);
        std::fs::write(&file, ron::ser::to_string(&stored).unwrap()).unwrap();

        app.settings.mono_pt = 20.0;
        let mut storage = TestStorage::default();
        eframe::App::save(&mut app, &mut storage);
        assert!(eframe::Storage::get_string(&storage, eframe::APP_KEY).is_none());
        let saved = Settings::load(Some(&file)).original;
        assert_eq!(saved.theme, ThemeChoice::Light, "the other window's change was overwritten");
        assert_eq!(saved.mono_pt, 20.0);

        // Once saved, this window's change is no longer news: if the other
        // window changes the same preference later, that is the newer choice.
        let later = Settings { mono_pt: 11.0, ..other_window };
        let stored = HashMap::from([(
            eframe::APP_KEY.to_owned(), ron::ser::to_string(&later).unwrap(),
        )]);
        std::fs::write(&file, ron::ser::to_string(&stored).unwrap()).unwrap();
        eframe::App::save(&mut app, &mut storage);
        assert_eq!(Settings::load(Some(&file)).original.mono_pt, 11.0);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn opening_and_saving_a_profile_persists_missing_font_repairs() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("app.ron");
        let missing = fonts::Face {
            family: "Delgui Test Missing Font".into(),
            path: dir.path().join("uninstalled.ttf"),
            index: 0,
        };
        let original = Settings {
            ui_font: Some(missing.clone()),
            ui_font_strong: Some(missing.clone()),
            mono_font: Some(missing),
            ..Settings::default()
        };
        original.save_to(&file, &original).unwrap();
        let loaded = Settings::load(Some(&file));
        let fallback = loaded.settings.ui_font.clone();
        assert_ne!(fallback, original.ui_font);
        let mut app = test_app_with_launch(test_delta(), loaded.settings, Launch {
            settings_file: Some(file.clone()),
            settings_before_repairs: Some(loaded.original),
            ..Launch::default()
        });
        eframe::App::save(&mut app, &mut TestStorage::default());

        let saved = Settings::load(Some(&file)).original;
        assert_eq!(saved.ui_font, fallback);
        assert!(saved.ui_font_strong.is_none());
        assert!(saved.mono_font.is_none());
    }

    #[test]
    fn a_skipped_paste_is_said_in_the_window() {
        let app = test_app_with_launch(test_delta(), Settings::default(), Launch {
            paste_skipped: true, ..Launch::default()
        });
        assert_eq!(app.notice.as_deref(), Some("The clipboard held no text, so --paste was skipped."));
        assert!(test_app().notice.is_none());
    }

    /// The example pair repeated to `bytes`, every line tagged with its copy so
    /// no two copies are identical: four independent changes per thirteen lines,
    /// which is the dense, many-hunk shape a large real diff has.
    fn repeated_example_pair(bytes: usize) -> (String, String) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).expect("example file");
        let (before, after) = (read("config_before.rs"), read("config_after.rs"));
        let (mut left, mut right) = (String::new(), String::new());
        let mut copy = 0;
        while left.len() < bytes {
            for line in before.lines() {
                left.push_str(&format!("{line} // {copy}\n"));
            }
            for line in after.lines() {
                right.push_str(&format!("{line} // {copy}\n"));
            }
            copy += 1;
        }
        (left, right)
    }

    /// Resident memory of this process, from `ps`, in megabytes.
    fn resident_mb() -> f64 {
        let out = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .expect("ps");
        String::from_utf8_lossy(&out.stdout).trim().parse::<f64>().unwrap_or(0.0) / 1024.0
    }

    /// A measurement, not a regression test: what the first frame of a large
    /// diff costs the UI thread, what it leaves resident, and what every later
    /// frame costs. The numbers in `docs/research.md` come from
    /// `DELGUI_MEASURE_KB=4000 cargo test --release -p delgui large_diff_frame_cost -- --ignored --nocapture`,
    /// with `DELGUI_MEASURE_MERGE=1` for a result being built.
    ///
    /// One size per process: the allocator keeps what an earlier size freed
    /// resident, so a second size measured in the same process reads low.
    #[test]
    #[ignore = "a measurement; run by hand in release"]
    fn large_diff_frame_cost() {
        let kilobytes = std::env::var("DELGUI_MEASURE_KB")
            .ok()
            .and_then(|kb| kb.parse::<usize>().ok())
            .unwrap_or(1000);
        let merging = std::env::var_os("DELGUI_MEASURE_MERGE").is_some();
        let delta = Delta::discover().expect("this measurement requires `delta` on PATH");
        let mut app = test_app_with_launch(delta, Settings::default(), Launch::default());
        app.opts.inherit_gitconfig = false;
        let (left, right) = repeated_example_pair(kilobytes * 1000);
        app.panels[0].text = left;
        app.panels[1].text = right;
        app.panels[0].edited = true;
        app.panels[1].edited = true;
        app.compared = true;
        app.columns = 160;
        if merging {
            app.start_result(Some(0));
        }
        let opts = app.effective_options();
        let (l, r) = (
            app.panels[app.reference].to_input(true),
            app.panels[app.shown].to_input(true),
        );
        let cached =
            render_job(&app.delta, &l, &r, &opts, app.current_key(), merging, &Cancel::default())
                .expect("render");
        let (rows, hunks) = (cached.lines.len(), cached.hunks.len());
        assert_eq!(cached.problem, None);
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::test_definitions());
        crate::theme::install(&ctx, crate::settings::DEFAULT_UI_PT, app.settings.mono_pt);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
        let frame = |app: &mut App| {
            let started = Instant::now();
            let mut output = ctx.run_ui(screen_input(screen), |ui| app.diff_area(ui, &ctx, 8.0));
            output.textures_delta.clear();
            started.elapsed()
        };
        // Fonts and the atlas are warmed on an empty diff, so the first
        // measured frame is only the diff's own cost.
        frame(&mut app);
        app.cache.insert(app.shown, cached);
        let before = resident_mb();
        let first = frame(&mut app);
        let after_first = resident_mb();
        let shaped_first = app.prepared.as_ref().map_or(0, |p| p.layout.shaped_rows());
        let mut steady = std::time::Duration::ZERO;
        for _ in 0..10 {
            steady += frame(&mut app);
        }
        let end = app.prepared.as_ref().map_or(0.0, |p| p.layout.height());
        app.restore_offset = Some(end);
        let mut scrolled = std::time::Duration::ZERO;
        for _ in 0..3 {
            scrolled = scrolled.max(frame(&mut app));
        }
        let at_end = resident_mb();
        let shaped_end = app.prepared.as_ref().map_or(0, |p| p.layout.shaped_rows());
        eprintln!(
            "{kilobytes} KB a side{}, {rows} rows, {hunks} differences: first frame {:.1} ms \
             (+{:.0} MB resident, {shaped_first} rows shaped), later frames {:.2} ms, jump to \
             the end {:.1} ms (scrolled to {:.0} of {end:.0} px, {shaped_end} rows shaped, \
             +{:.0} MB resident in all)",
            if merging { ", building a result" } else { "" },
            first.as_secs_f64() * 1e3,
            after_first - before,
            steady.as_secs_f64() * 1e3 / 10.0,
            scrolled.as_secs_f64() * 1e3,
            app.diff_offset,
            at_end - before,
        );
    }

    #[test]
    fn catalog_scan_stays_idle_until_settings_opens_and_clears_on_disconnect() {
        let closed = test_app();
        assert!(!closed.catalog_started);
        assert!(closed.catalog_rx.is_none());

        let mut open = test_app_with_settings(Settings {
            settings_open: true,
            ..Settings::default()
        });
        assert!(!open.catalog_started);
        assert!(open.catalog_rx.is_none());

        let (tx, rx) = channel::<Vec<Family>>();
        drop(tx);
        open.catalog_started = true;
        open.catalog_rx = Some(rx);
        let ctx = egui::Context::default();
        open.poll_catalog(&ctx);
        assert!(open.catalog_rx.is_none());
    }

    #[test]
    fn opening_settings_starts_catalog_scan_and_completion_requests_repaint() {
        let ctx = egui::Context::default();
        for _ in 0..3 {
            ctx.run_ui(Default::default(), |_ui| {}).textures_delta.clear();
        }
        let mut app = test_app();
        app.show_settings = true;
        app.ensure_catalog(&ctx);
        assert!(app.catalog_started);
        assert!(app.catalog_rx.is_some());

        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while Instant::now() < deadline && !ctx.has_requested_repaint() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            ctx.has_requested_repaint(),
            "font catalog completion never requested a repaint"
        );
        app.poll_catalog(&ctx);
        assert!(app.catalog_rx.is_none());
    }
}
