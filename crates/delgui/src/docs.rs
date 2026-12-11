//! `docs/reference.md`, built from the code it documents.
//!
//! The README went stale one commit after it was written, which is the ordinary
//! fate of a second copy of a fact. So the reference is not a second copy: every
//! chord, default, flag and limit in it is read out of the thing that defines
//! it, and the prose that cannot be -- what an option is *for* -- is guarded by
//! the compiler instead. Each `describe_*` below is an exhaustive `match` with
//! no wildcard arm, and the two `let … = …` destructurings name every field, so
//! adding an `Action`, an enum variant, a `Settings` field or an `Options` field
//! fails to compile until it has been documented.
//!
//! It is ordered by what a user is trying to do, with how delgui drives Git and
//! delta kept to an appendix at the end. What is left is the file itself, which
//! `tests::reference_is_current` pins. The hand-written pages beside it cannot
//! be generated, but the facts they cannot help restating can be checked:
//! `tests::hand_written_docs_name_real_chords` holds every `<kbd>` in them to
//! the keymap, and `docs/git.md`'s Git recipe is held to the one `--help`
//! prints.
//!
//! Nothing here may touch the environment. `Delta::discover` would bake the
//! local delta version into the document and `config::discover` the local
//! gitconfig, and then the golden file could only ever match on the machine that
//! wrote it. Defaults that genuinely differ by platform -- the interface font is
//! macOS's system font and egui's bundled stack everywhere else -- are described
//! rather than printed, and a chord is printed in both spellings.

use std::fmt::Write as _;

use delgui_core::delta::{
    Appearance, DeltaError, Granularity, MINIMUM_VERSION, Options, PROCESS_LIMITS,
    TIMEOUT_PER_MEGABYTE, WRAP_MAX_LINES, Whitespace,
};
use delgui_core::merge::HUNK_LABEL;

use crate::app;
use crate::hotkey;
use crate::keys::{self, Action};
use crate::settings::{self, Context, MONO_PT, ResultPlacement, Settings, ThemeChoice, UI_PT};

/// Where the generated file lives, relative to the workspace root.
pub const PATH: &str = "docs/reference.md";

/// What each command-line flag does. Keyed on `crate::cli::flags`, and
/// `tests::every_flag_is_documented` fails if one is added without a row.
fn describe_flag(flag: &str) -> Option<(&'static str, &'static str)> {
    Some(match flag {
        "--paste" => (
            "",
            "Load the clipboard into the first panel at startup. If the clipboard holds no text, nothing is loaded and the window says so.",
        ),
        "--combine" => (
            "",
            "Start with a result panel, seeded from the first input panel, ready to take differences into. With `--paste`, non-empty clipboard text takes that first panel before any file does.",
        ),
        "--watch" => (
            "",
            "Follow every file given on the command line, so a save on disk reloads its panel and updates the comparison. The panel header shows when following is active, paused by your edits, or a reload failed.",
        ),
        "--hotkey" => (
            "",
            "Turn on [clipboard capture from other apps](#clipboard-capture-from-other-apps), on macOS or in a Linux X11 session. If the shortcut cannot be registered, the window says so.",
        ),
        "--mergetool" => (
            "BASE LOCAL REMOTE MERGED",
            "Resolve a merge conflict for Git. All four arguments are literal paths in Git’s order. See [Use with Git](#use-with-git).",
        ),
        "--" => ("", "Read every remaining argument as a file path, including names such as `--help`."),
        "--version" => (
            "",
            "Print `delgui` and its version to stdout and exit 0, without looking for delta or Git.",
        ),
        "--help" => ("", "Print usage to stdout and exit 0."),
        "-h" => ("", "Same as `--help`."),
        _ => return None,
    })
}

/// What each keyboard action does, beyond the few words the help overlay has
/// room for. Printed after that label, so it does not repeat it, and empty where
/// the label says everything. Exhaustive on purpose: a new `Action` must be
/// documented before it compiles.
fn describe_action(action: Action) -> &'static str {
    match action {
        Action::OpenFile => "If the result is on screen, choose an input panel's tab first.",
        Action::CloseWindow => "Unsaved panel or result text is confirmed first.",
        Action::Quit => {
            "Unsaved panel or result text is confirmed first, as when closing the window. On macOS, Quit in the application menu asks too, where by default that menu item would end the app without asking."
        }
        Action::Compare => {
            "Re-reads any untouched file-backed panels from disk first, like the **Compare** button. This is also how to compare panels over the [automatic comparison](#limits) limit."
        }
        Action::Find => {
            "Searches the rendered rows for literal, case-sensitive text. Pressed again while the bar is open, it selects the query so typing replaces it. Return moves to the next match and Shift+Return moves back without leaving the field. The count also names the context it searched. After a miss in Changes only or Some context, when no result is being built, **Search whole file** switches the Show setting to Whole file and repeats the query. Esc closes Find."
        }
        Action::NextMatch => "Wraps at the end.",
        Action::PreviousMatch => "Wraps at the start.",
        Action::NextChange => {
            "Works in every comparison, not only while building a result. When context joins several changes into one block, the counter also says how many changes the blocks hold; in Whole file view there is a single block."
        }
        Action::PreviousChange => "",
        Action::AddPanel => "An empty one, up to the [panel limit](#limits).",
        Action::RemovePanel => "Asks first if it holds unsaved text.",
        Action::PasteIntoNewPanel => "Into the first empty panel, adding one if all are occupied and there is room. Its comparison is then shown, unless it is the baseline. Works while you are typing in a panel, too: the text goes to the fresh panel, not the focused one.",
        Action::ShowDiff(_) => {
            "Against the baseline. One shortcut per panel, matching the panel limit."
        }
        Action::MakeReference => {
            "Every other panel is then compared against it."
        }
        Action::SwapSides => {
            "Compares the same two panels the other way round: the baseline and the candidate on screen exchange places, so what was removed is now added. Not available while a result is being built, where the baseline is the result itself."
        }
        Action::ToggleSideBySide => "Toggles old and new in two columns instead of one.",
        Action::ToggleLineNumbers => "Toggles line numbers beside each line.",
        Action::ToggleWrap => {
            "Toggles wrapping long lines instead of cutting them off at the column edge."
        }
        Action::ToggleSettings => "Opens or closes the settings drawer.",
        Action::ToggleHelp => "Opens or closes the overlay listing every shortcut and gesture.",
        Action::SaveResult => {
            "The first save asks where, starting in the shared folder of the file-backed inputs when there is one. With `--mergetool` this writes MERGED and answers Git; saving an unchanged starting result there first asks for confirmation."
        }
        Action::SaveResultAs => {
            "Asks where, starting from the result's current file once it has one. With `--mergetool` it is labelled **Export copy…** and starts beside Git's MERGED file with a copy name such as `notes.copy.txt`: choosing anywhere else exports a copy without changing where later saves go or marking the conflict resolved, and choosing MERGED itself writes it and resolves the conflict."
        }
        Action::TakeCurrentDifference => {
            "While building a result, takes the selected difference from the candidate on screen."
        }
        Action::UndoTake => {
            "Ignored while a text field has focus, where it is that field's own undo."
        }
        Action::RedoTake => "",
    }
}

fn describe_context(context: Context) -> &'static str {
    match context {
        Context::Tight => {
            "Only the changed lines, so each independent change is its own difference."
        }
        Context::Normal => "Unchanged lines around each change, as many as Git shows by default.",
        Context::Whole => "The entire file, with the changes marked.",
    }
}

fn describe_whitespace(whitespace: Whitespace) -> (&'static str, &'static str) {
    match whitespace {
        Whitespace::Exact => ("Exact", "Every space is a difference. Git's default."),
        Whitespace::Amount => (
            "Ignore amount",
            "Changed indentation and trailing spaces are not differences, but space added where there was none still is. Git's `-b` (`--ignore-space-change`).",
        ),
        Whitespace::All => (
            "Ignore all",
            "Whitespace is never a difference, indentation included. Git's `-w` (`--ignore-all-space`).",
        ),
    }
}

fn describe_granularity(granularity: Granularity) -> (&'static str, &'static str) {
    match granularity {
        Granularity::Character => (
            "Characters",
            "Only the characters that actually differ are picked out, because a one-character change is the one a reader is most likely to miss. delta's `--word-diff-regex=.`.",
        ),
        Granularity::Word => (
            "Words",
            "A changed word is marked whole. delta's own default, `--word-diff-regex=\\w+`.",
        ),
        Granularity::Line => (
            "Whole lines",
            "Nothing is picked out within a line: removed and added lines are coloured as wholes, the way `diff` has always looked. delta's `--max-line-distance=0`.",
        ),
    }
}

fn describe_theme(theme: ThemeChoice) -> &'static str {
    match theme {
        ThemeChoice::System => "Follow the OS, and keep following it when it changes.",
        ThemeChoice::Light => "Stay light whatever the OS is doing.",
        ThemeChoice::Dark => "Stay dark whatever the OS is doing.",
    }
}

fn describe_placement(placement: ResultPlacement) -> &'static str {
    match placement {
        ResultPlacement::Bottom => {
            "A band under the diff. Costs the diff no width, which is the scarce dimension in a side-by-side view."
        }
        ResultPlacement::Left => {
            "A full-height column on the left, under the same half of the diff the result's own text appears in."
        }
        ResultPlacement::Right => {
            "A full-height column on the right. About eleven columns of diff at a 1600 px window, for the whole result at once."
        }
    }
}

fn describe_appearance(appearance: Appearance) -> &'static str {
    match appearance {
        Appearance::Dark => "`--dark`",
        Appearance::Light => "`--light`",
    }
}

/// Every way starting up or rendering can fail. Exhaustive so a new failure
/// mode cannot be added without saying what the user will see.
fn describe_error(error: &DeltaError) -> (&'static str, &'static str) {
    match error {
        DeltaError::NotFound => (
            "`delta` is not on `PATH`",
            "delgui names two ways to install it, `brew install git-delta` and `cargo install git-delta`, and exits.",
        ),
        DeltaError::TooOld { .. } => (
            "delta is older than the version above",
            "delgui names the version it found and exits.",
        ),
        DeltaError::UnreadableVersion { .. } => (
            "`delta --version` prints something delgui cannot read",
            "delgui exits.",
        ),
        DeltaError::Refused { .. } => (
            "delta refuses the patch",
            "Reported in a banner; the previous diff stays on screen.",
        ),
        DeltaError::GitNotFound => (
            "`git` is not on `PATH`",
            "delgui says so and exits. Every comparison runs `git diff` first, so Git is required, not optional.",
        ),
        DeltaError::GitRefused { .. } => (
            "`git` fails",
            "Fatal at startup if Git cannot read panel buffers; reported in a banner during a render or discovery.",
        ),
        DeltaError::TimedOut { .. } => (
            "delta or Git takes longer than its [timeout](#limits)",
            "The render is stopped and reported, suggesting Changes only or smaller inputs.",
        ),
        DeltaError::OutputTooLarge { .. } => (
            "delta or Git produces more output than its [cap](#limits)",
            "Reported, rather than read into memory.",
        ),
        DeltaError::Cancelled => (
            "the panels change while a render runs",
            "Nothing is reported: that render is abandoned, and a render of the panels as they are now takes its place.",
        ),
        DeltaError::Io(_) => (
            "delta or Git cannot be started, or its output cannot be read",
            "Fatal at startup; reported in a banner during a render.",
        ),
    }
}

fn bytes(n: usize) -> String {
    if n >= 1_000_000 && n.is_multiple_of(1_000_000) {
        format!("{} MB", n / 1_000_000)
    } else if n.is_multiple_of(1024 * 1024) {
        format!("{} MiB", n / (1024 * 1024))
    } else if n >= 1000 && n.is_multiple_of(1000) {
        format!("{} KB", n / 1000)
    } else {
        format!("{n} bytes")
    }
}

/// `text` with its first letter in upper case: the keymap's labels and group
/// names are lower case, because that is how the help overlay draws them.
fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The first binding for `action`, in both spellings, for prose that names it.
fn chord(action: Action) -> (&'static str, &'static str) {
    keys::bindings()
        .into_iter()
        .find(|b| b.action == action)
        .map(|b| (b.mac, b.other))
        .expect("every action the reference names has a binding")
}

/// `action`'s chord as a sentence writes it: macOS, then Linux.
fn both(action: Action) -> String {
    let (mac, other) = chord(action);
    format!("`{mac}` (`{other}` on Linux)")
}

/// The options the appendix prints: what the app builds from `settings`, in a
/// dark window. Everything else a running window adds -- the column count, the
/// language hint, the ticked presets -- is left at the value it starts from,
/// because reading the real ones would mean reading this machine.
fn documented_options(settings: &Settings) -> Options {
    Options {
        appearance: Some(Appearance::Dark),
        ..app::render_options(&app::preferred_options(settings), settings, false)
    }
}

/// The two halves of a render as one shell pipeline, the way the appendix
/// prints it. delta's arguments are wrapped onto continuation lines: on one
/// line they ran to some 270 characters, and one per line would be twenty.
fn pipeline(options: &Options) -> String {
    const COLUMNS: usize = 88;
    // Wide enough that each continued argument lines up under the first.
    const INDENT: &str = "         ";
    let mut delta = String::from("  | delta");
    let mut column = delta.chars().count();
    for arg in options.to_args() {
        let width = arg.chars().count();
        if column + 1 + width > COLUMNS {
            delta.push_str(" \\\n");
            delta.push_str(INDENT);
            column = INDENT.len();
        }
        delta.push(' ');
        delta.push_str(&arg);
        column += 1 + width;
    }
    format!("git {} A B \\\n{delta}", options.git_diff_args().join(" "))
}

/// The whole document.
pub fn reference() -> String {
    let mut d = String::new();
    let s = Settings::default();
    // Named in full rather than with `..`: adding a persisted field must not
    // compile until it appears below.
    let Settings {
        theme,
        ui_font: _,
        ui_font_strong: _,
        mono_font: _,
        ui_pt,
        mono_pt,
        side_by_side,
        line_numbers,
        wrap,
        hunk_headers,
        context,
        whitespace,
        granularity,
        ignore_blank_lines,
        ignore_cr_at_eol,
        ref ignore_matching,
        ref syntax_theme,
        inherit_gitconfig,
        ref features,
        settings_open,
        result_placement,
    } = s;
    // Same contract for the argument builder, over the options the appendix
    // documents -- the ones the app builds from those settings.
    let o = documented_options(&s);
    let Options {
        width,
        side_by_side: _,
        line_numbers: _,
        wrap: _,
        hunk_headers: _,
        marked_hunks: _,
        pin_hunk_structure: _,
        whitespace: _,
        granularity: _,
        ignore_blank_lines: _,
        ignore_cr_at_eol: _,
        ignore_matching: _,
        context: default_context,
        syntax_theme: _,
        appearance: _,
        default_language: _,
        features: _,
        inherit_gitconfig: _,
        working_dir: _,
        extra_args: _,
    } = o.clone();

    let onoff = |b: bool| if b { "on" } else { "off" };
    let by_default = |b: bool| format!("on or off; {} by default", onoff(b));
    let the_default = |is: bool| if is { ", the default" } else { "" };

    d.push_str("<!-- Generated by `crates/delgui/src/docs.rs`. Do not edit by hand. -->\n");
    d.push_str("<!-- Regenerate: DELGUI_BLESS=1 cargo test -p delgui docs:: -->\n\n");
    d.push_str("# delgui reference\n\n");
    d.push_str(
        "Every setting, shortcut, flag and limit in delgui, generated from the source that \
         defines it. New to delgui? Start with the [guide](guide.md). For why it works the way \
         it does, see [research.md](research.md).\n\n",
    );

    // ---- Concepts -----------------------------------------------------------
    let _ = write!(
        d,
        "## Concepts\n\n\
         - **Panel**: an editable text buffer. Type or paste into it, or load a file. delgui \
         opens two, and you can add more up to the limit of {}.\n\
         - **Baseline**: the panel every other panel is compared against. Click a panel's \
         letter to choose it.\n\
         - **Candidate**: a panel compared against the baseline. The candidate on screen is \
         the one whose tab is selected.\n\
         - **Comparison**: the baseline against one candidate. With more than two panels, \
         each comparison has its own tab.\n\
         - **Difference**: one block of changes, as Git reports it (Git calls it a *hunk*). \
         The Show setting decides how much unchanged context surrounds it, and so how many \
         changes one block holds.\n\
         - **Result**: a panel you build from the others with **Combine…** and then save. \
         Creating one makes it the baseline.\n\
         - **Take**: copying one difference into the result, with its **Use B's version** \
         button (named for the candidate on screen).\n\n",
        app::MAX_PANELS
    );

    // ---- Keyboard -----------------------------------------------------------
    let help = chord(Action::ToggleHelp);
    let _ = write!(
        d,
        "## Keyboard\n\n\
         Every shortcut includes ⌘ or Ctrl, so none of them fires while you type into a panel. \
         Plain paste, undo and redo act on the focused text field. Esc closes the help overlay \
         and the find bar. In the app, `{}` (`{}` on Linux) or the **?** button lists every \
         shortcut.\n\n",
        help.0, help.1
    );
    for group in ["file", "compare", "panels", "result", "view"] {
        let _ = writeln!(d, "### {}\n", capitalised(group));
        d.push_str("| macOS | Linux | action |\n| --- | --- | --- |\n");
        let mut seen: Vec<&str> = Vec::new();
        let mut described: Vec<Action> = Vec::new();
        for b in keys::bindings().iter().filter(|b| b.group == group) {
            if seen.contains(&b.mac) {
                continue;
            }
            seen.push(b.mac);
            // A second chord for the same action points at the first rather
            // than repeating its description word for word.
            let details = if described.contains(&b.action) {
                format!("Same as {}.", both(b.action))
            } else {
                described.push(b.action);
                describe_action(b.action).to_owned()
            };
            let label = capitalised(b.describe);
            let action = if details.is_empty() {
                format!("**{label}.**")
            } else {
                format!("**{label}.** {details}")
            };
            let _ = writeln!(d, "| `{}` | `{}` | {action} |", b.mac, b.other);
        }
        d.push('\n');
    }
    let _ = write!(
        d,
        "Extra Shift or Alt modifiers are accepted for `/` and `\\`, which some keyboard layouts \
         need to type them. On macOS layouts that need Option for `\\`, use `{}` for Wrap.\n\n",
        chord(Action::ToggleWrap).0
    );

    d.push_str("### Mouse\n\n| gesture | what it does |\n| --- | --- |\n");
    for row in keys::help_rows().iter().filter(|r| r.group == "mouse") {
        let _ = writeln!(d, "| {} | {} |", row.label, row.describe);
    }
    d.push_str("| `Combine…` | build a result you can take differences into |\n");
    d.push_str("| `Copy diff` | copy the current comparison as a unified diff, including panel names, removed lines (`-`) and added lines (`+`), with the selected context and ignores |\n\n");

    let paste = chord(Action::PasteIntoNewPanel);
    let _ = write!(
        d,
        "### Clipboard capture from other apps\n\n\
         Start delgui with `--hotkey` to capture the clipboard while another app has focus. \
         While delgui is running, press `{}` on macOS or `{}` in a Linux X11 session to bring \
         delgui forward and paste into a fresh panel. The shortcut works only while delgui is \
         running; it cannot start the app.\n\n\
         If the global shortcut is unavailable, including on Wayland, use `{}` on macOS or \
         `{}` on Linux with delgui focused. delgui shows a message if it cannot register the \
         global shortcut.\n\n",
        hotkey::CHORD.0,
        hotkey::CHORD.1,
        paste.0,
        paste.1
    );

    // ---- Settings -----------------------------------------------------------
    let _ = write!(
        d,
        "## Settings\n\n\
         Open the settings drawer with {} or the **Settings** button. Every setting is \
         remembered across restarts; see [Settings file and privacy](#settings-file-and-privacy).\n\n",
        both(Action::ToggleSettings)
    );

    d.push_str("### Appearance\n\n| setting | choice | what it does |\n| --- | --- | --- |\n");
    for t in ThemeChoice::ALL {
        let _ = writeln!(
            d,
            "| Theme | {}{} | {} |",
            t.label(),
            the_default(t == theme),
            describe_theme(t)
        );
    }
    let _ = writeln!(
        d,
        "| Interface | any installed font family; System Font on macOS and Hack (bundled) on \
         Linux by default | The font of labels and controls. A font file that cannot be read is \
         refused when you pick it, because loading it would crash the app a moment later. |"
    );
    let _ = writeln!(
        d,
        "| Interface size | {}–{} pt; {ui_pt} pt by default | The text size of labels and \
         controls. |",
        UI_PT.start(),
        UI_PT.end()
    );
    let _ = writeln!(
        d,
        "| Diff | any installed font family; Hack (bundled) by default | The font of the diff. \
         Measured when you pick it: a family that is not really monospaced is flagged, because \
         delta lays its output out in columns, and so is one without double-width CJK, where \
         lines containing CJK drift. |"
    );
    let _ = writeln!(
        d,
        "| Diff size | {}–{} pt; {mono_pt} pt by default | The text size of the diff, which also \
         decides how many columns fit. |\n",
        MONO_PT.start(),
        MONO_PT.end()
    );
    d.push_str(
        "Theme sets delta's colours as well as the window's, so the diff cannot disagree with \
         the window around it.\n\n",
    );

    d.push_str("### Syntax\n\n| setting | choice | what it does |\n| --- | --- | --- |\n");
    let _ = writeln!(
        d,
        "| Theme | any theme `delta --list-syntax-themes` lists, each labelled light or dark; {} | \
         The colours of the code. Picking a theme made for the other appearance offers a \
         one-click switch to match, rather than leaving a light diff on dark chrome. |\n",
        match syntax_theme {
            Some(t) => format!("{t} by default"),
            None => "by default from your gitconfig, or delta's own default when gitconfig is \
                     off"
                .into(),
        }
    );

    d.push_str(
        "### Differences\n\n\
         These decide what counts as a difference. Whatever is left out is printed beside the \
         difference count, and on the \"no differences\" screen, which would otherwise read as \
         \"these files are the same\" when it means \"the same apart from whitespace\".\n\n",
    );
    d.push_str("| setting | choice | what it does |\n| --- | --- | --- |\n");
    for c in Context::ALL {
        let lines = match c {
            // A million is the argument, not the offer: it is "the whole file".
            Context::Whole => String::new(),
            other => format!(" ({} lines)", other.lines()),
        };
        let _ = writeln!(
            d,
            "| Show | {}{lines}{} | {} |",
            c.label(),
            the_default(c == context),
            describe_context(c)
        );
    }
    for w in [Whitespace::Exact, Whitespace::Amount, Whitespace::All] {
        let (label, meaning) = describe_whitespace(w);
        let _ = writeln!(d, "| Whitespace | {label}{} | {meaning} |", the_default(w == whitespace));
    }
    let _ = writeln!(
        d,
        "| Ignore blank lines | {} | A change that only adds or removes blank lines is not a \
         difference. Git's `--ignore-blank-lines`. |",
        by_default(ignore_blank_lines)
    );
    let _ = writeln!(
        d,
        "| Ignore Windows line endings | {} | A file saved with Windows line endings no longer \
         differs on every line from the same file saved with Unix ones. Git's \
         `--ignore-cr-at-eol`. |",
        by_default(ignore_cr_at_eol)
    );
    let _ = writeln!(
        d,
        "| Ignore lines matching | a regular expression; {} by default | A change whose lines \
         all match, such as a timestamp or a build number, is not a difference. Applied when you \
         press Return or leave the field. Git's `--ignore-matching-lines`. |\n",
        if ignore_matching.is_empty() {
            "empty"
        } else {
            ignore_matching.as_str()
        }
    );
    d.push_str(
        "While a result is being built, all of these except Show are off and Show is Changes \
         only: a take copies a difference's lines exactly, so nothing may be left out of one. \
         Your settings are untouched; see [Forced while building a \
         result](#forced-while-building-a-result).\n\n",
    );

    d.push_str("### delta\n\n| setting | choice | what it does |\n| --- | --- | --- |\n");
    for (g, _) in settings::GRANULARITIES {
        let (label, meaning) = describe_granularity(g);
        let _ = writeln!(d, "| Highlight | {label}{} | {meaning} |", the_default(g == granularity));
    }
    let _ = writeln!(
        d,
        "| Hunk headers | {} | On: delta's header above each difference, a boxed line number \
         unless your gitconfig styles it otherwise. Off: no header, since the panel headers \
         already say what is being compared. While a result is being built, each header is \
         replaced by the control that takes it. |",
        by_default(hunk_headers)
    );
    let _ = writeln!(
        d,
        "| Use my `[delta]` gitconfig | {} | On: your gitconfig's `[delta]` settings and \
         `DELTA_FEATURES` apply, as in your terminal. Off: delta's own defaults, and a diff that \
         does not depend on your gitconfig or on the folder delgui was started in. |",
        by_default(inherit_gitconfig)
    );
    let _ = writeln!(
        d,
        "| Feature presets | one checkbox per `[delta \"name\"]` section, plus anything named in \
         `delta.features`; {} | Later choices take precedence. Unticking every box turns them all off. \
         Turning inheritance off pauses the selection, including across restarts. |\n",
        match features {
            None => "seeded from your gitconfig on first run",
            Some(_) => "an explicit selection",
        }
    );
    d.push_str(
        "Highlight colours part of a changed line and never decides which lines are changed. \
         That is why it is here and not under Differences, and why it stays as you set it while \
         a result is being built.\n\n\
         If your gitconfig turns on side-by-side, or line numbers in the unified view, delta has \
         no flag to turn them off again. So switching one of those off in the toolbar also \
         turns off **Use my `[delta]` gitconfig**, and delgui says so; turning it back on \
         restores the presets you had ticked. Numbers off in side-by-side view, and both \
         positions of Wrap, work either way, because delgui can state them to delta outright.\n\n",
    );

    // ---- Toolbar ------------------------------------------------------------
    d.push_str("## Toolbar\n\n| control | default | what it does |\n| --- | --- | --- |\n");
    d.push_str(
        "| Compare | — | Re-reads untouched file-backed panels and compares now. It reads **Rendering…** \
         while a render runs. |\n",
    );
    let _ = writeln!(
        d,
        "| Side by side | {} | Old and new in two columns, not one. |",
        onoff(side_by_side)
    );
    let _ = writeln!(
        d,
        "| Numbers | {} | Line numbers beside each line. |",
        onoff(line_numbers)
    );
    let _ = writeln!(
        d,
        "| Wrap | {} | Side-by-side view shows up to {WRAP_MAX_LINES} continuations per line and \
         marks longer lines as truncated. Off truncates at the column edge. Unified view scrolls \
         horizontally. |",
        onoff(wrap)
    );
    d.push_str("| + Panel | — | Adds an empty panel. |\n");
    d.push_str("| Settings | — | Opens or closes the settings drawer. |\n");
    d.push_str("| ? | — | Opens or closes the list of shortcuts and gestures. |\n\n");
    d.push_str(
        "There is no width control. delta lays its output out to a number of columns, so \
         delgui works out how many columns of the diff font fit the window and renders again \
         once a resize settles.\n\n",
    );

    // ---- Panel and result controls --------------------------------------------
    d.push_str("## Panel and result controls\n\n");
    d.push_str(
        "### Per-panel\n\n\
         | control | where | what it does |\n| --- | --- | --- |\n\
         | Syntax | the chip in each panel's header | The syntax delta highlights with: the \
         file's extension, a guess from the content, or `prose`, which is left unhighlighted. \
         Click it to enter a file extension such as `rs`, or choose **Detect automatically**. \
         Every panel reaches delta as a snapshot without a file name, so a value you type wins \
         over the file's extension. A comparison uses the candidate's chip, or the baseline's \
         when the candidate has none. |\n\
         | Open… | the panel's ⋯ menu | Loads a file into this panel. |\n\
         | Make baseline | the panel's ⋯ menu, on any panel but the baseline | Compares every \
         other panel against this one. |\n\
         | Reload from disk | the panel's ⋯ menu, file-backed panels only | Reads the file \
         again. |\n\
         | Discard my edits | the panel's ⋯ menu, edited file-backed panels only | Throws away \
         your typing and reloads the file. |\n\
         | Follow changes on disk | the panel's ⋯ menu, file-backed panels only | Reloads and \
         compares again whenever the file is saved. What `--watch` turns on. Not remembered \
         across restarts. |\n\
         | Clear panel | the panel's ⋯ menu | Empties the panel. |\n\
         | Remove panel | the panel's ⋯ menu, with more than two panels | Removes the panel. |\n\n\
         Typing into a file-backed panel marks it edited, and from then on your text, not the \
         file, is what gets compared. The panel header shows tags such as these:\n\n\
         | tag | meaning |\n| --- | --- |\n\
         | BASELINE | Every other panel is compared against this one. |\n\
         | EDITED | The text here no longer matches the file. What you see is what gets \
         compared. |\n\
         | FOLLOWING | Changes saved to this file on disk are reloaded automatically. |\n\
         | FOLLOW PAUSED | Following is paused while this panel has edits, so a disk change \
         cannot overwrite them. |\n\
         | CHANGED ON DISK | The file was written to after you edited this panel. Your text is \
         what gets compared; Discard my edits loads the newer file. |\n\
         | RELOAD FAILED | The file could not be reloaded. The previous snapshot is still here; \
         Reload from disk retries it. |\n\
         | NOT TEXT | Git handed over a file that is not text, so there is nothing to show on \
         this side. |\n\n\
         Language detection leans towards answering \"don't know\": prose is a normal thing to \
         paste, delta renders it fine unhighlighted, and prose sprayed with syntax colour is \
         worse than prose left plain.\n\n",
    );
    d.push_str(
        "### Result panel\n\n\
         The result sits in its own band, with **Save** (**Save…** before the first save) and \
         **Copy**. Its ⋯ menu holds:\n\n\
         - **Save as…**, once the result has a file (**Export copy…** under `--mergetool`)\n\
         - the placement, below\n\
         - the panels to start over from, and **Start empty**\n\
         - **Stop building**, which puts the take controls away and keeps the text\n\
         - **Remove the result panel**, when there are more than two panels\n\n\
         ### Result placement\n\n\
         Which edge of the window the result panel takes. It is forced to Bottom in a window \
         narrower than 760 px.\n\n\
         | placement | what it does |\n| --- | --- |\n",
    );
    for p in ResultPlacement::ALL {
        let _ = writeln!(
            d,
            "| {}{} | {} |",
            p.label(),
            the_default(p == result_placement),
            describe_placement(p)
        );
    }
    d.push_str(
        "\nEach placement remembers its own size, since a height dragged at the bottom is not a \
         width at the side.\n\n",
    );

    // ---- Command line ---------------------------------------------------------
    d.push_str(
        "## Command line\n\n```\ndelgui [OPTIONS] [--] [FILE]...\n\
         delgui --mergetool BASE LOCAL REMOTE MERGED\n```\n\n",
    );
    d.push_str("| flag | what it does |\n| --- | --- |\n");
    for flag in crate::cli::flags() {
        let (takes, what) = describe_flag(flag).unwrap_or(("", "undocumented"));
        let flag = if takes.is_empty() {
            format!("`{flag}`")
        } else {
            format!("`{flag} {takes}`")
        };
        let _ = writeln!(d, "| {flag} | {what} |");
    }
    let _ = write!(
        d,
        "\nOptions may appear between files until `--`. An unknown option such as `--wach`, including \
         a `--flag=value` spelling, prints usage to stderr and exits with status 2. \
         `--mergetool` takes exactly four paths and cannot follow other files or `--paste`.\n\n\
         In an ordinary comparison, files fill panels from the first empty one, adding \
         panels as needed up to the limit of {}; files beyond it are not loaded and the window \
         names them. A file larger than {} is refused, and so is a folder.\n\n",
        app::MAX_PANELS,
        bytes(app::MAX_PANEL_BYTES)
    );

    // ---- Use with Git ---------------------------------------------------------
    let _ = write!(
        d,
        "## Use with Git\n\n\
         These commands make delgui the tool `git difftool` and `git mergetool` open. How each \
         window behaves, and what to do in it, is in [Use delgui with Git](git.md).\n\n\
         ```sh\n{}```\n\n\
         `--mergetool` takes exactly four paths and binds them **by position**, because an empty \
         ancestor is an ordinary both-sides-added conflict and must not be filled in by \
         \"the first empty panel\". BASE, LOCAL and REMOTE become panels; MERGED is the write \
         target and never a panel.\n\n\
         The result is seeded from the ancestor, not from Git's half-merged file — seeding from \
         that would mean diffing against its conflict markers — so each side arrives as \
         differences to take.\n\n",
        crate::GIT_SETUP
    );
    d.push_str(
        "### Exit status\n\n\
         The exit status is the answer Git acts on under `trustExitCode`:\n\n\
         | status | meaning |\n| --- | --- |\n\
         | 0 | MERGED holds the merge. Git stages the file. |\n\
         | 1 | It does not. Git leaves the conflict. |\n\n\
         When MERGED holds the saved result, the status says to close the window to return to \
         Git. Editing the result or changing the saved file on disk updates that status. \
         Quitting unresolved can restore Git's backup over the working file. Use **Save disk copy…** \
         to keep an earlier save or an external edit, and **Export copy…** to keep your result.\n\n",
    );

    // ---- Settings file and privacy ---------------------------------------------
    d.push_str(
        "## Settings file and privacy\n\n\
         delgui remembers your preferences and nothing you compare.\n\n\
         | platform | file |\n| --- | --- |\n\
         | macOS | `~/Library/Application Support/delgui/app.ron` |\n",
    );
    // No Windows row: the app does not build there (`/dev/fd/N`, process
    // groups), and a settings path would advertise a platform it does not support.
    // eframe's `storage_dir` reads `XDG_DATA_HOME` first, when it is absolute.
    d.push_str(
        "| Linux | `~/.local/share/delgui/app.ron`, or `$XDG_DATA_HOME/delgui/app.ron` when that \
         is set |\n\n",
    );
    d.push_str(
        "It is a plain-text RON file, written when you quit and every 30 seconds while delgui \
         runs. Window size and position are kept beside it in `window.ron`.\n\n\
         **To reset every preference**, quit delgui, then delete `app.ron`; delete `window.ron` \
         too to forget the window's size and position. The next start uses the defaults.\n\n",
    );
    d.push_str("| field | holds |\n| --- | --- |\n");
    for (field, holds) in [
        ("theme", "Appearance › Theme"),
        ("ui_font", "Appearance › Interface"),
        ("ui_font_strong", "the heavier cut of the interface font, when its family has one"),
        ("mono_font", "Appearance › Diff"),
        ("ui_pt", "Appearance › Interface size"),
        ("mono_pt", "Appearance › Diff size"),
        ("side_by_side", "Toolbar › Side by side"),
        ("line_numbers", "Toolbar › Numbers"),
        ("wrap", "Toolbar › Wrap"),
        ("hunk_headers", "delta › Hunk headers"),
        ("context", "Differences › Show"),
        ("whitespace", "Differences › Whitespace"),
        ("granularity", "delta › Highlight"),
        ("ignore_blank_lines", "Differences › Ignore blank lines"),
        ("ignore_cr_at_eol", "Differences › Ignore Windows line endings"),
        ("ignore_matching", "Differences › Ignore lines matching"),
        ("syntax_theme", "Syntax › Theme"),
        ("inherit_gitconfig", "delta › Use my `[delta]` gitconfig"),
        ("features", "delta › Feature presets"),
        (
            "settings_open",
            if settings_open {
                "whether the settings drawer was open; it starts open"
            } else {
                "whether the settings drawer was open; it starts closed"
            },
        ),
        ("result_placement", "the result's placement"),
    ] {
        let _ = writeln!(d, "| `{field}` | {holds} |");
    }
    d.push_str(
        "\n**Not saved: panel contents, panel paths, which panel is the baseline, which comparison \
         is shown, per-panel follow flags, the find query, the result, or the undo history.** This \
         is the point rather than an omission — delgui exists partly so that text you would not \
         paste into a web diff can still be diffed, and writing that text to a settings \
         directory every 30 seconds would quietly undo it. Only an explicit Save writes a \
         result to disk.\n\n\
         Unknown and missing fields are tolerated, so an older file keeps working. An unreadable \
         file is backed up as `app.unreadable.ron` (or a numbered copy if that name is taken) \
         before delgui replaces it; the window reports the damage and uses defaults. Text sizes \
         outside the supported range are corrected with a notice, so a hand-edited file cannot \
         produce a window with 2 pt text and no way back to the control that fixes it. Two more \
         repairs happen on load, each announced: a saved syntax theme the installed delta no \
         longer lists is dropped, and a saved feature preset your gitconfig no longer defines is \
         disabled. A font that is missing or no longer readable falls back rather than \
         crashing.\n\n\
         Each save locks, rereads and atomically replaces the file, keeping preferences this \
         window left alone, so two windows do not undo each other's changes.\n\n",
    );

    // ---- Requirements and errors -----------------------------------------------
    let (major, minor) = MINIMUM_VERSION;
    let _ = write!(
        d,
        "## Requirements and errors\n\n\
         | tool | version |\n| --- | --- |\n\
         | `delta` | {major}.{minor} or newer, on `PATH` |\n\
         | `git` | on `PATH` with named pipe support (Git 2.42 or newer) |\n\n\
         delgui looks both up on `PATH` when it starts. There is no setting or environment variable \
         for another location and no bundled copy, and delgui never substitutes a renderer of its own. Git is needed \
         because delgui runs `git diff` itself before every render. See \
         [install.md](install.md#install-delta) to install delta, and \
         [why a copy started from Finder may not find it](install.md#start-delgui-from-a-terminal-on-macos).\n\n\
         If either is missing or unsupported, delgui prints why to stderr and exits 1. Started without a \
         terminal, it shows the same message in a dialog.\n\n"
    );
    d.push_str("| condition | what happens |\n| --- | --- |\n");
    // One of each variant, so the exhaustive match above is actually reached.
    for e in [
        DeltaError::NotFound,
        DeltaError::TooOld {
            found: String::new(),
        },
        DeltaError::UnreadableVersion {
            output: String::new(),
        },
        DeltaError::Refused {
            code: None,
            message: String::new(),
        },
        DeltaError::GitNotFound,
        DeltaError::GitRefused {
            code: None,
            message: String::new(),
        },
        DeltaError::TimedOut {
            program: "",
            after: PROCESS_LIMITS.timeout,
        },
        DeltaError::OutputTooLarge {
            program: "",
            stream: "",
            limit: 0,
        },
        DeltaError::Cancelled,
        DeltaError::Io(std::io::Error::other("")),
    ] {
        let (what, then) = describe_error(&e);
        let _ = writeln!(d, "| {what} | {then} |");
    }
    d.push('\n');

    // ---- Limits ---------------------------------------------------------------
    d.push_str("## Limits\n\n| limit | value | why |\n| --- | --- | --- |\n");
    let _ = writeln!(
        d,
        "| Panels | {} | delta compares two things at a time; more panels means more \
         comparisons against one baseline, and past a handful the columns are too narrow to read. |",
        app::MAX_PANELS
    );
    let _ = writeln!(
        d,
        "| Panel size | {} | Beyond this delta is the bottleneck: about 0.8 s at 2 MB, producing \
         roughly seven times its input in terminal colour codes. This limit also applies to edits, \
         pastes, clipboard captures and taking differences. |",
        bytes(app::MAX_PANEL_BYTES)
    );
    let _ = writeln!(
        d,
        "| Git target verification | {} | Allows all three inputs and conflict markers. \
         A plain save requires a regular file within this limit or a target still missing since launch. |",
        bytes(app::MAX_TARGET_BYTES)
    );
    let _ = writeln!(
        d,
        "| Queued captures | {} | Presses beyond the queue limit are skipped with a notice. |",
        app::MAX_PANELS
    );
    let _ = writeln!(
        d,
        "| Automatic comparison | up to {} of combined input | Above this, loading and editing \
         wait for **Compare**, so typing is not held up by renders. |",
        bytes(app::AUTO_RENDER_BYTES)
    );
    let _ = writeln!(
        d,
        "| Undo history | {} takes or {} | Snapshots of a result that may be megabytes, so it is \
         bounded twice. |",
        app::UNDO_DEPTH,
        bytes(app::UNDO_BYTES)
    );
    let _ = writeln!(
        d,
        "| Timeout for Git and delta | {} s, plus {} s per MB of input | A render that would \
         otherwise hang is stopped. The input is the two panels for Git and the patch for delta, \
         which is what grows when the two panels differ a lot. |",
        PROCESS_LIMITS.timeout.as_secs(),
        TIMEOUT_PER_MEGABYTE.as_secs()
    );
    let _ = writeln!(
        d,
        "| Output from Git and delta | {} on stdout, {} on stderr | More is reported as a \
         failure rather than read into memory. |\n",
        bytes(PROCESS_LIMITS.stdout_bytes),
        bytes(PROCESS_LIMITS.stderr_bytes)
    );

    // ---- Appendix -------------------------------------------------------------
    d.push_str(
        "## Appendix: how delgui runs delta\n\n\
         You do not need this to use delgui. It records what delgui passes to Git and delta and \
         why, for comparing its output with your terminal's. The settings drawer's *render \
         pipeline* section shows the same command for the comparison on screen, with **Copy \
         pipeline shape**.\n\n",
    );
    let _ = write!(
        d,
        "### The pipeline\n\n\
         With every setting at its default, in a dark window, delgui runs:\n\n\
         ```\n{}\n```\n\n\
         A and B are the two panels. Each reaches Git as an in-memory pipe (`/dev/fd/N`), never \
         as a temporary file. delgui runs the diff step itself and pipes Git's patch into delta, \
         rather than letting delta's two-file mode run `git diff`, so it knows exactly which \
         differences it is showing. The rendering matches what delta's two-file mode draws, as \
         [research.md](research.md) §7 and §16 record. Git exits 1 when the inputs differ, \
         which is not an error when a patch came back.\n\n",
        pipeline(&o)
    );
    d.push_str("| argument | why |\n| --- | --- |\n");
    d.push_str("| `--no-pager diff --no-index` | Two paths that are not in a repository. |\n");
    d.push_str("| `--no-color` | Colour would arrive inside the text about to be parsed. Git suppresses it off a terminal, but `color.diff = always` overrides that. |\n");
    d.push_str("| `--no-ext-diff` `--no-textconv` | Never run a configured helper against private panel content. |\n");
    let _ = writeln!(
        d,
        "| `--unified={default_context}` | The Show setting: {} for Changes only, {} for Some \
         context, and {} for Whole file, which covers any file the panel size limit admits. |",
        Context::Tight.lines(),
        Context::Normal.lines(),
        Context::Whole.lines()
    );
    d.push_str("| `--inter-hunk-context=0` | Keeps separate changes independently selectable in Changes only and while building a result. |\n");
    d.push_str("| `--ignore-space-change`, `--ignore-all-space`, `--ignore-blank-lines`, `--ignore-cr-at-eol`, `--ignore-matching-lines=PATTERN` | The Differences settings, each only when on. They reach Git's diff step and never delta. The pattern is one argument, so a leading dash stays part of it. |\n");
    d.push_str("| `--paging=never` | There is no pager. |\n");
    let _ = writeln!(
        d,
        "| `--width={width}` | The number of columns of the diff font that fit the window, \
         worked out from its pixel width and the glyph width, starting from {width}. delta lays its whole output out against it, so a resize is a re-render, \
         debounced by {} ms. |",
        app::RESIZE_DEBOUNCE.as_millis()
    );
    d.push_str("| `--file-style=omit` | There is one \"file\" in a two-buffer comparison and the app draws its own headers. |\n");
    d.push_str("| `--side-by-side` | The Side by side toggle. |\n");
    d.push_str("| `--line-numbers` | The Numbers toggle. Off in side-by-side view passes `--line-numbers-left-format=` and `--line-numbers-right-format=` instead: delta forces numbers on in that layout, has no `--no-line-numbers`, and `--line-numbers=false` exits 2. |\n");
    let _ = writeln!(
        d,
        "| `--wrap-max-lines={WRAP_MAX_LINES}` | The Wrap toggle: {WRAP_MAX_LINES} when on, 0 \
         when off. Both positions are stated, so wrapping never depends on your gitconfig. |"
    );
    d.push_str("| `--hunk-header-style=line-number` | Passed while Hunk headers is off. delgui needs one row to find per difference, so delta draws the smallest header it can and delgui removes it before drawing; the result matches `--hunk-header-style=omit` exactly. With Hunk headers on, no style is passed and delta draws its own header, or your gitconfig's. |\n");
    d.push_str("| `--hunk-header-decoration-style=none` | Passed with the style above, so the header row being removed carries no box or rule. |\n");
    let _ = writeln!(d, "| `--hunk-label={HUNK_LABEL}` | One marked row per difference, so the app can say where each one was drawn. If the patch contains the marker, delgui leaves the original content intact and disables hunk actions. Otherwise Previous change, Next change and the \"n of m\" counter need it too. The marks are taken back out before drawing. With Hunk headers on, the kept header's decoration comes out as wide as the label made it. |");
    let _ = writeln!(
        d,
        "| {} or {} | The window's theme: Light, Dark, or under System whichever the OS \
         currently is. delta picks its plus and minus backgrounds by querying the terminal, \
         which a GUI does not have, so delgui states the answer. This is a separate axis from \
         the syntax theme, and getting it wrong is how you end up with a light diff on dark \
         chrome. |",
        describe_appearance(Appearance::Dark),
        describe_appearance(Appearance::Light)
    );
    d.push_str("| `--syntax-theme=NAME` | The Syntax theme setting, when one is chosen. |\n");
    d.push_str("| `--default-language=EXT` | The syntax chip of the candidate on screen, or else the baseline's, when either has one. delta infers syntax from the right-hand file name, and panels reach it as `/dev/fd/N` snapshots with no name to infer from, so this is always what decides the syntax. |\n");
    d.push_str("| `--word-diff-regex=.` | The Highlight setting: `--word-diff-regex=.`, `--word-diff-regex=\\w+` or `--max-line-distance=0`. The two flags are independent in delta: `--max-line-distance` decides whether a removed and added pair is refined at all, `--word-diff-regex` what a token is. Each choice states only the one that defines it, so a `max-line-distance` set in your own gitconfig keeps working. |\n");
    d.push_str("| `--features=` | The ticked feature presets, separated by spaces. Passed even when empty, so that unticking everything genuinely disables them: without it, `delta.features` would apply. Left out when gitconfig is off and nothing is ticked. |\n");
    d.push_str("| `--no-gitconfig` | Use my `[delta]` gitconfig, when off. delta's output also depends on the folder it runs in, which picks up a repository's own `[delta]` section; this flag is the only way to rule both out, because delta ignores `GIT_CONFIG_GLOBAL`. |\n\n");
    d.push_str("`--hunk-header-style=line-number` is stated even though it is delta's default, because a `[delta]` section can set the style to `omit`, and then there would be no row to find.\n\n");

    d.push_str("### Forced while building a result\n\nSet for that render only, never written to the saved settings.\n\n| setting | forced to | why |\n| --- | --- | --- |\n");
    let _ = writeln!(
        d,
        "| Show | {} ({} lines) | At Git's default of three, a thirteen-line file with four \
         independent changes comes back as a *single* hunk — one button for the whole file. |",
        Context::Tight.label(),
        Context::Tight.lines()
    );
    d.push_str("| Whitespace | Exact | A take splices a difference's lines wholesale, and the check that makes every take correct requires the regions between differences to be identical on both sides — which is precisely what an ignore makes false. |\n");
    d.push_str("| Ignore blank lines | off | The same reason as Whitespace. |\n");
    d.push_str("| Ignore Windows line endings | off | The same reason as Whitespace. |\n");
    d.push_str("| Ignore lines matching | empty | The same reason as Whitespace. |\n");
    d.push_str(
        "| Hunk headers | off | The result draws its own control row where the header was. |\n",
    );
    d.push_str("| Diff shape | `--diff-algorithm=myers --no-indent-heuristic` | A take is a pair of line ranges, so building a result owns the structure it splices from. A plain render must *not* pin this: `diff.indentHeuristic` is on by default, it decides whether an added function arrives whole or split mid-comment, and delta's own two-file mode honours it. |\n\n");
    d.push_str("Highlight is left exactly as set: it is a delta flag, it colours part of a changed line, and it cannot change which lines a take copies.\n\n");

    d.push_str("### Environment\n\nApplied to both Git and delta on every render.\n\n");
    d.push_str("| variable | treatment |\n| --- | --- |\n");
    d.push_str("| `COLORTERM` | **Set to `truecolor`, always.** A GUI process inherits none, and without it delta silently drops from 24-bit to 256 colours — invisible until you compare with your terminal. |\n");
    d.push_str("| `TERM` | Set to `xterm-256color` only when unset. |\n");
    d.push_str("| `GIT_DIFF_OPTS` | Removed so the selected number of context lines takes effect. |\n");
    d.push_str("| `GIT_EXTERNAL_DIFF` | Removed, always. |\n");
    d.push_str("| `GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_*`, `GIT_CONFIG_VALUE_*` | Removed, always, so the launching environment cannot inject config into a diff of private content. |\n");
    d.push_str("| `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM`, `GIT_CONFIG_NOSYSTEM` | Set to `/dev/null`, `/dev/null` and `1` only when gitconfig inheritance is off. delta ignores `GIT_CONFIG_GLOBAL`, but the diff step honours it. |\n");
    d.push_str("| `DELTA_FEATURES` | Read when discovering your configuration — a leading `+` appends to `delta.features`, otherwise it replaces. Removed from child processes after discovery so it cannot override your selection. |\n\n");
    d.push_str("delgui has no environment variable of its own: the `DELGUI_` variables in its source are read only by its tests.\n\n");

    d.push_str("### Timings\n\n| what | value | why |\n| --- | --- | --- |\n");
    let _ = writeln!(
        d,
        "| Typing debounce | {} ms, or {} ms below {} combined | Long enough for a pause between \
         words; a small comparison renders in tens of milliseconds, so it waits less. |",
        app::EDIT_DEBOUNCE.as_millis(),
        app::SMALL_PAIR_EDIT_DEBOUNCE.as_millis(),
        bytes(app::SMALL_PAIR_BYTES)
    );
    let _ = writeln!(
        d,
        "| Resize debounce | {} ms | Every width change re-runs delta, so a resize has to settle \
         first. |",
        app::RESIZE_DEBOUNCE.as_millis()
    );
    let _ = writeln!(
        d,
        "| Watch debounce | {} ms | A save is rarely one filesystem event, and a file mid-write \
         reads as truncated. |",
        app::WATCH_DEBOUNCE.as_millis()
    );
    let _ = writeln!(
        d,
        "| Followed-folder check | {} s | Removing or renaming a folder above a followed file's \
         own is not reported by the filesystem watcher, so while a file is followed its folder \
         is checked for still existing. |",
        app::WATCH_LIVENESS.as_secs()
    );
    let _ = writeln!(
        d,
        "| Superseded render | abandoned after {} ms | A render whose panels change while it \
         runs is killed when a render of the current panels is due, provided it has run this \
         long, and that render starts in its place. The floor stops a held key restarting delta \
         at key-repeat rate. |\n",
        app::ABANDON_AFTER.as_millis()
    );
    d.push_str("A child that outruns its [timeout](#limits), or a superseded render, is killed together with its whole process group.\n\n");
    d.push_str("Rendering is single-flight: one render runs at a time, and one whose inputs change while it runs is abandoned as soon as a render of the current inputs is due to start. A result that arrives for inputs that have since changed is dropped without being drawn, unless the panels are over the automatic comparison limit and nothing will replace it until Compare. Only the rows on screen and about a screen above and below them are laid out for drawing, and while a result is being built only the take controls near the screen are drawn, so a long diff costs a frame and memory about what a short one does. Find and screen readers use the parsed rows. Copy diff uses the cached Git patch for the comparison on screen.\n\n");

    // ---- Colophon -------------------------------------------------------------
    let _ = write!(
        d,
        "---\n\nGenerated from `crates/delgui/src/docs.rs`. Editing this file by hand will \
         fail `cargo test`.\n"
    );

    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn golden() -> PathBuf {
        root().join(PATH)
    }

    /// The generated file is committed, so a change to a default, a chord, a
    /// flag or a limit shows up as a diff in review rather than as documentation
    /// that quietly stopped being true.
    #[test]
    fn reference_is_current() {
        let generated = reference();
        let path = golden();
        if std::env::var_os("DELGUI_BLESS").is_some() {
            std::fs::write(&path, &generated).expect("could not write the reference");
            return;
        }
        let committed = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            committed, generated,
            "docs/reference.md is out of date -- regenerate it with \
             `DELGUI_BLESS=1 cargo test -p delgui docs::`"
        );
    }

    /// Adding a flag to the parser without a row here would document an app that
    /// has one more option than the one that ships.
    #[test]
    fn every_flag_is_documented() {
        let doc = reference();
        for flag in crate::cli::flags() {
            assert!(
                describe_flag(flag).is_some(),
                "{flag} has no description in docs.rs"
            );
            assert!(doc.contains(flag), "{flag} is missing from the reference");
        }
    }

    /// Same contract for the keymap. The help overlay has its own version of
    /// this test; this one is about the document.
    #[test]
    fn every_binding_is_documented() {
        let doc = reference();
        for b in keys::bindings() {
            assert!(
                doc.contains(b.mac) && doc.contains(b.other),
                "{} is missing from the reference",
                b.describe
            );
            assert!(
                doc.contains(&format!("**{}.**", capitalised(b.describe))),
                "{} has no row",
                b.describe
            );
        }
    }

    /// A chord table that resolved at compile time could only ever match the
    /// golden file on the platform that generated it.
    #[test]
    fn the_reference_is_the_same_on_every_platform() {
        let doc = reference();
        for b in keys::bindings() {
            assert!(
                doc.contains(b.mac),
                "{} lost its macOS spelling",
                b.describe
            );
            assert!(
                doc.contains(b.other),
                "{} lost its non-macOS spelling",
                b.describe
            );
        }
        for spelling in [hotkey::CHORD.0, hotkey::CHORD.1] {
            assert!(doc.contains(spelling), "the capture shortcut lost {spelling}");
        }
        // The font default is the one value that genuinely differs by platform.
        assert!(
            !doc.contains("SFNS"),
            "a platform-specific font path reached the reference"
        );
    }

    /// Every enum variant reaches its description, so the exhaustive matches are
    /// doing work rather than sitting unused.
    #[test]
    fn every_variant_reaches_the_document() {
        let doc = reference();
        for c in Context::ALL {
            assert!(doc.contains(describe_context(c)), "{:?} undocumented", c);
        }
        for p in ResultPlacement::ALL {
            assert!(doc.contains(describe_placement(p)), "{:?} undocumented", p);
        }
        for t in ThemeChoice::ALL {
            assert!(doc.contains(describe_theme(t)), "{:?} undocumented", t);
        }
        for w in [Whitespace::Exact, Whitespace::Amount, Whitespace::All] {
            assert!(
                doc.contains(describe_whitespace(w).1),
                "{:?} undocumented",
                w
            );
        }
        for (g, _) in settings::GRANULARITIES {
            assert!(
                doc.contains(describe_granularity(g).1),
                "{g:?} undocumented"
            );
        }
        for a in [Appearance::Dark, Appearance::Light] {
            assert!(doc.contains(describe_appearance(a)), "{a:?} undocumented");
        }
    }

    /// The appendix used to print `Options::default()` -- core's defaults, with
    /// side-by-side off and hunk headers on -- while the toolbar table above it
    /// said side-by-side was on. It now prints what `documented_options` builds
    /// through the function the app calls, and
    /// `app::tests::a_fresh_window_renders_with_the_documented_options` holds a
    /// fresh window to that. What is left to check here is that the document
    /// prints it, and that it is the app's defaults rather than core's.
    #[test]
    fn the_documented_pipeline_matches_app_defaults() {
        let printed = pipeline(&documented_options(&Settings::default()));
        assert!(reference().contains(&printed), "the reference prints another pipeline");
        for flag in ["--side-by-side", "--hunk-label=", "--dark"] {
            assert!(printed.contains(flag), "{flag} is missing from the documented pipeline");
        }
    }

    /// `--help` and the reference print the same Git recipe, from one constant,
    /// and it is the one that changes nothing but delgui's own entries.
    /// `docs/git.md` is written by hand and says it shows the same lines, so it
    /// is held to them too.
    #[test]
    fn the_git_recipe_is_the_same_in_help_and_reference() {
        let usage = crate::usage();
        for line in crate::GIT_SETUP.lines() {
            assert!(usage.contains(line), "--help lacks {line:?}");
        }
        let block = format!("```sh\n{}```", crate::GIT_SETUP);
        assert!(reference().contains(&block), "the reference lacks the Git recipe");
        let guide = std::fs::read_to_string(root().join("docs/git.md")).expect("docs/git.md");
        assert!(guide.contains(&block), "docs/git.md lacks the Git recipe as `GIT_SETUP` spells it");
        assert!(!crate::GIT_SETUP.contains("difftool.prompt"));
    }

    /// Every `<kbd>` in `text`, in order, or the text after an unclosed one.
    fn kbd_elements(text: &str) -> Vec<Result<&str, &str>> {
        let mut found = Vec::new();
        let mut rest = text;
        while let Some(start) = rest.find("<kbd>") {
            rest = &rest[start + "<kbd>".len()..];
            match rest.find("</kbd>") {
                Some(end) => {
                    found.push(Ok(&rest[..end]));
                    rest = &rest[end + "</kbd>".len()..];
                }
                None => {
                    found.push(Err(rest.lines().next().unwrap_or_default()));
                    break;
                }
            }
        }
        found
    }

    /// The README and the guides are written by hand, so nothing generates
    /// their shortcuts -- and a chord renamed in `keys.rs` would leave them
    /// teaching a key that does nothing. Each `<kbd>` must be a binding's macOS
    /// or Linux spelling, the capture shortcut in either spelling, or Esc. Every
    /// page must be readable and at least one `<kbd>` must turn up, so moving the
    /// pages fails here instead of quietly turning the check off.
    #[test]
    fn hand_written_docs_name_real_chords() {
        let root = root();
        let mut pages = vec![root.join("README.md")];
        let mut docs: Vec<PathBuf> = std::fs::read_dir(root.join("docs"))
            .expect("the docs folder")
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
            .filter(|path| path.file_name() != Path::new(PATH).file_name())
            .collect();
        docs.sort();
        pages.extend(docs);
        let bindings = keys::bindings();
        let known = |chord: &str| {
            chord == "Esc"
                || chord == hotkey::CHORD.0
                || chord == hotkey::CHORD.1
                || bindings.iter().any(|b| b.mac == chord || b.other == chord)
        };
        let mut bad = Vec::new();
        let mut checked = 0;
        for page in pages {
            let text = std::fs::read_to_string(&page)
                .unwrap_or_else(|e| panic!("{} is unreadable: {e}", page.display()));
            let name = page.strip_prefix(&root).unwrap_or(&page).display().to_string();
            for element in kbd_elements(&text) {
                checked += 1;
                match element {
                    Ok(chord) if known(chord) => {}
                    Ok(chord) => bad.push(format!("{name}: <kbd>{chord}</kbd>")),
                    Err(after) => bad.push(format!("{name}: unclosed <kbd> before {after:?}")),
                }
            }
        }
        assert!(
            bad.is_empty(),
            "these <kbd> elements are not a chord from keys::bindings(), the capture shortcut \
             ({} or {}) or Esc -- write one chord per <kbd>, spelled exactly as keys.rs does:\n  {}",
            hotkey::CHORD.0,
            hotkey::CHORD.1,
            bad.join("\n  ")
        );
        assert!(checked > 0, "no <kbd> found in README.md or docs/, so nothing was checked");
    }
}
