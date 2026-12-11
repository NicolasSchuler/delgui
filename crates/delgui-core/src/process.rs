//! Bounded Unix child execution shared by comparisons and discovery.
//!
//! The runner owns pipe lifetimes, cancellation, timeouts and reaping. Each
//! caller interprets the returned status according to its program's protocol.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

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

const INITIAL_POLL_INTERVAL: Duration = Duration::from_micros(250);
const PROCESS_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// A request to stop a render nobody is waiting for any more.
///
/// Shared between whoever may change their mind and the thread running the
/// render. The running child is polled every 10 ms anyway, for its timeout, so
/// a cancelled one is killed as a process group within about that long -- the
/// same way a timeout is -- and the thread returns [`DeltaError::Cancelled`](crate::DeltaError::Cancelled).
/// Nothing else is shared: the thread that spawned the child is the only one
/// that kills or reaps it, so the pid cannot have been reused by the time the
/// signal is sent.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// Raise the request, for this handle and every clone of it.
    ///
    /// There is no lowering it again, so a `Cancel` serves one render. A render
    /// handed one that is already raised returns [`DeltaError::Cancelled`](crate::DeltaError::Cancelled)
    /// without spawning anything.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Whether [`Cancel::cancel`] has been called on this handle or any clone.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Ceilings on one child process: how long it may run and how much it may
/// print.
///
/// A child that goes past any of them is killed along with its process group,
/// and the call returns [`DeltaError::TimedOut`](crate::DeltaError::TimedOut) or
/// [`DeltaError::OutputTooLarge`](crate::DeltaError::OutputTooLarge). [`PROCESS_LIMITS`] holds the values every
/// child starts from.
#[derive(Clone, Copy)]
pub struct ProcessLimits {
    /// How long the child may run. In [`PROCESS_LIMITS`] this is the floor
    /// that [`ProcessLimits::for_input`] adds to for each megabyte of input.
    pub timeout: Duration,
    /// How many bytes of the child's stdout are read before it is killed,
    /// rather than buffered without bound.
    pub stdout_bytes: usize,
    /// A smaller cap for stderr, which supplies warnings and error messages.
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
pub(crate) struct Captured {
    pub(crate) status: ExitStatus,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
    pub(crate) input_error: Option<std::io::Error>,
}

pub(crate) enum RunError {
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

/// One side of a comparison.
pub enum Input {
    /// A real path. delta infers syntax from the right-hand filename.
    Path(PathBuf),
    /// An in-memory snapshot, handed to Git as a `/dev/fd/N` pipe.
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
    /// The bytes Git will compare, when they are in memory.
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
    pub(crate) fn size(&self) -> u64 {
        match self {
            Self::Buffer(bytes) => bytes.len() as u64,
            Self::Path(p) => std::fs::metadata(p).map_or(0, |m| m.len()),
        }
    }

    fn as_argument(&self, pipes: &mut Pipes) -> std::io::Result<PathBuf> {
        match self {
            // Even after the option terminator, Git reads "-" from stdin.
            Self::Path(p) if p.as_os_str() == "-" => Ok(PathBuf::from("./-")),
            Self::Path(p) => Ok(p.clone()),
            Self::Buffer(bytes) => {
                let (reader, writer) = std::io::pipe()?;
                let fd = reader.as_raw_fd();
                // Rust marks its file descriptors close-on-exec; clear that so
                // the fd survives into Git at the same number we name here.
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

pub(crate) fn run_simple_command(
    mut cmd: Command,
    program: &'static str,
    limits: ProcessLimits,
) -> Result<Captured, RunError> {
    prepare_command(&mut cmd, Stdio::null());
    let child = cmd.spawn()?;
    capture_child(child, Vec::new(), Vec::new(), program, limits, None)
}

pub(crate) fn run_with_stdin(
    mut cmd: Command,
    input: &[u8],
    program: &'static str,
    limits: ProcessLimits,
    cancel: &Cancel,
) -> Result<Captured, RunError> {
    prepare_command(&mut cmd, Stdio::piped());
    let mut child = cmd.spawn()?;
    // A child can start writing before it consumes all of its input. Pump
    // concurrently and close stdin at the end of the write to signal EOF.
    let mut stdin = child.stdin.take().expect("stdin was piped");
    let bytes = input.to_vec();
    let pump = std::thread::spawn(move || stdin.write_all(&bytes));
    capture_child(child, vec![pump], Vec::new(), program, limits, Some(cancel))
}

/// Run a command over two inputs given as arguments, keeping the pipe discipline
/// the `/dev/fd` trick depends on.
pub(crate) fn over_two_inputs(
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
                std::thread::sleep(Duration::from_millis(25));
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
