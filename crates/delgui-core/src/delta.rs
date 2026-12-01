//! Locating, probing and invoking the `delta` binary.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

/// Oldest delta we are willing to drive, as `(major, minor)`.
///
/// 0.18 is where the flags this app depends on (`--file-style=omit`,
/// `--default-language`) are all present and stable. Releases are
/// infrequent -- 0.18.2 (Sep 2024) to 0.19.0 (Mar 2026) -- so pinning a floor
/// costs little.
pub const MINIMUM_VERSION: (u32, u32) = (0, 18);

/// The ceilings every child process starts from.
///
/// Public so a frontend can state the ceilings it renders under.
///
/// `timeout` is the floor. A child handed input is allowed
/// [`TIMEOUT_PER_MEGABYTE`] more for every megabyte of it; see
/// [`ProcessLimits::for_input`].
pub const PROCESS_LIMITS: ProcessLimits = ProcessLimits {
    timeout: Duration::from_secs(15),
    stdout_bytes: 128 * 1024 * 1024,
    stderr_bytes: 1024 * 1024,
};

/// How much longer a child may run for each megabyte it is handed.
///
/// A fixed 15 s failed exactly the inputs the GUI admits. delta's cost follows
/// how much of the pair differs -- the patch -- far more than the pair's size.
/// Side by side, delta 0.20.1 on an Apple M4: two 4 MB panels with 5% of lines
/// changed render in 1.2 s, and with 65% changed (a 7 MB patch) in 5 to 8 s;
/// one dense pair of that size has been timed at 29.8 s, twice the old ceiling.
/// Eight seconds a megabyte gives that patch about 70 s, over twice the worst
/// time seen, while a 50 KB patch gets 15.4 s where it had 15 (research.md §20).
pub const TIMEOUT_PER_MEGABYTE: Duration = Duration::from_secs(8);

/// Maximum side-by-side continuations per line when Wrap is on. Unlimited
/// wrapping of a single minified line can exhaust the render budget.
pub const WRAP_MAX_LINES: u32 = 8;

const INITIAL_POLL_INTERVAL: Duration = Duration::from_micros(250);
const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// A request to stop a render nobody is waiting for any more.
///
/// Shared between whoever may change their mind and the thread running the
/// render. The running child is polled every 10 ms anyway, for its timeout, so
/// a cancelled one is killed as a process group within about that long -- the
/// same way a timeout is -- and the thread returns [`DeltaError::Cancelled`].
/// Nothing else is shared: the thread that spawned the child is the only one
/// that kills or reaps it, so the pid cannot have been reused by the time the
/// signal is sent.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// Raise the request, for this handle and every clone of it.
    ///
    /// There is no lowering it again, so a `Cancel` serves one render. A render
    /// handed one that is already raised returns [`DeltaError::Cancelled`]
    /// without spawning anything.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Whether [`Cancel::cancel`] has been called on this handle or any clone.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Every way locating or running delta, or the `git diff` step in front of it,
/// can fail.
///
/// `Display` is written for a person: it names the program, quotes the first
/// line of its complaint, and for a missing delta says how to install one.
/// [`DeltaError::Cancelled`] is the one that should not reach a person at all.
#[derive(Debug)]
pub enum DeltaError {
    /// `delta` is not on PATH. Per the non-goals, this is fatal and loud: we do
    /// not fall back to rendering diffs ourselves.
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
    /// Also how [`Delta::discover_at`] reports a `delta --version` that exits
    /// non-zero.
    Refused {
        /// delta's exit status; `None` when a signal killed it.
        code: Option<i32>,
        /// The first non-blank line of delta's stderr, colour escapes stripped,
        /// or a stock sentence if there was none. clap follows its one-line
        /// error with a usage block naming every flag, which is not something to
        /// put in front of a user.
        message: String,
    },
    /// `git` is not on PATH. Every render owns its `git diff --no-index` step,
    /// so Git is a required part of the rendering pipeline.
    GitNotFound,
    /// `git diff --no-index` refused. Exit 1 with a produced patch means the
    /// inputs differ; exit 1 without one is still a failure such as a vanished
    /// input.
    ///
    /// Also how [`require_git`] reports a `git --version` that exits non-zero.
    GitRefused {
        /// Git's exit status; `None` when a signal killed it.
        code: Option<i32>,
        /// The first non-blank line of Git's stderr, trimmed the way
        /// [`DeltaError::Refused`] trims delta's.
        message: String,
    },
    /// A child ran past its timeout and was killed along with its process
    /// group, so any helper it launched went with it.
    TimedOut {
        /// Which child: `"delta"`, `"git diff"` for the diff step, or `"git"`
        /// for [`require_git`].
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
    /// child its input, or waiting on it. A helper thread that panics is
    /// reported here too.
    Io(std::io::Error),
}

impl std::fmt::Display for DeltaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(
                f,
                "`delta` was not found on PATH.\n\
                 delgui renders diffs with the real delta binary and does not\n\
                 substitute its own renderer.\n\n  brew install git-delta\n  cargo install git-delta"
            ),
            Self::TooOld { found } => write!(
                f,
                "found delta {found}, but delgui needs at least {}.{}",
                MINIMUM_VERSION.0, MINIMUM_VERSION.1
            ),
            Self::UnreadableVersion { output } => {
                write!(f, "could not parse `delta --version` output: {output:?}")
            }
            Self::Refused { code, message } => match code {
                Some(c) => write!(f, "delta exited with status {c}.\n{message}"),
                None => write!(f, "delta was killed by a signal.\n{message}"),
            },
            Self::GitNotFound => write!(
                f,
                "`git` was not found on PATH.\n\
                 delgui runs `git diff --no-index` before every delta render,\n\
                 so it needs Git too."
            ),
            Self::GitRefused { code, message } => match code {
                Some(c) => write!(f, "git diff exited with status {c}.\n{message}"),
                None => write!(f, "git diff was killed by a signal.\n{message}"),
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
            Self::Io(e) => write!(f, "failed to run delta: {e}"),
        }
    }
}

impl std::error::Error for DeltaError {}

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
    /// [`Delta::discover`] that is the bare name `delta`, so it is looked up on
    /// `PATH` at each spawn rather than resolved once.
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
    /// `delta` is looked up on this process's `PATH`, at every spawn. A GUI
    /// launched from Finder inherits launchd's `PATH`, and would not find a
    /// Homebrew delta.
    ///
    /// # Errors
    ///
    /// As [`Delta::discover_at`]; [`DeltaError::NotFound`] means `delta` is not
    /// on `PATH`.
    pub fn discover() -> Result<Self, DeltaError> {
        Self::discover_at(Path::new("delta"))
    }

    /// Probe the delta at `path` and check it against [`MINIMUM_VERSION`].
    ///
    /// `path` is kept as given: a bare name is looked up on `PATH` at every
    /// spawn, as [`Delta::discover`] does with `delta`. Only the major and minor
    /// versions are compared; the patch number is recorded, not checked.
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
        let mut cmd = Command::new(path);
        cmd.arg("--version");
        let out = run_simple_command(cmd, "delta", PROCESS_LIMITS)
            .map_err(|e| map_run_error(e, DeltaError::NotFound))?;
        if !out.status.success() {
            return Err(DeltaError::Refused {
                code: out.status.code(),
                message: first_complaint(&out.stderr),
            });
        }
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let version = parse_version(&text).ok_or_else(|| DeltaError::UnreadableVersion {
            output: text.clone(),
        })?;
        if (version.0, version.1) < MINIMUM_VERSION {
            return Err(DeltaError::TooOld {
                found: format!("{}.{}.{}", version.0, version.1, version.2),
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
    /// Empty, rather than an error, if delta fails to list them.
    pub fn syntax_themes(&self) -> Vec<(String, bool)> {
        let mut cmd = Command::new(&self.path);
        cmd.arg("--list-syntax-themes");
        let Ok(out) = run_simple_command(cmd, "delta", PROCESS_LIMITS) else {
            return Vec::new();
        };
        if !out.status.success() {
            return Vec::new();
        }
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| {
                let (kind, name) = l.split_once('\t')?;
                Some((name.trim().to_string(), kind.trim() == "dark"))
            })
            .filter(|(name, _)| !name.is_empty())
            .collect()
    }

    /// The file extensions delta lists for `--default-language`, sorted and
    /// lowercased for case-insensitive lookup.
    ///
    /// Empty, rather than an error, if delta fails to list them.
    pub fn languages(&self) -> Vec<String> {
        let mut cmd = Command::new(&self.path);
        cmd.args(["--no-gitconfig", "--list-languages"]);
        let Ok(out) = run_simple_command(cmd, "delta", PROCESS_LIMITS) else {
            return Vec::new();
        };
        if !out.status.success() {
            return Vec::new();
        }
        parse_languages(&strip_sgr(&String::from_utf8_lossy(&out.stdout)))
    }

    /// Render a comparison, returning delta's raw ANSI stdout.
    ///
    /// [`Delta::diff`] and then [`Delta::render_patch`] over its result, with no
    /// way to cancel. The frontend calls the two `_cancellable` forms itself,
    /// because it keeps the patch as well as the rendering and abandons a
    /// render whose panels have changed under it.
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
    /// - [`DeltaError::GitNotFound`] if `git` is not on `PATH`.
    /// - [`DeltaError::GitRefused`] if `git diff` exits above 1, is killed, or
    ///   exits 1 without a patch, which is how it reports a missing input.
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
        if cancel.is_cancelled() {
            return Err(DeltaError::Cancelled);
        }
        let mut cmd = Command::new("git");
        cmd.args(opts.git_diff_args());
        opts.apply_env(&mut cmd);

        let limits = PROCESS_LIMITS.for_input(left.size() + right.size());
        let out = over_two_inputs(cmd, left, right, "git diff", limits, Some(cancel))
            .map_err(|e| map_run_error(e, DeltaError::GitNotFound))?;
        // Exit 1 plus a patch is "the files differ", which is the whole point.
        // Any higher status, or exit 1 without a patch, is a refusal. The
        // latter is how Git reports a missing input.
        let is_difference = out.status.code() == Some(1) && !out.stdout.is_empty();
        if !out.status.success() && !is_difference {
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
        prepare_command(&mut cmd, Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                DeltaError::NotFound
            } else {
                DeltaError::Io(e)
            }
        })?;
        // On a thread for the same reason the `/dev/fd` writers are: a pipe
        // holds ~64 KiB, and delta does not read all of its input before it
        // starts producing output. Dropping the handle at the end of the closure
        // is what tells delta the diff is over.
        let mut stdin = child.stdin.take().expect("stdin was piped");
        let bytes = patch.to_vec();
        let pump = std::thread::spawn(move || stdin.write_all(&bytes));
        // Scaled by the patch rather than by the panels: the patch is all delta
        // is handed, and it is what grows with how much of the pair differs.
        let limits = PROCESS_LIMITS.for_input(patch.len() as u64);
        let out = capture_child(child, vec![pump], Vec::new(), "delta", limits, Some(cancel))
            .map_err(|e| map_run_error(e, DeltaError::NotFound))?;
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

/// Confirm Git is present, before a render needs it.
///
/// Every render owns its `git diff --no-index` step, so a missing Git is as
/// fatal as a missing delta. Asking once at startup is the difference between a
/// message that names the problem and a diff area that fails identically on
/// every keystroke.
///
/// # Errors
///
/// [`DeltaError::GitNotFound`] if `git` is not on `PATH`, and
/// [`DeltaError::GitRefused`] if `git --version` exits non-zero or is killed.
/// [`DeltaError::TimedOut`], [`DeltaError::OutputTooLarge`] and
/// [`DeltaError::Io`] arise as they do for any child.
pub fn require_git() -> Result<(), DeltaError> {
    let mut cmd = Command::new("git");
    cmd.arg("--version");
    let out = run_simple_command(cmd, "git", PROCESS_LIMITS)
        .map_err(|e| map_run_error(e, DeltaError::GitNotFound))?;
    if !out.status.success() {
        return Err(DeltaError::GitRefused {
            code: out.status.code(),
            message: first_complaint(&out.stderr),
        });
    }
    Ok(())
}

/// Run a command over two inputs given as arguments, keeping the pipe discipline
/// the `/dev/fd` trick depends on.
fn over_two_inputs(
    mut cmd: Command,
    left: &Input,
    right: &Input,
    program: &'static str,
    limits: ProcessLimits,
    cancel: Option<&Cancel>,
) -> Result<Captured, RunError> {
    let mut pipes = Pipes::default();
    let left_arg = left.as_argument(&mut pipes)?;
    let right_arg = right.as_argument(&mut pipes)?;
    cmd.arg(left_arg).arg(right_arg);

    prepare_command(&mut cmd, Stdio::null());
    let child = cmd.spawn()?;

    // Feed every in-memory panel concurrently: a pipe holds ~64 KiB, so
    // writing them in sequence would deadlock on anything larger.
    let pumps: Vec<_> = pipes
        .writers
        .into_iter()
        .map(|(mut w, buf)| std::thread::spawn(move || w.write_all(&buf)))
        .collect();

    // `/dev/fd/N` is resolved by name by the child at whatever moment it gets
    // round to it. The descriptor has to still be ours for the whole run, or a
    // concurrent render can be handed the number in the meantime.
    //
    // Dropped, though, and not leaked as this once did. Leaking cost two
    // descriptors per render, and the GUI renders per keystroke -- a few
    // minutes of typing reached the 256-descriptor ceiling a Finder-launched
    // process gets, and everything failed from there on.
    capture_child(child, pumps, pipes.readers, program, limits, cancel)
}

/// Ceilings on one child process: how long it may run and how much it may
/// print.
///
/// A child that goes past any of them is killed along with its process group,
/// and the call returns [`DeltaError::TimedOut`] or
/// [`DeltaError::OutputTooLarge`]. [`PROCESS_LIMITS`] holds the values every
/// child starts from.
#[derive(Clone, Copy)]
pub struct ProcessLimits {
    /// How long the child may run. In [`PROCESS_LIMITS`] this is the floor
    /// that [`ProcessLimits::for_input`] adds to for each megabyte of input.
    pub timeout: Duration,
    /// How many bytes of the child's stdout are read before it is killed,
    /// rather than buffered without bound.
    pub stdout_bytes: usize,
    /// The same cap on stderr, set far lower: only its first non-blank line is
    /// ever used, as the message of a refusal.
    pub stderr_bytes: usize,
}

impl ProcessLimits {
    /// These limits for a child handed `bytes` of input.
    ///
    /// The timeout grows by [`TIMEOUT_PER_MEGABYTE`] for each (decimal)
    /// megabyte, pro rata, and nothing else changes. The one place the
    /// allowance is computed, so that what a frontend documents and what a
    /// render is given cannot drift apart.
    ///
    /// # Examples
    ///
    /// ```
    /// use delgui_core::delta::{PROCESS_LIMITS, TIMEOUT_PER_MEGABYTE};
    ///
    /// let limits = PROCESS_LIMITS.for_input(2_000_000);
    /// assert_eq!(limits.timeout, PROCESS_LIMITS.timeout + 2 * TIMEOUT_PER_MEGABYTE);
    /// assert_eq!(limits.stdout_bytes, PROCESS_LIMITS.stdout_bytes);
    /// ```
    pub fn for_input(self, bytes: u64) -> Self {
        Self {
            timeout: self.timeout + TIMEOUT_PER_MEGABYTE.mul_f64(bytes as f64 / 1e6),
            ..self
        }
    }
}

#[derive(Debug)]
struct Captured {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    input_error: Option<std::io::Error>,
}

enum RunError {
    Io(std::io::Error),
    TimedOut {
        program: &'static str,
        after: Duration,
    },
    OutputTooLarge {
        program: &'static str,
        stream: &'static str,
        limit: usize,
    },
    Cancelled,
}

impl From<std::io::Error> for RunError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

fn map_run_error(error: RunError, not_found: DeltaError) -> DeltaError {
    match error {
        RunError::Io(error) if error.kind() == std::io::ErrorKind::NotFound => not_found,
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

fn run_simple_command(
    mut cmd: Command,
    program: &'static str,
    limits: ProcessLimits,
) -> Result<Captured, RunError> {
    prepare_command(&mut cmd, Stdio::null());
    let child = cmd.spawn()?;
    capture_child(child, Vec::new(), Vec::new(), program, limits, None)
}

fn prepare_command(cmd: &mut Command, stdin: Stdio) {
    cmd.stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0);
}

enum StreamRead {
    Data(Vec<u8>),
    TooLarge,
    Io(std::io::Error),
}

fn read_bounded<R: Read>(
    mut stream: R,
    limit: usize,
    initial_capacity: usize,
    signal: Arc<AtomicU8>,
    signal_value: u8,
    wakeup: Arc<(Mutex<u32>, Condvar)>,
) -> StreamRead {
    let mut output = Vec::with_capacity(limit.min(initial_capacity));
    let mut chunk = [0_u8; 16 * 1024];
    let outcome = loop {
        match stream.read(&mut chunk) {
            Ok(0) => break StreamRead::Data(output),
            Ok(read) if read > limit.saturating_sub(output.len()) => {
                signal.store(signal_value, Ordering::Release);
                break StreamRead::TooLarge;
            }
            Ok(read) => output.extend_from_slice(&chunk[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => {
                signal.store(3, Ordering::Release);
                break StreamRead::Io(error);
            }
        }
    };
    *wakeup.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
    wakeup.1.notify_one();
    outcome
}

fn capture_child(
    mut child: Child,
    pumps: Vec<std::thread::JoinHandle<std::io::Result<()>>>,
    inherited_readers: Vec<std::io::PipeReader>,
    program: &'static str,
    limits: ProcessLimits,
    cancel: Option<&Cancel>,
) -> Result<Captured, RunError> {
    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");
    let signal = Arc::new(AtomicU8::new(0));
    let wakeup = Arc::new((Mutex::new(0_u32), Condvar::new()));
    let stdout_signal = Arc::clone(&signal);
    let stderr_signal = Arc::clone(&signal);
    let stdout_wakeup = Arc::clone(&wakeup);
    let stderr_wakeup = Arc::clone(&wakeup);
    // Stdout normally carries a patch or ANSI diff; stderr is empty unless a
    // child complains, so avoid pre-allocating 64 KiB for it on every spawn.
    let stdout_reader = std::thread::spawn(move || {
        read_bounded(stdout, limits.stdout_bytes, 4 * 1024, stdout_signal, 1, stdout_wakeup)
    });
    let stderr_reader = std::thread::spawn(move || {
        read_bounded(stderr, limits.stderr_bytes, 0, stderr_signal, 2, stderr_wakeup)
    });

    let started = Instant::now();
    let mut poll_interval = INITIAL_POLL_INTERVAL;
    let mut timed_out = false;
    let mut cancelled = false;
    let mut poll_error = None;
    let status = loop {
        let seen = *wakeup.0.lock().unwrap_or_else(PoisonError::into_inner);
        if signal.load(Ordering::Acquire) != 0 {
            terminate_child(&mut child);
            break None;
        }
        // Killed exactly as a timeout is, so everything below -- dropping the
        // read ends, joining the pumps -- runs the same way. A pump blocked on a
        // full pipe is released once no process holds a read end: the group is
        // dead and ours are dropped next. A render spawned concurrently can
        // have inherited one, since a `/dev/fd` read end is deliberately not
        // close-on-exec; that holds the pump only until that child exits.
        if cancel.is_some_and(Cancel::is_cancelled) {
            cancelled = true;
            terminate_child(&mut child);
            break None;
        }
        if seen == 2 {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => {}
                Err(error) => {
                    poll_error = Some(error);
                    terminate_child(&mut child);
                    break None;
                }
            }
        }
        let elapsed = started.elapsed();
        if elapsed >= limits.timeout {
            timed_out = true;
            terminate_child(&mut child);
            break None;
        }
        // Wake immediately when stdout or stderr closes (or hits its byte cap)
        // instead of paying a 10 ms sleep floor on a 2 ms `git diff`; back off
        // to 10 ms while a long render is quiet.
        let wait = poll_interval.min(limits.timeout - elapsed);
        let guard = wakeup.0.lock().unwrap_or_else(PoisonError::into_inner);
        if *guard == seen {
            let (guard, _) = wakeup
                .1
                .wait_timeout(guard, wait)
                .unwrap_or_else(PoisonError::into_inner);
            if *guard != seen {
                poll_interval = INITIAL_POLL_INTERVAL;
            } else {
                poll_interval = (poll_interval * 2).min(PROCESS_POLL_INTERVAL);
            }
        } else {
            poll_interval = INITIAL_POLL_INTERVAL;
        }
    };

    // The parent-held read ends must survive until the child exits, but must be
    // closed before joining writers or an early-exiting child can leave those
    // writers blocked forever.
    drop(inherited_readers);
    let mut input_error = None;
    for pump in pumps {
        match pump.join() {
            Ok(Ok(())) => {}
            Ok(Err(error)) if input_error.is_none() => input_error = Some(error),
            Err(_) if input_error.is_none() => {
                input_error = Some(std::io::Error::other("input pump thread panicked"));
            }
            Ok(Err(_)) | Err(_) => {}
        }
    }

    let stdout = stdout_reader
        .join()
        .map_err(|_| RunError::Io(std::io::Error::other("stdout reader thread panicked")))?;
    let stderr = stderr_reader
        .join()
        .map_err(|_| RunError::Io(std::io::Error::other("stderr reader thread panicked")))?;

    if cancelled {
        return Err(RunError::Cancelled);
    }
    if timed_out {
        return Err(RunError::TimedOut {
            program,
            after: limits.timeout,
        });
    }
    if let Some(error) = poll_error {
        return Err(RunError::Io(error));
    }
    let stdout = match stdout {
        StreamRead::Data(output) => output,
        StreamRead::TooLarge => {
            return Err(RunError::OutputTooLarge {
                program,
                stream: "stdout",
                limit: limits.stdout_bytes,
            });
        }
        StreamRead::Io(error) => return Err(RunError::Io(error)),
    };
    let stderr = match stderr {
        StreamRead::Data(output) => output,
        StreamRead::TooLarge => {
            return Err(RunError::OutputTooLarge {
                program,
                stream: "stderr",
                limit: limits.stderr_bytes,
            });
        }
        StreamRead::Io(error) => return Err(RunError::Io(error)),
    };
    Ok(Captured {
        status: status.expect("child status is present after a normal exit"),
        stdout,
        stderr,
        input_error,
    })
}

fn terminate_child(child: &mut Child) {
    #[cfg(unix)]
    unsafe {
        // Every child is placed in its own process group by `prepare_command`,
        // so terminate helpers it may have launched as well as the immediate
        // process. A negative pid addresses that group.
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The useful part of delta's stderr: clap prints a one-line error followed by
/// a usage block naming every flag it knows, which is not something to put in
/// front of a user.
fn first_complaint(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let plain = strip_sgr(&text);
    plain
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("delta printed nothing to explain itself.")
        .to_string()
}

/// Extensions from `delta --list-languages`, with colours already stripped.
/// A long list of extensions continues on rows with a blank name column.
fn parse_languages(listing: &str) -> Vec<String> {
    // Infer the column from a padded name. A name that fills the column
    // (such as HTTP Request and Response) may have only one space after it.
    let Some(column) = listing.lines().find_map(|line| {
        let (name, rest) = line.split_once("  ")?;
        (!name.is_empty() && !rest.trim().is_empty())
            .then(|| line.len() - rest.trim_start().len())
    }) else {
        return Vec::new();
    };
    let mut extensions = listing.lines()
        .filter_map(|line| line.get(column..))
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
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        for c in chars.by_ref() {
            if c.is_ascii_alphabetic() {
                break;
            }
        }
    }
    out
}

fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let token = text.split_whitespace().find(|t| {
        t.split('.').count() >= 2 && t.chars().next().is_some_and(|c| c.is_ascii_digit())
    })?;
    let mut parts = token.split('.');
    Some((
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts
            .next()
            .and_then(|p| {
                p.trim_end_matches(|c: char| !c.is_ascii_digit())
                    .parse()
                    .ok()
            })
            .unwrap_or(0),
    ))
}

/// One side of a comparison.
pub enum Input {
    /// A real path. delta infers the syntax from its extension.
    Path(PathBuf),
    /// An in-memory buffer, handed to delta as `/dev/fd/N` -- exactly what the
    /// shell does for `delta <(pbpaste) file.rs`.
    Buffer(Vec<u8>),
}

/// The pipes standing in for temp files, held together so their lifetimes are
/// obvious: the read ends must outlive `spawn`, the write ends must outlive it
/// by longer still, since they are what feeds the child.
#[derive(Default)]
struct Pipes {
    readers: Vec<std::io::PipeReader>,
    writers: Vec<(std::io::PipeWriter, Vec<u8>)>,
}

impl Input {
    /// The bytes this side will hand delta, when they are in memory.
    ///
    /// Merge mode requires both sides to be buffers, so that the line ranges it
    /// splices provably describe the same text that was diffed -- a `Path` side
    /// is re-read by git at diff time and can have changed since.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Buffer(bytes) => Some(bytes),
            Self::Path(_) => None,
        }
    }

    /// How many bytes this side holds, for sizing the timeout. A path that
    /// cannot be read counts as empty and leaves the floor: the diff is about to
    /// fail on it anyway, and say why.
    fn size(&self) -> u64 {
        match self {
            Self::Buffer(bytes) => bytes.len() as u64,
            Self::Path(p) => std::fs::metadata(p).map_or(0, |m| m.len()),
        }
    }

    fn as_argument(&self, pipes: &mut Pipes) -> std::io::Result<PathBuf> {
        match self {
            Self::Path(p) => Ok(p.clone()),
            Self::Buffer(bytes) => {
                let (reader, writer) = std::io::pipe()?;
                let fd = reader.as_raw_fd();
                // Rust marks its file descriptors close-on-exec; clear that so
                // the fd survives into delta at the same number we name here.
                if unsafe { libc::fcntl(fd, libc::F_SETFD, 0) } < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                pipes.readers.push(reader);
                pipes.writers.push((writer, bytes.clone()));
                Ok(PathBuf::from(format!("/dev/fd/{fd}")))
            }
        }
    }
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
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Granularity {
    /// One character is one token, so only the characters that actually differ
    /// are marked. The finest delta can draw, and the default: a one-character
    /// change is the one a reader is most likely to miss.
    #[default]
    Character,
    /// delta's own default: `\w+`, so a changed word is marked whole.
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
            Self::Character => "--word-diff-regex=.",
            Self::Word => "--word-diff-regex=\\w+",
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
    /// `--line-numbers`. Off in the unified view is simply the flag left out.
    /// Side by side, delta switches numbers on for itself and has no flag to
    /// refuse, so [`Options::to_args`] empties both line-number column formats
    /// instead, which takes the column separators with them.
    pub line_numbers: bool,
    /// Whether delta wraps side-by-side lines up to [`WRAP_MAX_LINES`] continuations.
    /// Off truncates each side at its column edge.
    pub wrap: bool,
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
    ///
    /// These reach `git diff` and nothing else, which is why they sit apart from
    /// the delta options: `delta -w a b` is not an ignore, it is delta parsing
    /// `-w` as `--width` and then refusing the filename. Owning the diff step is
    /// what makes them reachable at all.
    pub whitespace: Whitespace,
    /// How much of a changed line is picked out inside it. Unlike the ignores
    /// above this is presentation only -- it reaches delta, never the diff -- so
    /// merge mode leaves it exactly as the user set it.
    pub granularity: Granularity,
    /// `--ignore-blank-lines`: a change whose lines are all blank is not a
    /// difference.
    pub ignore_blank_lines: bool,
    /// `--ignore-cr-at-eol`. The cheap half of the CRLF problem: a file saved on
    /// Windows against one saved anywhere else differs on every single line.
    pub ignore_cr_at_eol: bool,
    /// `--ignore-matching-lines`: changes where every changed line matches are
    /// not differences. A timestamp or a build number is the case for it.
    pub ignore_matching: Option<String>,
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
    /// Inherit `[delta]` from gitconfig and `DELTA_FEATURES`. When false we
    /// pass `--no-gitconfig`, which is the only way to get reproducible output
    /// for tests (`GIT_CONFIG_GLOBAL` is *not* honoured by delta).
    pub inherit_gitconfig: bool,
    /// Directory delta runs in. This is load-bearing: a repo-local `[delta]`
    /// section is picked up from here when `inherit_gitconfig` is set.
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
            hunk_headers: true,
            marked_hunks: false,
            pin_hunk_structure: false,
            whitespace: Whitespace::Exact,
            granularity: Granularity::default(),
            ignore_blank_lines: false,
            ignore_cr_at_eol: false,
            ignore_matching: None,
            context: 3,
            syntax_theme: None,
            appearance: None,
            default_language: None,
            features: Vec::new(),
            inherit_gitconfig: true,
            working_dir: None,
            extra_args: Vec::new(),
        }
    }
}

impl Options {
    /// The owned Git half of the render pipeline.
    ///
    /// This is public so a frontend can show the pipeline it actually runs
    /// without duplicating safety-critical flags in presentation code.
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
        ];
        // Only where a hunk is a pair of line ranges something will be spliced
        // at; see the field. A plain render leaves git's own heuristics alone.
        if self.pin_hunk_structure {
            a.push("--diff-algorithm=myers".into());
            a.push("--no-indent-heuristic".into());
        }
        if let Some(flag) = self.whitespace.flag() {
            a.push(flag.into());
        }
        if self.ignore_blank_lines {
            a.push("--ignore-blank-lines".into());
        }
        if self.ignore_cr_at_eol {
            a.push("--ignore-cr-at-eol".into());
        }
        // One argument rather than `-I` and its value, so that a pattern
        // beginning with a dash stays a pattern and does not become an option.
        if let Some(pattern) = &self.ignore_matching {
            a.push(format!("--ignore-matching-lines={pattern}"));
        }
        // Stated rather than inherited from `diff.context`, because the width is
        // a control the app offers and merge mode depends on it being zero.
        a.push(format!("--unified={}", self.context));
        a
    }

    /// What is being ignored, for saying so on screen.
    ///
    /// An ignore that suppresses a difference silently is the one way this does
    /// harm, so the app never leaves it invisible.
    pub fn ignoring(&self) -> Option<String> {
        let mut what: Vec<&str> = Vec::new();
        match self.whitespace {
            Whitespace::Exact => {}
            Whitespace::Amount => what.push("whitespace changes"),
            Whitespace::All => what.push("whitespace"),
        }
        if self.ignore_blank_lines {
            what.push("blank lines");
        }
        if self.ignore_cr_at_eol {
            what.push("line endings");
        }
        if self.ignore_matching.is_some() {
            what.push("matching lines");
        }
        (!what.is_empty()).then(|| format!("ignoring {}", what.join(", ")))
    }

    /// delta's argv for this render; the patch itself arrives on stdin.
    ///
    /// Only what delta draws with: settings that shape the diff are in
    /// [`Options::git_diff_args`], so this alone is not a cache key -- use
    /// [`Options::fingerprint`]. Public so a frontend can show the command it
    /// actually runs.
    pub fn to_args(&self) -> Vec<String> {
        let mut a = vec![
            "--paging=never".into(),
            format!("--width={}", self.width),
            // The app draws its own panel headers, so delta's
            // "dev/fd/63 ⟶ b.rs" line would be noise.
            "--file-style=omit".into(),
        ];
        if self.side_by_side {
            a.push("--side-by-side".into());
        }
        if self.line_numbers {
            a.push("--line-numbers".into());
        } else if self.side_by_side {
            // delta's side-by-side layout switches line numbers on for itself
            // and offers no way to say no: there is no `--no-line-numbers`, and
            // `--line-numbers=false` exits 2. Emptying both column formats is
            // the only lever that works, and it takes the column separators
            // with it. Without this the checkbox is dead in the app's default
            // mode, which is exactly how it was found.
            a.push("--line-numbers-left-format=".into());
            a.push("--line-numbers-right-format=".into());
        }
        let wrap_limit = if self.wrap { WRAP_MAX_LINES } else { 0 };
        a.push(format!("--wrap-max-lines={wrap_limit}"));
        // One `--hunk-header-style` or none: delta exits 2 on a repeated flag,
        // and the app emits `=omit` by default, so an out-of-band `=raw` on top
        // of it would kill the whole diff rather than just the take controls.
        if self.marked_hunks && !self.hunk_headers {
            // A row to find, and as little of one as possible, because it is
            // about to be dropped. Stated even though `line-number` is delta's
            // default, because a `[delta]` section can set it to `omit` -- and
            // then there is no row to find at all.
            a.push("--hunk-header-style=line-number".into());
            a.push("--hunk-header-decoration-style=none".into());
        } else if !self.marked_hunks && !self.hunk_headers {
            a.push("--hunk-header-style=omit".into());
        }
        if self.marked_hunks {
            // `raw` (git's own `@@ …` line) would carry the ranges too, but
            // `--hunk-label` does not apply to it, and a line of file content
            // can look exactly like a header. The ranges come from the diff
            // itself instead; this row only has to be findable.
            a.push(format!("--hunk-label={}", crate::merge::HUNK_LABEL));
        }
        if let Some(t) = &self.syntax_theme {
            a.push(format!("--syntax-theme={t}"));
        }
        match self.appearance {
            Some(Appearance::Dark) => a.push("--dark".into()),
            Some(Appearance::Light) => a.push("--light".into()),
            None => {}
        }
        if let Some(l) = &self.default_language {
            a.push(format!("--default-language={l}"));
        }
        a.push(self.granularity.arg().into());
        // Emitted even when empty, and only then: an omitted `--features` lets
        // `delta.features` and `DELTA_FEATURES` apply, so unticking every box in
        // the UI would otherwise silently leave them all on.
        if self.inherit_gitconfig || !self.features.is_empty() {
            a.push(format!("--features={}", self.features.join(" ")));
        }
        if !self.inherit_gitconfig {
            a.push("--no-gitconfig".into());
        }
        a.extend(self.extra_args.iter().cloned());
        a
    }

    /// Everything that changes what comes back, including what reaches the diff
    /// step rather than delta's argv.
    ///
    /// The frontend keys its render cache off this and not off [`to_args`],
    /// which mentions nothing that shapes the diff: a setting that moves only
    /// that step would otherwise leave the cache serving the previous render
    /// forever. Both argument lists whole, rather than the diff-only settings
    /// spelled out again here, so that adding one cannot forget this.
    ///
    /// [`to_args`]: Options::to_args
    pub fn fingerprint(&self) -> Vec<String> {
        let mut a = self.to_args();
        a.extend(self.git_diff_args());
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
        cmd.env_remove("GIT_CONFIG_PARAMETERS");
        cmd.env_remove("GIT_CONFIG_COUNT");
        for (key, _) in std::env::vars_os() {
            let key_text = key.to_string_lossy();
            if key_text.starts_with("GIT_CONFIG_KEY_") || key_text.starts_with("GIT_CONFIG_VALUE_")
            {
                cmd.env_remove(key);
            }
        }
        if !self.inherit_gitconfig {
            cmd.env_remove("DELTA_FEATURES");
            // delta ignores `GIT_CONFIG_GLOBAL` (research.md §4) but the `git
            // diff` step honours it. Without this, "output that does not depend
            // on your gitconfig" would still leave the hunk boundaries to
            // whatever `diff.algorithm` the user has set.
            cmd.env("GIT_CONFIG_GLOBAL", "/dev/null");
            cmd.env("GIT_CONFIG_SYSTEM", "/dev/null");
            cmd.env("GIT_CONFIG_NOSYSTEM", "1");
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn test_limits(timeout: Duration, stdout_bytes: usize) -> ProcessLimits {
        ProcessLimits {
            timeout,
            stdout_bytes,
            stderr_bytes: 1024,
        }
    }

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
                "--diff-algorithm=myers",
                "--no-indent-heuristic",
                "--unified=7",
            ]
        );
    }

    /// These reach `git diff` and nothing else. Spelled out because they are
    /// the difference between re-indenting a file being one difference or forty,
    /// and because `-I` takes its pattern joined to it: split into two argv
    /// entries, a pattern starting with a dash becomes the next option.
    #[test]
    fn ignore_settings_reach_the_diff_step() {
        let options = Options {
            whitespace: Whitespace::All,
            ignore_blank_lines: true,
            ignore_cr_at_eol: true,
            ignore_matching: Some("--version".into()),
            ..Options::default()
        };
        let args = options.git_diff_args();
        assert!(args.contains(&"--ignore-all-space".to_string()));
        assert!(args.contains(&"--ignore-blank-lines".to_string()));
        assert!(args.contains(&"--ignore-cr-at-eol".to_string()));
        assert!(args.contains(&"--ignore-matching-lines=--version".to_string()));
        assert!(!args.iter().any(|a| a == "--version"), "split into two");

        // `-b` and `-w` are not the same offer, and neither is the default.
        let amount = Options {
            whitespace: Whitespace::Amount,
            ..Options::default()
        };
        assert!(
            amount
                .git_diff_args()
                .contains(&"--ignore-space-change".to_string())
        );
        assert!(
            !Options::default()
                .git_diff_args()
                .iter()
                .any(|a| a.starts_with("--ignore"))
        );
    }

    /// None of these reach delta's argv, so the cache key has to carry them or
    /// switching one on would leave the previous diff on screen forever.
    #[test]
    fn the_fingerprint_covers_every_ignore() {
        let base = Options::default();
        for changed in [
            Options {
                whitespace: Whitespace::All,
                ..Options::default()
            },
            Options {
                ignore_blank_lines: true,
                ..Options::default()
            },
            Options {
                ignore_cr_at_eol: true,
                ..Options::default()
            },
            Options {
                ignore_matching: Some("x".into()),
                ..Options::default()
            },
        ] {
            assert_eq!(base.to_args(), changed.to_args(), "not a delta flag");
            assert_ne!(base.fingerprint(), changed.fingerprint());
        }
    }

    /// An ignore that quietly removes a difference is the one way this feature
    /// does harm, so the app can always say what is being left out.
    #[test]
    fn what_is_being_ignored_can_be_said_out_loud() {
        assert_eq!(Options::default().ignoring(), None);
        let options = Options {
            whitespace: Whitespace::All,
            ignore_blank_lines: true,
            ..Options::default()
        };
        assert_eq!(
            options.ignoring().as_deref(),
            Some("ignoring whitespace, blank lines")
        );
    }

    /// Git is now asked for at startup, so the check has to be right about the
    /// binary it is checking: a wrong program name would turn every launch on a
    /// perfectly good machine into "`git` was not found on PATH".
    #[test]
    fn git_is_found_where_every_render_will_need_it() {
        super::require_git().expect("these tests already require git on PATH");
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

        assert!(args(Granularity::Character).contains(&"--word-diff-regex=.".to_owned()));
        assert!(args(Granularity::Word).contains(&"--word-diff-regex=\\w+".to_owned()));
        assert!(args(Granularity::Line).contains(&"--max-line-distance=0".to_owned()));
        assert!(!distance(&args(Granularity::Character)));
        assert!(!distance(&args(Granularity::Word)));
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
    fn capture_times_out_and_reaps_a_stuck_child() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 30"]);
        let started = Instant::now();
        let error = run_simple_command(
            command,
            "test child",
            test_limits(Duration::from_millis(50), 1024),
        )
        .expect_err("sleeping child should time out");
        assert!(
            matches!(error, RunError::TimedOut { .. }),
            "unexpected timeout result"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "timeout did not promptly cancel and reap the child"
        );
    }

    #[test]
    fn capture_stops_an_unbounded_stdout_stream() {
        let mut command = Command::new("sh");
        command.args(["-c", "while :; do printf 0123456789abcdef; done"]);
        let error = run_simple_command(
            command,
            "test child",
            test_limits(Duration::from_secs(2), 1024),
        )
        .expect_err("unbounded stdout should hit the cap");
        assert!(
            matches!(
                error,
                RunError::OutputTooLarge {
                    stream: "stdout",
                    limit: 1024,
                    ..
                }
            ),
            "unexpected output-limit result"
        );
    }

    /// The allowance is pro rata on top of the floor, and touches nothing but
    /// the timeout. A small input keeps essentially the timeout it always had;
    /// a 7 MB patch, about what two dense 4 MB panels make, gets 71 s against
    /// the 29.8 s the slowest of them has been measured at.
    #[test]
    fn the_timeout_grows_with_what_the_child_is_handed() {
        let timeout = |bytes| PROCESS_LIMITS.for_input(bytes).timeout;
        assert_eq!(timeout(0), PROCESS_LIMITS.timeout);
        assert_eq!(timeout(1_000_000), Duration::from_secs(23));
        assert_eq!(timeout(500_000), Duration::from_secs(19));
        assert_eq!(timeout(7_000_000), Duration::from_secs(71));
        assert!(timeout(50_000) < Duration::from_millis(15_500));
        let scaled = PROCESS_LIMITS.for_input(8_000_000);
        assert_eq!(scaled.stdout_bytes, PROCESS_LIMITS.stdout_bytes);
        assert_eq!(scaled.stderr_bytes, PROCESS_LIMITS.stderr_bytes);
    }

    /// A child that never reads its `/dev/fd` inputs leaves both pumps blocked
    /// on a full pipe -- a megabyte each against ~64 KiB of buffer. Cancelling
    /// has to kill it and release them, or the render thread never returns and
    /// its four descriptors are never closed.
    #[test]
    fn a_cancelled_child_is_killed_and_releases_its_pumps_and_descriptors() {
        let run_and_cancel = || {
            let cancel = Cancel::default();
            let raise = cancel.clone();
            let canceller = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                raise.cancel();
            });
            let mut command = Command::new("sh");
            command.args(["-c", "sleep 30"]);
            let big = || Input::Buffer(vec![b'x'; 1_000_000]);
            let started = Instant::now();
            let result = over_two_inputs(
                command,
                &big(),
                &big(),
                "test child",
                test_limits(Duration::from_secs(60), 1024),
                Some(&cancel),
            );
            canceller.join().unwrap();
            assert!(matches!(result, Err(RunError::Cancelled)), "not reported as cancelled");
            // Generous, because a child another test spawns meanwhile can
            // inherit a read end and hold a pump until it exits. Blocked for
            // good would be thirty seconds, or forever.
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "cancelling took {:?}",
                started.elapsed()
            );
        };
        run_and_cancel();
        let before = std::fs::read_dir("/dev/fd").map(|d| d.count()).unwrap_or(0);
        for _ in 0..8 {
            run_and_cancel();
        }
        let after = std::fs::read_dir("/dev/fd").map(|d| d.count()).unwrap_or(0);
        assert!(
            after <= before + 4,
            "8 cancelled runs went from {before} open descriptors to {after}"
        );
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
        let input = || Input::Buffer(b"a\n".to_vec());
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

    #[test]
    fn capture_times_out_when_a_descendant_keeps_stdout_open() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 30 & exit 0"]);
        let started = Instant::now();
        let error = run_simple_command(
            command,
            "test child",
            test_limits(Duration::from_millis(50), 1024),
        )
        .expect_err("descendant holding stdout should time out");
        assert!(
            matches!(error, RunError::TimedOut { .. }),
            "unexpected timeout result"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "timeout did not promptly kill descendant and return"
        );
    }

    #[test]
    fn capture_cancels_when_a_descendant_keeps_stdout_open() {
        let cancel = Cancel::default();
        let raise = cancel.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            raise.cancel();
        });
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 30 & exit 0"]);
        prepare_command(&mut command, Stdio::null());
        let child = command.spawn().expect("spawn test child");
        let started = Instant::now();
        let error = capture_child(
            child,
            Vec::new(),
            Vec::new(),
            "test child",
            test_limits(Duration::from_secs(30), 1024),
            Some(&cancel),
        )
        .expect_err("descendant holding stdout should cancel");
        canceller.join().unwrap();
        assert!(
            matches!(error, RunError::Cancelled),
            "unexpected cancel result"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancel did not promptly kill descendant and return"
        );
    }
}
