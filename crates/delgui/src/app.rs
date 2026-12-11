mod document;
mod files;
mod follow;
mod merge_session;
mod navigation;
mod preferences;
mod render_controller;
mod result;

use std::collections::BTreeSet;
#[cfg(test)]
use std::fs::File;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
#[cfg(test)]
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use delgui_core::ansi;
use delgui_core::config::{self, DeltaConfig};
use delgui_core::delta::{Appearance, Delta, DeltaError, Options, Whitespace};
use delgui_core::merge::Hunk;
#[cfg(test)]
use delgui_core::{Input, Line, delta::Cancel, merge};
use egui::{Align, Color32, Frame, Key, Layout, Margin, RichText, Stroke, TextStyle, Vec2};

use document::{DocumentId, Panel};
use files::{
    ReadFailure, SavedFileStamp, atomic_write, matches_snapshot, paths_refer_to_same_file,
    read_panel_text, same_entry, saved_file_stamp,
};
use follow::Following;
use merge_session::{MergeSession, SaveAction};
use navigation::Navigation;
use preferences::{Languages, Preferences, render_context};
#[cfg(test)]
pub(crate) use preferences::preferred_options;
pub(crate) use preferences::render_options;
use render_controller::{Cached, RenderController, RenderKey, Update, comparison_mode};
#[cfg(test)]
use render_controller::{Job, describe_render_failure, render_job};
use result::ResultState;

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
/// Git's conflict target can contain all three inputs, markers and context.
pub(crate) const MAX_TARGET_BYTES: usize = 4 * MAX_PANEL_BYTES;

fn panel_limit_notice() -> String {
    format!("That change would exceed the {} MB panel limit. The previous text was kept.", MAX_PANEL_BYTES / 1_000_000)
}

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
}

struct ResultIdentityView {
    name: Option<String>,
    state: String,
    state_is_success: bool,
    destination: Option<String>,
    detail: Option<String>,
    flash: Option<String>,
}

enum Seed {
    Empty,
    Panel(usize),
}

enum DestructiveAction {
    LoadFiles(Vec<(usize, PathBuf)>),
    Reload(usize),
    Clear(usize),
    Remove(usize),
    Reseed(Option<usize>),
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
    installed: (Option<Face>, Option<Face>, Option<Face>, f32, f32),
    catalog: Vec<Family>,
    catalog_rx: Option<Receiver<Vec<Family>>>,
    catalog_started: bool,
    probe: Option<Probe>,
    /// The pass in which the font definitions were last replaced, until the
    /// pass after it has dropped what the old faces shaped and measured.
    fonts_replaced: Option<u64>,

    /// What `delta --list-languages` accepts, once something has asked.
    known_languages: Languages,
    show_settings: bool,
    show_help: bool,

    renders: RenderController,
    /// One slot, not a map keyed by panel: only `shown` is ever drawn, so every
    /// other entry was an unreachable galley kept alive -- and a stale entry
    /// also kept the find bar and *Copy diff* serving a comparison the cache no
    /// longer held, which is how *Copy diff* could put the previous pair's diff
    /// on the clipboard after a panel was removed.
    prepared: Option<PreparedDiff>,
    /// Matches belong to the prepared layout and current query, not to a frame.
    find_matches: Option<(String, Vec<usize>)>,
    error: Option<String>,
    startup_error: Option<String>,
    notice: Option<String>,
    /// Every warning delta has printed during a successful render this session
    /// that has already been shown, so each is shown once.
    reported_warnings: BTreeSet<String>,

    columns: usize,
    pending_resize: Option<Instant>,
    pending_edit: Option<Instant>,
    following: Following,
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
    result: ResultState,
    /// A save of the untouched Git seed needs an explicit decision first.
    seed_save: Option<(PathBuf, SaveAction)>,
    quit_after_seed_save: bool,
    /// The baseline the result displaced when it became one, so removing the
    /// result puts the comparison back the way it was read before.
    baseline_before_result: Option<usize>,
    /// Set when git launched the app to resolve a conflict, which changes two
    /// things: where a save goes, and what the process exit means.
    mergetool: Option<MergeSession>,
    mergetool_load_failed: bool,
    dismissed_merge_status: Option<String>,
    /// Where each hunk is drawn, as (top, height) relative to the start of the
    /// diff's content, so a take can put the viewport back where it was and
    /// Previous/Next change know where to go. Arithmetic on the prepared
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
    /// A close request held back while the result holds unsaved work, and the
    /// answer once it has been given.
    quit_guard: bool,
    /// The prompt above is up for an unresolved Git merge whose target another
    /// program has changed, so a save there would be refused.
    quit_target_changed: bool,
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
    /// Separate from `flash` so "Diff copied" never appears in the result band.
    diff_flash: Option<Instant>,
    last_window_title: Option<String>,
    /// Where the preferences are kept, and this session's own view of them as
    /// of its last save -- or as loaded, before the first. Together they are
    /// how `save` tells a preference this window changed from one another
    /// window changed in the file meanwhile.
    settings_file: Option<PathBuf>,
    last_saved: Settings,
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
        let themes = delta.try_syntax_themes();
        Self::with_catalogs(delta, settings, launch, themes, config::try_discover(None))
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
        let mut error = None;
        let mut mergetool_load_failed = false;
        if let Some(text) = preload {
            if text.len() > MAX_PANEL_BYTES {
                error = Some(panel_limit_notice());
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
        let mergetool = mergetool.map(MergeSession::open);
        // An explicitly opened empty file is still an input. Only untouched
        // paste slots wait for the first comparison request -- and a side that
        // is not text has nothing to compare at all.
        let compared = !mergetool_load_failed
            && panels.iter().take(2).all(|p| !p.is_empty() && p.not_text.is_none());
        let installed = (
            settings.ui_font.clone(),
            settings.ui_font_strong.clone(),
            settings.mono_font.clone(),
            settings.ui_pt,
            settings.mono_pt,
        );
        let mut startup_notices = load_notices;
        if let Some(Err(message)) = &hotkey {
            startup_notices.push(message.clone());
        }
        if paste_skipped {
            startup_notices.push("The clipboard held no text, so --paste was skipped.".into());
        }
        let show_settings = settings.settings_open;
        let preferences = Preferences::load(settings, themes, gitconfig, &mut startup_notices);
        let notice = (!startup_notices.is_empty()).then(|| startup_notices.join(" "));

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
            probe: None,
            fonts_replaced: None,
            known_languages: Languages::Idle,
            show_settings,
            show_help: false,
            renders: RenderController::new(),
            prepared: None,
            find_matches: None,
            error: None,
            startup_error: error,
            notice,
            reported_warnings: BTreeSet::new(),
            columns: 120,
            pending_resize: None,
            pending_edit: None,
            following: Following::new(),
            hotkey,
            pending_panel_pastes: Vec::new(),
            panel_rects: Vec::new(),
            compared,
            revision: 0,
            result: ResultState::default(),
            seed_save: None,
            quit_after_seed_save: false,
            baseline_before_result: None,
            hunk_boxes: Vec::new(),
            hunk_control_height: None,
            navigation: Navigation::default(),
            show_find: false,
            find_query: String::new(),
            focus_find: false,
            quit_guard: false,
            quit_target_changed: false,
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
            diff_flash: None,
            last_window_title: None,
            settings_file,
            last_saved,
            mergetool,
            mergetool_load_failed,
            dismissed_merge_status: None,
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
        self.preferences.persisted(self.show_settings)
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
        Options {
            width: self.columns as u16,
            default_language: self.resolve_language(),
            features: self.preferences.features.clone(),
            ..render_options(&self.preferences.opts, &self.preferences.settings, self.merging())
        }
    }

    fn current_key(&self) -> RenderKey {
        RenderKey {
            revision: self.revision,
            reference: self.reference,
            shown: self.shown,
            baseline: self.panels[self.reference].version(),
            candidate: self.panels[self.shown].version(),
            context: self.effective_context(),
            args: self.effective_options().fingerprint(),
        }
    }

    /// Record that panel contents changed, invalidating cached diffs.
    fn touch(&mut self) {
        self.revision += 1;
        self.renders.failed = None;
    }

    fn touch_panel(&mut self, i: usize) {
        if let Some(panel) = self.panels.get_mut(i) {
            panel.changed();
            if panel.result {
                self.result.changed(panel);
            }
        }
        self.renders.failed = None;
        self.renders.retain_documents(&self.panels);
        self.sync_navigation();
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
        // A render of the preserved snapshot cannot recover a failed reload.
        // It also must not clear that failure's actionable banner. A side that
        // is not text has no snapshot at all, only an empty buffer standing in.
        let (reference, shown) = self.pair();
        if self.panels[reference].disk_stale || self.panels[shown].disk_stale
            || self.pair_not_text().is_some()
        {
            self.renders.requested = false;
            return;
        }
        if !self.renders.can_start(&key, ctx) {
            return;
        }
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
                self.renders.failed = Some(key);
                return;
            }
        }
        self.error = None;
        self.renders.start(ctx, key, &self.panels, self.delta.clone(), self.effective_options(), self.merging());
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
        self.renders.failed = None;
        self.compared = true;
        self.pending_edit = None;
        self.renders.requested = true;
        self.schedule(ctx);
    }

    fn poll(&mut self) {
        let key = self.current_key();
        while let Some(update) = self.renders.poll(&key, self.auto_renders()) {
            match update {
                Update::Display { panel, warnings, problem } => {
                    if panel == self.shown {
                        self.navigation.restore_offset = self.navigation.pending_offset.take();
                    }
                    if problem.is_some() {
                        self.notice = problem;
                    }
                    self.report_delta_warnings(&warnings);
                }
                Update::Error(error) => self.error = Some(error),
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
        let (reference, shown) = self.pair();
        self.renders.cache.get(&shown).filter(|cached| {
            cached.key.reference == reference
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
        self.renders.current(&key).is_some()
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
                DestructiveAction::Remove(_) => Some(self.panels[0].editor_id()),
                _ => affected.first().map(|&i| self.panels[i].editor_id()),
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

    fn show_candidate(&mut self, i: usize) {
        self.shown = i;
        self.sync_navigation();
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
        if text.len() > MAX_PANEL_BYTES {
            self.notice = Some(panel_limit_notice());
            return;
        }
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
        self.panels[slot].replace(text);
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
        self.result.start(&mut self.panels[slot], text, language, self.mergetool.is_some());
        self.touch_panel(slot);
        self.compared = true;
        self.make_result_baseline(slot);
        if let Some(i) = (0..self.panels.len())
            .find(|&i| i != slot && self.panels[i].text != self.panels[slot].text)
        {
            self.shown = i;
        }
        self.sync_navigation();
        self.focused = slot;
        if created {
            self.focus_panel = Some(slot);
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
            self.notice = Some("The comparison changed. Compare again before taking a difference.".into());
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
                self.notice = Some(reason);
                return;
            }
        };
        if let Some(&(top, height)) = self.hunk_boxes.get(index) {
            self.navigation.took(top, height);
        }
        self.write_result(reference, text, ctx);
        self.renders.requested = true;
        self.schedule(ctx);
    }

    /// Replace the result's text from outside its own text field.
    fn write_result(&mut self, i: usize, text: String, ctx: &egui::Context) {
        self.result.replace_text(&mut self.panels[i], text);
        forget_text_undo(ctx, self.panels[i].editor_id());
        self.touch_panel(i);
        self.pending_edit = None;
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
            Some(PANELS_FULL)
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
            Err(reason) => self.notice = Some(reason.into()),
        }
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
        self.mergetool.is_some() && self.result.needs_confirmation(&self.panels[i])
    }

    /// Choose a destination, then guard it before writing the result.
    fn save_result(&mut self, action: SaveAction) -> bool {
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
            Some(p) if action == SaveAction::Save => p,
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
    ) -> bool {
        if self.seed_save_needs_confirmation(i)
            && self.mergetool.as_ref().is_some_and(|tool| same_entry(&path, &tool.merged))
        {
            self.seed_save = Some((path, action));
            return false;
        }
        self.write_result_to(i, path, action)
    }

    fn write_result_to(&mut self, i: usize, path: PathBuf, action: SaveAction) -> bool {
        if self.mergetool_load_failed {
            self.error = Some("Git merge inputs did not load. Nothing was saved; close this window and retry the merge.".into());
            return false;
        }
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
        let export_only = self.mergetool.as_ref().is_some_and(|tool| !same_entry(&path, &tool.merged));
        if action == SaveAction::Save && let Some(refusal) = self.plain_save_refusal(i, &path) {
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
                    let snapshot = self.panels[i].record_save(path);
                    if let Some(session) = &mut self.mergetool {
                        session.record_save(snapshot);
                    }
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
                self.renders.cache.remove(&i);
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
            Ok(_) => {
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
        let failed = match self.following.sync(&self.panels, ctx) {
            Ok(failed) => failed,
            Err(error) => {
                self.notice = Some(format!("Could not start file watching: {error}"));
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
        if let Some((error, affected)) = self.following.poll() {
            self.handle_watch_backend_error(&error, &affected);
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
        let inherited = self.preferences.gitconfig.inherited_view_modes(self.preferences.features.iter().map(String::as_str));
        // Turning side-by-side off also removes our empty number-column
        // override, so a Numbers-off choice must remain effective in unified.
        let disables_inherited_mode =
            (before.0 && !self.preferences.opts.side_by_side && inherited.side_by_side)
            || ((before.0 || before.1) && !self.preferences.opts.line_numbers
                && !self.preferences.opts.side_by_side && inherited.line_numbers);
        if self.preferences.opts.inherit_gitconfig && disables_inherited_mode {
            self.preferences.opts.inherit_gitconfig = false;
            self.set_aside_features();
            self.notice = Some(VIEW_OVERRIDES_GITCONFIG.into());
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
    /// Three things used not to follow. The presets went back to the
    /// gitconfig's own list, discarding what had been ticked before the toolbar
    /// switched inheritance off. The notice saying it had been switched off
    /// stayed on screen. And the toolbar went on showing the mode that had
    /// caused the override, beside a diff drawn in the gitconfig's.
    fn resume_gitconfig(&mut self) {
        self.preferences.resume_features();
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
        if !self.preferences.opts.inherit_gitconfig {
            return;
        }
        let inherited = self.preferences.gitconfig.inherited_view_modes(self.preferences.features.iter().map(String::as_str));
        self.preferences.opts.side_by_side |= inherited.side_by_side;
        self.preferences.opts.line_numbers |= !self.preferences.opts.side_by_side && inherited.line_numbers;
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

    fn move_change(&mut self, direction: isize) {
        let count = self.shown_diff().map_or(0, |diff| diff.hunks.len());
        self.navigation.move_change(count, direction);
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
            if self.modal_active() {
                break;
            }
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
                    let before = (self.preferences.opts.side_by_side, self.preferences.opts.line_numbers, self.preferences.opts.wrap);
                    self.preferences.opts.side_by_side = !self.preferences.opts.side_by_side;
                    self.take_view_control(before);
                }
                Action::ToggleLineNumbers => {
                    let before = (self.preferences.opts.side_by_side, self.preferences.opts.line_numbers, self.preferences.opts.wrap);
                    self.preferences.opts.line_numbers = !self.preferences.opts.line_numbers;
                    self.take_view_control(before);
                }
                Action::ToggleWrap => {
                    let before = (self.preferences.opts.side_by_side, self.preferences.opts.line_numbers, self.preferences.opts.wrap);
                    self.preferences.opts.wrap = !self.preferences.opts.wrap;
                    self.take_view_control(before);
                }
                Action::ToggleSettings => self.set_settings_open(!self.show_settings, ctx),
                Action::ToggleHelp => self.show_help = !self.show_help,
                Action::Find => self.open_find(),
                // Walking the matches only makes sense once there is something
                // to walk; before that ⌘G is the same request as ⌘F.
                Action::NextMatch | Action::PreviousMatch => {
                    if self.find_query.is_empty() {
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
                    let _ = self.save_result(self.alternate_save_action());
                }
                Action::TakeCurrentDifference => {
                    let hunk_count = self.shown_diff().map_or(0, |cached| cached.hunks.len());
                    if self.merging() && self.is_fresh() && hunk_count > 0 {
                        self.take_hunk(self.navigation.hunk_cursor.min(hunk_count - 1), ctx);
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

    fn merge_status(&self) -> Option<String> {
        let tool = self.mergetool.as_ref()?;
        let i = self.result_panel()?;
        let target = tool.merged.display();
        // The frame already checked the target stamp in publish_resolution.
        // Result editing happens before this banner is drawn, so also check
        // the local dirty bit for a change in this same frame.
        let panel = &self.panels[i];
        let message = if panel.saved_to.is_some() && !panel.dirty && tool.published() {
            format!("Saved {target}. Close this window to return to Git.")
        } else if panel.saved_to.is_some() && !panel.dirty {
            format!("Git’s target {target} changed on disk. Check the file before saving again.")
        } else if panel.saved_to.is_none() && self.result.untouched() {
            format!("Resolving {target} for Git. Take changes or edit the result, then save before closing.")
        } else {
            format!("Unsaved changes for {target}. Save the result before returning to Git.")
        };
        Some(message)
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
            .is_some_and(|cached| !render::is_empty(&cached.lines))
        {
            self.show_find = true;
            self.focus_find = true;
        } else {
            self.notice = Some("There is no rendered diff to search yet.".into());
        }
    }

    fn apply_global_captures(&mut self, ctx: &egui::Context, captures: Vec<crate::hotkey::Capture>) {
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
        for capture in captures {
            match capture {
                Ok(text) => self.paste_into_new_panel(text),
                Err(message) => self.notice = Some(message),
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
        }
        let want = (
            self.preferences.settings.ui_font.clone(),
            self.preferences.settings.ui_font_strong.clone(),
            self.preferences.settings.mono_font.clone(),
            self.preferences.settings.ui_pt,
            self.preferences.settings.mono_pt,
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
        ctx.set_theme(self.preferences.settings.theme.preference());
        // delta decides its own plus/minus backgrounds from a terminal query a
        // GUI cannot answer. Saying which mode we are in is what keeps a light
        // window from wrapping a dark diff.
        let appearance = if ctx.theme() == egui::Theme::Dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        self.preferences.opts.appearance = Some(appearance);
    }

    fn set_settings_open(&mut self, open: bool, ctx: &egui::Context) {
        if self.show_settings == open {
            return;
        }
        self.show_settings = open;
        if open {
            self.ensure_catalog(ctx);
        } else if self.preferences.commit_ignore() {
            self.touch();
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
        if let Some(message) = self.preferences.poll_retry() {
            self.notice = Some(message);
            self.adopt_inherited_view_modes();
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
        let before = (self.preferences.opts.side_by_side, self.preferences.opts.line_numbers, self.preferences.opts.wrap);
        let opts = &mut self.preferences.opts;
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
            self.set_settings_open(!self.show_settings, ctx);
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
        let mut menu_request: Option<(usize, PanelRequest)> = None;
        let mut new_reference = None;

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
                                    if let Some(request) = self.panel_menu(ui, i, &t) {
                                        menu_request = Some((i, request));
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
                            .id_salt(self.panels[i].id())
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
                                let (response, changed) = self.panels[i].edit(ui, &mut self.notice, |text, id| {
                                    egui::TextEdit::multiline(text)
                                        .id(id)
                                        .font(TextStyle::Monospace)
                                        .frame(Frame::new().inner_margin(Margin::symmetric(8, 6)))
                                        .background_color(t.surface_sunken)
                                        .desired_width(f32::INFINITY)
                                        .desired_rows(8)
                                        // Not "Panel A editor — …": the card is
                                        // already headed by an A chip, and the
                                        // screen reader gets `editor_name` below.
                                        .hint_text("Paste here, or drop a file")
                                });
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
                                if changed {
                                    self.panels[i].edited_by_hand();
                                    self.touch_edit(i);
                                }
                            });
                    });
                });
                self.panel_rects[i] = card.response.rect;
                if reveal_target == Some(i) || editor_gained_focus {
                    card.response.scroll_to_me(Some(Align::Center));
                    panel_revealed |= reveal_target == Some(i);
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
        if let Some((i, request)) = menu_request {
            match request {
                PanelRequest::Open => self.choose_file_for_panel(i),
                PanelRequest::MakeReference => self.set_reference(i),
                PanelRequest::Reload => self.request_destructive(DestructiveAction::Reload(i)),
                PanelRequest::Clear => self.request_destructive(DestructiveAction::Clear(i)),
                PanelRequest::Remove => self.request_destructive(DestructiveAction::Remove(i)),
            }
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
                request = Some(PanelRequest::MakeReference);
                ui.close();
            }
            if has_file {
                if ui.button("Reload from disk").clicked() {
                    request = Some(PanelRequest::Reload);
                    ui.close();
                }
                if self.panels[i].edited && ui.button("Discard my edits").clicked() {
                    request = Some(PanelRequest::Reload);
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
                request = Some(PanelRequest::Clear);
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
        let explicit = panel
            .language
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let from_path = !explicit && panel.path.as_deref().and_then(Path::extension).is_some();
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
                            .id(self.panels[i].language_id())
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
                // Keep the button above the asynchronous lookup result so a
                // warning arriving during a click cannot move its target.
                if ui.button("Detect automatically").clicked() {
                    self.panels[i].language = None;
                    self.touch_panel(i);
                    ui.close();
                }
                // Said, not refused: delta draws an unknown name without
                // syntax colours, which is also what a deliberate `txt` looks
                // like, so a slip -- `xtt` -- was invisible.
                if self.panels[i].language.is_some() {
                    self.known_languages.request(&self.delta, ui.ctx());
                    if matches!(self.known_languages, Languages::Failed) {
                        ui.label("Could not check delta language extensions.");
                        if ui.button("Retry language lookup").clicked() {
                            self.known_languages = Languages::Idle;
                            self.known_languages.request(&self.delta, ui.ctx());
                        }
                    }
                }
                if let Some(note) = self.unknown_language_note(i) {
                    ui.add(egui::Label::new(ui::small(note).color(t.warning)).wrap());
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
        response.on_hover_text(if explicit {
            "Language override — click to change or clear"
        } else if from_path {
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
    fn unknown_language_note(&self, i: usize) -> Option<String> {
        let typed = self.panels[i].language.as_deref()?.trim();
        if typed.is_empty() {
            return None;
        }
        let Languages::Ready(known) = &self.known_languages else { return None };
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
            .filter_map(|(index, panel)| (!panel.result && !panel.text.is_empty()).then_some(index))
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
        let can_undo = self.result.can_undo();
        let reveal_pair = self.reveal_pair;
        let fresh = self.is_fresh();
        let merge_status = merging.then(|| {
            if !fresh {
                if self.renders.in_flight().is_some() {
                    "Comparing…".to_owned()
                } else {
                    "Count out of date".to_owned()
                }
            } else if self
                .renders.cache
                .get(&shown)
                .is_some_and(|cached| cached.problem.is_some())
            {
                "Take unavailable".to_owned()
            } else {
                let left = self.renders.cache.get(&shown).map_or(0, |c| c.hunks.len());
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
                                                    pair_revealed |= reveal_pair == Some(i);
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
                        .on_disabled_hover_text(self.result.undo_unavailable_reason())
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
        let Some(cached) = self.shown_diff() else {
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
        let render_key = cached.key.clone();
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
            render_key,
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
            let dismissed = ui.push_id("startup-error", |ui| {
                ui::banner(ui, &t, ui::Tone::Error, &text)
            }).inner;
            if dismissed {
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
            let dismissed = ui.push_id("notice", |ui| {
                ui::banner(ui, &t, ui::Tone::Warning, &text)
            }).inner;
            if dismissed {
                self.notice = None;
            }
            ui.add_space(8.0);
        }
        if let Some(text) = self.error.clone() {
            let dismissed = ui.push_id("error", |ui| {
                ui::banner(ui, &t, ui::Tone::Error, &text)
            }).inner;
            if dismissed {
                self.error = None;
            }
            ui.add_space(8.0);
        }

        let font = self.mono_font();
        let palette = Palette::from_tokens(&t);
        // On the pixel grid, because every position in the diff is a multiple
        // of it -- see `render::row_height`.
        let line_height = render::row_height(self.preferences.settings.mono_pt * 1.36, ctx.pixels_per_point());
        let control_height = self
            .hunk_control_height
            .unwrap_or_else(|| estimated_hunk_control_height(ui));
        self.sync_navigation();
        self.prepare_shown_diff(ctx, &font, &palette, line_height, control_height);
        let fresh = self.is_fresh();
        let copied_status = match self.diff_flash {
            Some(at) if at.elapsed() < FLASH => true,
            Some(_) => {
                self.diff_flash = None;
                false
            }
            None => false,
        };
        let mut move_hunk = 0;
        let mut move_find = std::mem::take(&mut self.navigation.pending_find_move);
        let mut find_row = None;
        let mut take = None;
        let mut drawn_control_height = None;
        // Whether the diff owns the keyboard, learned inside the scroll area --
        // which is the only place that knows -- and painted after it.
        let mut focused = false;
        let mut offset = self.navigation.diff_offset;

        if let Some(prepared) = self.prepared.as_ref()
            && !prepared.layout.is_empty()
        {
            // Every difference, drawn or not: the counter and the walk are over
            // the whole diff, and merge mode culls only what is off screen.
            let hunk_count = self.shown_diff().map_or(0, |c| c.hunks.len());
            self.navigation.hunk_cursor = self.navigation.hunk_cursor.min(hunk_count.saturating_sub(1));
            // Said beside the counter whenever the two differ. The counter and
            // Previous/Next walk git's hunks, because a hunk is the only thing
            // whose drawn position is known -- and in Whole file view there is
            // one, so "1 of 1" stood alone over a diff with 900 changes in it.
            let changes = self.shown_diff().map_or(0, |c| c.changes);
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
            let hunk_cursor = self.navigation.hunk_cursor;
            let ignoring = self.effective_options().ignoring();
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
                                        let position = self.renders.cache.get(&self.shown)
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
                        ctx.request_repaint_after(FLASH);
                    }
                    },
                );
            if copy && let Some(text) = self.clipboard_diff() {
                ctx.copy_text(text);
                self.diff_flash = Some(Instant::now());
            }
            if self.show_find {
                let scope = prepared.render_key.context;
                let can_expand = !self.merging() && self.preferences.settings.context != Context::Whole;
                let mut search_whole = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Find in diff");
                    let find_id = egui::Id::new("find-in-diff");
                    // A single-line editor normally surrenders focus on Return.
                    // Claim the key first so successive matches remain reachable.
                    if ui.memory(|memory| memory.has_focus(find_id)) {
                        ui.input_mut(|input| {
                            if input.consume_key(egui::Modifiers::SHIFT, Key::Enter) {
                                move_find = -1;
                            } else if input.consume_key(egui::Modifiers::NONE, Key::Enter) {
                                move_find = 1;
                            }
                        });
                    }
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.find_query)
                            .id(find_id)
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
                        self.navigation.query_changed();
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
                    if ui::ghost(ui, "Next").clicked() {
                        move_find = 1;
                    }
                    self.navigation.find_cursor = self.navigation.find_cursor.min(find_lines.len().saturating_sub(1));
                    if self.navigation.find_jump && !find_lines.is_empty() {
                        self.navigation.find_cursor = 0;
                        find_row = Some(find_lines[0]);
                        self.navigation.find_jump = false;
                    } else if move_find != 0 && !find_lines.is_empty() {
                        self.navigation.find_cursor = moved_cursor(self.navigation.find_cursor, find_lines.len(), move_find);
                        find_row = Some(find_lines[self.navigation.find_cursor]);
                    }
                    let feedback = if self.find_query.is_empty() {
                        "Type to search".to_string()
                    } else if find_lines.is_empty() {
                        "No matches".to_string()
                    } else {
                        format!("{} of {}", self.navigation.find_cursor.min(find_lines.len() - 1) + 1, find_lines.len())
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
                    self.preferences.settings.context = Context::Whole;
                    self.touch();
                    self.navigation.find_jump = true;
                    // An explicit request, including for a pair above the auto-render ceiling.
                    self.renders.requested = true;
                }
            }
            if move_hunk != 0 {
                self.move_change(move_hunk);
            }
            if std::mem::take(&mut self.navigation.reveal_hunk)
                && let Some((top, _)) = self.hunk_boxes.get(self.navigation.hunk_cursor)
            {
                self.navigation.restore_offset = Some(*top);
            }
            // Arithmetic, like every other position in the diff: a find lands on a
            // row whether or not it has ever been shaped. A match outside every
            // hunk merge mode draws has nowhere to scroll to.
            if let Some(top) = find_row.and_then(|row| self.prepared.as_ref()?.layout.row_top(row)) {
                self.navigation.restore_offset = Some(top);
            }
            if close_find {
                self.show_find = false;
            }
            ui.add_space(4.0);
        }

        let restore = self.navigation.restore_offset.take();
        let mut copy_empty = false;
        ui::card(&t, t.surface_sunken, false)
            .inner_margin(Margin::symmetric(PAD as i8, 10))
            .show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                match self.shown_diff() {
                    Some(c) if !render::is_empty(&c.lines) => {
                        let stale = !self.is_fresh();
                        let Some(prepared) = self.prepared.as_ref() else {
                            return;
                        };
                        let mut area = egui::ScrollArea::both()
                            // Salted per panel: one shared offset means switching
                            // candidate keeps a pixel position into a different
                            // document.
                            .id_salt((self.panels[self.reference].id(), self.panels[self.shown].id()))
                            .auto_shrink([false, false]);
                        if let Some(y) = restore {
                            area = area.vertical_scroll_offset(y);
                        }
                        let out = area.show_viewport(ui, |ui, viewport| {
                            // delta's colours are reproduced exactly; the only
                            // thing that may be tinted is the selection over
                            // them, whose default washes out on a diff ground.
                            ui.visuals_mut().selection.bg_fill = t.diff_selection;
                            // ScrollArea salts its scroll state, but its child Ui also needs
                            // a document-specific scope for selection and Take button IDs.
                            ui.push_id((c.key.baseline, c.key.candidate), |ui| {
                                // Establish the accessible parent before the chunks and
                                // visible Take buttons. Page keys target this scroll area.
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
                    Some(c) if fresh => {
                        ui.label(c.problem.as_deref().unwrap_or("Git found differences that delta could not display."));
                        ui.horizontal(|ui| {
                            if ui::ghost(ui, "Copy diff")
                                .on_hover_text("Copy the unified diff with panel names and signed lines.")
                                .clicked()
                            {
                                copy_empty = true;
                            }
                            if copied_status || copy_empty {
                                ui::status(ui, "Diff copied", t.success);
                                ctx.request_repaint_after(FLASH);
                            }
                        });
                    }
                    Some(_) => {
                        self.stale_empty_diff(ui, &t);
                        self.stale_pill(ui, &t);
                    }
                    None => self.nothing_yet(ui, &t),
                }
            });
        if copy_empty && let Some(patch) = self.clipboard_diff() {
            ctx.copy_text(patch);
            self.diff_flash = Some(Instant::now());
        }

        self.navigation.diff_offset = offset;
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
                    let response = render::take_button(ui, button, live)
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
                    render::hunk_location(ui, ui::small(location(hunk)).color(t.text_muted))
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
            if self.panels[i].saved_at(&tool.merged) {
                ("saved".to_owned(), true)
            } else if self.panels[i].saved_to.is_none() && self.result.untouched() {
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
    fn alternate_save_action(&self) -> SaveAction {
        if self.mergetool.is_some() { SaveAction::Export } else { SaveAction::SaveAs }
    }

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
            act.save = Some(SaveAction::Save);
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
                act.save = Some(self.alternate_save_action());
                ui.close();
            }
            ui.label(ui::micro("place").color(t.text_muted));
            for placement in ResultPlacement::ALL {
                let on = self.preferences.settings.result_placement == placement;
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
                    act.seed = Some(Seed::Panel(j));
                    ui.close();
                }
            }
            if ui.button("Start empty").clicked() {
                act.seed = Some(Seed::Empty);
                ui.close();
            }
            ui.separator();
            if self.result.building && ui.button("Stop building").clicked() {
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
            .id_salt(("result-band", self.panels[i].id()))
            .auto_shrink([false, false])
            .min_scrolled_height(0.0)
            .max_height(whole_rows(ui, EDITOR_PAD))
            .show(ui, |ui| {
                let editor_name = format!("Result editor, {}", self.panel_label(i));
                let (response, changed) = self.panels[i].edit(ui, &mut self.notice, |text, id| {
                    egui::TextEdit::multiline(text)
                        // Addressable, so a take can clear the field's own undo
                        // history rather than leave it describing a text that no
                        // longer exists.
                        .id(id)
                        .font(TextStyle::Monospace)
                        .frame(Frame::new().inner_margin(Margin::symmetric(8, 6)))
                        .background_color(t.surface_sunken)
                        .desired_width(f32::INFINITY)
                        .desired_rows(6)
                        .hint_text("Result editor — take differences from the diff, or type here")
                });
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
                if changed {
                    self.result_edited(i);
                }
            });
        if let Some(action) = act.save {
            self.save_result(action);
        }
        if act.copy {
            self.copy_result(ctx);
        }
        if let Some(placement) = act.placement {
            self.preferences.settings.result_placement = placement;
        }
        if let Some(seed) = act.seed {
            let from = match seed {
                Seed::Panel(i) => Some(i),
                Seed::Empty => None,
            };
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
        } else if self.renders.failed.as_ref() == Some(&self.current_key()) {
            format!("Render failed — {} to retry", keys::compare_label())
        } else if self.renders.in_flight().is_some() {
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
        let (a_lines, b_lines) = (self.panels[a].line_count, self.panels[b].line_count);
        let count = if a_lines == b_lines {
            format!("{b_lines} line{}", if b_lines == 1 { "" } else { "s" })
        } else {
            format!("{a_lines} and {b_lines} lines")
        };
        ui::identical(
            ui,
            t,
            &format!(
                "{} and {} are identical — {count}{qualifier}.",
                self.panel_label(a),
                self.panel_label(b),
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
            if self.renders.in_flight().is_some() {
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
                            self.set_settings_open(false, ui.ctx());
                        }
                    });
                });
                ui.add_space(12.0);

                // Section names are lower case, like every other `ui::micro`
                // tag: it uppercases them for display either way.
                ui::section(ui, &t, "appearance");
                let mut theme = self.preferences.settings.theme;
                let options: Vec<(ThemeChoice, &str)> =
                    ThemeChoice::ALL.iter().map(|c| (*c, c.label())).collect();
                ui::field(ui, &t, fields, "Theme", |ui| {
                    ui::choice(ui, &t, "Appearance theme", &mut theme, &options, |_| None);
                });
                self.preferences.settings.theme = theme;

                let catalog_ready = self.catalog_started && self.catalog_rx.is_none();
                ui::field(ui, &t, fields, "Interface", |ui| {
                    self.font_combo(ui, false, catalog_ready);
                });
                ui::field(ui, &t, fields, "Interface size", |ui| {
                    ui.spacing_mut().slider_width = 112.0;
                    ui::slider_visuals(ui, &t);
                    let response = ui.add(
                        egui::Slider::new(&mut self.preferences.settings.ui_pt, UI_PT).suffix(" pt"),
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
                        egui::Slider::new(&mut self.preferences.settings.mono_pt, MONO_PT).suffix(" pt"),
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
                if !self.preferences.themes_available || !self.preferences.config_available {
                    if !self.preferences.themes_available {
                        ui.label("Could not list delta syntax themes.");
                    }
                    if ui.add_enabled(
                        !self.preferences.retrying(),
                        egui::Button::new("Retry theme and Git discovery"),
                    ).clicked() {
                        self.preferences.retry_catalogs(&self.delta, ui.ctx());
                    }
                }
                ui::field(ui, &t, fields, "Theme", |ui| {
                    let automatic = if self.preferences.opts.inherit_gitconfig {
                        "from your gitconfig"
                    } else {
                        "delta default"
                    };
                    let current = self.preferences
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
                                    &mut self.preferences.opts.syntax_theme,
                                    None,
                                    automatic,
                                )
                                .changed();
                            for (name, dark) in &self.preferences.themes {
                                let label =
                                    format!("{name}  ·  {}", if *dark { "dark" } else { "light" });
                                dirty |= ui
                                    .selectable_value(
                                        &mut self.preferences.opts.syntax_theme,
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
                if let Some(name) = &self.preferences.opts.syntax_theme {
                    let dark_theme = self.preferences.themes.iter().find(|(n, _)| n == name).map(|(_, d)| *d);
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
                                self.preferences.settings.theme = if dark {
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
                        &mut self.preferences.settings.context,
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
                        &mut self.preferences.opts.whitespace,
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
                    .checkbox(&mut self.preferences.opts.ignore_blank_lines, "Ignore blank lines")
                    .on_hover_text(
                        "Passes --ignore-blank-lines. A change that only adds or removes blank \
                         lines is not a difference.",
                    )
                    .changed();
                dirty |= ui
                    .checkbox(
                        &mut self.preferences.opts.ignore_cr_at_eol,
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
                                        you press Return or leave the field.";
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.preferences.ignore_draft)
                            .id(egui::Id::new("ignore-lines"))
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
                    dirty |= response.lost_focus() && self.preferences.commit_ignore();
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
                        &mut self.preferences.opts.granularity,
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
                    .checkbox(&mut self.preferences.opts.hunk_headers, "Hunk headers")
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
                    .checkbox(&mut self.preferences.opts.inherit_gitconfig, "Use my [delta] gitconfig")
                    .on_hover_text(
                        "Off passes --no-gitconfig, which is the only way to get output that \
                     does not depend on your gitconfig or working directory.",
                    )
                    .changed();
                if inherit_changed {
                    if self.preferences.opts.inherit_gitconfig {
                        self.resume_gitconfig();
                    } else {
                        self.set_aside_features();
                    }
                    dirty = true;
                }

                if !self.preferences.opts.inherit_gitconfig {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "Gitconfig inheritance is off. Config-defined feature presets are disabled.",
                        )
                        .color(t.text_muted),
                    );
                } else if !self.preferences.config_available {
                    ui.label("Git configuration is unavailable. Retry under Syntax.");
                } else if self.preferences.gitconfig.is_empty() {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "No [delta] section in your gitconfig, so delgui is using \
                         delta's own defaults.",
                        )
                        .color(t.text_muted),
                    );
                } else {
                    let names = self.preferences.gitconfig.selectable_features();
                    if !names.is_empty() {
                        ui.add_space(8.0);
                        ui.label(ui::micro("features from your gitconfig").color(t.text_muted));
                        for name in names {
                            let mut on = self.preferences.features.contains(&name);
                            let hover = self.preferences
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
                                    self.preferences.features.push(name.clone());
                                    // A preset can force a view mode too.
                                    self.adopt_inherited_view_modes();
                                } else {
                                    self.preferences.features.retain(|selected| selected != &name);
                                }
                                dirty = true;
                            }
                        }
                    }
                    if !self.preferences.gitconfig.sources.is_empty() {
                        ui.add_space(6.0);
                        for src in &self.preferences.gitconfig.sources {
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
            self.preferences.settings.mono_font.clone()
        } else {
            self.preferences.settings.ui_font.clone()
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
                        (true, c) => self.preferences.settings.mono_font = c.map(|(r, _)| r),
                        (false, Some((regular, strong))) => {
                            self.preferences.settings.ui_font = Some(regular);
                            self.preferences.settings.ui_font_strong = strong;
                        }
                        (false, None) => {
                            self.preferences.settings.ui_font = None;
                            self.preferences.settings.ui_font_strong = None;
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
        let Some((path, action)) = self.seed_save.clone() else { return };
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
            if confirm {
                if self.result_panel().is_some_and(|i| self.write_result_to(i, path, action)) {
                    if self.quit_after_seed_save {
                        self.closing = true;
                        self.quit_guard = false;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else if let Some(action) = self.destructive.take() {
                        self.apply_destructive(action);
                    }
                } else if self.quit_guard {
                    self.quit_target_changed = self.merge_unresolved() && self.merge_target_changed_outside();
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
        if save_first && self.save_result(SaveAction::Save) {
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
        let offer_disk_copy = merge_unresolved && (target_changed
            || self.mergetool.as_ref().is_some_and(MergeSession::has_written));
        let t = Tokens::of(ctx.theme());
        let mut discard = false;
        let mut keep = false;
        let mut save_and_quit = false;
        let mut save_result = false;
        let mut preserve_disk = false;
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
                                        "Git's file {target} changed on disk. Quitting unresolved can restore Git's backup over the external edit. Save a disk copy first. To keep your result too, choose Keep working and use Export copy…"
                                    )
                                } else {
                                    format!(
                                        "The current result is unsaved for {target}. Quitting unresolved lets Git restore its backup over earlier saves."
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
                    if offer_disk_copy {
                        preserve_disk = ui::ghost(ui, "Save disk copy…").clicked();
                    }
                    if !target_changed && merge_unresolved && !other_unsaved && has_result {
                        if ui::primary(
                            ui,
                            &t,
                            "Save to Git target and quit",
                            keys::save_label(),
                            true,
                        ) {
                            save_and_quit = true;
                        }
                    } else if !target_changed && merge_unresolved && has_result {
                        if ui::primary(
                            ui,
                            &t,
                            "Save to Git target",
                            keys::save_label(),
                            true,
                        ) {
                            save_result = true;
                        }
                    } else if !merge_unresolved && result.is_some() && !other_unsaved {
                        if ui::primary(ui, &t, "Save and quit", keys::save_label(), true) {
                            save_and_quit = true;
                        }
                    } else if !merge_unresolved && result.is_some() && ui::ghost(ui, "Save result").clicked() {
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
        if preserve_disk && let Some(session) = &self.mergetool {
            let name = tagged_file_name(&session.merged, "on-disk");
            let mut dialog = rfd::FileDialog::new().set_file_name(name);
            if let Ok(folder) = session
                .merged
                .parent()
                .filter(|dir| !dir.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .canonicalize()
            {
                dialog = dialog.set_directory(folder);
            }
            if let Some(path) = dialog.save_file() {
                let input = self.panels.iter().filter_map(|panel| panel.path.as_ref())
                    .any(|source| paths_refer_to_same_file(source, &path));
                if input {
                    self.error = Some("Choose a disk copy destination outside the open inputs.".into());
                } else {
                    match session.preserve_disk_copy(&path) {
                        Ok(()) => self.notice = Some(format!("Saved the version on disk to {}", path.display())),
                        Err(error) => self.error = Some(format!("Could not preserve Git's file. {error}")),
                    }
                }
                // Show the outcome in the window and require another close
                // request before Git can restore its backup.
                keep = true;
            }
        }
        if save_shortcut && !target_changed {
            if has_result && !other_unsaved && (merge_unresolved || result.is_some())
            {
                save_and_quit = true;
            } else if has_result && (merge_unresolved || result.is_some()) {
                save_result = true;
            }
        }
        if save_result && !self.save_result(SaveAction::Save) {
            // The file can change while the prompt is up, too.
            self.quit_target_changed = merge_unresolved && self.merge_target_changed_outside();
        }
        if save_and_quit {
            if self.save_result(SaveAction::Save) {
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
        let reloads = self.following.reload_due(&mut self.panels, ctx);
        if let Some((error, affected)) = reloads.watch_error {
            self.handle_watch_backend_error(&error, &affected);
        }
        for (i, outcome) in reloads.outcomes {
            match outcome {
                Ok(()) => self.touch_panel(i),
                Err(error) => {
                    eprintln!("delgui: watched panel {} could not reload, keeping previous snapshot", title(i));
                    self.error = Some(format!(
                        "Panel {} could not reload: {error} The previous snapshot is still shown; retry Reload from disk when the file is available.",
                        title(i),
                    ));
                }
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
        if self.renders.requested || should_auto_render(resized, typed, self.pair_bytes()) {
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
            let captures = hotkey.take_captures();
            self.apply_global_captures(ctx, captures);
        }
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
        if !self.modal_active() {
            // Reject a huge paste before egui can lay it out or delete the selection.
            input.events.retain(|event| {
                if let egui::Event::Paste(text) | egui::Event::Text(text) = event
                    && text.len() > MAX_PANEL_BYTES
                {
                    self.notice = Some(panel_limit_notice());
                    return false;
                }
                true
            });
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
        self.sync_appearance(ctx);
        if !self.show_settings && self.preferences.commit_ignore() {
            self.touch();
        }
        self.poll();
        self.poll_catalog(ctx);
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
                effective_result_placement(ui.available_width(), self.preferences.settings.result_placement);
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
mod tests;
