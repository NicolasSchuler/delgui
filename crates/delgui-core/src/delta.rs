//! Locating, probing and invoking the `delta` binary.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use crate::fit::{LONG_LINE_TOKENS, LineLimits};
use crate::process::{Captured, RunError, over_two_inputs, run_simple_command, run_with_stdin};
pub use crate::process::{Cancel, Input, PROCESS_LIMITS, ProcessLimits, TIMEOUT_PER_MEGABYTE};
use crate::programs::Folders;
pub use crate::programs::INSTALL_FOLDERS;

/// Oldest delta we are willing to drive, as `(major, minor)`.
///
/// 0.18 is where the flags this app depends on (`--file-style=omit`,
/// `--default-language`) are all present and stable. Releases are
/// infrequent -- 0.18.2 (Sep 2024) to 0.19.0 (Mar 2026) -- so pinning a floor
/// costs little.
pub const MINIMUM_VERSION: (u32, u32) = (0, 18);

/// The style stated for each kind of line number: removed, added, unchanged.
///
/// delta's own colours leave the numbers of unchanged lines at a contrast of
/// 2.0:1 on a near-black background and 1.4:1 on a white one, and those of
/// removed lines at 1.9:1 on the dark one. These are ANSI names, so the
/// frontend's palette decides what they look like.
pub const LINE_NUMBER_STYLES: [(&str, &str); 3] = [
    ("line-numbers-minus-style", "red"),
    ("line-numbers-plus-style", "green"),
    ("line-numbers-zero-style", "brightblack"),
];

/// The left number column of the single-column view: delta's own format, with
/// `┊` (U+250A) in place of its `⋮` (U+22EE).
///
/// Most fixed-width fonts, Hack, Menlo and SF Mono among them, have no glyph for
/// those dots and would show an empty box in every row.
pub const UNIFIED_LEFT_FORMAT: &str = "{nm:^4}┊";

/// How many columns delta gives a tab unless its `tabs` option says otherwise.
pub const DEFAULT_TAB_WIDTH: usize = 8;

/// Every way a comparison or discovery command can fail.
///
/// `Display` is written for a person: it names the program, quotes the first
/// line of its complaint, and for a missing delta says how to install one.
/// [`DeltaError::Cancelled`] is the one that should not reach a person at all.
#[derive(Debug)]
pub enum DeltaError {
    /// `delta` is neither on PATH nor in one of the [`INSTALL_FOLDERS`]. Per the
    /// non-goals, this is fatal and loud: we do not fall back to rendering diffs
    /// ourselves.
    ///
    /// Also what [`Delta::discover_at`] reports for a path with nothing there,
    /// and what a render reports if [`Delta::path`] has since gone.
    NotFound,
    /// delta answered `--version` with a release older than
    /// [`MINIMUM_VERSION`].
    TooOld {
        /// The version it reported, as `major.minor.patch` -- `0.17.0`, say.
        /// The number alone, not the line `delta --version` printed: that line
        /// starts with the program's name, and the message supplies its own.
        found: String,
        /// Which delta that was. One on PATH is used even if a newer one is
        /// installed elsewhere, so the number alone could puzzle.
        path: PathBuf,
    },
    /// `delta --version` succeeded but printed no `major.minor` number, so
    /// there is nothing to hold against [`MINIMUM_VERSION`].
    UnreadableVersion {
        /// What it printed, trimmed, for the message to quote.
        output: String,
    },
    /// delta ran and refused the patch-rendering invocation. The owned Git step
    /// is where exit 1 means "the inputs differ"; delta itself must exit 0 after
    /// consuming that patch.
    ///
    /// Also used when a version probe or catalog lookup exits non-zero.
    Refused {
        /// delta's exit status; `None` when a signal killed it.
        code: Option<i32>,
        /// The first non-blank line of delta's stderr, colour escapes stripped,
        /// or a stock sentence if there was none. clap follows its one-line
        /// error with a usage block naming every flag, which is not something to
        /// put in front of a user.
        message: String,
    },
    /// `git` is neither on PATH nor in one of the [`INSTALL_FOLDERS`]. Every
    /// render owns its `git diff --no-index` step, so Git is a required part of
    /// the rendering pipeline.
    GitNotFound,
    /// Git failed the comparison [`require_git`] tries, and is older than
    /// [`MINIMUM_GIT_VERSION`], which explains it.
    GitTooOld {
        /// The version it reported, as `major.minor.patch`.
        found: String,
        /// Which Git that was, as in [`DeltaError::TooOld`].
        path: PathBuf,
    },
    /// `git diff --no-index` refused. Exit 1 with a produced patch means the
    /// inputs differ; exit 1 without one is still a failure, such as an input
    /// Git cannot get at.
    ///
    /// Also used when [`require_git`] or [`crate::config::discover`] fails.
    GitRefused {
        /// Git's exit status; `None` when a signal killed it.
        code: Option<i32>,
        /// Git's first complaint, or advice on checking the configuration
        /// when its diagnostics could include private values.
        message: String,
    },
    /// A child ran past its timeout and was killed along with its process
    /// group, so any helper it launched went with it.
    TimedOut {
        /// Which child ran too long, such as `"delta"`, `"git diff"` or `"git config"`.
        program: &'static str,
        /// The timeout it overran, not a measured run time. For a render that
        /// is [`PROCESS_LIMITS`] scaled by [`ProcessLimits::for_input`] for what
        /// the child was handed.
        after: Duration,
    },
    /// A child printed more on one stream than [`ProcessLimits`] allows, and
    /// was killed along with its process group rather than buffered without
    /// bound.
    OutputTooLarge {
        /// Which child, named as in [`DeltaError::TimedOut`].
        program: &'static str,
        /// `"stdout"` or `"stderr"`.
        stream: &'static str,
        /// The cap it went over, in bytes: [`ProcessLimits::stdout_bytes`] or
        /// [`ProcessLimits::stderr_bytes`], which no input size changes.
        limit: usize,
    },
    /// The caller withdrew the request through a [`Cancel`]. Not a failure of
    /// delta or of the inputs, so not something to put in front of a user.
    Cancelled,
    /// The operating system failed in some other way: spawning a child for a
    /// reason other than its absence, setting up a `/dev/fd` pipe, feeding a
    /// child its input, or waiting on it. This also covers malformed catalog
    /// output and a helper thread that panics.
    Io(std::io::Error),
}

impl std::fmt::Display for DeltaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(
                f,
                "`delta` was not found on PATH or where Homebrew, MacPorts, Cargo and ~/.local/bin install it.\n\
                 delgui renders diffs with the real delta binary and does not\n\
                 substitute its own renderer.\n\n  brew install git-delta\n  cargo install git-delta"
            ),
            Self::TooOld { found, path } => too_old(f, "delta", found, path, MINIMUM_VERSION),
            Self::UnreadableVersion { output } => {
                write!(f, "could not parse `delta --version` output: {output:?}")
            }
            Self::Refused { code, message } => match code {
                Some(c) => write!(f, "delta exited with status {c}.\n{message}"),
                None => write!(f, "delta was killed by a signal.\n{message}"),
            },
            Self::GitNotFound => write!(
                f,
                "`git` was not found on PATH or where Homebrew, MacPorts, Cargo and ~/.local/bin install it.\n\
                 delgui runs `git diff --no-index` before every delta render,\n\
                 so it needs Git too."
            ),
            Self::GitTooOld { found, path } => too_old(f, "Git", found, path, MINIMUM_GIT_VERSION),
            Self::GitRefused { code, message } => match code {
                Some(c) => write!(f, "git exited with status {c}.\n{message}"),
                None => write!(f, "git was killed by a signal.\n{message}"),
            },
            Self::TimedOut { program, after } => write!(
                f,
                "{program} did not finish within {} seconds",
                after.as_secs()
            ),
            Self::OutputTooLarge {
                program,
                stream,
                limit,
            } => write!(f, "{program} produced more than {limit} bytes on {stream}"),
            Self::Cancelled => write!(f, "the render was cancelled before it finished"),
            Self::Io(e) => write!(f, "comparison command failed: {e}"),
        }
    }
}

impl std::error::Error for DeltaError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

fn too_old(
    f: &mut std::fmt::Formatter<'_>, name: &str, found: &str, path: &Path, (major, minor): (u32, u32),
) -> std::fmt::Result {
    write!(
        f,
        "found {name} {found} at {}, but delgui needs at least {major}.{minor}.\n\
         Update it, or put the folder of a newer one first on PATH.",
        path.display()
    )
}

/// A located delta binary and the version it reported.
///
/// [`Delta::discover`] is how one is meant to be made, because it is what holds
/// the version against [`MINIMUM_VERSION`]; the fields are public, so tests
/// build one around a stand-in script and nothing checks it then. It holds no
/// process -- every call spawns a fresh child -- so it is cheap to clone onto a
/// render thread.
#[derive(Clone, Debug)]
pub struct Delta {
    /// The program every call spawns, exactly as it was given. From
    /// [`Delta::discover`] that is the full path it was found at.
    pub path: PathBuf,
    /// `(major, minor, patch)` parsed out of `version_string`; a missing or
    /// unparseable patch number reads as 0.
    pub version: (u32, u32, u32),
    /// What `delta --version` printed, trimmed -- `delta 0.19.2`, say. The
    /// frontend shows it as it is.
    pub version_string: String,
}

impl Delta {
    /// Probe `delta --version` and check it against [`MINIMUM_VERSION`].
    ///
    /// The delta on this process's `PATH` is used if there is one, even if it is
    /// too old. A GUI launched from Finder gets a `PATH` without the folders
    /// Homebrew or Cargo install into, so without one on `PATH` it is looked for
    /// in the [`INSTALL_FOLDERS`].
    ///
    /// # Errors
    ///
    /// As [`Delta::discover_at`]; [`DeltaError::NotFound`] means that no folder
    /// has it.
    pub fn discover() -> Result<Self, DeltaError> {
        Self::discover_at(&Self::locate())
    }

    /// The program that [`Delta::discover`] asks, for asking it something else at
    /// the same time.
    pub fn locate() -> PathBuf {
        Folders::of_this_process().find("delta")
    }

    /// Probe the delta at `path` and check it against [`MINIMUM_VERSION`].
    ///
    /// `path` is kept as given: a bare name is looked up on `PATH` at every
    /// spawn. Only the major and minor versions are compared; the patch number is
    /// recorded, not checked.
    ///
    /// # Errors
    ///
    /// - [`DeltaError::NotFound`] if there is no program at `path`.
    /// - [`DeltaError::Refused`] if `--version` exits non-zero or is killed.
    /// - [`DeltaError::UnreadableVersion`] if it prints no `major.minor` number.
    /// - [`DeltaError::TooOld`] if that number is below [`MINIMUM_VERSION`].
    /// - [`DeltaError::TimedOut`] or [`DeltaError::OutputTooLarge`] if it
    ///   overruns [`PROCESS_LIMITS`], and [`DeltaError::Io`] if it cannot be run
    ///   for any other reason.
    pub fn discover_at(path: &Path) -> Result<Self, DeltaError> {
        let output = probe_delta(path, &["--version"])?;
        let text = String::from_utf8_lossy(&output).trim().to_string();
        let version = parse_version(&text).ok_or_else(|| DeltaError::UnreadableVersion {
            output: text.clone(),
        })?;
        if (version.0, version.1) < MINIMUM_VERSION {
            return Err(DeltaError::TooOld {
                found: format!("{}.{}.{}", version.0, version.1, version.2),
                path: path.to_path_buf(),
            });
        }
        Ok(Self {
            path: path.to_path_buf(),
            version,
            version_string: text,
        })
    }

    /// Syntax themes this delta build knows about, as `(name, is_dark)`.
    ///
    /// # Errors
    ///
    /// Returns [`DeltaError`] if the command fails, exceeds [`PROCESS_LIMITS`]
    /// or prints an unrecognized listing.
    pub fn syntax_themes(&self) -> Result<Vec<(String, bool)>, DeltaError> {
        Self::syntax_themes_at(&self.path)
    }

    /// List the syntax themes of the delta at `path`, whose version may still be
    /// unknown.
    ///
    /// # Errors
    ///
    /// As [`Delta::syntax_themes`], and [`DeltaError::NotFound`] if there is
    /// no program at `path`.
    pub fn syntax_themes_at(path: &Path) -> Result<Vec<(String, bool)>, DeltaError> {
        let output = probe_delta(path, &["--paging=never", "--no-gitconfig", "--list-syntax-themes"])?;
        let listing = String::from_utf8_lossy(&output);
        let themes = listing
            .lines()
            .filter_map(|l| {
                let (kind, name) = l.split_once('\t')?;
                Some((name.trim().to_string(), kind.trim() == "dark"))
            })
            .filter(|(name, _)| !name.is_empty())
            .collect::<Vec<_>>();
        if themes.is_empty() && !listing.trim().is_empty() {
            return Err(invalid_listing("--list-syntax-themes"));
        }
        Ok(themes)
    }

    /// The file extensions delta lists for `--default-language`, sorted and
    /// lowercased for case-insensitive lookup.
    ///
    /// # Errors
    ///
    /// Returns [`DeltaError`] if the command fails, exceeds [`PROCESS_LIMITS`]
    /// or prints an unrecognized listing.
    pub fn languages(&self) -> Result<Vec<String>, DeltaError> {
        let output = probe_delta(&self.path, &["--paging=never", "--no-gitconfig", "--list-languages"])?;
        let listing = strip_sgr(&String::from_utf8_lossy(&output));
        let extensions = parse_languages(&listing);
        if extensions.is_empty() && !listing.trim().is_empty() {
            return Err(invalid_listing("--list-languages"));
        }
        Ok(extensions)
    }

    /// Render a comparison, returning delta's raw ANSI stdout.
    ///
    /// [`Delta::diff`] and then [`Delta::render_patch`] over its result, with no
    /// way to cancel. [`comparison::compare`](crate::comparison::compare) calls
    /// [`Delta::diff_cancellable`] and [`Delta::render_patch_reporting`] instead,
    /// because it keeps the patch and delta's warnings as well as the rendering.
    ///
    /// # Errors
    ///
    /// Whatever [`Delta::diff`] or [`Delta::render_patch`] returns. When the
    /// diff step fails, delta is never run.
    pub fn render(
        &self,
        left: &Input,
        right: &Input,
        opts: &Options,
    ) -> Result<Vec<u8>, DeltaError> {
        let patch = self.diff(left, right, opts)?;
        self.render_patch(&patch, opts)
    }

    /// Run the diff that [`Delta::render`] would have had delta run internally,
    /// and hand back the unified diff itself.
    ///
    /// Merge mode needs the comparison as *data* -- which lines of which buffer
    /// each hunk covers -- and taking that from delta's rendered output means
    /// reading program structure out of a presentation layer. Running the step
    /// here and piping the result to [`Delta::render_patch`] leaves exactly one
    /// diff in play instead of two that can disagree: `delta A B` is
    /// byte-identical to `git diff --no-index A B | delta` (research.md §7).
    ///
    /// Empty when `git diff` finds no differences, which takes the ignores in
    /// `opts` into account.
    ///
    /// # Errors
    ///
    /// - [`DeltaError::GitNotFound`] if there is no `git` to run.
    /// - [`DeltaError::GitRefused`] if `git diff` exits above 1, is killed, or
    ///   exits 1 without a patch, which is how it reports an input it cannot get
    ///   at.
    /// - [`DeltaError::TimedOut`] past [`PROCESS_LIMITS`] scaled by
    ///   [`ProcessLimits::for_input`] for the two sides' combined size.
    /// - [`DeltaError::OutputTooLarge`] if the patch outgrows
    ///   [`ProcessLimits::stdout_bytes`], or Git's stderr
    ///   [`ProcessLimits::stderr_bytes`].
    /// - [`DeltaError::Io`] if a `/dev/fd` pipe cannot be set up, a buffer
    ///   cannot be written into one, or `git` cannot be run for another reason.
    pub fn diff(&self, left: &Input, right: &Input, opts: &Options) -> Result<Vec<u8>, DeltaError> {
        self.diff_cancellable(left, right, opts, &Cancel::default())
    }

    /// [`Delta::diff`], stopped early -- child and all -- if `cancel` is
    /// raised while it runs.
    ///
    /// # Errors
    ///
    /// As [`Delta::diff`], and [`DeltaError::Cancelled`] once `cancel` is
    /// raised -- at once, with nothing spawned, if it already was.
    pub fn diff_cancellable(
        &self,
        left: &Input,
        right: &Input,
        opts: &Options,
        cancel: &Cancel,
    ) -> Result<Vec<u8>, DeltaError> {
        let out = run_git_diff(git(), left, right, opts, cancel)?;
        // Exit 1 plus a patch is "the files differ", which is the whole point.
        // Exit 1 with empty stdout and empty stderr also happens with
        // `--ignore-blank-lines` when only blank lines differ. Any higher
        // status, or exit 1 with stderr and no patch, is a refusal.
        let is_difference = out.status.code() == Some(1) && !out.stdout.is_empty();
        let ignored_difference = out.status.code() == Some(1) && out.stdout.is_empty() && out.stderr.is_empty();
        if !out.status.success() && !is_difference && !ignored_difference {
            return Err(DeltaError::GitRefused {
                code: out.status.code(),
                message: first_complaint(&out.stderr),
            });
        }
        if let Some(error) = out.input_error {
            return Err(DeltaError::Io(error));
        }
        Ok(out.stdout)
    }

    /// Render a diff we already hold, rather than one delta computes for itself.
    ///
    /// `patch` is a unified diff, normally what [`Delta::diff`] returned. It
    /// reaches delta on stdin, so `opts` supplies everything else delta is told.
    ///
    /// # Errors
    ///
    /// - [`DeltaError::NotFound`] if there is no program at [`Delta::path`].
    /// - [`DeltaError::Refused`] if delta exits non-zero or is killed -- given
    ///   a flag in [`Options::extra_args`] it does not know, for one.
    /// - [`DeltaError::TimedOut`] past [`PROCESS_LIMITS`] scaled by
    ///   [`ProcessLimits::for_input`] for the size of `patch`.
    /// - [`DeltaError::OutputTooLarge`] past [`ProcessLimits::stdout_bytes`] or
    ///   [`ProcessLimits::stderr_bytes`].
    /// - [`DeltaError::Io`] if delta cannot be run for another reason, or the
    ///   patch cannot be written to its stdin.
    pub fn render_patch(&self, patch: &[u8], opts: &Options) -> Result<Vec<u8>, DeltaError> {
        self.render_patch_cancellable(patch, opts, &Cancel::default())
    }

    /// [`Delta::render_patch`], stopped early -- child and all -- if `cancel`
    /// is raised while it runs.
    ///
    /// # Errors
    ///
    /// As [`Delta::render_patch`], and [`DeltaError::Cancelled`] once `cancel`
    /// is raised -- at once, with nothing spawned, if it already was.
    ///
    /// # Panics
    ///
    /// Only if the operating system refuses to start a thread, as
    /// [`std::thread::spawn`] does: the patch is fed to delta's stdin from one.
    pub fn render_patch_cancellable(
        &self,
        patch: &[u8],
        opts: &Options,
        cancel: &Cancel,
    ) -> Result<Vec<u8>, DeltaError> {
        self.render_patch_reporting(patch, opts, cancel)
            .map(|rendering| rendering.output)
    }

    /// [`Delta::render_patch_cancellable`], keeping what delta said on stderr
    /// while it succeeded.
    ///
    /// delta can exit 0 having ignored part of what it was asked: a
    /// `syntax-theme` it does not know is answered with `[bat warning]: Unknown
    /// theme 'x', using default.` and a rendering in some other theme. Nothing
    /// in the rendering says so, which is why the frontend asks for this form.
    ///
    /// # Errors
    ///
    /// As [`Delta::render_patch_cancellable`].
    ///
    /// # Panics
    ///
    /// As [`Delta::render_patch_cancellable`].
    pub fn render_patch_reporting(
        &self,
        patch: &[u8],
        opts: &Options,
        cancel: &Cancel,
    ) -> Result<Rendering, DeltaError> {
        if cancel.is_cancelled() {
            return Err(DeltaError::Cancelled);
        }
        let mut cmd = Command::new(&self.path);
        cmd.args(opts.to_args());
        opts.apply_env(&mut cmd);
        // Scaled by the patch rather than by the panels: the patch is all delta
        // is handed, and it is what grows with how much of the pair differs.
        let limits = PROCESS_LIMITS.for_input(patch.len() as u64);
        let out = run_with_stdin(cmd, patch, "delta", limits, cancel)
            .map_err(|e| map_run_error_at(e, DeltaError::NotFound, opts.working_dir.as_deref()))?;
        if !out.status.success() {
            return Err(DeltaError::Refused {
                code: out.status.code(),
                message: first_complaint(&out.stderr),
            });
        }
        if let Some(error) = out.input_error {
            return Err(DeltaError::Io(error));
        }
        Ok(Rendering {
            warnings: complaints(&out.stderr),
            output: out.stdout,
        })
    }
}

/// What a delta that exited successfully produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendering {
    /// delta's raw ANSI stdout, as [`Delta::render_patch`] returns it.
    pub output: Vec<u8>,
    /// What delta printed on stderr although it succeeded: one entry per
    /// distinct non-blank line, colour escapes stripped, in the order printed
    /// and at most [`MAX_WARNINGS`] of them. Empty for a render delta had
    /// nothing to say about, which is nearly all of them.
    pub warnings: Vec<String>,
}

/// How many stderr lines of a successful render are kept as warnings.
///
/// They are shown to a person, and a child that repeats itself per input line
/// could otherwise fill [`ProcessLimits::stderr_bytes`] with them.
pub const MAX_WARNINGS: usize = 4;

/// Oldest Git whose `diff --no-index` reads the pipes that carry the panels, as
/// `(major, minor)`.
///
/// [`require_git`] tries such a comparison and names this version only if that
/// fails, so an older Git with the change added by its distribution will do.
pub const MINIMUM_GIT_VERSION: (u32, u32) = (2, 42);

/// The Git that comparisons, the start-up check and configuration discovery run.
///
/// Settled once per process, so that all three speak of the same one.
pub(crate) fn git() -> &'static Path {
    static GIT: OnceLock<PathBuf> = OnceLock::new();
    let apples = cfg!(target_os = "macos").then_some(Path::new("/usr/bin/git"));
    GIT.get_or_init(|| locate_git(&Folders::of_this_process(), apples))
}

/// `PATH` decides, unless all it has is the Git that comes with macOS.
///
/// That one is on every `PATH`. It can be older than [`MINIMUM_GIT_VERSION`],
/// and without Apple's developer tools it only offers to install them, so an
/// app started from the Dock would never get to the newer one from Homebrew.
fn locate_git(folders: &Folders, apples: Option<&Path>) -> PathBuf {
    let git = folders.find("git");
    if Some(git.as_path()) == apples
        && let Some(other) = folders.find_other("git", &git)
        && git_version(&git).is_none_or(|(major, minor, _)| (major, minor) < MINIMUM_GIT_VERSION)
    {
        return other;
    }
    git
}

fn git_version(git: &Path) -> Option<(u32, u32, u32)> {
    let mut cmd = Command::new(git);
    cmd.arg("--version");
    let out = run_simple_command(cmd, "git", PROCESS_LIMITS).ok()?;
    if !out.status.success() {
        return None;
    }
    parse_version(&String::from_utf8_lossy(&out.stdout))
}

/// `git diff --no-index` as every comparison and the start-up check run it. Only
/// the two pipes are missing.
///
/// Two buffers belong to no repository, so none may have a say in how they are
/// compared: Git starts in a folder without one, and without the variables that
/// name one, which `git difftool` sets for its tools. Otherwise a `.gitattributes`
/// in the folder delgui was started in turns every diff into "Binary files
/// differ", and a damaged `.git/config` there stops them all.
fn git_diff_command(git: &Path, opts: &Options) -> Command {
    let mut cmd = Command::new(git);
    cmd.args(opts.git_diff_args());
    opts.apply_env(&mut cmd);
    cmd.current_dir("/").env_remove("GIT_DIR").env_remove("GIT_WORK_TREE");
    // Git refuses to run with this one where there is no repository.
    cmd.env_remove("GIT_ATTR_SOURCE");
    cmd
}

fn run_git_diff(
    git: &Path,
    left: &Input,
    right: &Input,
    opts: &Options,
    cancel: &Cancel,
) -> Result<Captured, DeltaError> {
    let limits = PROCESS_LIMITS.for_input((left.as_bytes().len() + right.as_bytes().len()) as u64);
    over_two_inputs(|| git_diff_command(git, opts), left, right, "git diff", limits, cancel)
        .map_err(|e| map_run_error(e, DeltaError::GitNotFound))
}

/// Confirm Git can compare the pipes that carry panel contents.
///
/// Every render owns its `git diff --no-index` step, so a missing Git is as
/// fatal as a missing delta. Asking once at startup is the difference between a
/// message that names the problem and a diff area that fails identically on
/// every keystroke.
///
/// `git` is looked up like delta in [`Delta::discover`], with one exception. If
/// `PATH` only has the Git that comes with macOS, and that is too old or does not
/// run, one from the [`INSTALL_FOLDERS`] is used.
///
/// # Errors
///
/// [`DeltaError::GitNotFound`] if there is no `git` to run,
/// [`DeltaError::GitTooOld`] if it cannot read both test buffers and its version
/// explains that, and [`DeltaError::GitRefused`] with Git's own complaint if the
/// version does not. [`DeltaError::TimedOut`], [`DeltaError::OutputTooLarge`] and
/// [`DeltaError::Io`] arise as they do for any child.
pub fn require_git() -> Result<(), DeltaError> {
    check_git(git())
}

fn check_git(git: &Path) -> Result<(), DeltaError> {
    let opts = Options { inherit_gitconfig: false, ..Options::default() };
    let (left, right) = (Input::new("delgui-left\n"), Input::new("delgui-right\n"));
    let out = run_git_diff(git, &left, &right, &opts, &Cancel::default())?;
    // Older Git on Linux successfully compares the two /dev/fd symlink
    // targets ("pipe:[...]") instead of reading either file. Check both
    // payloads so treating both pipes as empty cannot pass either.
    if out.status.code() == Some(1) && out.stdout.ends_with(b"\n-delgui-left\n+delgui-right\n") {
        return out.input_error.map_or(Ok(()), |error| Err(DeltaError::Io(error)));
    }
    if let Some((major, minor, patch)) = git_version(git)
        && (major, minor) < MINIMUM_GIT_VERSION
    {
        return Err(DeltaError::GitTooOld {
            found: format!("{major}.{minor}.{patch}"),
            path: git.to_path_buf(),
        });
    }
    let reason = if out.stderr.trim_ascii().is_empty() {
        "It did not read them from `/dev/fd`.".to_owned()
    } else {
        first_complaint(&out.stderr)
    };
    Err(DeltaError::GitRefused {
        code: out.status.code(),
        message: format!(
            "{} could not compare two short texts, which delgui tries before it starts.\n{reason}\n\
             Repair it, or put the folder of another Git first on PATH.",
            git.display()
        ),
    })
}

fn probe_delta(path: &Path, args: &[&str]) -> Result<Vec<u8>, DeltaError> {
    let mut cmd = Command::new(path);
    cmd.args(args)
        .env_remove("DELTA_FEATURES")
        .env_remove("DELTA_NAVIGATE")
        .env_remove("DELTA_EXPERIMENTAL_MAX_LINE_DISTANCE_FOR_NAIVELY_PAIRED_LINES")
        .env_remove("BAT_THEME");
    clear_config_overrides(&mut cmd);
    let out = run_simple_command(cmd, "delta", PROCESS_LIMITS)
        .map_err(|e| map_run_error(e, DeltaError::NotFound))?;
    if !out.status.success() {
        return Err(DeltaError::Refused {
            code: out.status.code(),
            message: first_complaint(&out.stderr),
        });
    }
    Ok(out.stdout)
}

fn invalid_listing(flag: &str) -> DeltaError {
    DeltaError::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!("could not read the output of `delta {flag}`"),
    ))
}

/// Discovery must see the same Git configuration as the diff and render steps,
/// and all three read a child's complaints from its stderr. Remove all
/// `GIT_TRACE*` variables as well so `/dev/stderr`, `/dev/stdout` or fd paths
/// cannot pollute stdout/stderr.
pub(crate) fn clear_config_overrides(cmd: &mut Command) {
    cmd.env_remove("GIT_CONFIG_PARAMETERS");
    cmd.env_remove("GIT_CONFIG_COUNT");
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if name.starts_with("GIT_CONFIG_KEY_")
            || name.starts_with("GIT_CONFIG_VALUE_")
            || name.starts_with("GIT_TRACE")
        {
            cmd.env_remove(key);
        }
    }
}

pub(crate) fn map_run_error(error: RunError, not_found: DeltaError) -> DeltaError {
    map_run_error_at(error, not_found, None)
}

pub(crate) fn map_run_error_at(error: RunError, not_found: DeltaError, working_dir: Option<&Path>) -> DeltaError {
    match error {
        RunError::Io(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if let Some(dir) = working_dir && !dir.exists() {
                DeltaError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("working directory does not exist: {}", dir.display()),
                ))
            } else {
                not_found
            }
        }
        RunError::Io(error) => DeltaError::Io(error),
        RunError::TimedOut { program, after } => DeltaError::TimedOut { program, after },
        RunError::OutputTooLarge {
            program,
            stream,
            limit,
        } => DeltaError::OutputTooLarge {
            program,
            stream,
            limit,
        },
        RunError::Cancelled => DeltaError::Cancelled,
    }
}

/// The useful part of delta's stderr: clap prints a one-line error followed by
/// a usage block naming every flag it knows, which is not something to put in
/// front of a user. Skip leading `[bat warning]:` lines when a real error or
/// panic follows them.
fn first_complaint(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let plain = strip_sgr(&text);
    let lines = || plain.lines().map(str::trim).filter(|l| !l.is_empty());
    lines()
        .find(|l| !l.starts_with("[bat warning]:"))
        .or_else(|| lines().next())
        .unwrap_or("The command printed no diagnostic.")
        .to_string()
}

/// Extensions from `delta --list-languages`, with colours already stripped.
/// A long list of extensions continues on rows with a blank name column.
fn parse_languages(listing: &str) -> Vec<String> {
    use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

    // Infer the display column from a padded name. A name that fills the column
    // (such as HTTP Request and Response) may have only one space after it.
    let Some(column) = listing.lines().find_map(|line| {
        let (name, rest) = line.split_once("  ")?;
        if name.is_empty() || rest.trim().is_empty() {
            return None;
        }
        let prefix = &line[..line.len() - rest.trim_start().len()];
        Some(prefix.width())
    }) else {
        return Vec::new();
    };
    let mut extensions = listing.lines()
        .filter_map(|line| {
            let mut width = 0usize;
            for (idx, c) in line.char_indices() {
                if width >= column {
                    return Some(&line[idx..]);
                }
                width += c.width().unwrap_or(0);
            }
            None
        })
        .flat_map(|row| row.split(','))
        .map(str::trim)
        .filter(|extension| !extension.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>();
    extensions.sort();
    extensions.dedup();
    extensions
}

/// Every distinct non-blank line of a child's stderr, up to [`MAX_WARNINGS`].
fn complaints(stderr: &[u8]) -> Vec<String> {
    let plain = strip_sgr(&String::from_utf8_lossy(stderr));
    let mut lines: Vec<String> = Vec::new();
    for line in plain.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if lines.len() == MAX_WARNINGS {
            break;
        }
        if !lines.iter().any(|seen| seen == line) {
            lines.push(line.to_string());
        }
    }
    lines
}

/// delta colours its own error messages, and they are quoted back into a GUI
/// that has no terminal to interpret them.
fn strip_sgr(text: &str) -> String {
    if !text.contains('\u{1b}') {
        return text.to_owned();
    }
    crate::ansi::parse(text.as_bytes())
        .into_iter()
        .map(|row| row.plain_text())
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    text.split_whitespace().find_map(|token| {
        if !token.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return None;
        }
        let mut parts = token.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts
            .next()
            .and_then(|p| p.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|digits| digits.parse().ok())
            .unwrap_or(0);
        Some((major, minor, patch))
    })
}

/// Which of delta's two colour schemes to render in.
///
/// delta normally works this out by querying the terminal for its background,
/// which a GUI process has none of -- it falls back to dark. Stating it matters
/// because it decides the plus and minus backgrounds (`#002800`/`#3f0001` dark,
/// `#d0ffd0`/`#ffe0e0` light) *independently* of `syntax_theme`, so a light diff
/// on dark chrome is otherwise easy to produce by accident.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Appearance {
    /// `--dark`: the `#002800`/`#3f0001` backgrounds, and what delta falls back
    /// to when there is no terminal to ask.
    Dark,
    /// `--light`: the `#d0ffd0`/`#ffe0e0` backgrounds.
    Light,
}

impl Appearance {
    /// Whether this is [`Appearance::Dark`].
    pub fn is_dark(self) -> bool {
        self == Self::Dark
    }

    /// The syntax theme delta uses on this background when none is named.
    ///
    /// Only when none is named: what it uses for a name it does not know is
    /// the same on either background.
    pub fn default_syntax_theme(self) -> &'static str {
        match self {
            Self::Dark => "Monokai Extended",
            Self::Light => "GitHub",
        }
    }
}

/// How much of a whitespace change counts as a difference.
///
/// Every comparable tool offers some form of this, and it is the difference
/// between re-indenting a file being one difference or forty. Git spells it
/// three ways and they are not interchangeable: `-b` still reports a line that
/// gained indentation, where `-w` does not.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Whitespace {
    /// Every space is a difference. Git's own default.
    #[default]
    Exact,
    /// `-b`: changes in the *amount* of whitespace, including at end of line.
    Amount,
    /// `-w`: whitespace anywhere, including indentation.
    All,
}

impl Whitespace {
    fn flag(self) -> Option<&'static str> {
        match self {
            Self::Exact => None,
            Self::Amount => Some("--ignore-space-change"),
            Self::All => Some("--ignore-all-space"),
        }
    }
}

/// What to stop calling a difference.
///
/// These reach `git diff` and nothing else, which is why they sit apart from
/// the delta options: `delta -w a b` is not an ignore, it is delta parsing
/// `-w` as `--width` and then refusing the filename. Owning the diff step is
/// what makes them reachable at all.
///
/// Reading only. [`Mode::Merge`](crate::comparison::Mode::Merge) puts all of
/// them back to the default, which ignores nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IgnoreRules {
    /// How much of a whitespace change counts.
    pub whitespace: Whitespace,
    /// `--ignore-blank-lines`: a change whose lines are all blank is not a
    /// difference.
    pub blank_lines: bool,
    /// `--ignore-cr-at-eol`. The cheap half of the CRLF problem: a file saved on
    /// Windows against one saved anywhere else differs on every single line.
    pub cr_at_eol: bool,
    /// `--ignore-matching-lines`: changes where every changed line matches are
    /// not differences. A timestamp or a build number is the case for it.
    pub matching: Option<String>,
}

// Both methods name every rule rather than ending in `..`: a new one does not
// compile until it reaches Git and there are words for it on screen.
impl IgnoreRules {
    /// The rules as `git diff` takes them.
    fn args(&self) -> Vec<String> {
        let Self { whitespace, blank_lines, cr_at_eol, matching } = self;
        let mut a: Vec<String> = Vec::new();
        a.extend(whitespace.flag().map(String::from));
        if *blank_lines {
            a.push("--ignore-blank-lines".into());
        }
        if *cr_at_eol {
            a.push("--ignore-cr-at-eol".into());
        }
        // One argument rather than `-I` and its value, so that a pattern
        // beginning with a dash stays a pattern and does not become an option.
        if let Some(pattern) = matching {
            a.push(format!("--ignore-matching-lines={pattern}"));
        }
        a
    }

    /// What is being ignored, for saying so on screen. `None` when nothing is.
    ///
    /// An ignore that suppresses a difference silently is the one way this does
    /// harm, so the app never leaves it invisible.
    pub fn describe(&self) -> Option<String> {
        let Self { whitespace, blank_lines, cr_at_eol, matching } = self;
        let mut what: Vec<&str> = Vec::new();
        match whitespace {
            Whitespace::Exact => {}
            Whitespace::Amount => what.push("whitespace changes"),
            Whitespace::All => what.push("whitespace"),
        }
        if *blank_lines {
            what.push("blank lines");
        }
        if *cr_at_eol {
            what.push("line endings");
        }
        if matching.is_some() {
            what.push("matching lines");
        }
        (!what.is_empty()).then(|| format!("ignoring {}", what.join(", ")))
    }
}

/// How finely a changed line is coloured *within* the line.
///
/// delta refines a removed/added line pair into emphasized spans, and two
/// separate knobs decide what comes out: `--max-line-distance` says whether a
/// pair is close enough to be refined at all, and `--word-diff-regex` says what
/// a token is. This is the one control over both, because "how much of the line
/// is highlighted" is one question to a reader.
///
/// Measured against delta 0.19.2 on `examples/config_before.rs` vs
/// `config_after.rs`, on `"hi"` becoming `"hello"`:
/// `Character` marks `i`, `Word` marks `hi`, and `Line` marks neither -- the
/// whole line carries the plain removed background and nothing inside it is
/// picked out. `granularity_narrows_what_is_emphasized` pins exactly that.
///
/// None of them marks a part of what a reader takes for one character, such as
/// an emoji made of several, or a letter with its accents.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Granularity {
    /// One character is one token, so only the characters that actually differ
    /// are marked. The default: a one-character change is the one a reader is
    /// most likely to miss.
    #[default]
    Character,
    /// A changed word is marked whole, as delta does by itself.
    Word,
    /// No within-line diff at all. The removed and added lines are coloured as
    /// wholes, which is what `diff` has always looked like.
    Line,
}

impl Granularity {
    /// The flag that *defines* this mode, and only that one.
    ///
    /// `Character` and `Word` leave `--max-line-distance` alone deliberately:
    /// 0.6 against 0.8 is a real tuning, not a granularity, and a user who set
    /// it in their gitconfig meant it. The corollary is that a gitconfig
    /// `max-line-distance = 0` leaves this control nothing to size -- the same
    /// way any other inherited `[delta]` key wins, and only while
    /// `inherit_gitconfig` is on to say so.
    fn arg(self) -> &'static str {
        match self {
            // Stated rather than left to delta, for the reason every other
            // default here is stated: a `[delta]` section can set it, and then
            // the control would silently do nothing.
            //
            // delta compares what its pattern leaves over by character, as a
            // reader counts them, so this one matches nothing. A `.` would make a
            // token of every code point, and mark half an emoji.
            Self::Character => r"--word-diff-regex=[^\s\S]",
            // delta's `\w+`, except that no word begins with an accent or a joiner.
            // Those belong to the character before them, and an emoji has some.
            Self::Word => r"--word-diff-regex=[^\W\p{M}\p{Join_Control}]\w*",
            Self::Line => "--max-line-distance=0",
        }
    }
}

/// Everything that decides what a render looks like, for both halves of the
/// pipeline.
///
/// [`Options::git_diff_args`] carries what shapes the diff -- the ignores,
/// `context` and `pin_hunk_structure` -- and [`Options::to_args`] what delta
/// draws with. [`Options::fingerprint`] is both, which is why the render cache
/// is keyed off it and not off either half.
#[derive(Clone, Debug)]
pub struct Options {
    /// Terminal columns. delta's whole layout keys off this, so the GUI must
    /// translate its pixel width into a column count and re-render on resize.
    pub width: u16,
    /// `--side-by-side`: removed lines on the left, added on the right. delta
    /// forces line numbers on in this layout; see `line_numbers`.
    pub side_by_side: bool,
    /// `--line-numbers`. Off in the unified view keeps the `+` and `-` instead,
    /// because colour would otherwise be all that tells an added line from a
    /// removed one. Side by side, delta switches numbers on for itself and has
    /// no flag to refuse, so [`Options::to_args`] empties both line-number
    /// column formats, which takes the column separators with them.
    pub line_numbers: bool,
    /// Whether a side-by-side line continues on further rows, up to
    /// [`LineLimits::wrap_lines`] of them. Off truncates each side at its
    /// column edge. The single column never wraps.
    pub wrap: bool,
    /// How long lines are drawn before they are cut.
    ///
    /// [`compare`](crate::comparison::compare) chooses these for every patch
    /// and puts them in place of what is here. Only a caller that renders a
    /// patch itself has a use for setting them.
    pub limits: LineLimits,
    /// delta's `@@ …` replacement: a boxed line number above each hunk. Useful
    /// on a long diff and pure noise on a two-buffer comparison of ten lines,
    /// where the app's own panel headers already say what is being compared.
    pub hunk_headers: bool,
    /// Label every hunk header, so the caller can say which rows belong to which
    /// hunk. `--hunk-label` is the only way to ask.
    ///
    /// It applies to whatever header style is in force, so this does not decide
    /// whether a header is drawn -- `hunk_headers` still does. With headers off,
    /// the cheapest markable header is drawn instead of none, and the caller
    /// drops the row once it has been found (`merge::prepare_rows`); the result
    /// is byte-identical to `--hunk-header-style=omit`, which
    /// `dropping_the_marked_rows_restores_the_unmarked_rendering` pins.
    ///
    /// Merge mode therefore asks for headers off as well as marks on: it draws
    /// its own control row, and delta's decoration rules would land inside the
    /// hunk rather than above it.
    pub marked_hunks: bool,
    /// Pin the diff's shape, so a hunk is the same hunk whatever git is
    /// configured to do.
    ///
    /// Merge mode describes every take as a pair of line ranges, so it owns the
    /// structure it operates on. A plain render must not: `diff.indentHeuristic`
    /// is on by default and moves hunk boundaries in indented code -- an added
    /// function comes out whole with it and split mid-comment without it -- and
    /// delta's own two-file mode reads it. Forcing it off everywhere would make
    /// every ordinary diff worse than the one delta would have drawn.
    pub pin_hunk_structure: bool,
    /// What to stop calling a difference.
    pub ignore: IgnoreRules,
    /// How much of a changed line is picked out inside it. Unlike the ignores
    /// above this is presentation only -- it reaches delta, never the diff -- so
    /// merge mode leaves it exactly as the user set it.
    pub granularity: Granularity,
    /// Lines of unchanged context each hunk carries, for the diff step.
    ///
    /// Three is git's default and what delta uses when it runs the diff itself.
    /// Merge mode drops it to zero: at three, `examples/config_before.rs` and
    /// `config_after.rs` -- thirteen lines with four independent changes --
    /// arrive as a *single* hunk, which is one take for the whole file.
    /// Wide enough to mean "the whole file": `u8` would cap the offer at 255
    /// lines of context, which is not the same offer.
    pub context: u32,
    /// `--syntax-theme`, by a name [`Delta::syntax_themes`] lists. `None`
    /// passes nothing, which leaves delta's default or an inherited one.
    pub syntax_theme: Option<String>,
    /// Colour scheme to pin delta to. `None` leaves the choice to delta and to
    /// gitconfig, which is what the tests want; the GUI always states it so the
    /// diff cannot disagree with the window around it.
    pub appearance: Option<Appearance>,
    /// Fallback syntax used when delta cannot infer one from a filename --
    /// which is the case for every pasted panel. Note delta infers from the
    /// *right-hand* path only, so a paste on the right silently loses
    /// highlighting without this.
    pub default_language: Option<String>,
    /// Named feature presets to activate, passed as `--features`.
    pub features: Vec<String>,
    /// Inherit `[delta]` from gitconfig. The resolved `DELTA_FEATURES` selection
    /// belongs in [`features`](Self::features) after discovery. When false we
    /// pass `--no-gitconfig`, which is the only way to get reproducible output
    /// for tests (`GIT_CONFIG_GLOBAL` is *not* honoured by delta).
    pub inherit_gitconfig: bool,
    /// What delta will find in gitconfig under these options, one value per
    /// option of its own, as [`DeltaConfig::inherited_by`] resolves it.
    ///
    /// delta reads the configuration itself. This is here because an argument
    /// beats it: [`Options::to_args`] states the line-number colours and
    /// separator and the `+` and `-` only where the user has not said otherwise.
    /// Left empty, they are stated over whatever the user set.
    ///
    /// [`DeltaConfig::inherited_by`]: crate::config::DeltaConfig::inherited_by
    pub inherited: BTreeMap<String, String>,
    /// Directory delta runs in. This is load-bearing: a repo-local `[delta]`
    /// section is picked up from here when `inherit_gitconfig` is set. The `git
    /// diff` step runs outside every repository, whatever this says.
    pub working_dir: Option<PathBuf>,
    /// Appended to delta's argv verbatim, after everything the fields above
    /// produce. It is for flags they do not cover: repeating a flag
    /// [`Options::to_args`] already emits is not an override, and delta exits 2
    /// on a repeated `--hunk-header-style`, for instance.
    pub extra_args: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            width: 120,
            side_by_side: false,
            line_numbers: true,
            wrap: true,
            limits: LineLimits::default(),
            hunk_headers: true,
            marked_hunks: false,
            pin_hunk_structure: false,
            ignore: IgnoreRules::default(),
            granularity: Granularity::default(),
            context: 3,
            syntax_theme: None,
            appearance: None,
            default_language: None,
            features: Vec::new(),
            inherit_gitconfig: true,
            inherited: BTreeMap::new(),
            working_dir: None,
            extra_args: Vec::new(),
        }
    }
}

impl Options {
    /// The owned Git half of the render pipeline.
    ///
    /// Includes the final `--` before the two operands, so a frontend can
    /// show the actual pipeline without duplicating safety-critical flags.
    pub fn git_diff_args(&self) -> Vec<String> {
        let mut a = vec![
            "--no-pager".into(),
            "diff".into(),
            "--no-index".into(),
            // Colour would arrive inside the text we are about to parse. Git
            // suppresses it when not writing to a terminal, but `color.diff =
            // always` in a gitconfig overrides that.
            "--no-color".into(),
            // Never execute configured helpers against private panel content.
            "--no-ext-diff".into(),
            "--no-textconv".into(),
            // The user's own attributes file can call everything binary, and Git
            // does so itself for a text with a NUL in it. The diff would then be
            // one line without anything to read or take.
            "--text".into(),
            // `diff.orderFile` may be relative, and Git stops if it is not in
            // the folder Git runs in. One pair has no order to begin with.
            "-O/dev/null".into(),
        ];
        // Only where a hunk is a pair of line ranges something will be spliced
        // at; see the field. A plain render leaves git's own heuristics alone.
        if self.pin_hunk_structure {
            a.push("--diff-algorithm=myers".into());
            a.push("--no-indent-heuristic".into());
        }
        a.extend(self.ignore.args());
        // Stated rather than inherited from `diff.context`, because the width is
        // a control the app offers and merge mode depends on it being zero.
        a.push(format!("--unified={}", self.context));
        if self.context == 0 {
            // Even at zero context Git may join nearby edits according to
            // diff.interHunkContext. They must be separately takeable.
            a.push("--inter-hunk-context=0".into());
        }
        a.push("--".into());
        a
    }

    /// How many columns each tab takes in what delta draws with these options.
    ///
    /// delta writes that many spaces for a tab wherever on the line it stands,
    /// so this is a width and not the distance between tab stops. With
    /// `tabs = 0` it leaves the tabs in and counts one column for each.
    pub fn tab_width(&self) -> usize {
        self.configured("tabs").and_then(|tabs| tabs.parse().ok()).map_or(DEFAULT_TAB_WIDTH, |columns: usize| columns.max(1))
    }

    /// What the user's configuration sets for `key`, one of delta's options.
    pub(crate) fn configured(&self, key: &str) -> Option<&str> {
        self.inherited.get(key).filter(|_| self.inherit_gitconfig).map(String::as_str)
    }

    /// delta's argv for this render; the patch itself arrives on stdin.
    ///
    /// Only what delta draws with: settings that shape the diff are in
    /// [`Options::git_diff_args`], so this alone is not a cache key -- use
    /// [`Options::fingerprint`]. Public so a frontend can show the command it
    /// actually runs.
    pub fn to_args(&self) -> Vec<String> {
        // Named in full rather than with `..`: a new option does not compile
        // until delta is told about it here or it is listed with the rest.
        let Self {
            width, side_by_side, line_numbers, wrap, limits, hunk_headers, marked_hunks,
            granularity, syntax_theme, appearance, default_language, features,
            inherit_gitconfig, extra_args,
            // Asked for below through `configured`.
            inherited: _,
            // What shapes the diff is in `git_diff_args`, where both run in `apply_env`.
            pin_hunk_structure: _, ignore: _, context: _, working_dir: _,
        } = self;
        let mut a = vec![
            "--paging=never".into(),
            format!("--width={width}"),
            // The app draws its own panel headers, so delta's
            // "dev/fd/63 ⟶ b.rs" line would be noise.
            "--file-style=omit".into(),
        ];
        let has_extra = |flag: &str| {
            let prefix = format!("{flag}=");
            extra_args.iter().any(|arg| arg == flag || arg.starts_with(&prefix))
        };
        if *side_by_side {
            a.push("--side-by-side".into());
        }
        if *line_numbers {
            a.push("--line-numbers".into());
            for (option, style) in LINE_NUMBER_STYLES {
                let flag = format!("--{option}");
                if self.configured(option).is_none() && !has_extra(&flag) {
                    a.push(format!("{flag}={style}"));
                }
            }
            if !side_by_side
                && self.configured("line-numbers-left-format").is_none()
                && !has_extra("--line-numbers-left-format")
            {
                a.push(format!("--line-numbers-left-format={UNIFIED_LEFT_FORMAT}"));
            }
        } else if *side_by_side {
            // delta's side-by-side layout switches line numbers on for itself
            // and offers no way to say no: there is no `--no-line-numbers`, and
            // `--line-numbers=false` exits 2. Emptying both column formats is
            // the only lever that works, and it takes the column separators
            // with it. Without this the checkbox is dead in the app's default
            // mode, which is exactly how it was found.
            if !has_extra("--line-numbers-left-format") {
                a.push("--line-numbers-left-format=".into());
            }
            if !has_extra("--line-numbers-right-format") {
                a.push("--line-numbers-right-format=".into());
            }
        } else if self.configured("keep-plus-minus-markers").is_none()
            && !has_extra("--keep-plus-minus-markers")
        {
            // One column and no numbers: without the signs only the background
            // says which lines went and which came.
            a.push("--keep-plus-minus-markers".into());
        }
        a.push(format!("--wrap-max-lines={}", if *wrap { limits.wrap_lines } else { 0 }));
        if let Some(length) = limits.length && !has_extra("--max-line-length") {
            a.push(format!("--max-line-length={length}"));
        }
        // One `--hunk-header-style` or none: delta exits 2 on a repeated flag,
        // and the app emits `=line-number` for hidden marked headers and `=omit`
        // only when headers are off and unmarked.
        if *marked_hunks && !hunk_headers {
            // A row to find, and as little of one as possible, because it is about to be
            // dropped. It has to be stated, because a `[delta]` section can set the style
            // to `omit`, and then there is no row to find at all.
            a.push("--hunk-header-style=line-number".into());
            a.push("--hunk-header-decoration-style=none".into());
        } else if !marked_hunks && !hunk_headers {
            a.push("--hunk-header-style=omit".into());
        } else if *marked_hunks
            && !has_extra("--hunk-header-style")
            && self.configured("hunk-header-style").is_some_and(|style| {
                style.split_whitespace().any(|word| matches!(word, "omit" | "raw"))
            })
        {
            // `omit` suppresses every marked row and `raw` ignores `--hunk-label`;
            // override them so navigation can still locate each hunk.
            a.push("--hunk-header-style=line-number syntax".into());
        }
        if *marked_hunks {
            // `raw` (git's own `@@ …` line) would carry the ranges too, but
            // `--hunk-label` does not apply to it, and a line of file content
            // can look exactly like a header. The ranges come from the diff
            // itself instead; this row only has to be findable.
            a.push(format!("--hunk-label={}", crate::merge::HUNK_LABEL));
        }
        if let Some(t) = syntax_theme {
            a.push(format!("--syntax-theme={t}"));
        }
        match appearance {
            Some(Appearance::Dark) => a.push("--dark".into()),
            Some(Appearance::Light) => a.push("--light".into()),
            None => {}
        }
        if let Some(l) = default_language {
            a.push(format!("--default-language={l}"));
        }
        // One `--word-diff-regex` or none, or delta exits 2. With `Line` nothing
        // in a line is marked, but delta 0.18 compares the two all the same.
        if limits.whole_words {
            a.push(format!("--word-diff-regex={LONG_LINE_TOKENS}"));
        }
        if !limits.whole_words || *granularity == Granularity::Line {
            a.push(granularity.arg().into());
        }
        // Even when empty: omitting this lets delta.features re-enable presets
        // the user has just unticked. apply_env also clears DELTA_FEATURES.
        if *inherit_gitconfig || !features.is_empty() {
            a.push(format!("--features={}", features.join(" ")));
        }
        if !inherit_gitconfig {
            a.push("--no-gitconfig".into());
        }
        a.extend(extra_args.iter().cloned());
        a
    }

    /// Everything that changes what comes back, including what reaches the diff
    /// step rather than delta's argv.
    ///
    /// The frontend keys its render cache off this and not off [`to_args`],
    /// which mentions nothing that shapes the diff: a setting that moves only
    /// that step would otherwise leave the cache serving the previous render
    /// forever. Both argument lists are included whole, along with the working
    /// directory that determines repository-local settings.
    ///
    /// [`to_args`]: Options::to_args
    pub fn fingerprint(&self) -> Vec<String> {
        let mut a = self.to_args();
        a.push("--git-diff".into());
        a.extend(self.git_diff_args());
        if self.inherit_gitconfig {
            a.push("--inherited".into());
            for (key, value) in &self.inherited {
                a.push(format!("{key}={value}"));
            }
        }
        // Path's Debug escapes non-UTF-8 bytes that display() would collapse.
        a.push(format!("cwd={:?}", self.working_dir));
        a
    }

    fn apply_env(&self, cmd: &mut Command) {
        // A GUI launched from Finder or a hotkey inherits no COLORTERM, and
        // delta silently degrades from 24-bit to 256-colour without it. That
        // single missing variable is the likeliest cause of "this doesn't look
        // like my terminal".
        cmd.env("COLORTERM", "truecolor");
        if std::env::var_os("TERM").is_none() {
            cmd.env("TERM", "xterm-256color");
        }
        if let Some(dir) = &self.working_dir {
            cmd.current_dir(dir);
        }

        // Do not let the launching environment replace the owned diff command
        // with an executable of its choice. `--no-ext-diff` is the primary
        // guard; clearing the environment also protects delta subcommands and
        // old Git versions from inheriting an injected configuration layer.
        cmd.env_remove("GIT_EXTERNAL_DIFF");
        // Git consults GIT_DIFF_OPTS even with an explicit --unified argument.
        cmd.env_remove("GIT_DIFF_OPTS");
        // Discovery has already incorporated these presets. delta reads these
        // variables even with `--no-gitconfig` or after `--features`.
        cmd.env_remove("DELTA_FEATURES");
        cmd.env_remove("DELTA_NAVIGATE");
        cmd.env_remove("DELTA_EXPERIMENTAL_MAX_LINE_DISTANCE_FOR_NAIVELY_PAIRED_LINES");
        clear_config_overrides(cmd);
        if !self.inherit_gitconfig {
            // delta ignores `GIT_CONFIG_GLOBAL` (research.md §4) but the `git
            // diff` step honours it. Without this, "output that does not depend
            // on your gitconfig" would still leave the hunk boundaries to
            // whatever `diff.algorithm` the user has set.
            cmd.env("GIT_CONFIG_GLOBAL", "/dev/null");
            cmd.env("GIT_CONFIG_SYSTEM", "/dev/null");
            cmd.env("GIT_CONFIG_NOSYSTEM", "1");
            // delta takes its syntax theme from here even with --no-gitconfig.
            cmd.env_remove("BAT_THEME");
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_language_listing_yields_extensions_including_continuations() {
        let listing = concat!(
            "Plain Text                txt\n",
            "SQL (Rails)               erbsql, sql.erb,\n",
            "                          another, ERBSQL\n",
            "HTTP Request and Response http\n",
            "Rust                      rs\n",
            "Extensionless\n",
        );
        assert_eq!(
            parse_languages(listing),
            ["another", "erbsql", "http", "rs", "sql.erb", "txt"]
        );
    }

    #[test]
    fn git_diff_args_state_every_safety_and_hunk_option() {
        let options = Options {
            context: 7,
            pin_hunk_structure: true,
            ..Options::default()
        };
        assert_eq!(
            options.git_diff_args(),
            [
                "--no-pager",
                "diff",
                "--no-index",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--text",
                "-O/dev/null",
                "--diff-algorithm=myers",
                "--no-indent-heuristic",
                "--unified=7",
                "--",
            ]
        );
    }

    /// These reach `git diff` and nothing else. Spelled out because they are
    /// the difference between re-indenting a file being one difference or forty,
    /// and because `-I` takes its pattern joined to it: split into two argv
    /// entries, a pattern starting with a dash becomes the next option.
    #[test]
    fn ignore_settings_reach_the_diff_step() {
        let ignoring = |ignore| Options { ignore, ..Options::default() }.git_diff_args();
        let args = ignoring(IgnoreRules {
            whitespace: Whitespace::All,
            blank_lines: true,
            cr_at_eol: true,
            matching: Some("--version".into()),
        });
        assert!(args.contains(&"--ignore-all-space".to_string()));
        assert!(args.contains(&"--ignore-blank-lines".to_string()));
        assert!(args.contains(&"--ignore-cr-at-eol".to_string()));
        assert!(args.contains(&"--ignore-matching-lines=--version".to_string()));
        assert!(!args.iter().any(|a| a == "--version"), "split into two");

        // `-b` and `-w` are not the same offer, and neither is the default.
        let amount = ignoring(IgnoreRules { whitespace: Whitespace::Amount, ..IgnoreRules::default() });
        assert!(amount.contains(&"--ignore-space-change".to_string()));
        assert!(!ignoring(IgnoreRules::default()).iter().any(|a| a.starts_with("--ignore")));
    }

    /// None of these reach delta's argv, so the cache key has to carry them or
    /// switching one on would leave the previous diff on screen forever. Each
    /// one has to be announced, and none may be on while a result is built.
    #[test]
    fn every_ignore_rule_reaches_git_is_said_out_loud_and_ends_with_a_merge() {
        use crate::comparison::Mode;
        // Named in full: a new rule belongs in the list below as well.
        let IgnoreRules { whitespace: _, blank_lines: _, cr_at_eol: _, matching: _ } = IgnoreRules::default();
        let base = Options::default();
        let mut words = Vec::new();
        for ignore in [
            IgnoreRules { whitespace: Whitespace::Amount, ..IgnoreRules::default() },
            IgnoreRules { whitespace: Whitespace::All, ..IgnoreRules::default() },
            IgnoreRules { blank_lines: true, ..IgnoreRules::default() },
            IgnoreRules { cr_at_eol: true, ..IgnoreRules::default() },
            IgnoreRules { matching: Some("x".into()), ..IgnoreRules::default() },
        ] {
            let changed = Options { ignore, ..Options::default() };
            assert_eq!(base.to_args(), changed.to_args(), "not a delta flag");
            assert_ne!(base.fingerprint(), changed.fingerprint(), "{:?}", changed.ignore);
            words.push(changed.ignore.describe().unwrap_or_else(|| panic!("{:?} is silent", changed.ignore)));
            assert_eq!(Mode::Read.options(&changed).ignore, changed.ignore);
            assert_eq!(Mode::Merge.options(&changed).ignore, IgnoreRules::default());
        }
        words.sort();
        words.dedup();
        assert_eq!(words.len(), 5, "two rules are described alike: {words:?}");
    }

    /// An ignore that quietly removes a difference is the one way this feature
    /// does harm, so the app can always say what is being left out.
    #[test]
    fn what_is_being_ignored_can_be_said_out_loud() {
        assert_eq!(IgnoreRules::default().describe(), None);
        let rules = |matching: Option<&str>| IgnoreRules {
            whitespace: Whitespace::All,
            blank_lines: true,
            cr_at_eol: matching.is_some(),
            matching: matching.map(String::from),
        };
        assert_eq!(rules(None).describe().as_deref(), Some("ignoring whitespace, blank lines"));
        assert_eq!(
            rules(Some("^build")).describe().as_deref(),
            Some("ignoring whitespace, blank lines, line endings, matching lines")
        );
    }

    /// Git is now asked for at startup, so the check has to be right about the
    /// binary it is checking: a wrong program name would turn every launch on a
    /// perfectly good machine into "`git` was not found on PATH".
    #[test]
    fn git_is_found_where_every_render_will_need_it() {
        super::require_git().expect("these tests already require git on PATH");
    }

    fn test_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("delgui-git-{label}-{}", std::process::id()))
    }

    /// A `git` in `folder` that runs `version` for `--version` and `diff` for
    /// everything else.
    fn stand_in(folder: &Path, version: &str, diff: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::create_dir_all(folder).unwrap();
        let git = folder.join("git");
        std::fs::write(&git, format!("#!/bin/sh\n[ \"$1\" = --version ] && {{ {version}; exit; }}\n{diff}\n")).unwrap();
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
        git
    }

    #[test]
    fn a_git_that_cannot_compare_two_buffers_is_refused_for_the_real_reason() {
        let dir = test_dir("startup");
        let git = dir.join("git");
        let too_old = |found| format!("found Git {found} at {}, but delgui needs at least 2.42.", git.display());
        let refused = |status, reason: &str| format!(
            "git exited with status {status}.\n{} could not compare two short texts, which delgui tries before it starts.\n{reason}",
            git.display()
        );
        for (version, diff, expected) in [
            // On Linux, an older Git compares where the links in `/dev/fd` point.
            ("echo git version 2.39.5", "echo '-pipe:[100]'; echo '+pipe:[101]'; exit 1", too_old("2.39.5")),
            ("echo git version 2.41.0", "echo 'fatal: something else' >&2; exit 128", too_old("2.41.0")),
            // The version is fine, so it is not the reason.
            ("echo git version 2.42.0", "echo 'fatal: bad config line 1' >&2; exit 128", refused(128, "fatal: bad config line 1")),
            ("echo git version 2.56.1", "exit 0", refused(0, "It did not read them from `/dev/fd`.")),
            // What stands in for Git on macOS until the developer tools are installed.
            ("exit 1", "echo 'xcrun: error: invalid active developer path' >&2; exit 1", refused(1, "xcrun: error: invalid active developer path")),
        ] {
            stand_in(&dir, version, diff);
            let message = check_git(&git).unwrap_err().to_string();
            assert!(message.starts_with(&expected), "{version}; {diff}: {message}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `/usr/bin` is on every `PATH`, and an app started from the Dock gets no
    /// folder with a newer Git before it.
    #[test]
    fn only_an_unusable_git_from_apple_gives_way_to_an_installed_one() {
        let dir = test_dir("apple");
        let (system, brew) = (dir.join("system"), dir.join("brew"));
        let installed = stand_in(&brew, "echo git version 2.56.1", "");
        for (version, from_apple, gives_way) in [
            ("echo 'git version 2.39.5 (Apple Git-154)'", true, true),
            ("echo 'xcode-select: note: No developer tools were found' >&2; exit 1", true, true),
            ("echo 'git version 2.54.0 (Apple Git-157)'", true, false),
            ("echo git version 2.39.5", false, false),
        ] {
            let git = stand_in(&system, version, "");
            let folders = |install: &[&PathBuf]| Folders {
                path: vec![system.clone()],
                install: install.iter().copied().cloned().collect(),
            };
            let apples = from_apple.then_some(git.as_path());
            let expected = if gives_way { &installed } else { &git };
            assert_eq!(&locate_git(&folders(&[&brew]), apples), expected, "{version}, Apple's: {from_apple}");
            assert_eq!(locate_git(&folders(&[]), apples), git, "{version}: there is no other");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The safety flags are not negotiable; the two that shape the diff are.
    /// `diff.indentHeuristic` is on by default and decides whether an added
    /// function arrives whole or split mid-comment, and delta's own two-file
    /// mode honours it -- so a plain render has to as well.
    #[test]
    fn a_plain_render_leaves_git_s_own_heuristics_alone() {
        let args = Options::default().git_diff_args();
        assert!(args.contains(&"--no-ext-diff".to_string()));
        assert!(args.contains(&"--no-textconv".to_string()));
        assert!(args.contains(&"--no-color".to_string()));
        assert!(!args.iter().any(|a| a.starts_with("--diff-algorithm")));
        assert!(!args.iter().any(|a| a == "--no-indent-heuristic"));
    }

    /// One flag per mode, and the one that defines it.
    ///
    /// `Character` and `Word` must not touch `--max-line-distance`: that is how
    /// close two lines have to be to be refined at all, which is a tuning a user
    /// may have set deliberately and is not what this control is about.
    #[test]
    fn each_granularity_states_the_flag_that_defines_it() {
        let args = |granularity| {
            Options {
                granularity,
                ..Options::default()
            }
            .to_args()
        };
        let distance = |args: &[String]| args.iter().any(|a| a.starts_with("--max-line-distance"));

        assert!(args(Granularity::Character).contains(&r"--word-diff-regex=[^\s\S]".to_owned()));
        assert!(args(Granularity::Word).contains(&r"--word-diff-regex=[^\W\p{M}\p{Join_Control}]\w*".to_owned()));
        assert!(args(Granularity::Line).contains(&"--max-line-distance=0".to_owned()));
        assert!(!distance(&args(Granularity::Character)));
        assert!(!distance(&args(Granularity::Word)));
        // Lines too long for any of them get one pattern of their own, and only
        // one, because delta exits 2 on a repeated flag.
        let long = |granularity| Options {
            granularity,
            limits: LineLimits { whole_words: true, ..LineLimits::default() },
            ..Options::default()
        }.to_args();
        for granularity in [Granularity::Character, Granularity::Word, Granularity::Line] {
            let patterns: Vec<_> = long(granularity).into_iter().filter(|a| a.starts_with("--word-diff-regex")).collect();
            assert_eq!(patterns, [format!("--word-diff-regex={LONG_LINE_TOKENS}")]);
            assert_eq!(distance(&long(granularity)), granularity == Granularity::Line);
        }
        // And the cache follows: three renderings, three keys.
        assert_ne!(args(Granularity::Character), args(Granularity::Word));
        assert_ne!(args(Granularity::Word), args(Granularity::Line));
    }

    /// The cache key is built from `fingerprint`, and a setting that never
    /// reaches delta's argv would otherwise leave it serving the previous
    /// render forever.
    #[test]
    fn the_fingerprint_covers_settings_that_only_reach_the_diff() {
        let base = Options::default();
        let wider_context = Options {
            context: 0,
            ..Options::default()
        };
        assert_eq!(base.to_args(), wider_context.to_args(), "not a delta flag");
        assert_ne!(base.fingerprint(), wider_context.fingerprint());

        let pinned = Options {
            pin_hunk_structure: true,
            ..Options::default()
        };
        assert_eq!(base.to_args(), pinned.to_args(), "not a delta flag either");
        assert_ne!(base.fingerprint(), pinned.fingerprint());
    }

    #[test]
    fn fingerprint_includes_the_working_directory_without_lossy_conversion() {
        use std::os::unix::ffi::OsStrExt;
        let key = |directory: &[u8]| Options {
            working_dir: Some(std::ffi::OsStr::from_bytes(directory).into()),
            ..Options::default()
        }.fingerprint();
        assert_ne!(key(b"repo-a"), key(b"repo-b"));
        assert_ne!(key(b"repo-\xff"), key(b"repo-\xfe"));
        assert_ne!(key(b""), Options::default().fingerprint());
    }

    /// Withdrawn before it started, nothing is spawned at all.
    #[test]
    fn a_render_cancelled_before_it_starts_spawns_nothing() {
        let delta = Delta {
            path: PathBuf::from("delgui-test-delta-does-not-exist"),
            version: (0, 20, 1),
            version_string: "delta test".into(),
        };
        let cancel = Cancel::default();
        cancel.cancel();
        let input = || Input::new("a\n");
        // A missing binary would be `NotFound` had anything been spawned.
        assert!(matches!(
            delta.render_patch_cancellable(b"", &Options::default(), &cancel),
            Err(DeltaError::Cancelled)
        ));
        assert!(matches!(
            delta.diff_cancellable(&input(), &input(), &Options::default(), &cancel),
            Err(DeltaError::Cancelled)
        ));
    }
}
