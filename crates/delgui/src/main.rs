//! delgui, a GUI frontend for the real delta binary: paste or open two versions,
//! see delta's diff, and merge them a difference at a time.
//!
//! It opens two editable panels by default and up to [`app::MAX_PANELS`]; one is the reference,
//! and each of the others is diffed against it as its own pair. Every render
//! runs `git diff --no-index` over the pair, pipes that patch through delta,
//! and parses delta's ANSI output back into styled spans for egui. Because the
//! real delta draws every line, the user's `[delta]` gitconfig applies. delta
//! is a hard dependency rather than a fallback: [`main`] looks for it and for
//! git before opening a window, and exits with the reason if either is missing.
//! The same binary is git's difftool and, with `--mergetool`, its mergetool;
//! [`usage`] has the recipe.
//!
//! The git and delta subprocesses, the ANSI parser and the hunk arithmetic live
//! in [`delgui_core`], which has no GUI dependency. This crate is the egui
//! frontend over it: [`app`] coordinates document state and the frame loop, [`render`]
//! places parsed lines by arithmetic and shapes only the rows near the
//! viewport, [`theme`], [`fonts`] and [`ui`] are how it looks, [`keys`] is the
//! single keymap, [`settings`] is what survives a restart, [`desktop`] asks for
//! files, the clipboard and a drag's position, which `pointer` finds on macOS, and
//! [`hotkey`] and `menu` handle the system-wide paste shortcut and macOS Quit requests.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod cli;
mod desktop;
/// Compiled only for tests: it exists to generate `docs/reference.md` and to
/// fail when the code it documents moves out from under it.
#[cfg(test)]
mod docs;
mod fonts;
mod grid;
mod hotkey;
mod keys;
#[cfg(target_os = "macos")]
mod menu;
#[cfg(all(target_os = "macos", not(test)))]
mod pointer;
mod render;
mod settings;
mod theme;
mod ui;

use std::io::{IsTerminal as _, Write as _};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use delgui_core::config::{self, DeltaConfig};
use delgui_core::delta::{self, DEFAULT_TAB_WIDTH, Delta, DeltaError};

use app::Catalogs;
use cli::{Command, Inputs};

/// What `git config` needs to make delgui Git's diff and merge tool.
///
/// One copy, printed by `--help` and `docs/reference.md`, and checked against
/// `docs/git.md`: the README's copy once carried a `difftool.prompt false` the
/// others did not, and that setting changes every difftool, not only this one.
const GIT_SETUP: &str = "\
git config --global diff.tool delgui
git config --global difftool.delgui.cmd 'delgui -- \"$LOCAL\" \"$REMOTE\"'
git config --global merge.tool delgui
git config --global mergetool.delgui.cmd \\
    'delgui --mergetool \"$BASE\" \"$LOCAL\" \"$REMOTE\" \"$MERGED\"'
git config --global mergetool.delgui.trustExitCode true
";

/// A function rather than a `const`, because the two chords in it are written
/// the way this platform writes them -- the rule `keys::chord` applies in the
/// app, where a `⌘` on Linux names a key that keyboard does not have.
fn usage() -> String {
    let (major, minor) = delta::MINIMUM_VERSION;
    let (git_major, git_minor) = delta::MINIMUM_GIT_VERSION;
    format!(
        "\
delgui — paste two versions, see the real delta diff, merge them a click at a time

  delgui [OPTIONS] [--] [FILE]...
  delgui --mergetool BASE LOCAL REMOTE MERGED

  delgui                       two empty panels to paste into
  delgui old.rs new.rs         compare two files
  delgui --combine a.rs b.rs   build one version from both, a difference at a time

  --paste       load the clipboard into the first panel
  --combine     start a result panel, seeded from the first input panel
  --watch       re-diff when a file given here changes on disk
  --hotkey      capture with {hotkey} from another app while delgui is running
                Linux requires an X11 desktop. In delgui, use {paste} to paste into a fresh panel.
  --mergetool   resolve a conflict for git using exactly four literal paths
  --            treat all following arguments as files, even if they start with -
  --version     print the version and exit
  -h, --help    this message

Needs delta {major}.{minor} or newer and Git {git_major}.{git_minor} or newer (with named pipe support). Both are looked for on
PATH, then where Homebrew, MacPorts, Cargo and ~/.local/bin install them. Rendering is done by the real
delta binary, so your [delta] gitconfig applies.

Drop files on the window to open them (not on Wayland). In the app, {help} or the
? button lists every keyboard shortcut.

As git's diff and merge tool:

{git}
Documentation: {docs}
",
        hotkey = hotkey::LABEL,
        paste = keys::paste_panel_label(),
        help = keys::help_label(),
        git = GIT_SETUP.lines().map(|line| format!("  {line}\n")).collect::<String>(),
        docs = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/v", env!("CARGO_PKG_VERSION"), "/docs/README.md"),
    )
}

/// How a run ended, which is all that decides what Git is told.
enum End {
    /// `--help` or `--version` answered, or the window was closed. `merged` is
    /// whether Git's file holds the merge, and `None` outside a merge for Git.
    Done { merged: Option<bool> },
    /// The arguments make no sense. Holds what is wrong with them.
    Misused(String),
    /// delta or Git is missing or not usable.
    CannotStart(DeltaError),
    /// The system gave delgui no window, or took it away. Carries `merged`
    /// so an already-saved Git merge does not lose its exit status on teardown.
    NoWindow { error: eframe::Error, merged: Option<bool> },
}

impl End {
    /// The exit status. Git stages the file it handed over only on a zero exit,
    /// and only with `trustExitCode`, so nothing but a finished merge may end a
    /// `--mergetool` run with 0.
    ///
    /// `App::on_exit` asks [`app::mergetool_exit_status`] too, for the case that
    /// macOS ends the loop without returning to [`main`].
    fn status(&self) -> i32 {
        match self {
            Self::Done { merged } => app::mergetool_exit_status(*merged).unwrap_or(0),
            Self::Misused(_) => 2,
            Self::CannotStart(_) => 1,
            Self::NoWindow { merged: Some(true), .. } => 0,
            Self::NoWindow { .. } => 1,
        }
    }

    /// Say why on stderr, if there is something to say.
    fn explain(&self) {
        match self {
            Self::Done { .. } => {}
            Self::Misused(message) => {
                let _ = writeln!(std::io::stderr(), "delgui: {message}\nRun `delgui --help` for usage.");
            }
            Self::CannotStart(error) => explain_failed_start(error),
            Self::NoWindow { error, .. } => {
                let _ = writeln!(std::io::stderr(), "delgui: {error}");
            }
        }
    }
}

fn main() {
    let end = run();
    end.explain();
    std::process::exit(end.status());
}

fn run() -> End {
    let (inputs, watch, want_hotkey) = match cli::parse(std::env::args_os().skip(1)) {
        Ok(Command::Help) => {
            let _ = write!(std::io::stdout(), "{}", usage());
            return End::Done { merged: None };
        }
        Ok(Command::Version) => {
            let _ = writeln!(std::io::stdout(), "delgui {}", env!("CARGO_PKG_VERSION"));
            return End::Done { merged: None };
        }
        Ok(Command::Open { inputs, watch, hotkey }) => (inputs, watch, hotkey),
        Err(message) => return End::Misused(message),
    };
    #[cfg(target_os = "macos")]
    menu::install();
    let mut launch = launch(inputs, watch, desktop::clipboard_text);

    // delta is a hard dependency by design: if it is missing we say so rather
    // than quietly rendering a worse diff ourselves. Git is one too, and for the
    // same reason -- every render runs `git diff --no-index` before delta sees
    // anything -- so it is asked for here rather than discovered by a diff that
    // fails on every keystroke.
    let (delta, catalogs) = match check_programs() {
        Ok(found) => found,
        Err(error) => return End::CannotStart(error),
    };

    let resolved = launch.mergetool.as_ref().map(|tool| Arc::clone(&tool.resolved));
    let settings_file = eframe::storage_dir("delgui").map(|dir| dir.join("app.ron"));
    let outcome = eframe::run_native(
        "delgui",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([1240.0, 860.0])
                .with_min_inner_size([720.0, 480.0])
                .with_app_id("delgui")
                .with_title("delgui"),
            persistence_path: settings_file.as_deref().map(settings::window_storage_path),
            ..Default::default()
        },
        Box::new(move |cc| {
            #[cfg(target_os = "macos")]
            menu::connect(&cc.egui_ctx);
            let settings = launch.load_settings(settings_file);
            // Fonts before the theme: the type scale names a font family that
            // only exists once the faces are registered.
            cc.egui_ctx.set_fonts(settings.font_set(DEFAULT_TAB_WIDTH).definitions());
            theme::install(&cc.egui_ctx, settings.ui_pt, settings.mono_pt);
            cc.egui_ctx.set_theme(settings.theme.preference());
            launch.hotkey = want_hotkey.then(|| hotkey::Hotkey::register(cc).map_err(|reason| {
                let message = hotkey::unavailable_message(&reason);
                let _ = writeln!(std::io::stderr(), "delgui: {message}");
                message
            }));
            Ok(Box::new(app::App::new(delta, catalogs, settings, launch)))
        }),
    );
    let merged = resolved.map(|resolved| resolved.load(Ordering::Relaxed));
    match outcome {
        Ok(()) => End::Done { merged },
        Err(error) => End::NoWindow { error, merged },
    }
}

/// What the command line asks of the window. `clipboard` is read only if it asks for that.
fn launch(inputs: Inputs, watch: bool, clipboard: impl FnOnce() -> Option<String>) -> app::Launch {
    let (files, merged, paste, combine) = match inputs {
        Inputs::Panels { files, paste, combine } => (files, None, paste, combine),
        Inputs::Merge { files, merged } => (files.into(), Some(merged), false, false),
    };
    let pasted = paste.then(clipboard);
    app::Launch {
        // Asked for and not possible, which the window says: the flag would
        // otherwise be dropped without a word, and the first file would sit in the
        // panel the paste was meant for.
        paste_skipped: pasted == Some(None),
        preload: pasted.flatten(),
        files,
        watch,
        combine,
        mergetool: merged.map(|merged| app::MergeTool { merged, resolved: Arc::default() }),
        ..app::Launch::default()
    }
}

/// Ask delta and Git everything the window has to know before it opens.
fn check_programs() -> Result<(Delta, Catalogs), DeltaError> {
    let path = Delta::locate();
    side_by_side(
        || Delta::discover_at(&path),
        delta::require_git,
        || Delta::syntax_themes_at(&path),
        || config::discover(None),
    )
}

/// Run the four checks at the same time. Each one starts a program and waits for
/// it, and none of them needs to know what another found.
///
/// # Errors
///
/// What is wrong with delta, or else with Git, whichever was noticed first. The
/// two lists can fail without keeping the window from opening.
fn side_by_side(
    delta: impl FnOnce() -> Result<Delta, DeltaError> + Send,
    git: impl FnOnce() -> Result<(), DeltaError> + Send,
    themes: impl FnOnce() -> Result<Vec<(String, bool)>, DeltaError> + Send,
    config: impl FnOnce() -> Result<DeltaConfig, DeltaError> + Send,
) -> Result<(Delta, Catalogs), DeltaError> {
    let join_err = |what: &str| {
        DeltaError::Io(std::io::Error::other(format!("{what} startup check panicked")))
    };
    std::thread::scope(|scope| {
        let (delta, git, themes) = (scope.spawn(delta), scope.spawn(git), scope.spawn(themes));
        let config = config();
        let delta = delta.join().unwrap_or_else(|_| Err(join_err("delta")));
        let git = git.join().unwrap_or_else(|_| Err(join_err("git")));
        let themes = themes.join().unwrap_or_else(|_| Err(join_err("themes")));
        let delta = delta?;
        git?;
        Ok((delta, Catalogs { themes, config }))
    })
}

/// Say why, where someone is looking: always on stderr, and in a dialog for
/// someone who double-clicked the app and has no terminal to read it in.
///
/// Only then, because the dialog is a system-wide alert. macOS draws it from
/// its notification agent on whichever display is active and gives it the
/// keyboard, so from a shell it interrupts whatever is being typed elsewhere
/// to repeat a sentence the terminal already shows -- once per file under
/// `git difftool`.
fn explain_failed_start(error: &DeltaError) {
    let _ = writeln!(std::io::stderr(), "delgui: {error}");
    if !std::io::stderr().is_terminal() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("delgui can’t start")
            .set_description(error.to_string())
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Condvar, Mutex, mpsc};
    use std::time::Duration;

    use super::*;

    /// Git stages the file on a zero exit, conflict markers and all. A closed
    /// window without a saved merge is a real answer, "not resolved".
    #[test]
    fn git_hears_of_a_resolved_conflict_only_after_a_saved_merge() {
        assert_eq!(End::Done { merged: Some(true) }.status(), 0);
        assert_eq!(
            End::NoWindow {
                error: eframe::Error::AppCreation("display lost".into()),
                merged: Some(true),
            }
            .status(),
            0,
            "an already-saved merge keeps exit 0 even if window teardown fails",
        );
        for (end, status) in [
            (End::Done { merged: Some(false) }, 1),
            (End::CannotStart(DeltaError::NotFound), 1),
            (End::NoWindow { error: eframe::Error::AppCreation("no display".into()), merged: None }, 1),
            (End::NoWindow { error: eframe::Error::AppCreation("no display".into()), merged: Some(false) }, 1),
            (End::Misused("too few files".into()), 2),
        ] {
            assert_eq!(end.status(), status);
        }
        assert_eq!(End::Done { merged: None }.status(), 0, "outside a merge, closing the window is no failure");
    }

    #[test]
    fn a_panicking_startup_check_becomes_an_error() {
        let out = side_by_side(
            || panic!("boom"),
            || Ok(()),
            || Ok(Vec::new()),
            || Ok(DeltaConfig::default()),
        );
        assert!(matches!(out, Err(DeltaError::Io(_))));
    }

    /// A flag that is understood and then forgotten is worse than an unknown one:
    /// nobody is told.
    #[test]
    fn what_the_command_line_asks_for_reaches_the_window() {
        let launch = |args: &[&str], clipboard: Option<&str>| {
            let command = cli::parse(args.iter().map(Into::into));
            let Ok(Command::Open { inputs, watch, .. }) = command else { panic!("{args:?}: {command:?}") };
            launch(inputs, watch, || clipboard.map(str::to_owned))
        };
        let paths = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();

        let all = launch(&["--watch", "--combine", "--paste", "a", "b"], Some("copied"));
        assert!(all.watch && all.combine && !all.paste_skipped && all.mergetool.is_none());
        assert_eq!((all.preload.as_deref(), all.files), (Some("copied"), paths(&["a", "b"])));

        let none = launch(&["a"], Some("copied"));
        assert!(!none.watch && !none.combine && !none.paste_skipped);
        assert_eq!((none.preload, none.files), (None, paths(&["a"])), "nobody asked for the clipboard");

        let empty = launch(&["--paste"], None);
        assert!(empty.paste_skipped && empty.preload.is_none());

        let merge = launch(&["--mergetool", "base", "local", "remote", "merged"], Some("copied"));
        assert_eq!(merge.files, paths(&["base", "local", "remote"]));
        assert_eq!(merge.mergetool.map(|tool| tool.merged), Some("merged".into()));
    }

    fn some_delta() -> Delta {
        Delta { path: "delta".into(), version: (0, 18, 2), version_string: "delta 0.18.2".into() }
    }

    /// Each takes about as long as a program takes to start, so one after another
    /// they would hold up the window four times.
    #[test]
    fn the_checks_before_the_window_opens_run_at_the_same_time() {
        let (running, another) = (Mutex::new(0), Condvar::new());
        let until_all_run = || {
            let mut running = running.lock().unwrap();
            *running += 1;
            another.notify_all();
            let wait = another.wait_timeout_while(running, Duration::from_secs(20), |running| *running < 4);
            assert!(!wait.unwrap().1.timed_out(), "one check waited for another to finish");
        };
        let found = side_by_side(
            || { until_all_run(); Ok(some_delta()) },
            || { until_all_run(); Ok(()) },
            || { until_all_run(); Ok(vec![("GitHub".into(), false)]) },
            || { until_all_run(); Ok(DeltaConfig::default()) },
        );
        assert!(found.is_ok());
    }

    #[test]
    fn a_problem_with_delta_is_reported_before_one_with_git() {
        // Git's problem is known first.
        let (git_failed, hears_of_it) = mpsc::channel();
        let both = side_by_side(
            move || { hears_of_it.recv().unwrap(); Err(DeltaError::NotFound) },
            move || { git_failed.send(()).unwrap(); Err(DeltaError::GitNotFound) },
            || Err(DeltaError::NotFound),
            || Err(DeltaError::GitNotFound),
        );
        assert!(matches!(both, Err(DeltaError::NotFound)));

        let git = side_by_side(
            || Ok(some_delta()), || Err(DeltaError::GitNotFound), || Ok(Vec::new()), || Ok(DeltaConfig::default()),
        );
        assert!(matches!(git, Err(DeltaError::GitNotFound)));

        let lists = side_by_side(
            || Ok(some_delta()), || Ok(()), || Err(DeltaError::NotFound), || Err(DeltaError::GitNotFound),
        );
        assert!(lists.is_ok_and(|(_, lists)| lists.themes.is_err() && lists.config.is_err()));
    }

    #[test]
    fn the_checks_ask_the_installed_programs() {
        let (delta, catalogs) = check_programs().expect("this test requires `delta` and `git` on PATH");
        assert_eq!(delta.path, Delta::discover().unwrap().path);
        assert!(!catalogs.themes.unwrap().is_empty());
        assert!(catalogs.config.is_ok());
    }

    /// A flag the parser accepts and `--help` never mentions is a flag nobody
    /// finds. Whole words, because a substring test passes `-h` on the strength
    /// of `--hotkey`.
    #[test]
    fn usage_names_every_flag() {
        let usage = super::usage();
        let words: Vec<&str> = usage.split(|c: char| c.is_whitespace() || c == ',').collect();
        for flag in super::cli::flags() {
            assert!(words.contains(&flag), "--help does not mention {flag}:\n{usage}");
        }
    }

    /// The pages on `main` can describe an option or a button this copy does
    /// not have, so the link names the tag the release was built from.
    #[test]
    fn the_help_links_to_the_pages_of_this_version() {
        let page = "docs/README.md";
        let link = format!("/blob/v{}/{page}", env!("CARGO_PKG_VERSION"));
        assert!(super::usage().contains(&link), "--help does not link to {link}");
        assert!(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(page).is_file());
    }
}
