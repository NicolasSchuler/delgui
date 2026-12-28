mod dialogs;
mod diff_view;
mod document;
mod editor;
mod effects;
mod files;
mod follow;
mod font_list;
mod merge_session;
mod messages;
mod navigation;
mod panel_view;
mod preferences;
mod reader_tree;
mod render_controller;
mod result;
mod result_view;
mod settings_view;
mod versions;

#[cfg(test)]
use std::fs::File;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
#[cfg(test)]
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use delgui_core::ansi;
use delgui_core::config::DeltaConfig;
use delgui_core::delta::{Appearance, DEFAULT_TAB_WIDTH, Delta, DeltaError, Options};
use delgui_core::merge::{Effect, Hunk};
#[cfg(test)]
use delgui_core::{Input, Line, delta::Cancel, merge};
use egui::{Align, Color32, Frame, Key, Layout, Margin, RichText, Stroke, TextStyle, Vec2};

use dialogs::Dialog;
pub(crate) use document::Tag;
use document::{DocumentId, Panel, Reload, TextStamp};
use effects::{Original, Taking};
use files::{
    ReadFailure, SavedFileStamp, atomic_write, matches_snapshot, paths_refer_to_same_file,
    read_panel_text, same_entry, save_destination, saved_file_stamp,
};
use follow::Following;
use font_list::FontList;
use merge_session::{MergeSession, SaveAction, SaveOutcome};
use messages::{About, Message, Messages, Remedy};
use navigation::{Navigation, Place, Wanted};
use preferences::{Languages, Preferences, render_context};
pub(crate) use preferences::{Catalogs, render_options};
use render_controller::{Cached, OriginalId, Purpose, RenderController, RenderKey, SourcePair, comparison_mode};
#[cfg(test)]
use render_controller::{describe_render_failure, render_job};
use result::{Beginning, NotTaken, ResultState, Start};
use settings_view::DrawerFocus;
use versions::{Branch, Lacks, Versions};

use crate::desktop;
use crate::fonts::{self, Family, FontSet, Probe};
use crate::hotkey::Hotkey;
use crate::keys::{self, Action};
use crate::render::{self, Palette};
use crate::settings::{Context, Loaded, ResultPlacement, Settings};
use crate::theme::{Tokens, radius};
use crate::ui::{self, Tone};

/// Beyond this, delta itself becomes the bottleneck: two 2 MB panels took it
/// about 1 s with 5% of their lines changed and about 4 s with two thirds, and
/// two 4 MB ones up to 8 s (research.md §20). We refuse rather than hang, since
/// a diff you wait ten seconds for is a diff you did by eye.
///
/// Decimal megabytes, because that is the unit the message reports in.
pub(crate) const MAX_PANEL_BYTES: usize = 4_000_000;
/// Git's conflict target can contain all three inputs, markers and context.
pub(crate) const MAX_TARGET_BYTES: usize = 4 * MAX_PANEL_BYTES;

fn panel_limit_notice() -> String {
    format!("That change would exceed the {} MB panel limit. The previous text was kept.", MAX_PANEL_BYTES / 1_000_000)
}

/// Up to this much text in the two panels together, comparing never waits to be
/// asked. Above it, delta can take seconds, and nobody wants those after every
/// pause in typing: see [`QUICK_COMPARISON`].
pub(crate) const AUTO_RENDER_BYTES: usize = 1_000_000;

/// A larger pair is compared by itself as long as its last comparison took less
/// than this.
///
/// delta's time follows how much the two sides differ, not how much there is of
/// them: 8 MB with one changed line were done in a seventh of the time that
/// 0.5 MB with a third of the lines changed took (research.md §20). So only a
/// comparison can tell.
pub(crate) const QUICK_COMPARISON: Duration = Duration::from_millis(500);

/// Delta re-runs on every width change, so resizing has to settle first. The
/// width a window opens with is not a change.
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

/// A file that is written to all the time, a log for one, never rests that long. It
/// is read again at the latest after this.
pub(crate) const WATCH_LIMIT: Duration = Duration::from_secs(1);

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

/// How long a "Copied" or "Saved" confirmation stays up.
const FLASH: Duration = Duration::from_secs(4);

/// The margins of the panels below the toolbar. The handle of the source panels runs
/// down the middle of the gap under the cards, so either panel has one half of that gap.
const HALF_GAP: i8 = 6;
const SOURCES_MARGIN: Margin = Margin { left: 16, right: 16, top: 12, bottom: HALF_GAP };
const STRIP_MARGIN: Margin = Margin { left: 16, right: 16, top: HALF_GAP, bottom: 10 };
const RESULT_MARGIN: Margin = Margin::symmetric(16, 12);
const DIFF_MARGIN: Margin = Margin { left: 16, right: 16, top: 0, bottom: 16 };
/// The cards inside them: a source panel's with its header and its editor, and the diff's.
const CARD_BORDER: f32 = 1.0;
const CARD_HEADER_MARGIN: Margin = Margin::symmetric(10, 7);
const CARD_EDITOR_MARGIN: Margin = Margin::same(4);
const DIFF_PAD: Margin = Margin::symmetric(12, 10);
/// What lies between a row of buttons and the text it belongs to, besides the usual gap.
const BEFORE_DIFF: f32 = 4.0;
const BEFORE_RESULT: f32 = 6.0;

/// What the toolbar says when it has had to switch gitconfig inheritance off.
/// A constant because switching it back on takes exactly this notice down.
const VIEW_OVERRIDES_GITCONFIG: &str =
    "The view controls now override your gitconfig; config inheritance was turned off.";

/// Why `+ Panel` and `Combine…` are disabled at [`MAX_PANELS`]. One string, so
/// the two controls that need a free slot give the same reason for lacking one.
static PANELS_FULL: LazyLock<String> = LazyLock::new(|| format!("All {MAX_PANELS} panels are in use"));

/// Why a drop without a position has nowhere to go: the panels are full, and the
/// one on screen is the result, which no file may replace.
static NO_PANEL_CHOSEN: LazyLock<String> =
    LazyLock::new(|| format!("{}. Select the tab of the one to replace, then drop again.", *PANELS_FULL));

/// Why Wrap is disabled in one column: delta wraps side by side only.
const ONE_COLUMN_NEVER_WRAPS: &str =
    "Wrap works side by side only. In one column, scroll sideways to read a long line.";

/// Takes to remember. These are snapshots of a buffer that may be megabytes, so
/// they are bounded twice; the Undo control goes quiet at the end of the history
/// rather than silently doing nothing.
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
/// `eframe::run_native` returns, and [`App`]'s `on_exit` as a fallback if
/// macOS ends the event loop without a window close.
pub fn mergetool_exit_status(resolved: Option<bool>) -> Option<i32> {
    // Git stages the file only on a zero exit, and only with `trustExitCode`.
    (resolved == Some(false)).then_some(1)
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

impl Launch {
    /// Read the preferences from `file`, which is also where the window will save them.
    pub fn load_settings(&mut self, file: Option<PathBuf>) -> Settings {
        let Loaded { settings, original, notices } = Settings::load(file.as_deref());
        self.notices = notices;
        self.settings_before_repairs = Some(original);
        self.settings_file = file;
        settings
    }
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

/// The last part of `path`, for a sentence about a file that is on screen.
fn short_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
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
/// differences than there are blocks.
fn joined_changes_note(changes: usize, blocks: usize) -> String {
    format!("{changes} differences in {blocks} block{}", if blocks == 1 { "" } else { "s" })
}

/// What a launch says about saved delta features the gitconfig no longer
/// defines. Named, because with several presets "a saved feature" does not say
/// which one went.
fn features_gone_notice(gone: &[&String]) -> Option<String> {
    let mut unique = Vec::new();
    for name in gone {
        if !unique.contains(name) {
            unique.push(*name);
        }
    }
    let names = unique.iter().map(|name| format!("“{name}”")).collect::<Vec<_>>().join(", ");
    match unique.len() {
        0 => None,
        1 => Some(format!(
            "The saved delta feature {names} is no longer defined by your gitconfig, so it was disabled."
        )),
        _ => Some(format!(
            "The saved delta features {names} are no longer defined by your gitconfig, so they were disabled."
        )),
    }
}

/// Files over the window that have not been dropped yet.
struct Drag {
    /// The panels they would go into.
    targets: Vec<usize>,
    /// The same in words, if the pointer has no say in it.
    caption: Option<String>,
}

/// Where the pointer is while files are dragged or dropped, if anything says so.
fn drag_position(ctx: &egui::Context) -> desktop::DragAt {
    match desktop::dragging_at() {
        desktop::DragAt::At(at) => desktop::DragAt::At((at.to_vec2() / ctx.zoom_factor()).to_pos2()),
        desktop::DragAt::Outside => desktop::DragAt::Outside,
        desktop::DragAt::Unknown => ctx
            .input(|i| i.pointer.latest_pos())
            .map_or(desktop::DragAt::Unknown, desktop::DragAt::At),
    }
}

/// What a drop says when it holds more files than there are panels for them.
/// `aimed` if it had a position, so that another one would help.
fn drop_too_large_notice(files: usize, slots: usize, aimed: bool) -> String {
    format!(
        "This drop has {files} files but only {slots} available panel slot{}. Nothing was loaded; drop fewer files{}.",
        if slots == 1 { "" } else { "s" },
        if aimed { " or start at an earlier panel" } else { "" },
    )
}

/// Where a drop would go, for a desktop on which the pointer cannot choose.
fn drop_caption(files: usize, targets: &[usize]) -> String {
    let letters: Vec<String> = targets.iter().map(|i| title(*i).to_string()).collect();
    match letters.as_slice() {
        [] => NO_PANEL_CHOSEN.clone(),
        _ if letters.len() < files => format!("There is room for {} of these {files} files", letters.len()),
        [first @ .., last] if !first.is_empty() => format!("Drop to open in panels {} and {last}", first.join(", ")),
        one => format!("Drop to open in panel {}", one.concat()),
    }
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

/// Panels are labelled by position, so the labels stay stable as a set rather
/// than travelling with a panel when one is removed.
fn title(i: usize) -> char {
    (b'A' + i as u8) as char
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
    MakeReference,
    Reload,
    Clear,
    Remove,
}

/// What the result band's header asked for, applied once its borrows are over.
#[derive(Default)]
struct BandActions {
    save: Option<SaveAction>,
    copy: bool,
    placement: Option<ResultPlacement>,
    seed: Option<Seed>,
    stop: bool,
    remove: bool,
    return_to_git: bool,
}

struct ResultIdentityView {
    name: Option<String>,
    state: String,
    state_is_success: bool,
    /// The state of a merge in whole sentences.
    explanation: Option<String>,
    /// What Git merged by itself.
    merged: Option<String>,
    /// What the path is, and the path.
    destination: Option<(&'static str, String)>,
    detail: Option<String>,
    flash: Option<(String, Duration)>,
}

/// Whether the diff is to have the keyboard, which it can only take once it is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusDiff {
    No,
    Requested,
    /// The control that had the keyboard has given it up. Whatever gets it now was
    /// chosen by the user, and keeps it.
    Waiting,
}

/// What a result starts with.
enum Seed {
    Empty,
    Panel(usize),
    /// What Git merges by itself.
    Merge,
}

enum DestructiveAction {
    LoadFiles(Vec<(usize, PathBuf)>),
    Reload(usize),
    Clear(usize),
    Remove(usize),
    Reseed(Seed),
}

/// Report a stashed failure if macOS exits without returning from
/// `eframe::run_native`.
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

    preferences: Preferences,
    /// What is currently installed in egui, so fonts are rebuilt on a change and
    /// not on every frame -- `set_fonts` compares the whole file byte by byte
    /// and then throws away the glyph atlas.
    installed: (FontSet, f32, f32),
    catalog: Vec<Family>,
    catalog_rx: Option<Receiver<Vec<Family>>>,
    catalog_started: bool,
    /// The list a font is being chosen from, while one is open.
    font_list: Option<FontList>,
    probe: Option<Probe>,
    /// The pass in which the font definitions were last replaced, until the
    /// pass after it has dropped what the old faces shaped and measured.
    fonts_replaced: Option<u64>,

    /// What `delta --list-languages` accepts, once something has asked.
    known_languages: Languages,
    show_settings: bool,
    drawer_focus: DrawerFocus,

    renders: RenderController,
    /// One slot, not a map keyed by panel: only `shown` is ever drawn, so every
    /// other entry was an unreachable galley kept alive -- and a stale entry
    /// also kept the find bar and *Copy diff* serving a comparison the cache no
    /// longer held, which is how *Copy diff* could put the previous pair's diff
    /// on the clipboard after a panel was removed.
    prepared: Option<PreparedDiff>,
    /// Matches belong to the prepared layout and current query, not to a frame.
    find_matches: Option<diff_view::Matches>,
    messages: Messages,

    /// When the frame being drawn began, in seconds on egui's clock.
    now: f64,
    columns: usize,
    /// Whether a frame has measured `columns` yet. Until then it is a default.
    measured: bool,
    /// When the width last changed and when text was last typed, on the same
    /// clock, for as long as a comparison waits for more of it.
    pending_resize: Option<f64>,
    pending_edit: Option<f64>,
    following: Following,
    hotkey: Option<Result<Hotkey, String>>,
    /// Global hotkey captures queued while a modal dialog was open, replayed as
    /// soon as the dialog closes so captured text is not silently discarded.
    pending_captures: Vec<crate::hotkey::Capture>,
    /// Held until the focused editor has applied the frame's ordinary typing and pastes.
    panel_pastes: keys::PanelPastes,
    /// What was last copied or cut out of a text made here. Pasted as a panel of its
    /// own, it can be the last copy of that work.
    copied_here: Option<TextStamp>,
    /// Rects of the panels, recorded during layout so a dropped file can be
    /// routed to whichever one it landed on.
    panel_rects: Vec<egui::Rect>,
    /// Rect of the floating Settings window when open on a narrow viewport, so
    /// file drops landing on the drawer do not fall through to panels behind it.
    settings_overlay_rect: Option<egui::Rect>,
    /// The pair that Compare was last pressed for. It is compared even while one
    /// of its panels is empty, see [`Self::compares`].
    asked: Option<SourcePair>,
    /// Bumped when rendering configuration or panel topology changes. Individual
    /// content changes use `Panel::revision`, so an unrelated panel does not
    /// invalidate the pair on screen.
    revision: u64,
    result: ResultState,
    /// The baseline the result displaced when it became one, so removing the
    /// result puts the comparison back the way it was read before.
    baseline_before_result: Option<usize>,
    /// Set when git launched the app to resolve a conflict, which changes two
    /// things: where a save goes, and what the process exit means.
    mergetool: Option<MergeSession>,
    mergetool_load_failed: bool,
    /// Where each hunk is drawn, as (top, height) relative to the start of the
    /// diff's content, so a take can put the viewport back where it was and
    /// Previous and Next difference know where to go. Arithmetic on the prepared
    /// layout, so it covers every hunk, drawn or not.
    hunk_boxes: Vec<(f32, f32)>,
    /// How tall a take control row came out when last drawn. Merge mode places
    /// every hunk by arithmetic, culled controls included, so it has to know
    /// before drawing any; until one has been drawn it is estimated.
    hunk_control_height: Option<f32>,
    navigation: Navigation,
    show_find: bool,
    find_query: String,
    focus_find: bool,
    dialog: Option<Dialog>,
    /// The answer to a held close request was to quit.
    closing: bool,
    /// `App::logic` already held this frame's close request, so `quit_guard`
    /// need not re-read Git's file or emit a second `CancelClose`.
    close_held_in_logic: bool,
    /// The window accepted a close, including one requested via macOS Quit.
    /// After teardown `eframe::run_native` will return to `main`.
    close_allowed: bool,
    /// Fallback status for a macOS exit without an accepted window close.
    /// Set only by `App::on_exit` so dropping an `App` in tests never exits.
    exit_on_drop: ExitOnDrop,
    reader_tree: reader_tree::ReaderTree,
    /// Non-pointer state changed since the last AccessKit update (background
    /// render, watch event, capture, message or dialog transition), so
    /// `ReaderTree` must publish an update even while the pointer is moving.
    accesskit_dirty: bool,
    focus_panel: Option<usize>,
    focus_diff: FocusDiff,
    /// One-shot requests that keep a keyboard-selected source card and
    /// candidate tab visible inside their independent horizontal scroll areas.
    reveal_panel: Option<usize>,
    reveal_pair: Option<usize>,
    /// The active modal, the control that had focus before it opened, and the
    /// modal's safe default control. egui traps focus to a modal layer, but it
    /// does not choose or restore a meaningful control for us.
    modal_focus: Option<(egui::Id, Option<egui::Id>, egui::Id)>,
    /// Focus below a modal is still disabled for the pass in which that modal
    /// disappears. Restore on the following pass, after the old modal layer has
    /// been retired, rather than requesting an id egui cannot yet register.
    pending_modal_focus_restore: Option<(egui::Id, u64)>,
    /// Focus the "Undo reset" button on the next pass after confirming a reset,
    /// so repeated resets in one session still move focus onto "Undo reset".
    focus_undo_reset: bool,
    /// The source panels show their editors although a result is being built in a window
    /// too short for that, because one of them is new or was cleared.
    open_sources: bool,
    /// How high the messages above the diff and the row for Find were when they were last
    /// drawn. The window's height is shared out before they are.
    above_diff: f32,
    /// A short confirmation next to the result's own controls -- "Copied",
    /// "Saved". Not a banner: these answer a button that was just pressed,
    /// and a dismissible strip across the diff is too much furniture for that.
    flash: Option<(String, Instant)>,
    /// Separate from `flash` so "Diff copied" never appears in the result band.
    diff_flash: Option<Instant>,
    /// Why the shortcut just pressed did nothing, for a moment and over the diff. A
    /// button without a use is disabled and says so when pointed at. A key cannot.
    key_note: Option<(String, f64)>,
    last_window_title: Option<String>,
    /// Where the preferences are kept, and this session's own view of them as
    /// of its last save -- or as loaded, before the first. Together they are
    /// how `save` tells a preference this window changed from one another
    /// window changed in the file meanwhile.
    settings_file: Option<PathBuf>,
    last_saved: Settings,
}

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
    pub fn new(delta: Delta, catalogs: Catalogs, settings: Settings, launch: Launch) -> Self {
        Self::with_catalogs(delta, settings, launch, catalogs.themes, catalogs.config)
    }

    #[cfg(test)]
    fn new_with_environment(
        delta: Delta,
        settings: Settings,
        launch: Launch,
        themes: Vec<(String, bool)>,
        gitconfig: DeltaConfig,
    ) -> Self {
        Self::with_catalogs(delta, settings, launch, Ok(themes), Ok(gitconfig))
    }

    fn with_catalogs(
        delta: Delta,
        settings: Settings,
        launch: Launch,
        themes: Result<Vec<(String, bool)>, DeltaError>,
        gitconfig: Result<DeltaConfig, DeltaError>,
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
        let mut panels = vec![Panel::empty(), Panel::empty()];
        let mut messages = Messages::default();
        let mut mergetool_load_failed = false;
        if let Some(text) = preload {
            if text.len() > MAX_PANEL_BYTES {
                messages.too_large();
            } else {
                panels[0].replace(text);
            }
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
        // `git difftool --dir-diff` hands over two folders. Each would be
        // reported alone as "is a folder", which says nothing about the pair or
        // about the flag that caused it, so the pair gets its own sentence.
        let two_folders = mergetool.is_none() && files.len() == 2 && files.iter().all(|f| f.is_dir());
        let mut first_file_failed = false;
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
                    messages.report(About::Note, Tone::Error, not_loaded_notice(&files[n..]), None);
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
                if n == 0 && slot == 0 {
                    first_file_failed = true;
                }
                if !two_folders {
                    messages.report(About::Open(panels[slot].id()), Tone::Error, e, None);
                }
            }
            panels[slot].version_of = mergetool.as_ref().map(|tool| tool.merged.clone());
            panels[slot].watch = watch && panels[slot].path.is_some();
        }
        if two_folders {
            let text = "Both arguments are folders. delgui compares one pair of files at a time; \
                        from Git, run git difftool without --dir-diff.";
            messages.report(About::Open(panels[0].id()), Tone::Error, text, None);
        }
        let mergetool = mergetool.map(|tool| {
            let versions = if mergetool_load_failed {
                Err(messages::MERGE_UNAVAILABLE.into())
            } else {
                Versions::compare(&delta, &panels, &render_options(&settings, true))
            };
            MergeSession::open(tool, versions)
        });
        let installed = (settings.font_set(DEFAULT_TAB_WIDTH), settings.ui_pt, settings.mono_pt);
        if paste_skipped {
            let text = "The clipboard held no text, so --paste was skipped.";
            messages.report(About::Paste, Tone::Warning, text, None);
        }
        let mut startup_notices = load_notices;
        if let Some(Err(message)) = &hotkey {
            startup_notices.push(message.clone());
        }
        let show_settings = settings.settings_open;
        let preferences = Preferences::load(settings, themes, gitconfig, &mut startup_notices);
        for notice in startup_notices {
            messages.report(About::Note, Tone::Warning, notice, None);
        }

        // Enumerating installed fonts takes a few hundred milliseconds warm and
        // considerably longer cold. Start it on the first frame the Settings
        // drawer is open (where `egui::Context` can wake the UI on completion):
        // a quick `git difftool` session or a headless test that never opens
        // Settings pays nothing.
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
            preferences,
            installed,
            catalog: Vec::new(),
            catalog_rx: None,
            catalog_started: false,
            font_list: None,
            probe: None,
            fonts_replaced: None,
            known_languages: Languages::Idle,
            show_settings,
            drawer_focus: DrawerFocus::default(),
            renders: RenderController::new(),
            prepared: None,
            find_matches: None,
            messages,
            now: 0.0,
            columns: 120,
            measured: false,
            pending_resize: None,
            pending_edit: None,
            following: Following::new(),
            hotkey,
            pending_captures: Vec::new(),
            panel_pastes: keys::PanelPastes::default(),
            copied_here: None,
            panel_rects: Vec::new(),
            settings_overlay_rect: None,
            asked: None,
            revision: 0,
            result: ResultState::default(),
            baseline_before_result: None,
            hunk_boxes: Vec::new(),
            hunk_control_height: None,
            navigation: Navigation::default(),
            show_find: false,
            find_query: String::new(),
            focus_find: false,
            dialog: None,
            closing: false,
            close_held_in_logic: false,
            close_allowed: false,
            exit_on_drop: ExitOnDrop::default(),
            reader_tree: reader_tree::ReaderTree::default(),
            accesskit_dirty: true,
            focus_panel,
            focus_diff: FocusDiff::No,
            reveal_panel: None,
            reveal_pair: None,
            modal_focus: None,
            pending_modal_focus_restore: None,
            focus_undo_reset: false,
            open_sources: false,
            above_diff: 0.0,
            flash: None,
            diff_flash: None,
            key_note: None,
            last_window_title: None,
            settings_file,
            last_saved,
            mergetool,
            mergetool_load_failed,
        };
        if app.mergetool.is_some() {
            app.start_merge();
        } else if combine && !first_file_failed {
            // The first panel is the one `--combine a.rs b.rs` names first, and
            // the likeliest starting point.
            app.start_result(Some(0));
        }
        app
    }

    /// The preferences as this window would save them now.
    fn persisted(&self) -> Settings {
        self.preferences.persisted(self.show_settings)
    }

    // ---- comparison ------------------------------------------------------

    /// Resolve the syntax to hand delta, in order of how much we trust it.
    ///
    /// delta infers from the right-hand path only, so the shown panel is
    /// consulted first: whatever it says is what delta would conclude alone.
    fn resolve_language(&self) -> Option<String> {
        let known = self.known_languages.known();
        self.panels
            .get(self.shown)
            .and_then(|panel| panel.language_hint(known))
            .or_else(|| self.panels[self.reference].language_hint(known))
    }

    /// Ask delta which names it knows, or take its answer.
    ///
    /// The answer to a file opened at launch usually comes after the first
    /// render. A small pair is then rendered again by itself, because its options
    /// have changed. A large one waits for Compare, and if it was up to date
    /// until now the user has chosen that already, so ask for it here.
    fn look_up_languages(&mut self, ctx: &egui::Context) {
        if matches!(self.known_languages, Languages::Ready(_) | Languages::Failed) {
            return;
        }
        let before = self.current_key();
        let up_to_date = self.renders.current(&before).is_some() || self.renders.in_flight() == Some(&before);
        self.known_languages.request(&self.delta, ctx);
        if up_to_date && self.current_key() != before {
            self.renders.requested = true;
        }
    }

    /// Whether the diff on screen is "my result against a candidate".
    ///
    /// A result survives leaving take mode. Offer takes only while building
    /// that result and comparing against it as the baseline.
    fn merging(&self) -> bool {
        self.result.building && self.panels.get(self.reference).is_some_and(|p| p.result)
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
        render_context(self.preferences.settings.context, self.merging())
    }

    fn effective_options(&self) -> Options {
        let mut options = Options {
            width: self.columns as u16,
            default_language: self.resolve_language(),
            features: self.preferences.features.clone(),
            appearance: self.preferences.appearance,
            ..render_options(&self.preferences.settings, self.merging())
        };
        self.preferences.inherit(&mut options);
        options
    }

    fn current_key(&self) -> RenderKey {
        RenderKey {
            revision: self.revision,
            reference: self.reference,
            shown: self.shown,
            baseline: self.panels[self.reference].version(),
            candidate: self.panels[self.shown].version(),
            original: self.original_id(),
            context: self.effective_context(),
            args: self.effective_options().fingerprint(),
        }
    }

    /// What Git handed over for a merge, unless it could not be compared.
    fn versions(&self) -> Option<&Arc<Versions>> {
        self.mergetool.as_ref()?.versions.as_ref().ok()
    }

    /// The text that tells what a take does, if there is one: Git's ancestor in
    /// a merge, and otherwise the version of a panel the result was started
    /// from, for as long as a panel still holds it.
    fn original_id(&self) -> Option<OriginalId> {
        if !self.merging() {
            None
        } else if self.versions().is_some() {
            Some(OriginalId::Ancestor)
        } else {
            let (id, revision) = self.panels[self.original_panel()?].version();
            Some(OriginalId::Panel(id, revision))
        }
    }

    /// The panel that the result was started from, unless it has changed since.
    fn original_panel(&self) -> Option<usize> {
        let Start::Panel(id, revision) = self.result.start else { return None };
        self.panels.iter().position(|panel| panel.version() == (id, revision))
    }

    fn original(&self) -> Option<Original> {
        match self.original_id()? {
            OriginalId::Ancestor => self.versions().cloned().map(Original::Ancestor),
            OriginalId::Panel(id, revision) => {
                let panel = self.panels.iter().find(|panel| panel.version() == (id, revision))?;
                Some(Original::Panel(panel.text.clone()))
            }
        }
    }

    /// Record that panel contents changed, invalidating cached diffs.
    fn touch(&mut self) {
        self.revision += 1;
    }

    fn touch_panel(&mut self, i: usize) {
        if let Some(panel) = self.panels.get_mut(i) {
            panel.changed();
            if panel.result {
                self.result.changed(panel);
            } else {
                self.result.recognise(panel);
            }
        }
        self.renders.retain_documents(&self.panels);
        self.sync_navigation();
    }

    /// Same, for a change that arrived one keystroke at a time.
    fn touch_edit(&mut self, i: usize) {
        self.touch_panel(i);
        self.messages.settle(&About::Paste);
        self.pending_edit = Some(self.now);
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
        if !self.compares() {
            self.renders.requested = false;
            return;
        }
        let key = self.current_key();
        // A side that is not text has no snapshot at all, only an empty buffer
        // standing in. A file that can no longer be read has the last one that
        // was read: its diff still follows the view, and `is_fresh` keeps it
        // marked as out of date.
        let (reference, shown) = self.pair();
        if self.pair_not_text().is_some() {
            self.renders.requested = false;
            return;
        }
        if !self.renders.can_start(&key, ctx) {
            return;
        }
        for i in [reference, shown] {
            if self.panels[i].text.len() > MAX_PANEL_BYTES {
                let reason = format!(
                    "Panel {} holds {:.1} MB. delgui stops at {} MB because delta can take \
                     seconds per megabyte when much of it differs, and produces seven times \
                     its input in styled output.",
                    title(i),
                    self.panels[i].text.len() as f64 / 1e6,
                    MAX_PANEL_BYTES / 1_000_000
                );
                self.renders.fail(key, reason);
                return;
            }
        }
        let purpose = if self.merging() { Purpose::Taking(self.original()) } else { Purpose::Reading };
        self.renders.start(ctx, key, &self.panels, self.delta.clone(), self.effective_options(), purpose);
    }

    /// Render now, whatever the cache thinks.
    ///
    /// Also re-reads the active pair: a file can change on disk without anything
    /// in the app noticing, but an unrelated broken panel must not block A vs B.
    fn compare_now(&mut self, ctx: &egui::Context) {
        self.messages.reopen();
        if self.mergetool_load_failed {
            return;
        }
        let (reference, shown) = self.pair();
        for i in [reference, shown] {
            if !self.panels[i].edited && self.panels[i].path.is_some()
                && self.panels[i].reload() != Reload::Failed
            {
                self.touch_panel(i);
            }
        }
        // Nothing to read again and nothing changed, as with two pasted texts.
        // The button was pressed all the same, and must not look dead.
        if self.renders.current(&self.current_key()).is_some() {
            self.touch();
        }
        // Automatic scheduling suppresses a key that has already failed so a
        // transient delta error cannot spin. Compare is the explicit retry
        // path, so it must be allowed to try that same key exactly once.
        self.renders.forget_failure();
        self.asked = Some(SourcePair::of(self.panels[reference].id(), self.panels[shown].id()));
        self.pending_edit = None;
        self.renders.requested = true;
        self.schedule(ctx);
    }

    fn poll(&mut self) {
        let before_failure = self.renders.failure(&self.current_key()).map(str::to_owned);
        let polled = self.renders.poll(&self.current_key(), self.is_small());
        let after_failure = self.renders.failure(&self.current_key());
        if polled.is_some() || before_failure.as_deref() != after_failure {
            self.accesskit_dirty = true;
        }
        let Some(panel) = polled else { return };
        if panel == self.shown {
            self.navigation.restore_offset = self.navigation.pending_offset.take();
        }
        if self.is_fresh() {
            self.messages.settle(&About::Take);
            let lacks = self.shown_diff().and_then(|cached| cached.effects.as_ref()?.lacks);
            let result = self.result_panel().map(|i| self.panels[i].version());
            if self.merging() && let Some(session) = &mut self.mergetool {
                session.lacks = result.zip(lacks);
            }
        }
    }

    fn shown_diff(&self) -> Option<&Cached> {
        let (reference, shown) = self.pair();
        self.renders.cache.get(&shown).filter(|cached| {
            // What a panel held before it was emptied is no diff of the pair.
            self.compares()
                && cached.key.reference == reference
                && cached.key.shown == shown
                && cached.key.baseline.0 == self.panels[reference].id()
                && cached.key.candidate.0 == self.panels[shown].id()
        })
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
        // Git writes hunks for whatever the texts contain, because it is always given `--text`.
        let patch = String::from_utf8_lossy(&cached.patch);
        let (_, hunks) = patch.split_once("\n@@ ")?;
        text.push_str("@@ ");
        text.push_str(hunks);
        Some(text)
    }

    /// Whether what is on screen was rendered from what is in the panels now.
    fn is_fresh(&self) -> bool {
        let (reference, shown) = self.pair();
        if self.panels[reference].disk_stale.is_some() || self.panels[shown].disk_stale.is_some()
            || self.pair_not_text().is_some()
        {
            return false;
        }
        let key = self.current_key();
        self.renders.current(&key).is_some()
    }

    /// The file behind a side of the pair on screen that is not text, if either
    /// is. While this holds there is nothing to render and nothing to claim.
    fn pair_not_text(&self) -> Option<&str> {
        let (reference, shown) = self.pair();
        [reference, shown].into_iter().find_map(|i| self.panels[i].not_text.as_deref())
    }

    /// Whether there is a pair to compare: both panels hold something, however it
    /// got there. A file with nothing in it counts, and so does an empty result. An
    /// empty panel is still waiting for its text, unless Compare was pressed.
    fn compares(&self) -> bool {
        let (a, b) = self.pair();
        let (a, b) = (&self.panels[a], &self.panels[b]);
        // Without all of its files, two of Git's are not the conflict. A file opened
        // by hand can still be compared.
        if self.mergetool_load_failed && a.version_of.is_some() && b.version_of.is_some() {
            return false;
        }
        (!a.is_empty() && !b.is_empty()) || self.asked == Some(SourcePair::of(a.id(), b.id()))
    }

    /// Whether the pair on screen is compared again without being asked.
    fn auto_renders(&self) -> bool {
        let (a, b) = self.pair();
        self.is_small() || self.renders.was_quick(self.panels[a].id(), self.panels[b].id())
    }

    fn is_small(&self) -> bool {
        self.pair_bytes() <= AUTO_RENDER_BYTES
    }

    fn pair_bytes(&self) -> usize {
        let (a, b) = self.pair();
        self.panels[a].text.len() + self.panels[b].text.len()
    }

    fn reports_no_differences(&self) -> bool {
        self.is_fresh()
            && self
                .shown_diff()
                .is_some_and(|cached| cached.patch.is_empty())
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
        self.sync_navigation();
    }

    fn sync_navigation(&mut self) {
        if self.navigation.select(&self.panels, self.reference, self.shown) {
            self.hunk_boxes.clear();
            self.find_matches = None;
            self.prepared = None;
        }
    }

    // ---- panel management ------------------------------------------------

    /// Whether a panel holds a text that has no file with the same contents. Clear,
    /// Remove and Replace ask about any of it, because one click loses the text and
    /// the window goes on.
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

    /// Whether discarding panel `i` (Clear, Remove, Replace or Reseed) would
    /// lose text without a matching copy on disk or undo a finished Git merge
    /// save. Stricter than closing the window, where unedited files close
    /// without asking.
    fn panel_would_lose_content(&self, i: usize) -> bool {
        if self.panel_has_unsaved_content(i) {
            return true;
        }
        self.panels.get(i).is_some_and(|panel| {
            if panel.result {
                self.mergetool
                    .as_ref()
                    .is_some_and(|session| session.is_saved(Some(panel)))
            } else if let Some(path) = panel.path.as_deref() {
                panel.loaded.is_some() && saved_file_stamp(path) != panel.loaded
            } else {
                false
            }
        })
    }

    /// The panels that closing the window asks about: those with work made in it. A
    /// text that was only pasted or opened closes with the window. In a merge for
    /// Git, any unsaved text counts.
    fn unsaved_panels(&self) -> Vec<usize> {
        (0..self.panels.len())
            .filter(|&i| {
                let panel = &self.panels[i];
                if self.mergetool.is_some() {
                    self.panel_has_unsaved_content(i)
                } else if panel.result {
                    self.result.only_here(panel)
                } else {
                    panel.made_here()
                }
            })
            .collect()
    }

    /// Whether panel `i` holds work that was done in this window and that no file has.
    fn made_here(&self, i: usize) -> bool {
        let panel = &self.panels[i];
        if panel.result { self.result.made_here(panel) } else { panel.made_here() }
    }

    /// Whether a paste of `text` moves work done here instead of bringing something that
    /// exists elsewhere.
    fn is_from_here(&self, text: &str) -> bool {
        self.copied_here.is_some_and(|copied| copied == TextStamp::of_copy(text))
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
            self.result.reset_history();
        }
        self.renders.cache.remove(&i);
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
            self.result = ResultState::default();
            self.baseline_before_result = None;
        }
        // Cached diffs are keyed by index, which the removal has shifted.
        self.renders.cache.clear();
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
        self.renders.cache.clear();
        self.touch();
        self.normalize();
    }

    /// Mark the lines that a difference leads from and to, and have both editors go
    /// there. The diff of a result has nothing around its differences.
    fn mark_places(&mut self, in_result: Range<usize>, in_version: Range<usize>) {
        if self.merging() {
            let (reference, shown) = self.pair();
            let place = |i: usize, lines| Place { version: self.panels[i].version(), lines, found: None, reveal: true };
            self.navigation.places = vec![place(reference, in_result), place(shown, in_version)];
        }
    }

    /// Make this the current difference and show it, in the diff and in both texts.
    fn go_to_difference(&mut self, n: usize) {
        let Some((hunk, _)) = self.shown_diff().and_then(|cached| cached.hunks.get(n)) else { return };
        let Hunk { old, new, .. } = hunk.clone();
        self.navigation.hunk_cursor = n;
        self.navigation.reveal_hunk = true;
        // The lines of an outdated comparison may be other ones by now.
        if self.is_fresh() {
            self.mark_places(old, new);
        }
    }

    /// The first difference from `n` on, and then from the top, that brings in a change
    /// of the version on screen and costs the result nothing. Where nobody knows what a
    /// take does, that is `n`.
    fn next_change(&self, n: usize) -> Option<usize> {
        let cached = self.shown_diff()?;
        let Some(effects) = &cached.effects else { return Some(n) };
        let count = effects.takes.len();
        (0..count).map(|i| (n + i) % count).find(|&i| effects.takes[i].effect == Effect::OwnChange)
    }

    fn show_candidate(&mut self, i: usize) {
        // What the two sides of a merge made of the same lines is read one after the other.
        let here = self.shown_diff().filter(|_| i != self.shown && self.mergetool.is_some() && self.is_fresh())
            .and_then(|cached| Some(cached.hunks.get(self.navigation.hunk_cursor)?.0.old.clone()));
        self.shown = i;
        self.sync_navigation();
        if let Some(lines) = here {
            self.navigation.wanted = Some(Wanted { lines, or_near: false });
        }
        self.reveal_panel = (!self.panels[i].result).then_some(i);
        self.reveal_pair = Some(i);
    }

    /// The panel with a side of Git's merge, wherever it stands by now.
    fn side_panel(&self, branch: Branch) -> Option<usize> {
        let source = self.versions()?.source(branch);
        self.panels.iter().position(|panel| panel.id().source() == source)
    }

    /// Go to a place in the result of a merge, with a side that differs there:
    /// the one whose change it is, or either of them in a conflict.
    fn show_place(&mut self, at: Range<usize>, change: Option<Branch>) {
        if !self.merging()
            && let Some(result) = self.result_panel()
        {
            self.result.building = true;
            self.make_result_baseline(result);
        }
        let sides = [Branch::Ours, Branch::Theirs]
            .into_iter()
            .filter(|branch| change.is_none_or(|own| own == *branch));
        let sides: Vec<usize> = sides
            .filter_map(|branch| self.side_panel(branch))
            .filter(|&side| side != self.reference)
            .collect();
        if let Some(&side) = sides.first() && !sides.contains(&self.shown) {
            self.show_candidate(side);
        }
        self.navigation.wanted = Some(Wanted { lines: at, or_near: true });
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
        let Some(text) = self.text_to_paste(text) else { return };
        let slot = match self.panels.iter().position(Panel::is_empty) {
            Some(i) => i,
            None if self.panels.len() < MAX_PANELS => {
                self.panels.push(Panel::empty());
                self.panels.len() - 1
            }
            // Never destroy: the hotkey fires from other applications, where
            // overwriting a panel would happen out of sight.
            None => {
                let text = format!(
                    "All {MAX_PANELS} panels are full. Clear one from its ⋯ menu, or remove a panel."
                );
                self.messages.report(About::RoomForText, Tone::Warning, text, None);
                return;
            }
        };
        self.fill_panel(slot, text);
    }

    /// What a panel can hold of the clipboard's text, or a message why it cannot.
    fn text_to_paste(&mut self, text: Option<String>) -> Option<String> {
        if text.is_none() {
            let text = if desktop::takes_drops() {
                "The clipboard holds no text. To open a file, drop it onto a panel or choose \
                 Open… in the panel's ⋯ menu."
            } else {
                "The clipboard holds no text. To open a file, choose Open… in a panel's ⋯ menu."
            };
            self.messages.report(About::Paste, Tone::Warning, text, None);
        }
        let text = text?;
        if text.len() > MAX_PANEL_BYTES {
            self.messages.too_large();
            return None;
        }
        Some(text)
    }

    fn fill_panel(&mut self, slot: usize, text: String) {
        let text = self.with_line_ends_for(slot, text);
        let from_here = self.is_from_here(&text);
        self.panels[slot].replace(text);
        if from_here {
            self.panels[slot].came_from_here();
        }
        self.touch_panel(slot);
        self.messages.settle(&About::Paste);
        if slot != self.reference {
            self.show_candidate(slot);
        }
        self.focused = slot;
        self.focus_panel = Some(slot);
    }

    /// A text from the clipboard, with the line ends of the one it will stand beside.
    ///
    /// egui-winit pastes `\n` where the clipboard has `\r\n`, and every other way here keeps
    /// it. Two copies of one text that came in different ways would differ in every line.
    fn with_line_ends_for(&self, slot: usize, text: String) -> String {
        let beside = &self.panels[if slot == self.reference { self.shown } else { self.reference }].text;
        if beside.is_empty() {
            text
        } else if !beside.contains("\r\n") {
            text.replace("\r\n", "\n")
        } else if text.contains("\r\n") {
            text
        } else {
            // The clipboard can hold something else by now.
            desktop::clipboard_text().filter(|whole| whole.replace("\r\n", "\n") == text).unwrap_or(text)
        }
    }

    // ---- building a result -----------------------------------------------

    /// Start, or re-seed, the result panel.
    ///
    /// It becomes the baseline, which is what puts the take controls on screen:
    /// every diff then reads "my result against a candidate". The shown tab moves
    /// to one that actually differs -- decided by comparing the text, since
    /// nothing has been rendered against it yet.
    fn start_result(&mut self, seed: Option<usize>) {
        let beginning = seed.map_or_else(Beginning::default, |i| {
            let panel = &self.panels[i];
            let (id, revision) = panel.version();
            Beginning {
                text: panel.text.clone(), language: panel.language.clone(),
                start: Start::Panel(id, revision), made_here: panel.made_here(),
            }
        });
        self.start_result_with(beginning);
    }

    /// Start with what Git merges by itself, which leaves the conflicts to decide.
    ///
    /// Without the versions nothing is merged on a guess: the result starts as the
    /// ancestor, and every change of either side is there to take.
    fn start_merge(&mut self) {
        let Some(versions) = self.versions().cloned() else { return self.start_result(Some(0)) };
        self.start_result_with(Beginning { text: versions.seed().to_owned(), start: Start::Merge, ..Beginning::default() });
        // Between what Git started with and the same text nothing has changed yet.
        let left = versions.changes().outstanding(&[], &[]);
        // The first difference would rather be a change that Git merged from the other side.
        if let Some(conflict) = left.conflicts.first() {
            self.show_place(conflict.clone(), None);
        }
        let result = self.result_panel().map(|i| self.panels[i].version());
        if let Some(session) = &mut self.mergetool {
            session.lacks = result.map(|version| (version, left.into()));
        }
    }

    fn start_result_with(&mut self, beginning: Beginning) {
        if self.mergetool_load_failed {
            return;
        }
        let (slot, created) = match self.result_panel() {
            Some(existing) => (existing, false),
            None if self.panels.len() < MAX_PANELS => {
                self.panels.push(Panel::empty());
                (self.panels.len() - 1, true)
            }
            None => {
                let text = format!("All {MAX_PANELS} panels are in use. Remove one from its ⋯ menu first.");
                self.messages.report(About::RoomForResult, Tone::Warning, text, None);
                return;
            }
        };
        self.result.start(&mut self.panels[slot], beginning);
        if let Some(session) = &mut self.mergetool {
            session.lacks = None;
        }
        self.touch_panel(slot);
        self.make_result_baseline(slot);
        // Git's ancestor comes last. It differs wherever Git merged something,
        // and has nothing to take.
        let is_ancestor = |i: usize| self.versions().is_some_and(|versions| versions.is_ancestor(&self.panels[i]));
        if let Some(i) = (0..self.panels.len())
            .filter(|&i| i != slot && self.panels[i].text != self.panels[slot].text)
            .min_by_key(|&i| is_ancestor(i))
        {
            self.shown = i;
        }
        self.sync_navigation();
        self.focused = slot;
        if created {
            // Not in the result: there is much to read in it before anything is typed, and
            // a stray key would be in it, and take the history of takes with it.
            self.focus_panel = None;
            self.focus_diff = FocusDiff::Requested;
        }
        self.renders.requested = true;
    }

    /// Leave merge mode, keeping the text.
    ///
    /// Not "remove the panel": `remove_panel` refuses below two panels, so with a
    /// result and one candidate the advertised way out would be greyed out
    /// exactly when it is wanted.
    fn stop_building(&mut self) {
        if self.result_panel().is_some() {
            self.result.building = false;
            self.renders.cache.clear();
            self.touch();
        }
    }

    fn resume_result(&mut self, i: usize) {
        if self.panels.get(i).is_some_and(|p| p.result) {
            self.result.building = true;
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
        // Every caller, including a click delivered after a panel changed,
        // must prove the ranges still describe the two documents we splice.
        if !self.merging() || !self.is_fresh() {
            self.refuse_take(NotTaken::Outdated);
            return;
        }
        let (reference, shown) = self.pair();
        let Some(hunk) = self
            .renders.cache
            .get(&shown)
            .and_then(|c| c.hunks.get(index))
            .map(|(h, _)| h.clone())
        else {
            return;
        };
        let text = match self.result.take(&self.panels[reference], &self.panels[shown], &hunk) {
            Ok(text) => text,
            Err(reason) => {
                self.refuse_take(reason);
                return;
            }
        };
        self.navigation.took(index, &self.hunk_boxes);
        self.navigation.moving_on = true;
        self.write_result(reference, text, ctx);
        self.mark_places(hunk.old.start..hunk.old.start + hunk.new.len(), hunk.new);
        self.flash = Some((format!("Took {}'s version", title(shown)), Instant::now()));
        self.renders.requested = true;
        self.schedule(ctx);
    }

    /// Take, in one step, every change of the version on screen that replaces nothing
    /// in the result and decides no conflict.
    fn take_undisputed(&mut self, ctx: &egui::Context) {
        if !self.merging() || !self.is_fresh() {
            self.refuse_take(NotTaken::Outdated);
            return;
        }
        let (reference, shown) = self.pair();
        let Some(effects) = self.renders.cache.get(&shown).and_then(|cached| cached.effects.as_ref()) else { return };
        let taken = effects.undisputed.len();
        match self.result.take_all(&self.panels[reference], &self.panels[shown], &effects.undisputed) {
            Ok(text) => {
                // What is left begins at the top.
                self.navigation.hunk_cursor = 0;
                self.navigation.pending_offset = Some(0.0);
                self.write_result(reference, text, ctx);
                self.flash = Some((
                    format!(
                        "Took {taken} change{} from {}",
                        if taken == 1 { "" } else { "s" },
                        title(shown),
                    ),
                    Instant::now(),
                ));
                self.renders.requested = true;
                self.schedule(ctx);
            }
            Err(reason) => self.refuse_take(reason),
        }
    }

    fn refuse_take(&mut self, reason: NotTaken) {
        let (text, remedy) = match reason {
            NotTaken::Outdated => {
                let text = "The comparison changed. Compare again before taking a difference.";
                (text.into(), Some(Remedy::CompareAgain))
            }
            NotTaken::TooLarge => (panel_limit_notice(), None),
        };
        self.messages.report(About::Take, Tone::Warning, text, remedy);
    }

    /// Replace the result's text from outside its own text field.
    fn write_result(&mut self, i: usize, text: String, ctx: &egui::Context) {
        self.result.replace_text(&mut self.panels[i], text);
        forget_text_undo(ctx, self.panels[i].editor_id());
        self.touch_panel(i);
        self.pending_edit = None;
    }

    /// Someone typed, pasted or deleted in an input panel.
    fn panel_edited(&mut self, i: usize, ctx: &egui::Context) {
        self.panels[i].edited_by_hand();
        let text = &self.panels[i].text;
        let is_all = |event: &egui::Event| matches!(event, egui::Event::Paste(pasted) if pasted == text);
        if ctx.input(|input| input.events.iter().any(is_all)) && !self.is_from_here(text) {
            self.panels[i].came_by_paste();
        }
        self.touch_edit(i);
    }

    fn result_edited(&mut self, i: usize) {
        self.result.typed(&mut self.panels[i]);
        self.touch_edit(i);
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
            Some(&PANELS_FULL)
        } else {
            None
        }
    }

    fn undo_take(&mut self, ctx: &egui::Context) {
        let Some(i) = self.result_panel() else { return };
        let replacement = self.result.undo(&self.panels[i]);
        self.apply_history(i, replacement, ctx);
    }

    fn redo_take(&mut self, ctx: &egui::Context) {
        let Some(i) = self.result_panel() else { return };
        let replacement = self.result.redo(&self.panels[i]);
        self.apply_history(i, replacement, ctx);
    }

    fn apply_history(&mut self, i: usize, replacement: Result<Option<String>, &'static str>, ctx: &egui::Context) {
        match replacement {
            Ok(Some(text)) => {
                self.write_result(i, text, ctx);
                self.renders.requested = true;
                self.schedule(ctx);
            }
            Ok(None) => {}
            Err(reason) => self.messages.report(About::Take, Tone::Warning, reason, None),
        }
    }

    /// Write `text` to the system clipboard and withdraw the result's "copied"
    /// credit when delgui itself replaces the clipboard with different text.
    fn copy_to_clipboard(&mut self, ctx: &egui::Context, text: String) -> Result<(), String> {
        let stamp = TextStamp::of(&text);
        desktop::copy_text(ctx, text)?;
        self.result.clipboard_replaced(Some(stamp));
        Ok(())
    }

    fn copy_result(&mut self, ctx: &egui::Context) {
        let Some(i) = self.result_panel() else { return };
        let text = self.panels[i].text.clone();
        match desktop::copy_text(ctx, text) {
            Ok(()) => {
                if self.made_here(i) {
                    self.copied_here = Some(TextStamp::of_copy(&self.panels[i].text));
                }
                self.result.copied(&self.panels[i]);
                self.flash = Some(("Copied".into(), Instant::now()));
            }
            Err(error) => {
                self.messages.report(
                    About::Paste,
                    Tone::Error,
                    format!("Could not copy the result to the clipboard: {error}"),
                    None,
                );
            }
        }
    }

    /// The destination a plain Save should use without opening a dialog.
    fn result_save_target(&self, i: usize) -> Option<PathBuf> {
        self.mergetool
            .as_ref()
            .map(|tool| tool.merged.clone())
            .or_else(|| self.panels[i].saved_to.clone())
    }

    /// Choose a destination, then guard it before writing the result.
    ///
    /// A refusal is among the messages when this returns. A question that waits
    /// for the save is in front of them, so it is also told the reason.
    fn save_result(&mut self, action: SaveAction) -> SaveOutcome {
        if self.mergetool_load_failed {
            return self.refuse_merge_save();
        }
        let Some(i) = self.result_panel() else {
            let text = "There is no result to save yet. Combine… above the diff starts one from any panel.";
            self.messages.report(About::NoResult, Tone::Warning, text, None);
            return SaveOutcome::Refused(text.into());
        };
        // Git named the destination when it launched us, so the first ⌘S has
        // somewhere to go without asking. Save as… still asks, which is the way
        // out if the answer belongs somewhere else after all.
        let known = self.result_save_target(i);
        let path = match known {
            Some(p) if action == SaveAction::Save => p,
            _ => {
                let (name, folder) = self.save_dialog_start(i);
                let Some(path) = desktop::choose_destination(name, folder) else { return SaveOutcome::Cancelled };
                path
            }
        };
        self.save_result_to(i, path, action)
    }

    /// Write to a destination selected by `save_result`.
    ///
    /// In mergetool mode a different explicit destination is an export. Git's
    /// `MERGED` file remains the canonical Save target and the result stays
    /// dirty relative to it.
    fn save_result_to(
        &mut self,
        i: usize,
        path: PathBuf,
        action: SaveAction,
    ) -> SaveOutcome {
        // Compared once more here: the save writes what the panel holds now, and
        // that can be newer than the comparison on screen.
        if let Some(session) = self.mergetool.as_ref().filter(|session| same_entry(&path, &session.merged))
            && let Some(unfinished) = session.unfinished(&self.delta, &self.panels[i].text, &self.effective_options())
        {
            self.ask_about_unfinished(path, action, unfinished);
            return SaveOutcome::NeedsConfirmation;
        }
        self.write_result_to(i, path, action)
    }

    fn refuse_merge_save(&mut self) -> SaveOutcome {
        let text = "A file from Git could not be read, so nothing was saved. Close the window and start \
                    git mergetool again.";
        self.messages.report(About::NoResult, Tone::Error, text, Some(Remedy::CloseWindow));
        SaveOutcome::Refused(text.into())
    }

    fn refuse_save(&mut self, about: About, reason: String) -> SaveOutcome {
        self.messages.report(about, Tone::Error, reason.clone(), Some(Remedy::SaveElsewhere));
        SaveOutcome::Refused(reason)
    }

    fn write_result_to(&mut self, i: usize, path: PathBuf, action: SaveAction) -> SaveOutcome {
        if self.mergetool_load_failed {
            return self.refuse_merge_save();
        }
        // A copy beside Git's file saves nothing for Git, so the two succeed and
        // fail apart from each other.
        let export_only = self.mergetool.as_ref().is_some_and(|tool| !same_entry(&path, &tool.merged));
        let document = self.panels[i].id();
        let about = if export_only { About::Export(document) } else { About::Save(document) };
        // The path stays the one that was chosen, for the next save and for
        // everything the window says about it. Only the bytes go to this file.
        let file = match save_destination(&path, self.mergetool.as_ref().map(|tool| tool.merged.as_path())) {
            Ok(file) => file,
            Err(e) => return self.refuse_save(about, format!("Could not write {}: {e}.", path.display())),
        };
        // When Git's MERGED target is itself a symlink, exporting directly to
        // its target file (or an intermediate symlink in its chain) would
        // mutate what Git reads through MERGED. Hard links to a regular MERGED
        // remain safe because atomic_write replaces only the link's own entry.
        if export_only
            && let Some(tool) = &self.mergetool
            && files::symlink_chain_contains(&tool.merged, &file)
        {
            return self.refuse_save(about, format!(
                "{} is the file Git’s merge target {} points to. Exporting over it would \
                 change Git’s file — choose another name.",
                path.display(),
                tool.merged.display(),
            ));
        }
        // Saving over an input would leave that panel showing text the file no
        // longer holds, and take the difference it was there to show with it.
        if let Some(j) = self.panels.iter().position(|p| {
            p.input_path()
                .is_some_and(|input| [&path, &file].iter().any(|to| paths_refer_to_same_file(input, to)))
        }) {
            return self.refuse_save(about, format!(
                "{} is open in panel {}. Saving over it would replace what you are comparing \
                 against — choose another name.",
                path.display(),
                title(j)
            ));
        }
        if action == SaveAction::Save && let Some(refusal) = self.plain_save_refusal(i, &path) {
            return self.refuse_save(about, refusal);
        }

        match atomic_write(&file, self.panels[i].text.as_bytes()) {
            Ok(()) => {
                if export_only {
                    self.flash = Some((
                        format!("Exported a copy to {}", path.display()),
                        Instant::now(),
                    ));
                } else {
                    // The state in the result's header says that it is saved, and where.
                    let snapshot = self.panels[i].record_save(path);
                    if let Some(session) = &mut self.mergetool {
                        session.record_save(snapshot);
                    }
                }
                // Saving and closing can happen in one frame. Publish here so
                // Git sees the write even when there is no next frame.
                self.publish_resolution();
                self.messages.settle(&about);
                SaveOutcome::Saved
            }
            // Reported for the same reason a failed read is: a save that
            // silently did not happen is worse than no save button at all.
            Err(e) => {
                let link = if file == path { String::new() } else { format!(", a link to {}", file.display()) };
                self.refuse_save(about, format!("Could not write {}{link}: {e}", path.display()))
            }
        }
    }

    /// Why a plain Save must not replace `path`: it holds something this window
    /// did not put there. `None` means the save may go ahead.
    ///
    /// Asked by the save itself, and by the quit prompt before it offers to
    /// save -- which is why it is a question rather than a step of the write.
    fn plain_save_refusal(&self, i: usize, path: &Path) -> Option<String> {
        if let Some(session) = &self.mergetool {
            return session.overwrite_refusal();
        }
        let conflict_recovery = "Use Save as… to choose or confirm a destination.";

        // A native Save As dialog owns overwrite confirmation. A later plain
        // Save does not, so compare the destination with the exact bytes this
        // process last put there before replacing anything.
        if self.panels[i]
            .saved_to
            .as_deref()
            .is_some_and(|saved| paths_refer_to_same_file(saved, path))
            && let Some(snapshot) = self.panels[i].saved_snapshot.as_deref()
        {
            return match matches_snapshot(path, snapshot.as_bytes()) {
                Ok(true) => None,
                Ok(false) => Some(format!(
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
        self.mergetool.as_ref().is_some_and(|session| session.overwrite_refusal().is_some())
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
            let text = "Open files in an input panel. Select an input's comparison tab, or add a panel, then open the file.";
            let remedy = self.free_panel().map(|_| Remedy::OpenInOtherPanel);
            self.messages.report(About::Placing, Tone::Warning, text, remedy);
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
                self.renders.cache.remove(&i);
                self.touch_panel(i);
                self.messages.settle(&About::Placing);
                self.focused = i;
                self.focus_panel = Some(i);
                if i != self.reference {
                    self.show_candidate(i);
                }
            }
            Err(e) => self.messages.report(About::Open(self.panels[i].id()), Tone::Error, e, None),
        }
    }

    /// Where a file goes that is opened by shortcut: into the panel you are in if it
    /// is empty, or else the first empty one. A full window replaces the candidate.
    fn panel_for_opening(&self) -> usize {
        let empty = |i: &usize| self.panels.get(*i).is_some_and(Panel::is_empty);
        Some(self.focused).filter(empty).or_else(|| (0..self.panels.len()).find(empty)).unwrap_or(self.shown)
    }

    fn choose_file_for_panel(&mut self, i: usize) {
        if !self.can_open_in_panel(i) {
            return;
        }
        if let Some(path) = desktop::choose_file() {
            self.request_destructive(DestructiveAction::LoadFiles(vec![(i, path)]));
        }
    }

    /// Reload a panel through the user-facing action contract: a failed read
    /// leaves the buffer and render revision alone, and explains why.
    fn reload_panel(&mut self, i: usize) {
        self.messages.reopen();
        if self.panels[i].reload() != Reload::Failed {
            self.touch_panel(i);
            self.focus_panel = Some(i);
        }
    }

    /// Where a text can go without replacing another: an empty panel, or the
    /// place of a new one.
    fn free_panel(&self) -> Option<usize> {
        let new = (self.panels.len() < MAX_PANELS).then_some(self.panels.len());
        self.panels.iter().position(Panel::is_empty).or(new)
    }

    /// Bring the watcher in line with the panels' `watch` flags.
    fn sync_watches(&mut self, ctx: &egui::Context) {
        let failed = match self.following.sync(&self.panels, ctx) {
            Ok(failed) => failed,
            Err(error) => {
                let text = format!("Could not start following files: {error}");
                self.messages.report(About::Watching, Tone::Warning, text, None);
                for panel in &mut self.panels {
                    panel.watch = false;
                }
                return;
            }
        };
        for (path, error) in failed {
            // A file whose whole folder was removed cannot be registered again,
            // and no reload is ever attempted for it -- so unlike a deleted
            // file, it used to leave the diff claiming to be current.
            let gone = !path.exists();
            let text = if gone {
                format!("{} and its folder are gone, so it is no longer followed.", short_name(&path))
            } else {
                format!("Could not follow {}: {error}", path.display())
            };
            let mut marked = false;
            // Clearing the request is deliberate. Otherwise every repaint
            // retries the same failed registration and recreates the message
            // immediately after it is dismissed. Re-checking the menu item is
            // the explicit retry path.
            for panel in self.panels.iter_mut().filter(|panel| panel.path.as_ref() == Some(&path)) {
                panel.watch = false;
                // The same state a failed reload leaves: the snapshot is
                // kept and stops vouching for the file. An edited panel
                // never did vouch for it.
                if gone && !panel.edited {
                    panel.disk_stale = Some(text.clone());
                    marked = true;
                }
            }
            if !marked {
                self.messages.report(About::Follow(path), Tone::Warning, text, None);
            }
        }
    }

    fn poll_watches(&mut self) {
        if let Some((error, affected)) = self.following.poll() {
            self.handle_watch_backend_error(&error, &affected);
        }
    }

    fn handle_watch_backend_error(&mut self, error: &str, affected: &[PathBuf]) {
        let error = error.trim_end_matches('.');
        let mut said = false;
        for panel in &mut self.panels {
            let Some(path) = panel.path.as_deref() else {
                continue;
            };
            if panel.watch && !panel.edited && watch_error_affects(path, affected) {
                let name = short_name(path);
                panel.disk_stale.get_or_insert_with(|| {
                    format!("Following {name} reported a problem, so the file may have changed: {error}.")
                });
                said = true;
            }
        }
        if !said {
            let text = format!("Following files reported a problem, so a change may have been missed: {error}.");
            self.messages.report(About::Watching, Tone::Error, text, None);
        }
    }

    /// Panels a drop would land in, in order. Empty means that there is none, and
    /// the drop is refused rather than guessed at.
    ///
    /// Not every desktop says where the pointer is (`at`). Then empty panels are
    /// filled first and new ones added for the rest. The candidate makes room only
    /// if no panel is empty or the window is full, and the baseline never does.
    /// Several files dropped on an empty pair fill it from A wherever they land:
    /// from B on, there would be no baseline.
    fn drop_targets(&self, at: desktop::DragAt, count: usize) -> Vec<usize> {
        let empty = |i: &usize| self.panels.get(*i).is_some_and(Panel::is_empty);
        // The result is skipped rather than counted: its rect is `NOTHING` so a
        // drop cannot start on it, but a run of files dropped on an earlier
        // panel would otherwise spill into it and overwrite the merge.
        let input = |i: &usize| self.panels.get(*i).is_none_or(|p| !p.result);
        let mut targets: Vec<usize> = match at {
            desktop::DragAt::Outside => return Vec::new(),
            desktop::DragAt::At(at) if self.settings_overlay_rect.is_some_and(|rect| rect.contains(at)) => {
                return Vec::new();
            }
            desktop::DragAt::At(at) if count == 1 || !empty(&0) || !empty(&1) => {
                let Some(first) = self.panel_rects.iter().position(|r| r.contains(at)) else { return Vec::new() };
                (first..MAX_PANELS.max(self.panels.len())).filter(input).collect()
            }
            _ => {
                let new = self.panels.len()..MAX_PANELS;
                let free: Vec<usize> = (0..self.panels.len()).filter(empty).collect();
                let candidate = Some(self.shown).filter(|i| input(i) && !empty(i));
                if free.is_empty() {
                    candidate.into_iter().chain(new).collect()
                } else {
                    free.into_iter().chain(new).chain(candidate).collect()
                }
            }
        };
        targets.truncate(count);
        targets
    }

    /// Route dropped files to the panels they landed on, spilling into the
    /// following panels when several arrive at once.
    fn accept_drops(&mut self, ctx: &egui::Context) {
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
        if self.modal_active() {
            self.messages.report(
                About::Placing,
                Tone::Warning,
                "Close the open dialog before dropping files.",
                None,
            );
            return;
        }
        let at = drag_position(ctx);
        let targets = self.drop_targets(at, files.len());
        let known_pos = !matches!(at, desktop::DragAt::Unknown);
        if targets.is_empty() {
            let text = if known_pos { "Drop files onto a panel to load them." } else { NO_PANEL_CHOSEN.as_str() };
            self.messages.report(About::Placing, Tone::Warning, text, None);
            return;
        }
        if targets.len() < files.len() {
            let text = drop_too_large_notice(files.len(), targets.len(), known_pos);
            self.messages.report(About::Placing, Tone::Warning, text, None);
            return;
        }
        let loads = targets.into_iter().zip(files).collect();
        self.request_destructive(DestructiveAction::LoadFiles(loads));
    }

    // ---- input -----------------------------------------------------------

    /// Flip one of the toolbar's view modes, as its button does.
    fn flip_view(&mut self, mode: fn(&mut Settings) -> &mut bool) {
        let settings = &mut self.preferences.settings;
        let before = (settings.side_by_side, settings.line_numbers);
        let on = mode(settings);
        *on = !*on;
        self.take_view_control(before);
    }

    /// Stop inheriting from the gitconfig if it would turn on again what was just turned
    /// off. `side_by_side` and `line_numbers` are what the two were before.
    fn take_view_control(&mut self, before: (bool, bool)) {
        self.preferences.view_modes_pressed(before);
        let (side_by_side, line_numbers) = before;
        let inherited = self.preferences.gitconfig.inherited_view_modes(self.preferences.features.iter().map(String::as_str));
        // Turning side-by-side off also removes our empty number-column
        // override, so a Numbers-off choice must remain effective in unified.
        let disables_inherited_mode =
            (side_by_side && !self.preferences.settings.side_by_side && inherited.side_by_side)
            || ((side_by_side || line_numbers) && !self.preferences.settings.line_numbers
                && !self.preferences.settings.side_by_side && inherited.line_numbers);
        if self.preferences.settings.inherit_gitconfig && disables_inherited_mode {
            self.preferences.settings.inherit_gitconfig = false;
            self.set_aside_features();
            self.messages.report(About::Gitconfig, Tone::Warning, VIEW_OVERRIDES_GITCONFIG, None);
        } else if self.preferences.settings.inherit_gitconfig {
            self.preferences.adopt_inherited_view_modes();
        }
    }

    /// Gitconfig inheritance went off: no preset applies, but which ones were
    /// ticked is remembered for when it comes back.
    fn set_aside_features(&mut self) {
        self.preferences.pause_features();
    }

    /// Gitconfig inheritance came back on: put everything that depends on it
    /// back in step with the diff it will now produce.
    ///
    /// Two things used not to follow. The presets went back to the
    /// gitconfig's own list, discarding what had been ticked before the toolbar
    /// switched inheritance off. And the toolbar went on showing the mode that
    /// had caused the override, beside a diff drawn in the gitconfig's.
    fn resume_gitconfig(&mut self) {
        let gone = self.preferences.resume_features();
        let refs: Vec<&String> = gone.iter().collect();
        if let Some(notice) = features_gone_notice(&refs) {
            self.messages.report(About::Note, Tone::Warning, notice, None);
        }
        self.preferences.adopt_inherited_view_modes();
    }

    fn capture_keys(&self, ctx: &egui::Context) -> Vec<Action> {
        if self.modal_active() {
            // Let ⌘/ close the Help modal the same way it opened it.
            if matches!(self.dialog, Some(Dialog::Help))
                && ctx.input(keys::pressed).contains(&Action::ToggleHelp)
            {
                ctx.input_mut(|input| keys::consume(input, Action::ToggleHelp));
                return vec![Action::ToggleHelp];
            }
            return Vec::new();
        }
        // egui's own undo fires only for the field that has focus, so ⌘Z over
        // the diff does nothing at all -- which is exactly where it gets pressed
        // after a take. The result's own editor leaves it to the takes as well, as
        // long as there are any: a take clears what that editor could undo, and
        // typing there clears the takes, so the two never compete for one buffer.
        // In every other field it stays with the text.
        let focused = ctx.memory(|memory| memory.focused());
        let typing = ctx.text_edit_focused();
        let in_result = self.result_panel().is_some_and(|i| focused == Some(self.panels[i].editor_id()));
        let actions: Vec<_> = ctx.input(keys::pressed).into_iter().filter(|action| match action {
            Action::UndoTake => !typing || in_result && self.result.can_undo(),
            Action::RedoTake => !typing || in_result && self.result.can_redo(),
            _ => true,
        }).collect();
        for &action in &actions {
            ctx.input_mut(|input| keys::consume(input, action));
        }
        // Held Take is intentionally absent from actions, but its repeated
        // Enter must not activate the focused widget either.
        ctx.input_mut(|input| keys::consume(input, Action::TakeCurrentDifference));
        actions
    }

    fn move_change(&mut self, direction: isize) {
        let count = self.shown_diff().map_or(0, |diff| diff.hunks.len());
        self.navigation.move_change(count, direction);
        self.go_to_difference(self.navigation.hunk_cursor);
    }

    /// Why a shortcut would do nothing now, as the window says it. `None` if it does
    /// something, or if the reason is on screen already.
    fn why_nothing_happens(&self, action: Action, typing: bool) -> Option<String> {
        let name = |i: usize| match self.panels.get(i) {
            Some(panel) if panel.result => "The result".to_owned(),
            _ => format!("Panel {}", title(i)),
        };
        let (reference, shown) = self.pair();
        let holds_nothing = |i: usize| {
            let panel = &self.panels[i];
            panel.is_empty() || (panel.result && panel.text.is_empty())
        };
        let still_comparing = self.renders.in_flight().is_some() || self.pending_edit.is_some();
        let why = match action {
            Action::Compare if self.panels[reference].is_empty() && self.panels[shown].is_empty() => {
                "Both panels are empty".into()
            }
            Action::AddPanel if self.panels.len() >= MAX_PANELS => PANELS_FULL.clone(),
            Action::RemovePanel if self.panels.len() <= 2 && holds_nothing(shown) => {
                format!("{} is already empty", name(shown))
            }
            Action::ShowDiff(i) if i >= self.panels.len() => {
                format!("There is no panel {} yet. Add one with + Panel.", title(i))
            }
            Action::ShowDiff(i) if i == reference => {
                format!("{} is the baseline. The others are compared with it.", name(i))
            }
            Action::SwapSides if self.merging() => {
                "The result is the baseline while you build it. Choose Stop building to swap.".into()
            }
            Action::ToggleWrap if !self.preferences.settings.side_by_side => ONE_COLUMN_NEVER_WRAPS.into(),
            Action::GoToDiff if !self.navigation.is_drawn() => "There is no diff to go to".into(),
            Action::NextChange | Action::PreviousChange if !self.navigation.is_drawn() => {
                "There is no diff to step through".into()
            }
            Action::NextChange | Action::PreviousChange
                if self.shown_diff().is_none_or(|diff| diff.hunks.len() <= 1) =>
            {
                match self.shown_diff() {
                    Some(diff) if diff.hunks.is_empty() => "No differences".into(),
                    Some(diff) if diff.changes > diff.hunks.len() => format!(
                        "All {} differences are in one block. Choose {} to step through them.",
                        diff.changes,
                        Context::Tight.label(),
                    ),
                    _ => "Only one difference".into(),
                }
            }
            Action::TakeCurrentDifference if !self.merging() => {
                "Differences are taken into a result. Choose Combine… to start one.".into()
            }
            Action::TakeCurrentDifference if self.is_fresh() => match self.shown_diff() {
                Some(diff) if diff.problem.is_none() && (diff.hunks.is_empty() || self.next_change(0).is_none()) => {
                    let takes = diff.effects.as_ref().map_or(&[][..], |effects| &effects.takes);
                    if takes.iter().any(|take| take.effect != Effect::RestoresOriginal) {
                        format!(
                            "What is left in panel {} would replace something in the result. Use its button for that.",
                            title(shown),
                        )
                    } else {
                        format!("There is nothing left to take from panel {}", title(shown))
                    }
                }
                _ => return None,
            },
            Action::TakeCurrentDifference if still_comparing => "Still comparing. Try again in a moment.".into(),
            Action::TakeCurrentDifference if self.shown_diff().is_some() => {
                "The diff is out of date. Choose Compare first.".into()
            }
            // In an editor these two belong to the text.
            Action::UndoTake if !typing && !self.result.can_undo() => match self.result_panel() {
                Some(_) => self.result.undo_unavailable_reason().into(),
                None => "Nothing to undo".into(),
            },
            Action::RedoTake if !typing && !self.result.can_redo() => "Nothing to redo".into(),
            _ => return None,
        };
        Some(why)
    }

    fn handle_keys(&mut self, ctx: &egui::Context, actions: Vec<Action>) {
        let pastes = self.panel_pastes.take();
        if self.modal_active() {
            if matches!(self.dialog, Some(Dialog::Help)) && actions.contains(&Action::ToggleHelp) {
                self.toggle_help();
            }
            return;
        }
        for text in pastes {
            // If there is a text after all, something else took the key, such as a clipboard manager.
            if text.is_some() || desktop::clipboard_text().is_none() {
                self.paste_into_new_panel(text);
            }
        }
        let typing = ctx.text_edit_focused();
        for action in actions {
            if self.modal_active() {
                break;
            }
            self.key_note = self.why_nothing_happens(action, typing).map(|why| (why, self.now));
            if self.key_note.is_some() {
                continue;
            }
            match action {
                Action::OpenFile => self.choose_file_for_panel(self.panel_for_opening()),
                // One window, so quitting and closing it are the same request.
                // Both go through `close_requested`, which is the only thing
                // `quit_guard` can hook -- see the note on the ⌘Q binding.
                Action::CloseWindow | Action::Quit => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Action::Compare => self.compare_now(ctx),
                Action::AddPanel => self.add_panel(),
                // A comparison keeps its two panels, so only the text can go.
                Action::RemovePanel => self.request_destructive(if self.panels.len() > 2 {
                    DestructiveAction::Remove(self.shown)
                } else {
                    DestructiveAction::Clear(self.shown)
                }),
                // Its key press never arrives, see `keys::PanelPastes`.
                Action::PasteIntoNewPanel => {}
                Action::ShowDiff(i) => self.show_candidate(i),
                Action::MakeReference => {
                    let shown = self.shown;
                    self.set_reference(shown);
                }
                Action::SwapSides => self.swap_sides(),
                Action::ToggleSideBySide => self.flip_view(|settings| &mut settings.side_by_side),
                Action::ToggleLineNumbers => self.flip_view(|settings| &mut settings.line_numbers),
                Action::ToggleWrap => self.flip_view(|settings| &mut settings.wrap),
                Action::ToggleSettings => self.set_settings_open(!self.show_settings, ctx),
                Action::ToggleHelp => self.toggle_help(),
                Action::Find => self.open_find(),
                // Walking the matches only makes sense once there is something
                // to walk; before that ⌘G is the same request as ⌘F.
                Action::NextMatch | Action::PreviousMatch => {
                    let has_diff = self.shown_diff().is_some_and(|cached| !cached.is_blank());
                    if !has_diff || self.find_query.is_empty() {
                        self.open_find();
                    } else {
                        self.show_find = true;
                        self.navigation.pending_find_move = if action == Action::NextMatch { 1 } else { -1 };
                    }
                    ctx.request_repaint();
                }
                Action::NextChange => {
                    self.move_change(1);
                    ctx.request_repaint();
                }
                Action::PreviousChange => {
                    self.move_change(-1);
                    ctx.request_repaint();
                }
                Action::SaveResult => {
                    let _ = self.save_result(SaveAction::Save);
                }
                Action::SaveResultAs => {
                    let _ = self.save_result(SaveAction::SaveAs);
                }
                Action::TakeCurrentDifference => {
                    let hunk_count = self.shown_diff().map_or(0, |cached| cached.hunks.len());
                    if hunk_count > 0 {
                        let current = self.navigation.hunk_cursor.min(hunk_count - 1);
                        // A shortcut pressed again and again must not take out of the result
                        // what others put there, nor decide a conflict again. That has a button.
                        match self.next_change(current) {
                            Some(n) if n == current && self.navigation.in_view.contains(&n) => self.take_hunk(n, ctx),
                            // Nobody has seen yet what would be taken. The next press takes it.
                            Some(n) => {
                                self.go_to_difference(n);
                                self.key_note = Some((
                                    format!("Scrolled to difference — press {} again to take", keys::take_label()),
                                    self.now,
                                ));
                                ctx.request_repaint();
                            }
                            None => {}
                        }
                    }
                }
                Action::UndoTake => self.undo_take(ctx),
                Action::RedoTake => self.redo_take(ctx),
                Action::GoToDiff => {
                    if self.navigation.is_drawn() {
                        ctx.memory_mut(|memory| memory.request_focus(render::diff_region_id()));
                        self.navigation.reveal_hunk = !self.navigation.in_view.contains(&self.navigation.hunk_cursor);
                        ctx.request_repaint();
                    }
                }
            }
        }
    }

    /// Esc closes one thing at a time: a menu, which does so by itself and may be
    /// gone by now, then a visible Find bar, then Settings. The Esc that leaves a
    /// text field does not close Settings as well.
    fn escape(&mut self, ctx: &egui::Context, menu_was_open: bool) {
        if menu_was_open || self.modal_active() || !ctx.input(|i| i.key_pressed(Key::Escape)) {
            return;
        }
        let find_visible = self.show_find && self.shown_diff().is_some_and(|cached| !cached.is_blank());
        if find_visible {
            self.show_find = false;
            ctx.memory_mut(|memory| memory.request_focus(render::diff_region_id()));
            ctx.request_repaint();
        } else {
            // Clear a hidden Find flag so it cannot swallow Esc next time.
            self.show_find = false;
            if !self.drawer_focus.was_typing(ctx) {
                self.set_settings_open(false, ctx);
            }
        }
    }

    /// Recompute after a save and on each frame. A later edit invalidates a save.
    fn publish_resolution(&self) {
        if let Some(session) = &self.mergetool {
            session.publish(self.result_panel().map(|i| &self.panels[i]));
        }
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

    fn merge_status(&self) -> Option<Message> {
        let tool = self.mergetool.as_ref()?;
        let i = self.result_panel()?;
        let target = tool.merged.display();
        // The frame already checked the target stamp in publish_resolution.
        // Result editing happens before the messages are drawn, so also check
        // the local dirty bit for a change in this same frame.
        let panel = &self.panels[i];
        let (tone, text, remedy) = if panel.saved_to.is_some() && !panel.dirty && tool.published() {
            (Tone::Info, format!("Saved {target}. Close this window to return to Git."), Some(Remedy::CloseWindow))
        } else if panel.saved_to.is_some() && !panel.dirty {
            let text = format!("Git’s target {target} changed on disk. Check the file before saving again.");
            (Tone::Warning, text, None)
        } else if panel.saved_to.is_some() {
            (Tone::Info, format!("Unsaved changes for {target}. Save the result before returning to Git."), None)
        } else {
            match &tool.versions {
                Ok(_) => (Tone::Info, self.merge_progress(), None),
                Err(reason) => (Tone::Warning, format!(
                    "Git could not merge the two sides, so the result starts as the original text. \
                     Take every change you want to keep. {reason}"
                ), None),
            }
        };
        Some(Message { about: About::Merge, tone, text, remedy })
    }

    /// What Git merged by itself, what is left to decide, and what is gone again.
    fn merge_progress(&self) -> String {
        let count = |n: usize, one: &str, many: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}.")),
            n => Some(format!("{n} {many}.")),
        };
        let mut said: Vec<String> = self.merged_by_git().map(|merged| merged + ".").into_iter().collect();
        match self.lacks() {
            None => said.push("The result is not saved.".into()),
            Some(Lacks { conflicts: 0, changes: 0 }) => said.push("No conflict is left. Save the result to finish.".into()),
            Some(Lacks { conflicts, changes }) => {
                said.extend(count(conflicts, "conflict is left", "conflicts are left"));
                said.extend(count(changes, "change is missing", "changes are missing"));
            }
        }
        said.join(" ")
    }

    /// How much of the merge was done before the window opened, if the result
    /// started with it.
    fn merged_by_git(&self) -> Option<String> {
        let versions = self.versions().filter(|_| self.result.start == Start::Merge)?;
        match versions.merged() {
            0 => None,
            1 => Some("Git merged 1 change by itself".to_owned()),
            merged => Some(format!("Git merged {merged} changes by itself")),
        }
    }

    /// What the result still lacks of a merge.
    ///
    /// The last answer stays until the comparison after a take has the next one,
    /// but not if nobody knows when that will be.
    fn lacks(&self) -> Option<Lacks> {
        let result = &self.panels[self.result_panel()?];
        let (version, lacks) = self.mergetool.as_ref().filter(|_| self.merging())?.lacks?;
        let coming = || self.compares() && (self.renders.in_flight().is_some() || self.auto_renders())
            && self.renders.failure(&self.current_key()).is_none();
        (version == result.version() || coming()).then_some(lacks)
    }

    fn result_last_save_is_current(&self, i: usize) -> bool {
        self.panels.get(i).is_some_and(|panel| {
            panel.saved_to.as_deref().is_some_and(|target| panel.saved_at(target))
        })
    }

    fn merge_unresolved(&self) -> bool {
        self.mergetool.as_ref().is_some_and(|session| {
            !session.is_saved(self.result_panel().map(|i| &self.panels[i]))
        })
    }

    /// Decide from Git's file, read once more, whether the merge is still
    /// unresolved, and store the answer where the exit status is read from.
    ///
    /// Asked on the way out -- by a close request, and by `on_exit` for a quit
    /// that makes none -- because what the last drawn frame published is stale
    /// once another program rewrites the file, and a hidden window draws none.
    fn settle_merge_resolution(&mut self) -> bool {
        let result = self.result_panel();
        if let Some(i) = result {
            self.panels[i].verify_last_save();
        }
        self.mergetool.as_ref().is_some_and(|session| {
            !session.publish(result.map(|i| &self.panels[i]))
        })
    }

    /// The exit status Git has to be given if the process ended now; see
    /// [`mergetool_exit_status`].
    fn exit_status_for_git(&mut self) -> Option<i32> {
        let resolved = self.mergetool.is_some().then(|| !self.settle_merge_resolution());
        mergetool_exit_status(resolved)
    }

    /// Settle Git's file for `main`, and return the exit status `Drop` must
    /// emit if `eframe::run_native` will not return to `main`.
    fn drop_exit_status_for_git(&mut self, returns_to_main: bool) -> Option<i32> {
        let status = self.exit_status_for_git();
        (!returns_to_main).then_some(status).flatten()
    }

    #[cfg(test)]
    fn merge_unresolved_on_disk(&self) -> bool {
        self.mergetool.as_ref().is_some_and(|tool| {
            !self
                .result_panel()
                .is_some_and(|i| self.panels[i].saved_bytes_match(&tool.merged))
        })
    }

    /// The find bar, and the reason it is not there if it cannot be.
    fn open_find(&mut self) {
        if self
            .renders.cache
            .get(&self.shown)
            .is_some_and(|cached| !cached.is_blank())
        {
            self.show_find = true;
            self.focus_find = true;
        } else {
            let text = "There is no rendered diff to search yet.";
            self.messages.report(About::Search, Tone::Warning, text, None);
        }
    }

    fn apply_global_captures(&mut self, ctx: &egui::Context, captures: Vec<crate::hotkey::Capture>) {
        if !captures.is_empty() {
            // Brought forward even when a modal holds the capture back: the
            // shortcut is pressed from another application, and the modal may be
            // the quit prompt a close held while the window was out of sight
            // (`hold_close_request`). Queue the captures until the modal closes
            // so captured text is not silently discarded.
            Self::show_window(ctx);
            self.accesskit_dirty = true;
            let room = (MAX_PANELS + 1).saturating_sub(self.pending_captures.len());
            self.pending_captures.extend(captures.into_iter().take(room));
        }
        if self.modal_active() || self.pending_captures.is_empty() {
            return;
        }
        for capture in std::mem::take(&mut self.pending_captures) {
            match capture {
                Ok(text) => self.paste_into_new_panel(text),
                Err(message) => self.messages.report(About::Paste, Tone::Warning, message, None),
            }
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
            self.hunk_control_height = None;
        }
        let settings = &self.preferences.settings;
        let want = (settings.font_set(self.preferences.tab_width()), settings.ui_pt, settings.mono_pt);
        if self.installed != want {
            if self.installed.0 != want.0 {
                ctx.set_fonts(want.0.definitions());
                self.fonts_replaced = Some(ctx.cumulative_pass_nr());
                // Nothing else guarantees the pass that puts them to use.
                ctx.request_repaint();
            }
            if self.installed.0.ui != want.0.ui || self.installed.1 != want.1 {
                self.hunk_control_height = None;
            }
            ctx.all_styles_mut(|s| crate::theme::type_scale(s, want.1, want.2));
            self.installed = want;
        }
        crate::theme::fit_rows(ctx);
        ctx.set_theme(self.preferences.settings.theme.preference());
        // delta decides its own plus/minus backgrounds from a terminal query a
        // GUI cannot answer. Saying which mode we are in is what keeps a light
        // window from wrapping a dark diff.
        let appearance = if ctx.theme() == egui::Theme::Dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        self.preferences.appearance = Some(appearance);
    }

    fn set_settings_open(&mut self, open: bool, ctx: &egui::Context) {
        if self.show_settings == open {
            return;
        }
        self.show_settings = open;
        self.font_list = None;
        self.drawer_focus.moved(open, ctx);
        if open {
            self.ensure_catalog(ctx);
        } else {
            self.preferences.forget_reset();
            if self.preferences.commit_ignore() {
                self.touch();
            }
        }
        ctx.request_repaint();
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
        if let Some(notices) = self.preferences.poll_retry() {
            self.messages.reopen();
            for notice in notices {
                self.messages.report(About::Note, Tone::Warning, notice, None);
            }
            self.touch();
        }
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
        egui::FontId::new(self.preferences.settings.mono_pt, egui::FontFamily::Monospace)
    }

    /// The height of a row of the diff. On the pixel grid, because every position in the
    /// diff is a multiple of it -- see `render::row_height`.
    fn diff_row(&self, ctx: &egui::Context) -> f32 {
        render::row_height(self.preferences.settings.mono_pt * 1.36, ctx.pixels_per_point())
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
        let busy = self.renders.in_flight().is_some();
        const COMPARE: &str = "Compare";
        const RENDERING: &str = "Rendering…";
        let label = if busy { RENDERING } else { COMPARE };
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
        let before = (self.preferences.settings.side_by_side, self.preferences.settings.line_numbers);
        let opts = &mut self.preferences.settings;
        const ADD_PANEL: &str = "+ Panel";
        const SETTINGS: &str = "Settings";
        const HELP: &str = "?";
        // Measured, so that the last button ends where the cards below do, in any font.
        let gap = ui.spacing().item_spacing.x;
        let utility_width = [ADD_PANEL, SETTINGS, HELP].map(|label| ui::button_width(ui, label)).iter().sum::<f32>() + 2.0 * gap;
        let mode_width = (ui.available_width() - utility_width - gap).max(0.0);
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), strip_height),
            // Both halves are equally tall and center their own controls.
            Layout::left_to_right(Align::Min),
            |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(mode_width, strip_height),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_max_width(mode_width);
                        // The mode rail is taller than an ordinary button.
                        // Center both controls within the reserved strip.
                        ui.horizontal_centered(|ui| {
                            compare = ui::primary_among(
                                ui,
                                &t,
                                label,
                                &[COMPARE, RENDERING],
                                keys::compare_label(),
                                ready && !busy,
                            );
                            ui.add_space(8.0);
                            let rest = Vec2::new(ui.available_width(), strip_height);
                            egui::ScrollArea::horizontal()
                                .id_salt("toolbar-modes")
                                .auto_shrink([false, true])
                                .show(&mut ui::lane(ui, rest), |ui| {
                                    ui.ctx().accesskit_node_builder(ui.unique_id(), |node| {
                                        node.set_role(ui::scroll_region_role());
                                        node.set_label("View modes");
                                    });
                                    ui.spacing_mut().interact_size.y = strip_height - 6.0;
                                    let one_column = !opts.side_by_side;
                                    view_changed = ui::segmented(
                                        ui,
                                        &t,
                                        &mut [
                                            ui::Mode {
                                                label: "Side by side",
                                                hint: keys::side_by_side_hint(),
                                                on: &mut opts.side_by_side,
                                                unavailable: None,
                                            },
                                            ui::Mode {
                                                label: "Numbers",
                                                hint: keys::line_numbers_hint(),
                                                on: &mut opts.line_numbers,
                                                unavailable: None,
                                            },
                                            ui::Mode {
                                                label: "Wrap",
                                                hint: keys::wrap_hint(),
                                                on: &mut opts.wrap,
                                                unavailable: one_column.then_some(ONE_COLUMN_NEVER_WRAPS),
                                            },
                                        ],
                                    );
                                });
                        });
                    },
                );
                ui.allocate_ui_with_layout(
                    Vec2::new(utility_width, strip_height),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        if ui::disabled_reason(
                            ui::ghost_enabled(ui, ADD_PANEL, can_add_panel),
                            PANELS_FULL.as_str(),
                        )
                            .clicked()
                        {
                            add_panel = true;
                        }
                        let gear = ui::disclosure(ui, SETTINGS, self.show_settings);
                        if gear.on_hover_text(keys::settings_hint()).clicked() {
                            toggle_settings = true;
                        }
                        if ui::icon(ui, HELP, "Help", None)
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
            self.set_settings_open(!self.show_settings, ctx);
        }
        if toggle_help {
            self.toggle_help();
        }
    }

    fn result_seed_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.panels
            .iter()
            .enumerate()
            .filter_map(|(index, panel)| (!panel.result && !panel.text.is_empty()).then_some(index))
    }

    // ---- settings --------------------------------------------------------

    /// What is being dragged over the window, if a drop would be accepted now.
    fn drag(&self, ctx: &egui::Context) -> Option<Drag> {
        let files = ctx.input(|i| i.raw.hovered_files.len());
        if files == 0 || self.modal_active() {
            return None;
        }
        let at = drag_position(ctx);
        let targets = self.drop_targets(at, files);
        // Said as well as outlined: a panel that is yet to be added has no outline.
        let caption = matches!(at, desktop::DragAt::Unknown).then(|| drop_caption(files, &targets));
        Some(Drag { targets, caption })
    }

    /// Outline every panel a drop would land in -- all of them, not just the
    /// one under the cursor, since dropping three files writes three panels.
    fn draw_drop_hint(&self, ctx: &egui::Context, ui: &egui::Ui) {
        let Some(Drag { targets, caption }) = self.drag(ctx) else { return };
        let t = Tokens::of(ctx.theme());
        for rect in targets.iter().filter_map(|i| self.panel_rects.get(*i)) {
            ui.painter().rect_stroke(
                *rect,
                radius::CARD,
                Stroke::new(2.0, t.accent_hover),
                egui::StrokeKind::Inside,
            );
        }
        if caption.is_none() {
            // A drag can move on without an event for the window.
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    /// Debounced work, run once per frame after everything has been drawn.
    fn tick(&mut self, ctx: &egui::Context) {
        let reloads = self.following.reload_due(&mut self.panels, ctx);
        if reloads.watch_error.is_some() || !reloads.changed.is_empty() {
            self.accesskit_dirty = true;
        }
        if let Some((error, affected)) = reloads.watch_error {
            self.handle_watch_backend_error(&error, &affected);
        }
        for i in reloads.changed {
            self.touch_panel(i);
        }
        // Ask only for what is left of a wait. Other frames are drawn during it,
        // and egui wakes the window a frame early, so asking for the whole of it
        // each time would make it up to twice as long.
        let now = self.now;
        let settled = |since: &mut Option<f64>, wait: Duration| -> bool {
            let Some(at) = *since else { return true };
            let rest = wait.saturating_sub(Duration::try_from_secs_f64(now - at).unwrap_or_default());
            if rest.is_zero() {
                *since = None;
            } else {
                ctx.request_repaint_after(rest);
            }
            rest.is_zero()
        };
        let edit_wait = edit_debounce(self.pair_bytes());
        let resized = settled(&mut self.pending_resize, RESIZE_DEBOUNCE);
        let typed = settled(&mut self.pending_edit, edit_wait);
        // Every other change -- a toggle, a tab, a theme -- takes effect on its
        // own. Only the two streams above wait, and only a big pair that may be
        // slow waits for the user to ask.
        if self.renders.requested || (resized && typed && self.auto_renders()) {
            self.schedule(ctx);
        }
    }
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
    let row = editor_row(ui);
    let rows = ((ui.available_height() - pad) / row).floor().max(1.0);
    pad + rows * row
}

/// What an editor with one line of text takes in a source card, below its header.
fn one_line_editor(ui: &egui::Ui) -> f32 {
    ui.spacing().item_spacing.y + CARD_EDITOR_MARGIN.sum().y + EDITOR_PAD + editor_row(ui)
}

/// The height of one line of text in an editor.
fn editor_row(ui: &egui::Ui) -> f32 {
    // epaint rounds each laid-out row to a physical pixel; the raw font
    // metrics can be fractional (14.53 pt at the default 12.5 pt font).
    let scale = ui.ctx().pixels_per_point();
    (ui.text_style_height(&TextStyle::Monospace) * scale).round() / scale
}

fn panel_card_width(available: f32, count: usize) -> f32 {
    let count = count.max(1) as f32;
    // Rounded down. egui puts widgets on a grid, and a third of a point too much
    // is a scrollbar under cards that all fit.
    ((available - 8.0 * (count - 1.0)) / count).floor().max(280.0)
}

/// How wide each of these texts may be so that all of them fit into `room`. One that
/// needs less than its share leaves the rest to the others.
fn fair_share(natural: &[f32], room: f32) -> f32 {
    let mut natural = natural.to_vec();
    natural.sort_by(f32::total_cmp);
    let mut left = room;
    for (i, width) in natural.iter().enumerate() {
        let share = left / (natural.len() - i) as f32;
        if *width > share {
            return share.max(0.0);
        }
        left -= width;
    }
    f32::INFINITY
}

/// A panel with a handle: how large it starts out, and how small and large the handle
/// makes it. Its margins are included.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PanelSize {
    start: f32,
    min: f32,
    max: f32,
}

/// The least height at which each part of the window is of use, margins included, in the
/// fonts it is drawn in.
#[derive(Clone, Copy, Debug)]
struct Least {
    /// The source cards with nothing but their headers.
    headers: f32,
    /// The same with one line of each text.
    editors: f32,
    /// One more line of them.
    line: f32,
    strip: f32,
    /// A take button and one row of the difference it takes, with all that stands above.
    diff: f32,
    /// The result's buttons and one line of its text.
    result: f32,
}

impl Least {
    /// Measured on the window's own `Ui`, before any of these parts is drawn. `cards` is
    /// how many source panels there are, `diff_row` the height of a row of the diff, and
    /// `above_diff` that of the messages and of the row for Find.
    fn of(ui: &egui::Ui, cards: usize, diff_row: f32, above_diff: f32) -> Self {
        let (spacing, line) = (ui.spacing(), editor_row(ui));
        let (button, gap) = (spacing.interact_size.y, spacing.item_spacing.y);
        let row = ui::strip_height(ui);
        let across = ui.available_width() - SOURCES_MARGIN.sum().x;
        let cards_across = cards as f32 * (panel_card_width(across, cards) + spacing.item_spacing.x) - spacing.item_spacing.x;
        let bar = if cards_across > across { spacing.scroll.allocated_width() } else { 0.0 };
        let headers = SOURCES_MARGIN.sum().y + bar + 2.0 * CARD_BORDER + CARD_HEADER_MARGIN.sum().y + button;
        Self {
            headers,
            editors: headers + one_line_editor(ui).ceil(),
            line: line.ceil(),
            strip: STRIP_MARGIN.sum().y + row,
            diff: (above_diff + diff_view::least_height(ui, diff_row) + DIFF_MARGIN.sum().y).ceil(),
            result: (RESULT_MARGIN.sum().y + row + gap + BEFORE_RESULT + EDITOR_PAD + line).ceil(),
        }
    }
}

/// How large the source panels are, given the size left under the toolbar.
///
/// Until there is a result this is a share and not a constant: at a flat 260 a taller
/// window gave every one of its pixels to the diff, and the panels still showed seven
/// lines of a thirteen-line file. It is capped, because past a point the panels are just
/// a text editor with a diff underneath, and the diff is the thing being read.
///
/// While there is a result the texts come second. The diff shows both sides already, and
/// the result has to go somewhere. Two lines of each are enough to see which one is
/// marked, and only a tall window has room for more of what is around it. In a short one
/// only the headers stay, unless `open` asks for the editors.
///
/// Nothing here jumps. Every point a window gains is shared out, so a taller one never
/// shows less of the diff.
fn source_panel_sizes(available: f32, building: bool, open: bool, least: Least) -> PanelSize {
    let beyond_short = (available - 640.0).max(0.0);
    let start = if building {
        let wanted = least.editors + least.line + (available - 900.0).max(0.0) * 0.15;
        if open { wanted } else { wanted.min(least.headers + beyond_short) }
    } else {
        let half_gap = f32::from(HALF_GAP);
        (130.0 - half_gap + beyond_short).min((available * 0.3).clamp(260.0, 420.0) - half_gap).max(least.editors)
    };
    let max = (available - least.strip - least.diff - if building { least.result } else { 0.0 }).max(least.headers);
    PanelSize { start: start.min(max), min: least.headers, max }
}

fn effective_result_placement(width: f32, preferred: ResultPlacement) -> ResultPlacement {
    if width < 760.0 && preferred != ResultPlacement::Bottom {
        ResultPlacement::Bottom
    } else {
        preferred
    }
}

/// How large the result is, given the size left under the pair strip.
///
/// A third of it. The result is the text being written, so at a flat height it would be a
/// slit in a tall window; but what is taken into it is read in the diff, which therefore
/// gets the other two. The least it starts with, 128, is three lines.
///
/// A side already shows the whole result at once, and every pixel there is one delta does
/// not get to lay the diff out in. So a side stops growing earlier and always leaves the
/// diff 360.
fn result_panel_sizes(available: Vec2, placement: ResultPlacement, least: Least) -> PanelSize {
    match placement {
        ResultPlacement::Bottom => {
            let max = (available.y - least.diff).max(least.result).min(available.y.max(0.0));
            let start = (available.y / 3.0).clamp(least.result.max(128.0), 520.0).min(max);
            PanelSize { start, min: least.result.min(start), max }
        }
        ResultPlacement::Left | ResultPlacement::Right => {
            let max = (available.x - 360.0).max(240.0);
            PanelSize { start: (available.x * 0.32).clamp(240.0, 440.0).min(max), min: 240.0, max }
        }
    }
}

/// Show a panel at the share of `available` that someone dragged its handle to, and at
/// the size it starts out with until then.
///
/// egui remembers the size a panel was last drawn at, whether anyone chose it or a small
/// window had no more to give, and asks for a default only once. A window made small and
/// large again would keep the split of the small one. So egui is made to forget in every
/// frame, and what it keeps for the next start is a share, which suits any window. A plain
/// `f32`, because egui finds a value again by its type, and a type of this crate becomes
/// another one with every version.
/// Axis and sign for keyboard resizing of a split panel handle.
#[derive(Clone, Copy)]
enum SplitAxis {
    /// Top panel: Down grows, Up shrinks.
    Top,
    /// Bottom panel: Up grows, Down shrinks.
    Bottom,
    /// Left panel: Right grows, Left shrinks.
    Left,
    /// Right panel: Left grows, Right shrinks.
    Right,
}

fn show_split(
    ui: &mut egui::Ui,
    id: &'static str,
    panel: egui::Panel,
    axis: SplitAxis,
    available: f32,
    size: PanelSize,
    add: impl FnOnce(&mut egui::Ui),
) -> (f64, f64, f64) {
    let share_id = egui::Id::new(id).with("share");
    // The id egui registers a panel's handle under.
    let handle = ui.ctx().read_response(egui::Id::new(id).with("__resize"));
    let held = handle
        .as_ref()
        .is_some_and(|handle| handle.dragged() || handle.drag_stopped());
    let mut share = ui.data_mut(|data| {
        if !held {
            data.remove::<egui::containers::panel::PanelState>(egui::Id::new(id));
        }
        data.get_persisted::<f32>(share_id)
            .filter(|s| s.is_finite())
            .map(|s| s.clamp(0.0, 1.0))
    });
    let current = share
        .map_or(size.start, |s| (s * available).clamp(size.min, size.max))
        .round();
    if let Some(handle) = &handle
        && handle.has_focus()
        && available > 0.0
    {
        let horizontal = matches!(axis, SplitAxis::Left | SplitAxis::Right);
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                handle.id,
                egui::EventFilter {
                    vertical_arrows: !horizontal,
                    horizontal_arrows: horizontal,
                    ..Default::default()
                },
            );
        });
        let step = 24.0;
        let delta = ui.input_mut(|input| match axis {
            SplitAxis::Top => {
                if input.consume_key(egui::Modifiers::NONE, Key::ArrowDown) { step }
                else if input.consume_key(egui::Modifiers::NONE, Key::ArrowUp) { -step }
                else { 0.0 }
            }
            SplitAxis::Bottom => {
                if input.consume_key(egui::Modifiers::NONE, Key::ArrowUp) { step }
                else if input.consume_key(egui::Modifiers::NONE, Key::ArrowDown) { -step }
                else { 0.0 }
            }
            SplitAxis::Left => {
                if input.consume_key(egui::Modifiers::NONE, Key::ArrowRight) { step }
                else if input.consume_key(egui::Modifiers::NONE, Key::ArrowLeft) { -step }
                else { 0.0 }
            }
            SplitAxis::Right => {
                if input.consume_key(egui::Modifiers::NONE, Key::ArrowLeft) { step }
                else if input.consume_key(egui::Modifiers::NONE, Key::ArrowRight) { -step }
                else { 0.0 }
            }
        });
        if delta != 0.0 {
            let next = (current + delta).clamp(size.min, size.max);
            let next_share = (next / available).clamp(0.0, 1.0);
            share = Some(next_share);
            ui.data_mut(|data| data.insert_persisted(share_id, next_share));
            ui.ctx().request_repaint();
        }
    }
    let before = ui.available_size();
    panel
        .resizable(true)
        .show_separator_line(false)
        // In whole points. Between them, texts and the buttons beside them would be
        // rounded to different pixels.
        .default_size(share.map_or(size.start, |s| s * available).round())
        .min_size(size.min)
        .max_size(size.max)
        .show(ui, add);
    let taken = (before - ui.available_size()).max_elem();
    if held && available > 0.0 {
        let ratio = taken / available;
        if ratio.is_finite() {
            ui.data_mut(|data| data.insert_persisted(share_id, ratio.clamp(0.0, 1.0)));
        }
    }
    (f64::from(taken.round()), f64::from(size.min.round()), f64::from(size.max.round()))
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.reader_tree.is_paused() {
            render::note_accesskit_paused(ctx);
        }
        self.reader_tree.in_frame(ctx);
        if ctx.current_pass_index() == 0 {
            self.close_held_in_logic = false;
        }
        // eframe runs logic without drawing when the window is covered or minimized.
        let captures = if let Some(Ok(hotkey)) = &self.hotkey {
            hotkey.take_captures()
        } else {
            Vec::new()
        };
        self.apply_global_captures(ctx, captures);
        // Every frame, and after the captures so text that just arrived counts:
        // for a hidden window eframe decides a close request on this alone
        // (`update_logic_only`) and never replays it to `ui`, so a guard only
        // there let the window manager, an accessibility tool or a menu Quit
        // aimed at a covered window close it with unsaved text and no prompt.
        // Not gated on visibility -- eframe's `LogicOnly` passes skip `ui`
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
        #[cfg(target_os = "macos")]
        crate::menu::deliver_quit(input);
        let modal = self.modal_active();
        if !modal {
            // Reject a huge paste or IME commit before egui can lay it out or
            // delete the selection.
            let mut stripped_paste = false;
            input.events.retain(|event| {
                let oversized = match event {
                    egui::Event::Paste(text) if text.len() > MAX_PANEL_BYTES => {
                        stripped_paste = true;
                        true
                    }
                    egui::Event::Text(text)
                    | egui::Event::Ime(egui::ImeEvent::Commit(text))
                        if text.len() > MAX_PANEL_BYTES =>
                    {
                        true
                    }
                    _ => false,
                };
                if oversized {
                    self.messages.too_large();
                    return false;
                }
                true
            });
            if stripped_paste {
                self.panel_pastes.note_paste_intercepted();
            }
        }
        // Keep tracking V/modifier state even while a modal is open so key
        // state never goes stale, while only queuing pastes outside modals.
        self.panel_pastes.claim(input, ctx.input(|i| i.modifiers), !modal);
        let text = self.panels.iter().map(|panel| panel.text.len()).sum();
        let state_changed = modal
            || std::mem::take(&mut self.accesskit_dirty)
            || !self.pending_captures.is_empty();
        self.reader_tree.before_frame(ctx, input, text, state_changed);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let ours = self.persisted();
        // eframe asks every 30 seconds, and a save holds up the frame while the
        // file is replaced on the disk.
        if ours == self.last_saved {
            // Also after a save that failed, if the change was taken back since.
            self.messages.settle(&About::Preferences);
            return;
        }
        if let Some(file) = &self.settings_file {
            if let Err(error) = ours.save_to(file, &self.last_saved) {
                let text = format!("Could not save preferences to {}: {error}", file.display());
                self.messages.report(About::Preferences, Tone::Error, text, None);
                return;
            }
        } else {
            eframe::set_value(storage, eframe::APP_KEY, &ours);
        }
        self.messages.settle(&About::Preferences);
        self.last_saved = ours;
    }

    fn on_exit(&mut self) {
        // Always settle from Git's file. Application Quit normally reaches
        // the window guard via menu::deliver_quit and returns to main.
        // If macOS ends the loop without an accepted close, main may never
        // run again. Defer a failure status to Drop so eframe can destroy the
        // painter and finish writing window.ron first. WgpuWinitRunning drops
        // integration (which owns FileStorage) before app.
        let returns_to_main = !cfg!(target_os = "macos") || self.close_allowed;
        self.exit_on_drop.0 = self.drop_exit_status_for_git(returns_to_main);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        let menu_was_open = egui::Popup::is_any_open(ctx);
        self.now = ctx.input(|input| input.time);
        self.sync_appearance(ctx);
        if !self.show_settings && self.preferences.commit_ignore() {
            self.touch();
        }
        self.poll();
        self.poll_catalog(ctx);
        // Only delta can say whether a file name is one it knows as a whole.
        if self.panels.iter().any(Panel::has_file) {
            self.look_up_languages(ctx);
        }
        self.poll_watches();
        // Consume shortcuts before widgets see Enter, then dispatch after the
        // editors have applied this frame's text. Save must include an edit
        // arriving in the same frame, and TextEdit keeps its own undo/redo.
        let actions = self.capture_keys(ctx);
        self.update_merge_status(ctx);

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

        let mut split_panels = Vec::new();
        self.settings_overlay_rect = None;
        if self.show_settings && ui.available_width() < 760.0 {
            // No title bar: `settings_drawer` draws its own heading and its own
            // close button, and egui's would stack a second "Settings" and a
            // second ✕ on top of them -- in default window chrome that matches
            // nothing else here, with a collapse triangle that folds the drawer
            // into a stub for no reason anyone asked for.
            let overlay = egui::Window::new("Settings")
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
            self.settings_overlay_rect = overlay.map(|inner| inner.response.rect);
        } else if self.show_settings {
            // The cap leaves the diff at least 360: at the 760 the branch above
            // switches over at, that is exactly one default-width drawer.
            let available_x = ui.available_width();
            let max_width = (available_x - 360.0).clamp(240.0, 420.0);
            let value = show_split(
                ui,
                "settings",
                egui::Panel::right("settings").frame(
                    Frame::new()
                        .fill(t.surface_raised)
                        .inner_margin(Margin::symmetric(16, 14)),
                ),
                SplitAxis::Right,
                available_x,
                PanelSize {
                    start: SETTINGS_DRAWER_WIDTH.min(max_width),
                    min: 240.0,
                    max: max_width,
                },
                |ui| self.settings_drawer(ui),
            );
            split_panels.push(("settings", "Resize Settings", Some(value)));
        }

        let building = self.result_panel().is_some();
        // An empty panel that was just added or cleared has nothing but its editor to offer.
        let wants_editor = self.focus_panel.is_some_and(|i| !self.panels[i].result && self.panels[i].is_empty());
        self.open_sources = building && (self.open_sources || wants_editor);
        let cards = self.panels.len() - usize::from(building);
        let least = Least::of(ui, cards, self.diff_row(ctx), self.above_diff);
        // An id for each state. A split dragged for reading both texts is not the one
        // wanted while a third is written.
        let sources = if building { "panels-building" } else { "panels" };
        let available = ui.available_height();
        let sources_value = show_split(
            ui,
            sources,
            egui::Panel::top(sources).frame(Frame::new().fill(t.surface).inner_margin(SOURCES_MARGIN)),
            SplitAxis::Top,
            available,
            source_panel_sizes(available, building, self.open_sources, least),
            |ui| self.panel_row(ui),
        );
        split_panels.push((sources, "Resize the panels", Some(sources_value)));

        egui::Panel::top("pair")
            .show_separator_line(false)
            .frame(Frame::new().fill(t.surface).inner_margin(STRIP_MARGIN))
            .show(ui, |ui| self.pair_strip(ui, ctx));

        // The inputs stay across the top; the result takes a whole edge of what is
        // left, so the buffer being authored is never a sixth of the panel row.
        // Added after the top panels and before the diff, so a side placement
        // reaches from the pair strip to the bottom of the window.
        if building {
            let available = ui.available_size();
            let placement = effective_result_placement(available.x, self.preferences.settings.result_placement);
            // An id per placement, not one shared: a split is remembered under its
            // id, and a share of the height is not one of the width.
            let (id, panel, axis, available_along) = match placement {
                // Costs the diff no width, which matters: delta lays out against
                // a column count, and side by side is the widest thing here.
                ResultPlacement::Bottom => ("result-bottom", egui::Panel::bottom("result-bottom"), SplitAxis::Bottom, available.y),
                ResultPlacement::Left => ("result-left", egui::Panel::left("result-left"), SplitAxis::Left, available.x),
                ResultPlacement::Right => ("result-right", egui::Panel::right("result-right"), SplitAxis::Right, available.x),
            };
            let result_value = show_split(
                ui,
                id,
                panel.frame(Frame::new().fill(t.surface_raised).inner_margin(RESULT_MARGIN)),
                axis,
                available_along,
                result_panel_sizes(available, placement, least),
                |ui| self.result_band(ui, ctx),
            );
            split_panels.push((id, "Resize the result", Some(result_value)));
        }

        egui::CentralPanel::no_frame()
            .frame(Frame::new().fill(t.surface).inner_margin(DIFF_MARGIN))
            .show(ui, |ui| self.diff_area(ui, ctx, glyph));
        for (panel, name, value) in split_panels {
            ui::split_handle(ui, panel, name, value);
        }

        // If any widget (for example label selection in the diff) wrote other
        // text to the clipboard this frame, withdraw the result's "copied" credit.
        let copied_stamps: Vec<TextStamp> = ctx.output(|output| {
            output
                .commands
                .iter()
                .filter_map(|cmd| match cmd {
                    egui::OutputCommand::CopyText(text) => Some(TextStamp::of(text)),
                    _ => None,
                })
                .collect()
        });
        for stamp in copied_stamps {
            self.result.clipboard_replaced(Some(stamp));
        }

        self.handle_keys(ctx, actions);
        self.escape(ctx, menu_was_open);
        // Each returns at once unless `dialog` is its own. The save question
        // comes last: the two before it raise it.
        self.quit_guard(ctx);
        self.destructive_modal(ctx);
        self.reset_settings_modal(ctx);
        self.help_modal(ctx);
        self.unfinished_save_modal(ctx);
        // Replay any global hotkey capture queued while a modal was open.
        if !self.modal_active() && !self.pending_captures.is_empty() {
            self.apply_global_captures(ctx, Vec::new());
        }
        self.accept_drops(ctx);
        self.sync_watches(ctx);
        self.draw_drop_hint(ctx, ui);
        self.tick(ctx);
        self.forget_gone_editors(ctx);
        self.drawer_focus.settle(ctx);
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
        ctx.data_mut(|data| data.remove::<editor::UndoSteps>(id));
    }
}

#[cfg(test)] mod showcase;

#[cfg(test)]
mod tests;
