//! delgui, a GUI frontend for the real delta binary: paste or open two versions,
//! see delta's diff, and merge them a difference at a time.
//!
//! It opens two editable panels by default and up to six; one is the reference,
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
//! frontend over it: [`app`] holds all state and the frame loop, [`render`]
//! places parsed lines by arithmetic and shapes only the rows near the
//! viewport, [`theme`], [`fonts`] and [`ui`] are how it looks, [`keys`] is the
//! single keymap, [`settings`] is what survives a restart, and [`hotkey`] and
//! [`menu`] reach past the window into the platform -- a system-wide paste
//! shortcut and the macOS Quit item.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
/// Compiled only for tests: it exists to generate `docs/reference.md` and to
/// fail when the code it documents moves out from under it.
#[cfg(test)]
mod docs;
mod fonts;
mod hotkey;
mod keys;
mod menu;
mod render;
mod settings;
mod theme;
mod ui;

use std::io::IsTerminal as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use delgui_core::delta::{self, Delta, DeltaError};

/// What `git config` needs to make delgui Git's diff and merge tool.
///
/// One copy, printed by `--help` and `docs/reference.md`, and checked against
/// `docs/git.md`: the README's copy once carried a `difftool.prompt false` the
/// others did not, and that setting changes every difftool, not only this one.
const GIT_SETUP: &str = "\
git config --global diff.tool delgui
git config --global difftool.delgui.cmd 'delgui \"$LOCAL\" \"$REMOTE\"'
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
    format!(
        "\
delgui — paste two versions, see the real delta diff, merge them a click at a time

  delgui [OPTIONS] [FILE]...

  delgui                       two empty panels to paste into
  delgui old.rs new.rs         compare two files
  delgui --combine a.rs b.rs   build one version from both, a difference at a time

  --paste       load the clipboard into the first panel
  --combine     start a result panel, seeded from the first input panel
  --watch       re-diff when a file given here changes on disk
  --hotkey      capture with {hotkey} from another app while delgui is running
                Linux requires an X11 desktop. In delgui, use {paste} to paste into a fresh panel.
  --mergetool   resolve a conflict for git: BASE LOCAL REMOTE MERGED
  --version     print the version and exit
  -h, --help    this message

Needs delta {major}.{minor} or newer and git on PATH. Rendering is done by the
real delta binary, so your [delta] gitconfig applies.

Drop a file onto a panel to load it there. In the app, {help} or the ? button
lists every keyboard shortcut.

As git's diff and merge tool:

{git}
Documentation: {docs}
",
        hotkey = hotkey::LABEL,
        paste = keys::paste_panel_label(),
        help = keys::help_label(),
        git = GIT_SETUP.lines().map(|line| format!("  {line}\n")).collect::<String>(),
        docs = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/docs/README.md"),
    )
}

const FLAGS: [&str; 8] = [
    "--paste",
    "--combine",
    "--watch",
    "--hotkey",
    "--mergetool",
    "--version",
    "--help",
    "-h",
];

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{}", usage());
        return Ok(());
    }
    // Before delta is looked for: a version query has to answer on a machine
    // that cannot run the app, which is when someone is most likely to ask.
    if args.iter().any(|a| a == "--version") {
        println!("delgui {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    // Silently ignoring an unknown flag means `--wach` starts an app that does
    // not watch and never says why.
    if let Some(bad) = args
        .iter()
        .find(|a| a.starts_with('-') && !FLAGS.contains(&a.as_str()))
    {
        eprintln!("delgui: unknown option {bad}\n");
        eprint!("{}", usage());
        std::process::exit(2);
    }
    let flag = |name: &str| args.iter().any(|a| a == name);
    let pasted = flag("--paste").then(clipboard_text);
    // Asked for and not possible, which the window says: the flag would
    // otherwise be dropped without a word, and the first file would sit in the
    // panel the paste was meant for.
    let paste_skipped = pasted == Some(None);
    let preload = pasted.flatten();
    // Positional paths mirror `delta A B`, so the app is a drop-in for the
    // shell invocation as well as a paste target.
    let files: Vec<std::path::PathBuf> = args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .map(std::path::PathBuf::from)
        .collect();

    // delta is a hard dependency by design: if it is missing we say so rather
    // than quietly rendering a worse diff ourselves. Git is one too, and for the
    // same reason -- every render runs `git diff --no-index` before delta sees
    // anything -- so it is asked for here rather than discovered by a diff that
    // fails on every keystroke.
    let delta = Delta::discover().unwrap_or_else(cannot_start);
    delta::require_git().unwrap_or_else(cannot_start);

    let want_hotkey = flag("--hotkey");
    let watch = flag("--watch");
    let combine = flag("--combine");
    // Git's four, in git's order. Refused rather than guessed at: a merge tool
    // that took the wrong file for the ancestor would produce a plausible merge
    // of the wrong two things.
    let mergetool = flag("--mergetool").then(|| {
        let [base, local, remote, merged] = files.as_slice() else {
            eprintln!(
                "delgui: --mergetool needs exactly four files — BASE LOCAL REMOTE MERGED, \
                 which is what git passes.\n"
            );
            eprint!("{}", usage());
            std::process::exit(2);
        };
        (
            [base.clone(), local.clone(), remote.clone()],
            merged.clone(),
        )
    });
    let resolved = Arc::new(AtomicBool::new(false));
    // Only the three inputs become panels; the fourth is where the answer goes.
    let files = match &mergetool {
        Some((inputs, _)) => inputs.to_vec(),
        None => files,
    };
    let mergetool = mergetool.map(|(_, merged)| app::MergeTool {
        merged,
        resolved: Arc::clone(&resolved),
    });
    let in_mergetool = mergetool.is_some();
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
            let settings::Loaded { settings, original, notices } =
                settings::Settings::load(settings_file.as_deref());
            // Fonts before the theme: the type scale names a font family that
            // only exists once the faces are registered.
            cc.egui_ctx.set_fonts(fonts::definitions(
                settings.ui_font.as_ref(),
                settings.ui_font_strong.as_ref(),
                settings.mono_font.as_ref(),
            ));
            theme::install(&cc.egui_ctx, settings.ui_pt, settings.mono_pt);
            cc.egui_ctx.set_theme(settings.theme.preference());
            let hotkey = want_hotkey.then(|| hotkey::Hotkey::register(cc).map_err(|reason| {
                let message = hotkey::unavailable_message(&reason);
                eprintln!("delgui: {message}");
                message
            }));
            Ok(Box::new(app::App::new(
                delta,
                settings,
                app::Launch {
                    preload,
                    paste_skipped,
                    notices,
                    settings_file,
                    settings_before_repairs: Some(original),
                    files,
                    watch,
                    combine,
                    mergetool,
                    hotkey,
                },
            )))
        }),
    );
    // Git stages the file it handed over only on a zero exit, and only with
    // `trustExitCode`. Closing the window without writing the merge is a real
    // answer -- "not resolved" -- and has to be reported as one. `App::on_exit`
    // asks the same function, for the macOS quit that never gets back here.
    if let Some(status) = app::mergetool_exit_status(in_mergetool.then(|| resolved.load(Ordering::Relaxed))) {
        outcome?;
        std::process::exit(status);
    }
    outcome
}

/// Say why, where someone is looking: always on stderr, and in a dialog for
/// someone who double-clicked the app and has no terminal to read it in.
///
/// Only then, because the dialog is a system-wide alert. macOS draws it from
/// its notification agent on whichever display is active and gives it the
/// keyboard, so from a shell it interrupts whatever is being typed elsewhere
/// to repeat a sentence the terminal already shows -- once per file under
/// `git difftool`.
fn cannot_start<T>(error: DeltaError) -> T {
    eprintln!("delgui: {error}");
    if !std::io::stderr().is_terminal() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("delgui can’t start")
            .set_description(error.to_string())
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
    std::process::exit(1);
}

/// The clipboard's contents as text, or `None` if the clipboard cannot be
/// opened or holds no text.
///
/// Every failure folds into `None` because both callers -- `--paste` at launch
/// and pasting into a fresh panel -- have the same answer to all of them: there
/// is nothing to paste. Both say so; the second points at dropping a file.
pub fn clipboard_text() -> Option<String> {
    pasteable(arboard::Clipboard::new().ok()?.get_text().ok()?)
}

/// Text worth pasting, which the empty string is not.
///
/// An emptied clipboard does not read as "no text": arboard answers
/// `Ok("")` after `pbcopy </dev/null`. Passed on as text, that skipped the
/// paste without the notice that says it was skipped.
fn pasteable(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_emptied_clipboard_holds_no_text_to_paste() {
        assert_eq!(super::pasteable(String::new()), None);
        assert_eq!(super::pasteable(" \n".into()).as_deref(), Some(" \n"));
    }

    /// A flag the parser accepts and `--help` never mentions is a flag nobody
    /// finds. Whole words, because a substring test passes `-h` on the strength
    /// of `--hotkey`.
    #[test]
    fn usage_names_every_flag() {
        let usage = super::usage();
        let words: Vec<&str> = usage.split(|c: char| c.is_whitespace() || c == ',').collect();
        for flag in super::FLAGS {
            assert!(words.contains(&flag), "--help does not mention {flag}:\n{usage}");
        }
    }
}
