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
    Appearance, DeltaError, Granularity, INSTALL_FOLDERS, LINE_NUMBER_STYLES, MINIMUM_GIT_VERSION,
    MINIMUM_VERSION, Options, PROCESS_LIMITS, TIMEOUT_PER_MEGABYTE, UNIFIED_LEFT_FORMAT, Whitespace,
};
use delgui_core::fit::{LONG_LINE_TOKENS, MAX_LINE_LENGTH, MAX_WRAP_LINES, MIN_LINE_LENGTH, MIN_WRAP_LINES};
use delgui_core::merge::HUNK_LABEL;

use crate::app;
use crate::fonts::Purpose;
use crate::hotkey;
use crate::keys::{self, Action};
use crate::settings::{self, Context, MONO_PT, ResultPlacement, Settings, ThemeChoice, UI_PT};

/// Where the generated file lives, relative to the workspace root.
pub const PATH: &str = "docs/reference.md";

/// Read the two paste blocks as the reader sees them. Both the headless test
/// and the screenshot use these so an edit cannot silently join the changes.
pub(crate) fn tutorial_inputs() -> [&'static str; 2] {
    let mut blocks = include_str!("../../../docs/guide.md").split("```text\n").skip(1);
    std::array::from_fn(|_| {
        let block = blocks.next().expect("two text blocks in the tutorial");
        block.split_once("```").expect("closing tutorial fence").0
    })
}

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
        Action::OpenFile => "Fills an empty panel first, or replaces the candidate. Select an input tab first if you’re building a result.",
        Action::CloseWindow | Action::Quit => "Asks first if you would lose [work you did here](privacy.md#before-closing-the-window).",
        Action::Compare => "Reloads untouched files. Use this for [large inputs](#limits).",
        Action::Find => "Searches [visible diff text](comparing.md#finding-text) with case-sensitive matching.",
        Action::NextMatch => "Also Return in Find. Wraps at the end.",
        Action::PreviousMatch => "Also Shift+Return in Find. Wraps at the start.",
        Action::NextChange => "Use **Differences only** to stop at [each one](comparing.md#moving-between-differences).",
        Action::PreviousChange => "",
        Action::GoToDiff => "Then the arrow keys scroll it. While you build a result, <kbd>Tab</kbd> goes on to the button of the current difference.",
        Action::AddPanel => "Adds an empty panel up to the [limit](#limits).",
        Action::RemovePanel => "With two panels left, empties it instead. Asks first if it holds unsaved text.",
        Action::PasteIntoNewPanel => "Uses the first empty panel or adds one. Keeps your selection intact.",
        Action::ShowDiff(_) => "The number matches the panel’s letter.",
        Action::MakeReference => "Compares the other panels with this one.",
        Action::SwapSides => "Unavailable while building a result.",
        Action::ToggleSideBySide => "Switches between two columns and one.",
        Action::ToggleLineNumbers => "",
        Action::ToggleWrap => "Unavailable in one column.",
        Action::ToggleSettings => "Opens or closes the drawer.",
        Action::ToggleHelp => "Includes mouse gestures.",
        Action::SaveResult => "Asks where the first time. In a [Git merge](git.md), writes `MERGED`.",
        Action::SaveResultAs => "In a Git merge, **Export copy…** to a separate file leaves the conflict unresolved.",
        Action::TakeCurrentDifference => "Takes the difference with the blue bar and goes on to the next change. If it is out of view, the first press only shows it. Never puts original text back.",
        Action::UndoTake | Action::RedoTake => "In a source panel, and in a result you have typed in, this affects typing.",
    }
}

fn describe_context(context: Context) -> &'static str {
    match context {
        Context::Tight => {
            "Only the lines that differ, so Previous and Next stop at every difference."
        }
        Context::Normal => "Unchanged lines around each difference, as many as Git shows by default.",
        Context::Whole => "The entire file, with the differences marked.",
    }
}

fn describe_whitespace(whitespace: Whitespace) -> &'static str {
    match whitespace {
        Whitespace::Exact => "Every difference in whitespace counts. Git's default.",
        Whitespace::Amount => {
            "Changed indentation and trailing spaces are not differences, but space added where there was none still is. Git's `-b` (`--ignore-space-change`)."
        }
        Whitespace::All => {
            "Whitespace is never a difference, indentation included. Git's `-w` (`--ignore-all-space`)."
        }
    }
}

fn describe_granularity(granularity: Granularity) -> &'static str {
    match granularity {
        Granularity::Character => {
            "Only the characters that actually differ are picked out, because a difference of one character is the one a reader is most likely to miss. delta's `--word-diff-regex=.`."
        }
        Granularity::Word => "A word that differs is marked whole. delta's default, `--word-diff-regex=\\w+`.",
        Granularity::Line => {
            "Nothing is picked out within a line: removed and added lines are coloured as wholes, the way `diff` has always looked. delta's `--max-line-distance=0`."
        }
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
            "A column to the left of the diff, under the same half of it the result's own text appears in. It costs the diff the same width as Right."
        }
        ResultPlacement::Right => {
            "A column to the right of the diff. It starts about a third as wide as the window, at most 440 px, which is about 59 of the 204 diff columns in a 1600 px window. It shows more of the result at once."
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
            "`delta` is neither on `PATH` nor in the folders above",
            "delgui names two ways to install it, `brew install git-delta` and `cargo install git-delta`, and exits.",
        ),
        DeltaError::TooOld { .. } => (
            "delta is older than the version above",
            "delgui names the version it found and where, and exits.",
        ),
        DeltaError::UnreadableVersion { .. } => (
            "`delta --version` prints something delgui cannot read",
            "delgui exits.",
        ),
        DeltaError::Refused { .. } => (
            "delta refuses the patch",
            "The window gives the reason and offers **Try again**. A previous diff stays on screen.",
        ),
        DeltaError::GitNotFound => (
            "`git` is neither on `PATH` nor in the folders above",
            "delgui says so and exits. Every comparison runs `git diff` first, so Git is required, not optional.",
        ),
        DeltaError::GitTooOld { .. } => (
            "Git cannot read panel buffers and is older than the version above",
            "delgui names the version it found and where, and exits.",
        ),
        DeltaError::GitRefused { .. } => (
            "`git` fails",
            "delgui compares two short texts when it starts. If that fails, it quotes Git's complaint and exits. A later failure is reported in the window.",
        ),
        DeltaError::TimedOut { .. } => (
            "delta or Git takes longer than its [timeout](#limits)",
            "The render is stopped and reported, suggesting Differences only or smaller inputs.",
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
            "Fatal at startup; reported in the window during a render.",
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
        .iter()
        .find(|b| b.action == action)
        .map(|b| (b.mac.as_str(), b.other.as_str()))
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
pub(crate) fn documented_options(settings: &Settings) -> Options {
    Options {
        appearance: Some(Appearance::Dark),
        ..app::render_options(settings, false)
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
        limits: _,
        hunk_headers: _,
        marked_hunks: _,
        pin_hunk_structure: _,
        ignore: _,
        granularity: _,
        context: default_context,
        syntax_theme: _,
        appearance: _,
        default_language: _,
        features: _,
        inherit_gitconfig: _,
        inherited: _,
        working_dir: _,
        extra_args: _,
    } = o.clone();

    let onoff = |b: bool| if b { "on" } else { "off" };
    let by_default = |b: bool| format!("on or off (default {})", onoff(b));
    let the_default = |is: bool| if is { ", the default" } else { "" };

    d.push_str("<!-- Generated by `crates/delgui/src/docs.rs`. Do not edit by hand. -->\n");
    d.push_str("<!-- Regenerate: DELGUI_BLESS=1 cargo test -p delgui docs:: -->\n\n");
    d.push_str(
        "[← Documentation](README.md) · [First comparison](guide.md)\n\n\
         # delgui reference\n\n\
         These shortcuts, defaults, options and limits come from the source for this build.\n\n\
         - **Controls** · [Keyboard](#keyboard) · [Mouse](#mouse) · [Toolbar](#toolbar) · \
         [Panels and result](#panel-and-result-controls)\n\
         - **Configuration** · [Settings](#settings) · [Preferences and privacy](#settings-file-and-privacy)\n\
         - **Commands** · [Command line](#command-line) · [Git setup](#use-with-git) · [Exit status](#exit-status)\n\
         - **Diagnostics** · [Requirements and errors](#requirements-and-errors) · [Limits](#limits) · \
         [Pipeline](#the-pipeline) · [Environment](#environment) · [Timings](#timings)\n\n",
    );

    // ---- Concepts -----------------------------------------------------------
    let _ = write!(
        d,
        "## Concepts\n\n\
         A **panel** holds editable text. You start with two panels and can have up to {}. \
         Choose a **baseline** by clicking its letter. Each other panel is a **candidate**. \
         A **comparison** shows the baseline against one candidate.\n\n\
         A **difference** is a run of lines in which the two texts are not the same. \
         [Show](#differences) controls how much unchanged text surrounds each one. With text \
         around them, differences close to each other join into one **block**, called a \
         *hunk* in Git.\n\n\
         **Combine…** creates a **result** panel and makes it the baseline. A **take** \
         copies one difference from the selected candidate into the result. \
         [Try it with two snippets](guide.md#keep-only-the-longer-timeout).\n\n",
        app::MAX_PANELS
    );

    // ---- Keyboard -----------------------------------------------------------
    let help = chord(Action::ToggleHelp);
    let _ = write!(
        d,
        "## Keyboard\n\n\
         Open the shortcut list with `{}` on macOS, `{}` on Linux or the **?** button. \
         Press Esc to close it, the Find bar or Settings. In a text field of Settings, the first Esc only \
         leaves the field. Paste acts on the focused text field.\n\n\
         [File](#file) · [Compare](#compare) · [Panels](#panels) · [Result](#result) · \
         [View](#view) · [Global capture](#clipboard-capture-from-other-apps)\n\n",
        help.0, help.1
    );
    for group in ["file", "compare", "panels", "result", "view"] {
        let _ = writeln!(d, "### {}\n", capitalised(group));
        d.push_str("| Action | macOS | Linux |\n| --- | --- | --- |\n");
        let mut seen: Vec<&str> = Vec::new();
        let mut described: Vec<Action> = Vec::new();
        for b in keys::bindings().iter().filter(|b| b.group == group) {
            if seen.contains(&b.mac.as_str()) {
                continue;
            }
            seen.push(&b.mac);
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
            let _ = writeln!(d, "| {action} | <kbd>`{}`</kbd> | <kbd>`{}`</kbd> |", b.mac, b.other);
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
         remembered across restarts. See [Settings file and privacy](#settings-file-and-privacy).\n\n\
         [Appearance](#appearance) · [Syntax](#syntax) · [Differences](#differences) · [delta](#delta) · \
         [Diagnostics](#diagnostics) · [Reset to defaults](#reset-to-defaults)\n\n",
        both(Action::ToggleSettings)
    );

    d.push_str("### Appearance\n\n| setting | choice | what it does |\n| --- | --- | --- |\n");
    for t in ThemeChoice::ALL {
        let _ = writeln!(
            d,
            "| App theme | {}{} | {} |",
            t.label(),
            the_default(t == theme),
            describe_theme(t)
        );
    }
    let _ = writeln!(
        d,
        "| Interface font | any installed font family with letters; System Font on macOS and {} on \
         Linux by default | The font of labels and controls. Type to search the list. A font \
         file that cannot be read is refused when you pick it, because loading it would crash \
         the app a moment later. |",
        Purpose::Interface.name_of(None)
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
        "| Diff font | any installed font family with letters, the fixed-width ones first; {} by \
         default | The font of the panels and the diff. Measured when you pick it: a family that \
         is not really monospaced is flagged, because delta lays its output out in columns. \
         Chinese, Japanese, Korean and emoji line up in every monospaced one. |",
        Purpose::Diff.name_of(None)
    );
    let _ = writeln!(
        d,
        "| Diff size | {}–{} pt; {mono_pt} pt by default | The text size of the diff, which also \
         decides how many columns fit. |\n",
        MONO_PT.start(),
        MONO_PT.end()
    );
    d.push_str(
        "The app theme sets delta's colours as well as the window's, so the diff cannot disagree \
         with the window around it.\n\n",
    );

    d.push_str("### Syntax\n\n| setting | choice | what it does |\n| --- | --- | --- |\n");
    let _ = writeln!(
        d,
        "| Syntax theme | any theme `delta --list-syntax-themes` lists, each labelled light or dark; {} | \
         The colours of the code. Picking a theme made for the other appearance offers a \
         one-click switch to match, rather than leaving a light diff on dark chrome. |\n\n\
         A theme from your gitconfig or `BAT_THEME` is used if delta knows it and it was made for \
         the window's background. Otherwise the window uses delta's default for that background, \
         {} or {}, and this section names the theme it left out. A theme you pick here is always \
         used.\n",
        match syntax_theme {
            Some(t) => format!("{t} by default"),
            None => "by default from your gitconfig, or delta's default when gitconfig is \
                     off"
                .into(),
        },
        Appearance::Dark.default_syntax_theme(),
        Appearance::Light.default_syntax_theme()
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
    for (w, label) in settings::WHITESPACE {
        let _ = writeln!(d, "| Whitespace | {label}{} | {} |", the_default(w == whitespace), describe_whitespace(w));
    }
    let _ = writeln!(
        d,
        "| Ignore blank lines | {} | A difference made up of blank lines alone does not count. \
         Git's `--ignore-blank-lines`. |",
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
        "| Ignore lines matching | a regular expression; {} by default | A difference whose lines \
         all match, such as a timestamp or a build number, does not count. Applied when you \
         press Return or leave the field. Git's `--ignore-matching-lines`. |\n",
        if ignore_matching.is_empty() {
            "empty"
        } else {
            ignore_matching.as_str()
        }
    );
    d.push_str(
        "While a result is being built, these are greyed out. Show is Differences only, Whitespace \
         is Exact and the others are off: a take copies a difference's lines exactly, so nothing \
         may be left out of one. Your choices come back afterwards; see [Forced while building a \
         result](#forced-while-building-a-result).\n\n",
    );

    d.push_str("### delta\n\n| setting | choice | what it does |\n| --- | --- | --- |\n");
    for (g, label) in settings::GRANULARITIES {
        let _ = writeln!(d, "| Highlight | {label}{} | {} |", the_default(g == granularity), describe_granularity(g));
    }
    let _ = writeln!(
        d,
        "| Hunk headers | {} | On: delta's header above each difference, a boxed line number \
         unless your gitconfig styles it otherwise. Off: no header, since the panel headers \
         already say what is being compared. Greyed out while a result is being built, because \
         each header is then replaced by the control that takes it. |",
        by_default(hunk_headers)
    );
    let _ = writeln!(
        d,
        "| Use my `[delta]` gitconfig | {} | On: your gitconfig's `[delta]` settings, \
         `DELTA_FEATURES` and `BAT_THEME` apply, as in your terminal. Off: delta's defaults, and \
         a diff that does not depend on your gitconfig or on the folder delgui was started in. |",
        by_default(inherit_gitconfig)
    );
    let _ = writeln!(
        d,
        "| Features from your gitconfig | one checkbox per `[delta \"name\"]` section, plus anything named in \
         `delta.features`; {} | Later choices take precedence. Unticking every box turns them all off. \
         Turning inheritance off pauses the selection, including across restarts. |\n",
        match features {
            None => "seeded from your gitconfig on first run",
            Some(_) => "an explicit selection",
        }
    );
    let _ = write!(
        d,
        "Highlight colours part of a changed line and never decides which lines are changed. \
         That is why it is here and not under Differences, and why it stays as you set it while \
         a result is being built. When two changed lines are too long for delta to compare \
         that closely, more than about {MIN_LINE_LENGTH} characters each, Characters and Words \
         both mark whole words in that comparison, together with the spaces and punctuation \
         after them.\n\n\
         If your gitconfig turns on side-by-side, or line numbers in the unified view, delta has \
         no flag to turn them off again. So switching one of those off in the toolbar also \
         turns off **Use my `[delta]` gitconfig**, and delgui says so; turning it back on \
         restores the presets you had ticked. Numbers off in side-by-side view, and both \
         positions of Wrap, work either way, because delgui can state them to delta outright.\n\n"
    );
    d.push_str(
        "### Diagnostics\n\n\
         Folded until you open it. It shows [the Git and delta command](#the-pipeline) for the \
         comparison on screen, with **Copy pipeline shape**, and the versions of delgui and delta. \
         Nothing here is a setting.\n\n\
         ### Reset to defaults\n\n\
         **Reset to defaults…** gives everything in the settings drawer its default, and nothing \
         else: the toolbar, the [result's placement](#result-placement), your panels and the \
         window's size stay as they are. It lists what would change and asks first. **Undo reset** puts your \
         choices back until you close Settings. What you changed after the reset is kept.\n\n\
         If your gitconfig turns on side-by-side or line numbers and **Use my `[delta]` gitconfig** \
         comes back on, the toolbar follows it. The list names that too.\n\n",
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
        "| Numbers | {} | Line numbers beside each line. In one column without them, every line \
         begins with its `+`, `-` or space instead. |",
        onoff(line_numbers)
    );
    let _ = writeln!(
        d,
        "| Wrap | {} | Side by side, a long line continues on the rows below it, and `→` marks one \
         that is cut even so. See [Limits](#limits). Off cuts every line at the edge of its \
         column. Unavailable in one column, which scrolls sideways instead. |",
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
         Click the [language chip](appearance.md#the-language-chip) to choose a syntax. \
         The candidate’s language takes precedence, followed by the baseline’s. \
         Use **Detect automatically** to return to the file name or content guess.\n\n\
         | Panel ⋯ menu | What it does |\n| --- | --- |\n\
         | Open… | Loads a file into this panel. |\n\
         | Make baseline | Compares every other panel with this one. |\n\
         | Reload from disk | Reads the file again. |\n\
         | Discard my edits | Replaces your edits with the contents of the file. |\n\
         | Follow changes on disk | [Reloads a file on save](watching.md) for this session. |\n\
         | Clear panel | Empties the panel and detaches its file. |\n\
         | Remove panel | Closes this panel if more than two are open. |\n\n\
         The header tells you which version delgui is comparing.\n\n\
         | tag | meaning |\n| --- | --- |\n",
    );
    for tag in app::Tag::ALL {
        let _ = writeln!(d, "| {} | {} |", tag.label().to_uppercase(), tag.meaning());
    }
    d.push_str("\nWhen unsure, delgui leaves pasted text as `prose` without syntax highlighting.\n\n");
    d.push_str(
        "### Result panel\n\n\
         The result sits in its own band, with **Save** (**Save…** before the first save) and \
         **Copy**. Its ⋯ menu holds:\n\n\
         - **Save as…**, once the result has a file (**Export copy…** under `--mergetool`)\n\
         - the placement, below\n\
         - the panels to start over from, and **Start empty**. Under `--mergetool`, also **What Git \
         merged by itself**\n\
         - **Stop building**, which puts the take controls away and keeps the text\n\
         - **Remove the result panel**, when there are more than two panels\n\n\
         Under `--mergetool` there is also **Save and return to Git**, in the menu if the window is \
         small.\n\n\
         Above each difference in the diff is a button that copies the candidate’s lines into the \
         result:\n\n\
         | button | what it does |\n| --- | --- |\n\
         | Use B's version | Brings in a change that B made. A note beside it says if another change \
         would go. |\n\
         | Restore A's text | Takes a change out of the result again. B has the same text there as A, \
         the version you started from. In a merge for Git it reads **Restore the original text**. |\n\
         | Take all | Brings in every change from B, except those in an open conflict and those that \
         would replace something in the result. Undo takes them all back at once. |\n\n\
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
         a `--flag=value` spelling, is named on stderr and delgui exits with status 2. \
         `--mergetool` takes exactly four paths and cannot follow other files or `--paste`.\n\n\
         In an ordinary comparison, files fill panels from the first empty one, adding \
         panels as needed up to the limit of {}; files beyond it are not loaded and the window \
         names them. Each FILE must be a regular file of up to {}. A folder or a `<(command)` is \
         refused.\n\n",
        app::MAX_PANELS,
        bytes(app::MAX_PANEL_BYTES)
    );

    // ---- Use with Git ---------------------------------------------------------
    let _ = write!(
        d,
        "## Use with Git\n\n\
         [Git setup](git.md#set-up) explains these commands. The `--global` settings apply \
         to all your repositories.\n\n\
         ```sh\n{}```\n\n\
         `--mergetool` takes four literal paths in order. `BASE`, `LOCAL` and `REMOTE` fill \
         A, B and C respectively. `MERGED` is the save destination. The result starts with \
         every change that only one side made, and with the common ancestor where both changed \
         the same lines. `BASE` can be empty if both branches added the file. \
         [Decide the conflicts, then save](git.md#resolve-conflicts-with-git-mergetool).\n\n",
        crate::GIT_SETUP
    );
    d.push_str(
        "### Exit status\n\n\
         Git uses the exit status when `trustExitCode` is enabled.\n\n\
         | status | meaning |\n| --- | --- |\n\
         | 0 | MERGED holds the merge. Git stages the file. |\n\
         | 1 | It does not. Git leaves the conflict. |\n\n\
         When MERGED holds the saved result, the status says to close the window to return to \
         Git. Editing the result or changing the saved file on disk updates that status. \
         Quitting unresolved can restore Git's backup over the working file. See [what to preserve before quitting](git.md#before-you-quit-unresolved).\n\n",
    );

    // ---- Settings file and privacy ---------------------------------------------
    d.push_str(
        "## Settings file and privacy\n\n\
         Preferences include **Ignore lines matching**. [Check what goes to disk or the clipboard](privacy.md).\n\n\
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
        "It is a plain-text RON file. If you changed a setting, delgui writes it within 30 seconds \
         or when you quit. Window size and position are kept beside it in `window.ron`. An empty `app.lock` \
         beside them stops two windows from saving at the same time.\n\n\
         [Reset to defaults](#reset-to-defaults) is enough for everything in the settings drawer. **To \
         reset every preference**, quit delgui, then move `app.ron` aside. Move `window.ron` too to \
         forget the window's size and position. The next start uses the defaults.\n\n",
    );
    d.push_str("| field | holds |\n| --- | --- |\n");
    for (field, holds) in [
        ("theme", "Appearance › App theme"),
        ("ui_font", "Appearance › Interface font"),
        ("ui_font_strong", "the heavier cut of the interface font, when its family has one"),
        ("mono_font", "Appearance › Diff font"),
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
        ("syntax_theme", "Syntax › Syntax theme"),
        ("inherit_gitconfig", "delta › Use my `[delta]` gitconfig"),
        ("features", "delta › Features from your gitconfig"),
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
        "\nThe preferences exclude panel text and paths, the baseline, the selected comparison, \
         follow flags, Find queries, the result and undo history.\n\n\
         A field that is missing has its default. A value this version cannot read, such as one \
         that a newer version saved, leaves only its own setting at the default: delgui names the \
         setting, and keeps the value in the file until you choose another. If the file itself is \
         damaged, delgui keeps every setting it can still read, writes a clean file and keeps the \
         damaged one as `app.unreadable.ron` or a numbered copy.\n\n\
         delgui can also repair text sizes, drop missing syntax themes and disable missing presets. \
         Unreadable fonts fall back to the defaults. A message says what happened.\n\n\
         Each save locks, rereads and atomically replaces the file, keeping preferences this \
         window left alone so two windows do not undo each other’s changes.\n\n",
    );

    // ---- Requirements and errors -----------------------------------------------
    let (major, minor) = MINIMUM_VERSION;
    let (git_major, git_minor) = MINIMUM_GIT_VERSION;
    let _ = write!(
        d,
        "## Requirements and errors\n\n\
         | tool | version |\n| --- | --- |\n\
         | `delta` | {major}.{minor} or newer |\n\
         | `git` | named pipe support (Git {git_major}.{git_minor} or newer) |\n\n\
         delgui looks for both on `PATH` when it starts. An app started from Finder or the Dock gets a shorter \
         `PATH` than your terminal, so delgui then looks for a missing program in these folders, in this order: \
         {folders}. A program on `PATH` is used even if it is too old. The one exception is Apple's \
         `/usr/bin/git`: if it is older than {git_major}.{git_minor} or does not run, a Git from these folders \
         takes its place.\n\n\
         There is no setting or environment variable \
         for another location and no bundled copy, and delgui never substitutes a renderer of its own. Git is needed \
         because delgui runs `git diff` itself before every render. See \
         [install.md](install.md#install-delta) to install delta, and \
         [what to do if it is in another folder](install.md#start-delgui-from-a-terminal-on-macos).\n\n\
         If either is missing or unsupported, delgui prints why to stderr and exits 1. Started without a \
         terminal, it shows the same message in a dialog. While the window is open, a failed comparison, \
         open or save adds one line to stderr that starts with `delgui:`. Normal use prints nothing.\n\n",
        folders = INSTALL_FOLDERS.map(|folder| format!("`{folder}`")).join(", "),
    );
    d.push_str("| condition | what happens |\n| --- | --- |\n");
    // One of each variant, so the exhaustive match above is actually reached.
    for e in [
        DeltaError::NotFound,
        DeltaError::TooOld {
            found: String::new(),
            path: "".into(),
        },
        DeltaError::UnreadableVersion {
            output: String::new(),
        },
        DeltaError::Refused {
            code: None,
            message: String::new(),
        },
        DeltaError::GitNotFound,
        DeltaError::GitTooOld {
            found: String::new(),
            path: "".into(),
        },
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
        "| Panel size | {} | Beyond this delta is the bottleneck: two 2 MB panels took about 1 s \
         when 5% of the lines differed and about 4 s when two thirds did. This limit also applies \
         to edits, pastes, clipboard captures and taking differences. |",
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
        "| Automatic comparison | up to {} of combined input, or if the last comparison took less \
         than {} ms | How long delta takes depends on how much differs. A larger pair waits for \
         **Compare** the first time, and after an edit if the last comparison was slow. |",
        bytes(app::AUTO_RENDER_BYTES),
        app::QUICK_COMPARISON.as_millis()
    );
    let _ = writeln!(
        d,
        "| Rows for a long line, side by side | {MIN_WRAP_LINES} to {MAX_WRAP_LINES} below the \
         first | With Wrap on, every comparison gets as many as its longest changed line needs. \
         Many long lines share a budget, because each row takes delta time. A count beside the \
         difference counter says how many changed lines are cut off even so. |"
    );
    let _ = writeln!(
        d,
        "| Length of a line, in one column | {MIN_LINE_LENGTH} to {MAX_LINE_LENGTH} characters | \
         As many as the longest line needs. Beyond that, delta 0.18 takes too long to compare \
         two lines, and newer versions no longer find what changed in them. Lines cut off are \
         counted as they are side by side. |"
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
        "| Undo while typing | {} steps or {} in each panel | Each step is a copy of the whole \
         text, so a full panel can go back about {} times. |",
        app::UNDO_DEPTH,
        bytes(app::UNDO_BYTES),
        app::UNDO_BYTES / app::MAX_PANEL_BYTES - 1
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
         why, for comparing its output with your terminal's. **Diagnostics** at the end of the \
         settings drawer shows the same command for the comparison on screen.\n\n",
    );
    let _ = write!(
        d,
        "### The pipeline\n\n\
         In a dark window with default settings, the pipeline has this shape.\n\n\
         ```text\n{}\n```\n\n\
         A and B reach Git through pipes (`/dev/fd/N`). delgui pipes the patch to delta \
         and uses the same patch for navigation and taking differences. Git exiting 1 with a patch \
         means the inputs differ. The [design research](https://github.com/NicolasSchuler/delgui/blob/main/docs/research.md) \
         compares this output with delta’s two-file mode.\n\n",
        pipeline(&o)
    );
    d.push_str("| argument | why |\n| --- | --- |\n");
    d.push_str("| `--no-pager diff --no-index` | Two texts that belong to no repository. Git runs in `/`, so a `.gitattributes` or a damaged `.git/config` where you started delgui neither changes nor stops a comparison. |\n");
    d.push_str("| `--no-color` | Colour would arrive inside the text about to be parsed. Git suppresses it off a terminal, but `color.diff = always` overrides that. |\n");
    d.push_str("| `--no-ext-diff` `--no-textconv` | Never run a configured helper against private panel content. |\n");
    d.push_str("| `--text` | Show the lines that differ even if your attributes file calls every file binary, or the text has a NUL character in it. |\n");
    d.push_str("| `-O/dev/null` | Two texts have no order. Without this, Git stops when it cannot find the file that `diff.orderFile` names. |\n");
    let _ = writeln!(
        d,
        "| `--unified={default_context}` | The Show setting: {} for Differences only, {} for Some \
         context, and {} for Whole file, which covers any file the panel size limit admits. |",
        Context::Tight.lines(),
        Context::Normal.lines(),
        Context::Whole.lines()
    );
    d.push_str("| `--inter-hunk-context=0` | Keeps neighbouring differences apart in Differences only and while building a result. |\n");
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
    let [removed, added, unchanged] = LINE_NUMBER_STYLES.map(|(option, style)| format!("`--{option}={style}`"));
    let _ = writeln!(
        d,
        "| {removed} {added} {unchanged} | With Numbers on. delta's own colours for line numbers \
         are hard to read on the window's background. Any of these that your configuration sets \
         is left out. |"
    );
    let _ = writeln!(
        d,
        "| `--line-numbers-left-format={UNIFIED_LEFT_FORMAT}` | With Numbers on in one column. \
         delta separates the two numbers with `⋮`, which most fixed-width fonts do not have. Left \
         out if your configuration sets a format. |"
    );
    d.push_str("| `--keep-plus-minus-markers` | With Side by side and Numbers both off, where colour would otherwise be all that tells an added line from a removed one. Left out if your configuration sets it to either value. |\n");
    let _ = writeln!(
        d,
        "| `--wrap-max-lines={MIN_WRAP_LINES}` | The Wrap toggle: 0 when off, and when on the \
         [number of rows](#limits) this comparison needs. Always stated, so wrapping never \
         depends on your gitconfig. |"
    );
    d.push_str("| `--max-line-length=N` | Passed when a line is longer than delta reads by default. See [Limits](#limits). In one column, a limit from your configuration is kept. |\n");
    d.push_str("| `--hunk-header-style=line-number` | Passed while Hunk headers is off. delgui needs one row to find per difference, so delta draws the smallest header it can and delgui removes it before drawing; the result matches `--hunk-header-style=omit` exactly. With Hunk headers on, no style is passed and delta draws its own header, or your gitconfig's. |\n");
    d.push_str("| `--hunk-header-decoration-style=none` | Passed with the style above, so the header row being removed carries no box or rule. |\n");
    let _ = writeln!(d, "| `--hunk-label={HUNK_LABEL}` | One marked row per difference, so the app can say where each one was drawn. If the patch contains the marker, delgui leaves the original content intact and disables hunk actions. Otherwise Previous difference, Next difference and the \"n of m\" counter need it too. The marks are taken back out before drawing, and a box around a header is closed again. |");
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
    d.push_str("| `--syntax-theme=NAME` | The Syntax theme setting, when one is chosen, or delta's default in place of an [inherited theme](#syntax) that does not suit the window. |\n");
    d.push_str("| `--default-language=NAME` | The syntax chip of the candidate on screen, or else the baseline's, when either has one. delta infers syntax from the right-hand file name, and panels reach it as `/dev/fd/N` snapshots with no name to infer from, so this is always what decides the syntax. |\n");
    d.push_str("| `--word-diff-regex=.` | The Highlight setting: `--word-diff-regex=.`, `--word-diff-regex=\\w+` or `--max-line-distance=0`. The two flags are independent in delta: `--max-line-distance` decides whether a removed and added pair is refined at all, `--word-diff-regex` what a token is. Each choice states only the one that defines it, so a `max-line-distance` set in your own gitconfig keeps working. ");
    // A bar would end the table cell.
    let _ = writeln!(d, "Changed lines that are [too long](#delta) for either pattern get `--word-diff-regex={}`. |", LONG_LINE_TOKENS.replace('|', "\\|"));
    d.push_str("| `--features=` | The ticked feature presets, separated by spaces. Passed even when empty, so that unticking everything genuinely disables them: without it, `delta.features` would apply. Left out when gitconfig is off and nothing is ticked. |\n");
    d.push_str("| `--no-gitconfig` | Use my `[delta]` gitconfig, when off. delta's output also depends on the folder it runs in, which picks up a repository's own `[delta]` section; this flag is the only way to rule both out, because delta ignores `GIT_CONFIG_GLOBAL`. |\n\n");
    d.push_str("`--hunk-header-style=line-number` is stated even though it is delta's default, because a `[delta]` section can set the style to `omit`, and then there would be no row to find.\n\n");

    d.push_str("### Forced while building a result\n\nSet for that render only, never written to the saved settings.\n\n| setting | forced to | why |\n| --- | --- | --- |\n");
    let _ = writeln!(
        d,
        "| Show | {} ({} lines) | At Git's default of three, a thirteen-line file with four \
         separate differences comes back as a *single* hunk — one button for the whole file. |",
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
    d.push_str("| `GIT_DIR`, `GIT_WORK_TREE`, `GIT_ATTR_SOURCE` | Removed for Git, which compares outside every repository. `git difftool` sets the first two. |\n");
    d.push_str("| `GIT_TRACE` and every variable that starts with it | Removed unless it names a file by its full path. Git would write the trace where delgui reads error messages. |\n");
    d.push_str("| `GIT_DIFF_OPTS` | Removed so the selected number of context lines takes effect. |\n");
    d.push_str("| `GIT_EXTERNAL_DIFF` | Removed, always. |\n");
    d.push_str("| `GIT_CONFIG_PARAMETERS`, `GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_*`, `GIT_CONFIG_VALUE_*` | Removed, always, so the launching environment cannot inject config into a diff of private content. |\n");
    d.push_str("| `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM`, `GIT_CONFIG_NOSYSTEM` | Set to `/dev/null`, `/dev/null` and `1` only when gitconfig inheritance is off. delta ignores `GIT_CONFIG_GLOBAL`, but the diff step honours it. The list of presets comes from the files that delta reads, whatever these three say. |\n");
    d.push_str("| `BAT_THEME` | Read when discovering your configuration, for the [syntax theme](#syntax). Removed when gitconfig inheritance is off, because delta uses it even with `--no-gitconfig`. |\n");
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
         first. Opening a window is not one: files given to delgui are compared at once. |",
        app::RESIZE_DEBOUNCE.as_millis()
    );
    let _ = writeln!(
        d,
        "| Watch debounce | {} ms, {} s at most | A save is rarely one filesystem event, and a file \
         mid-write reads as truncated. A file that is written to all the time never rests that long. |",
        app::WATCH_DEBOUNCE.as_millis(),
        app::WATCH_LIMIT.as_secs()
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
    d.push_str("Rendering is single-flight: one render runs at a time, and one whose inputs change while it runs is abandoned as soon as a render of the current inputs is due to start. A result that arrives for inputs that have since changed is dropped without being drawn, unless the panels hold a large pair that waits for Compare and nothing will replace it until then. Only the rows on screen and about a screen above and below them are laid out for drawing, and while a result is being built only the take controls near the screen are drawn, so a long diff costs a frame and memory about what a short one does. Find and screen readers use the parsed rows. Copy diff uses the cached Git patch for the comparison on screen.\n\n");

    // ---- Colophon -------------------------------------------------------------
    let _ = write!(
        d,
        "---\n\nGenerated from `crates/delgui/src/docs.rs`. Editing this file by hand will \
         fail `cargo test`.\n"
    );

    d
}

mod imports;

#[cfg(test)]
mod tests {
    use super::imports::Sources;
    use super::*;
    use crate::app::{App, Catalogs, Launch};
    use delgui_core::delta::Delta;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable as _;
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    type Window = Harness<'static, App>;

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn golden() -> PathBuf {
        root().join(PATH)
    }

    fn read(path: &str) -> String {
        std::fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path} is unreadable: {e}"))
    }

    /// The Rust files below `folder`, named as the module map names them:
    /// relative to it and without the suffix.
    fn modules(folder: &str) -> Vec<String> {
        fn collect(dir: &Path, base: &Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    collect(&path, base, found);
                } else if path.extension().is_some_and(|extension| extension == "rs") {
                    let module = path.strip_prefix(base).unwrap().with_extension("");
                    found.push(module.to_str().unwrap().to_owned());
                }
            }
        }
        let base = root().join(folder);
        let mut found = Vec::new();
        collect(&base, &base, &mut found);
        found
    }

    /// The app over the real delta, as a first launch opens it apart from the
    /// size. Read by what it paints and used by its controls, because that is
    /// all a page can describe.
    fn open(size: egui::Vec2, settings: Settings, launch: Launch) -> Window {
        let delta = Delta::discover().expect("this test requires `delta` on PATH");
        let settings = Settings { inherit_gitconfig: false, ..settings };
        Harness::builder().with_size(size).with_os(egui::os::OperatingSystem::Mac).build_eframe(|cc| {
            cc.egui_ctx.set_fonts(crate::fonts::test_definitions());
            crate::theme::install(&cc.egui_ctx, settings.ui_pt, settings.mono_pt);
            App::new(delta.clone(), Catalogs::look_up(&delta), settings, launch)
        })
    }

    /// The text a reader can see in the last frame, piece by piece.
    fn painted(window: &Window) -> Vec<String> {
        fn collect(shape: &egui::Shape, clip: egui::Rect, found: &mut Vec<String>) {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, clip, found)),
                egui::Shape::Text(text) if clip.expand(0.5).contains_rect(text.visual_bounding_rect()) => {
                    found.push(text.galley.text().to_owned());
                }
                _ => {}
            }
        }
        let mut found = Vec::new();
        for clipped in &window.output().shapes {
            collect(&clipped.shape, clipped.clip_rect, &mut found);
        }
        found
    }

    /// Steps until `sought` is among the painted text. delta answers from its
    /// own thread, so this waits for what a reader would wait for.
    fn wait_for(window: &mut Window, sought: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            window.step();
            let texts = painted(window);
            if let Some(found) = texts.iter().find(|text| sought(text)) {
                return found.clone();
            }
            assert!(Instant::now() < deadline, "it never appeared; the window shows {texts:#?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Clicks the first control whose spoken name starts with `name`.
    fn click(window: &mut Window, name: &str) {
        window
            .query_all_by(|node| node.label().is_some_and(|label| label.starts_with(name)))
            .next()
            .unwrap_or_else(|| panic!("nothing is called {name:?}; the window shows {:#?}", painted(window)))
            .click();
        // A menu measures itself in one frame and takes its place in the next.
        window.run_ok();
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
                doc.contains(&b.mac) && doc.contains(&b.other),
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
                doc.contains(&b.mac),
                "{} lost its macOS spelling",
                b.describe
            );
            assert!(
                doc.contains(&b.other),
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
        for (w, label) in settings::WHITESPACE {
            assert!(doc.contains(label) && doc.contains(describe_whitespace(w)), "{w:?} undocumented");
        }
        for (g, label) in settings::GRANULARITIES {
            assert!(doc.contains(label) && doc.contains(describe_granularity(g)), "{g:?} undocumented");
        }
        for tag in app::Tag::ALL {
            let row = format!("| {} | {} |", tag.label().to_uppercase(), tag.meaning());
            assert!(doc.contains(&row), "{tag:?} undocumented");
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

    /// The modules a part of the map in `ARCHITECTURE.md` lists, one per row, and
    /// what it says of them. A row that needs a second line indents it further.
    fn rows(map: &str) -> Vec<(&str, String)> {
        let mut rows: Vec<(&str, String)> = Vec::new();
        for line in map.lines().filter_map(|line| line.strip_prefix("    ")) {
            match (line.split_once(' '), rows.last_mut()) {
                (Some(("", more)), Some((_, text))) => *text += &format!(" {}", more.trim()),
                (Some((name, text)), _) => rows.push((name, text.trim().to_owned())),
                (None, _) => {}
            }
        }
        rows
    }

    /// Changes are planned on the module map, so a module it leaves out or one
    /// that is gone sends the plan the wrong way.
    #[test]
    fn the_architecture_page_lists_every_module() {
        let page = read("ARCHITECTURE.md");
        let map = page.split("```").nth(1).expect("the module map is the first code block");
        let (core, gui) = map.split_once("\ncrates/delgui ").expect("the map has both crates");
        for (map, folder) in [(core, "crates/delgui-core/src"), (gui, "crates/delgui/src")] {
            let named: Vec<&str> = rows(map).into_iter().map(|(name, _)| name).collect();
            let modules = modules(folder);
            let left_out: Vec<&String> = modules
                .iter()
                .filter(|module| *module != "lib" && !module.starts_with("app/tests"))
                .filter(|module| !named.contains(&module.as_str()) && !map.contains(&format!("{module}.rs")))
                .collect();
            assert!(left_out.is_empty(), "the module map leaves out {left_out:?} of {folder}");
            let gone: Vec<&&str> = named.iter().filter(|name| !modules.iter().any(|m| m == *name)).collect();
            assert!(gone.is_empty(), "the module map names {gone:?}, which {folder} does not have");
        }
    }

    /// Where the code does what `ARCHITECTURE.md` rules out, or no longer does
    /// what it says. The lists of every rule come from the page, so the page and
    /// the code can only change together.
    fn broken_rules(page: &str, core_manifest: &str, sources: &Sources) -> Vec<String> {
        let quoted = |text: &str| text.split('`').skip(1).step_by(2).map(str::to_owned).collect::<Vec<_>>();
        let rule = |start: &str| {
            let rule = page.split_once(start).unwrap_or_else(|| panic!("the page has no {start:?}")).1;
            rule.lines().next().unwrap_or_default().to_owned()
        };
        let map = page.split("```").nth(1).expect("the module map is the first code block");
        let part = |start: &str| {
            let part = map.split_once(&format!("\n  {start}")).unwrap_or_else(|| panic!("the map has no {start:?}")).1;
            let part: Vec<&str> = part.lines().skip(1).take_while(|line| line.starts_with("    ")).collect();
            rows(&part.join("\n")).into_iter().map(|(name, _)| name.to_owned()).collect::<Vec<_>>()
        };
        let mut broken = Vec::new();

        let mut crates = BTreeSet::new();
        let mut table = "";
        for line in core_manifest.lines().filter(|line| !line.starts_with('#')) {
            if let Some(header) = line.strip_prefix('[') {
                table = header.trim_end_matches(']');
                // `[dependencies.serde]` is a table of its own.
                crates.extend(table.split_once("dependencies.").map(|(_, name)| name.to_owned()));
            } else if table.ends_with("dependencies") && !table.ends_with("dev-dependencies") {
                crates.extend(line.split(['.', ' ', '=']).next().filter(|name| !name.is_empty()).map(str::to_owned));
            }
        }
        if crates != quoted(&rule("The only crates that `delgui-core` depends on are ")).into_iter().collect() {
            broken.push(format!("delgui-core depends on {crates:?}"));
        }

        let state = part("Application state").into_iter().filter(|module| module != "app").collect::<Vec<_>>();
        let views = rule("draws nothing. It never uses ");
        let (views, data) = views.split_once(", except for ").expect("what the state may take from a view");
        let mut never = vec![(state, quoted(views), quoted(data))];
        for start in ["- Pure modules in `delgui-core` (", "- Leaf UI modules ("] {
            let rule = rule(start);
            let (modules, others) = rule.split_once(") never use ").expect("what the rule forbids");
            never.push((quoted(modules), quoted(others), Vec::new()));
        }
        for (modules, others, allowed) in never {
            assert!(!modules.is_empty() && !others.is_empty(), "a rule about {modules:?} and {others:?}");
            for module in modules {
                let names = sources.names(&module).filter(|name| others.iter().any(|other| sources.is_from(name, other)));
                let names = names.map(|name| name.join("::")).filter(|name| {
                    !allowed.iter().any(|item| format!("{name}::").starts_with(&format!("delgui::{item}::")))
                });
                broken.extend(names.map(|name| format!("{module} uses {name}")));
            }
        }

        let widgets = rule("- Widgets and painting are for ");
        let (painters, harmless) = widgets.split_once(". All that other modules use of `egui` is ").expect("what is no widget");
        let (painters, harmless) = ([quoted(painters), part("Application views")].concat(), quoted(harmless));
        for module in sources.files().filter(|module| !painters.iter().any(|painter| painter == module)) {
            for name in sources.names(module) {
                if let [first, item, ..] = &name[usize::from(name[0] == "eframe")..] && first == "egui" && !harmless.contains(item) {
                    broken.push(format!("{module} uses {}", name.join("::")));
                }
            }
        }

        let used: Vec<&str> = sources.files().collect();
        for (module, text) in rows(map).into_iter().filter(|(module, _)| used.contains(module) && !["main", "app"].contains(module)) {
            let arrow = sources.arrow(module);
            if text.find("[->").map_or("", |at| &text[at..]) != arrow {
                broken.push(format!("the row of {module} has to end in {arrow:?}"));
            }
        }
        broken
    }

    #[test]
    fn the_modules_keep_to_the_dependency_rules() {
        let broken = broken_rules(&read("ARCHITECTURE.md"), &read("crates/delgui-core/Cargo.toml"), &Sources::new(read));
        assert!(broken.is_empty(), "ARCHITECTURE.md says otherwise:\n  {}", broken.join("\n  "));
    }

    /// A rule is worth as much as what it notices.
    #[test]
    fn a_forbidden_import_is_noticed_however_it_is_written() {
        let (page, manifest) = (read("ARCHITECTURE.md"), read("crates/delgui-core/Cargo.toml"));
        let sources = Sources::new(read);
        let with = |module: &str, code: &str| broken_rules(&page, &manifest, &sources.with(module, code, read));
        for (module, code, noticed) in [
            ("merge", "use crate::process::Cancel;", "merge uses delgui_core::process::Cancel"),
            ("ansi", "use crate::{\n    language,\n    watch::{self as files, FileWatcher},\n};", "ansi uses delgui_core::watch"),
            ("language", "use crate::Options as Choices;", "language uses delgui_core::delta::Options"),
            ("markers", "fn planted() -> Option<crate::config::DeltaConfig> { None }", "markers uses delgui_core::config::DeltaConfig"),
            ("merge", "use std::{cmp::Reverse, fs as disk};", "merge uses std::fs"),
            ("ansi", "fn planted() { ::std::process::exit(1) }", "ansi uses std::process::exit"),
            ("language", "use std::*;", "language uses std::*"),
            ("language", "extern crate libc; fn planted() { libc::getpid(); }", "language uses libc::getpid"),
            ("keys", "pub(crate) use crate::app::App;", "keys uses delgui::app::App"),
            ("cli", "fn planted() { use super::app::{self}; app::title(0); }", "cli uses delgui::app::title"),
            ("app/files", "use super::RichText;", "app/files uses egui::RichText"),
            ("app/follow", "use super::*; fn planted() { RichText::new(\"\"); }", "app/follow uses egui::RichText::new"),
            ("app/follow", "use super::*; fn planted(_: Frame) {}", "app/follow uses egui::Frame"),
            ("app/result", "use super::*; use ui::card;", "app/result uses delgui::ui::card"),
            ("app/navigation", "fn planted(ui: &mut egui::Ui) { ui.label(\"\"); }", "app/navigation uses egui::Ui"),
            ("app/document", "use egui::*;", "app/document uses egui::*"),
            ("settings", "use eframe::egui::{self as gui}; fn planted(_: &gui::Painter) {}", "settings uses eframe::egui::Painter"),
            ("app/result", "use super::ui;", "app/result uses delgui::ui"),
            ("app/messages", "use crate::ui::{Tone, banners};", "app/messages uses delgui::ui::banners"),
            ("app/messages", "fn planted(_: crate::ui::Tones) {}", "app/messages uses delgui::ui::Tones"),
            ("app/preferences", "const PLANTED: u8 = crate::theme::radius::CONTROL;", "app/preferences uses delgui::theme::radius::CONTROL"),
            ("app/files", "use crate::desktop;", "the row of app/files has to end in \"[-> desktop]\""),
            ("hotkey/linux", "use crate::render;", "the row of hotkey has to end in \"[-> app constants, desktop, keys, render]\""),
            ("settings", "use crate::app::Launch;", "the row of settings has to end in \"[-> app, app constants, "),
        ] {
            let broken = with(module, code);
            assert!(broken.iter().any(|line| line.starts_with(noticed)), "{code:?} in {module} went unnoticed: {broken:?}");
        }
        for code in [
            "// use crate::process::Cancel;",
            "/* use crate::process::Cancel; */",
            "const PLANTED: &str = \"\\\"crate::process::Cancel\";",
            "const PLANTED: &str = r#\"\"crate::process::Cancel\"#;",
            "const PLANTED: (char, char, &str) = ('\"', '\\'', \"crate::process::Cancel\");",
            "#[cfg(test)]\nmod planted { use crate::process::Cancel; }",
            "#[cfg(all(test, unix))]\npub(crate) fn planted<A: Into<(u8, u8)>, B>(_: A) -> Option<B> { crate::process::x(); None }",
            "#[test]\n#[ignore = \"slow\"]\nfn planted() { crate::process::x(); }",
            "enum Planted { #[cfg(test)] A(crate::process::Cancel), #[cfg(test)] B(crate::process::Cancel) }",
        ] {
            assert_eq!(with("merge", code), Vec::<String>::new(), "{code:?} names nothing that merge uses");
        }

        for table in ["serde = \"1\"", "egui.workspace = true", "[dependencies.serde]\nversion = \"1\"",
            "[target.'cfg(unix)'.dependencies]\nclap = \"4\"", "[build-dependencies]\ndelgui = { path = \"../delgui\" }"] {
            let planted = manifest.replace("\n[lints]", &format!("{table}\n\n[lints]"));
            assert_eq!(broken_rules(&page, &planted, &sources).len(), 1, "{table:?} went unnoticed");
        }
    }

    /// The page promises the oldest delta and Git that work, and only a run with
    /// exactly those can show it. The delta on a developer's machine is newer.
    #[test]
    fn the_oldest_promised_versions_are_the_ones_ci_tests() {
        let (workflow, page) = (read(".github/workflows/ci.yml"), read("docs/install.md"));
        for (program, variable) in [("delta", "DELTA_VERSION"), ("Git", "GIT_VERSION")] {
            let promise = page.split_once(&format!("**{program} ")).expect("a minimum version").1;
            let oldest = promise.split_once(" or newer**").expect("a minimum version").0;
            let tested = format!("{variable}: \"{oldest}.");
            assert!(workflow.contains(&tested), "docs/install.md promises {program} {oldest}, but ci.yml has no {tested:?}");
        }
    }

    /// A measurement nobody is told to run goes stale, and the design research
    /// quotes its numbers.
    #[test]
    fn every_timing_probe_is_in_the_bench_recipe_and_the_guide() {
        let (justfile, guide) = (read("justfile"), read("CONTRIBUTING.md"));
        let recipe = justfile.split_once("\nbench-probes:\n").expect("the recipe").1;
        let commands: Vec<&str> = recipe.lines().map_while(|line| line.strip_prefix("    ")).collect();
        let mut probes = Vec::new();
        for module in modules("crates/delgui/src") {
            let source = read(&format!("crates/delgui/src/{module}.rs"));
            let functions = source.split("\nfn ").skip(1).filter_map(|rest| Some(rest.split_once('(')?.0));
            probes.extend(functions.filter(|name| name.ends_with("_frame_cost")).map(str::to_owned));
        }
        assert!(!probes.is_empty(), "no probe found, so nothing was checked");
        for probe in probes {
            let command = commands.iter().find(|command| command.contains(&format!(" {probe} -- --ignored")));
            let command = command.unwrap_or_else(|| panic!("`just bench-probes` leaves out {probe}"));
            assert!(guide.contains(command), "CONTRIBUTING.md does not have {command:?}");
        }
    }

    #[test]
    fn the_pages_name_recipes_that_exist() {
        let justfile = read("justfile");
        let recipes: Vec<&str> = justfile
            .lines()
            .filter(|line| line.starts_with(|first: char| first.is_ascii_lowercase()) && line.contains(':'))
            .filter_map(|line| line.split([' ', ':']).next())
            .collect();
        for path in ["AGENTS.md", "CONTRIBUTING.md", "RELEASING.md", "docs/install.md", "docs/troubleshooting.md"] {
            let page = read(path);
            let blocks = page.split("```").skip(1).step_by(2).flat_map(str::lines);
            let commands = blocks.filter_map(|line| line.strip_prefix("just ")).chain(page.split("`just ").skip(1));
            for name in commands.filter_map(|command| command.split([' ', '`']).next()) {
                assert!(recipes.contains(&name), "{path} names `just {name}`, which the justfile does not have");
            }
        }
    }

    /// `dist-workspace.toml` decides which systems a release runs on, where the
    /// installer puts it and what Homebrew brings along, so the page that says
    /// all three is held to it.
    #[test]
    fn the_install_page_describes_what_a_release_ships() {
        let (config, page) = (read("dist-workspace.toml"), read("docs/install.md"));
        let between = |start: &str, end: &str| {
            let rest = config.split_once(start).unwrap_or_else(|| panic!("no {start:?} in dist-workspace.toml")).1;
            rest.split(end).next().unwrap_or_default()
        };
        let says = |text: &str| assert!(page.contains(text), "docs/install.md does not say {text:?}");
        let targets = between("\ntargets = [", "]");
        for target in targets.split('"').skip(1).step_by(2) {
            says(&format!("/releases/latest/download/delgui-{target}.tar.xz"));
        }
        says(&format!("built on Ubuntu {} ", between("x86_64-unknown-linux-gnu = \"ubuntu-", "\"")));
        assert!(!targets.contains("aarch64-unknown-linux"), "the page still sends Linux arm64 to the source build");
        says("Linux arm64, [build from source]");

        assert_eq!(between("\ninstall-path = \"", "\""), "CARGO_HOME");
        says("| The shell installer or Cargo | `~/.cargo/bin` |");
        let brings = between("\n[dist.dependencies.homebrew]", "\n[");
        assert!(brings.contains("\ngit-delta = ") && brings.contains("\ngit = "), "Homebrew brings only {brings}");
        let place = |heading: &str| page.find(heading).unwrap_or_else(|| panic!("no section {heading:?}"));
        assert!(place("\n## Install with Homebrew") < place("\n## Download a prebuilt binary"), "one command comes first");
    }

    /// Whoever opens the settings folder finds more than the preferences in it.
    #[test]
    fn the_pages_name_every_file_a_save_leaves() {
        let folder = tempfile::tempdir().unwrap();
        let settings = Settings::default();
        settings.save_to(&folder.path().join("app.ron"), &settings).unwrap();
        let left: Vec<_> = std::fs::read_dir(folder.path()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert!(left.iter().any(|name| name == "app.ron"), "{left:?}");
        for name in left {
            let name = format!("`{}`", name.display());
            for (page, text) in [(PATH, reference()), ("docs/privacy.md", read("docs/privacy.md"))] {
                assert!(text.contains(&name), "{page} does not explain {name}");
            }
        }
    }

    /// Git leaves a file behind after a resolved merge, not delgui, so what the
    /// page says about it is checked with the installed Git.
    #[test]
    fn the_git_page_explains_the_backup_a_resolved_merge_leaves() {
        const OFF: &str = "git config --global mergetool.keepBackup false";
        let page = read("docs/git.md");
        assert!(page.contains("`name.orig`") && page.contains(&format!("`{OFF}`")), "docs/git.md does not explain it");
        for turned_off in [false, true] {
            let folder = tempfile::tempdir().unwrap();
            let run = |command: &str| {
                let shell = std::process::Command::new("sh")
                    .args(["-ec", command])
                    .current_dir(folder.path())
                    .env("HOME", folder.path())
                    .envs([("GIT_CONFIG_NOSYSTEM", "1"), ("LC_ALL", "C")])
                    .env_remove("XDG_CONFIG_HOME")
                    .output()
                    .unwrap();
                assert!(shell.status.success(), "{command}: {shell:?}");
            };
            run("git init -q
                git config --global mergetool.ours.trustExitCode true
                git config --global mergetool.ours.cmd 'cp \"$LOCAL\" \"$MERGED\"'
                for stage in 1 2 3; do
                    printf '100644 %s %s\\tname\\n' $(echo $stage | git hash-object -w --stdin) $stage
                done | git update-index --index-info
                echo '<<<<<<<' > name");
            if turned_off {
                run(OFF);
            }
            run("git mergetool --tool=ours --no-prompt");
            assert_eq!(std::fs::read_to_string(folder.path().join("name")).unwrap(), "2\n");
            assert_eq!(folder.path().join("name.orig").exists(), !turned_off);
        }
    }

    /// A page describes the version it comes with. What an older release did
    /// differently stands in the upgrade section alone, since everyone else has
    /// to read past it: another page may only link there.
    #[test]
    fn only_the_upgrade_section_describes_an_older_release() {
        let changelog = read("CHANGELOG.md");
        let older: Vec<&str> = changelog
            .lines()
            .filter_map(|line| line.strip_prefix("## [")?.split_once(']'))
            .map(|(version, _)| version)
            .filter(|version| !["Unreleased", env!("CARGO_PKG_VERSION")].contains(version))
            .collect();
        assert!(older.contains(&"0.2.0"), "no older release found in the changelog: {older:?}");
        let summary = read("docs/SUMMARY.md");
        let chapters = summary.split("](").skip(1).filter_map(|link| link.split_once(')'));
        let mut pages: Vec<String> = chapters.map(|(page, _)| format!("docs/{page}")).collect();
        pages.extend(["README.md", "llms.txt", "llm.txt"].map(String::from));
        let mut stray = Vec::new();
        for page in pages {
            let mut heading = String::new();
            // Not the file for the generated page: another test may be writing it.
            let text = if page == PATH { reference() } else { read(&page) };
            for line in text.lines() {
                if line.starts_with('#') {
                    heading = line.to_owned();
                }
                let allowed = (page == "docs/install.md" && heading.starts_with("## Upgrading from "))
                    || line.contains("](install.md#upgrading-from-");
                if !allowed && older.iter().any(|version| line.contains(version)) {
                    stray.push(format!("{page}: {line}"));
                }
            }
        }
        assert!(stray.is_empty(), "these describe an older release outside docs/install.md:\n{}", stray.join("\n"));
    }

    /// What a side placement costs is a count the window shows, so the reference
    /// quotes that count rather than an estimate.
    #[test]
    fn the_reference_states_the_columns_a_side_placement_costs() {
        let columns = |placement| {
            let launch = Launch { preload: Some("one\ntwo\n".into()), combine: true, ..Launch::default() };
            let settings = Settings { result_placement: placement, ..Settings::default() };
            let mut window = open(egui::vec2(1600.0, 900.0), settings, launch);
            click(&mut window, "Compare");
            let shown = wait_for(&mut window, |text| text.ends_with(" columns"));
            shown.trim_end_matches(" columns").parse::<usize>().expect("a column count")
        };
        let [bottom, left, right] = ResultPlacement::ALL.map(columns);
        assert_eq!(left, right, "the two sides cost the same");
        let cost = format!("about {} of the {bottom} diff columns in a 1600 px window", bottom - right);
        assert!(reference().contains(&cost), "the reference does not say {cost:?}");
    }

    /// A newcomer follows the first page step by step, so the walk is taken here
    /// as it is written: a label, a count or a button that the page names and
    /// the window does not show fails, and so does a count it leaves out.
    #[test]
    fn the_first_comparison_page_describes_what_the_window_shows() {
        let page = read("docs/guide.md");
        let on_the_page = |label: &'static str| {
            assert!(page.contains(&format!("**{label}**")), "docs/guide.md does not name {label:?}");
            label
        };
        let mut window = open(egui::vec2(1240.0, 860.0), Settings::default(), Launch::default());
        for (panel, text) in ["Panel A editor", "Panel B editor"].iter().zip(tutorial_inputs()) {
            click(&mut window, panel);
            window.event(egui::Event::Paste(text.into()));
            window.step();
        }
        for count in ["1 of 1", "2 differences in 1 block"].map(on_the_page) {
            wait_for(&mut window, |text| text == count);
        }

        click(&mut window, on_the_page("Combine…"));
        click(&mut window, on_the_page("A · Pasted text"));
        wait_for(&mut window, |text| text == "2 changes from B");
        let take = on_the_page("Use B's version");
        assert_eq!(painted(&window).iter().filter(|text| *text == take).count(), 2, "a button for each change");
        click(&mut window, take);
        wait_for(&mut window, |text| text == "1 change from B");
        let result = window.get_by(|node| node.label().is_some_and(|label| label.starts_with("Result editor")));
        let result = result.value().expect("the result editor holds text");
        for line in ["timeout_seconds=45", "retries=2"] {
            assert!(page.contains(&format!("`{line}`")) && result.lines().any(|l| l == line), "{line} in {result:?}");
        }
    }
}
