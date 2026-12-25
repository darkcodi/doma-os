//! Running programs that can be stopped at any moment, together with everything they started.

use crate::error::{Error, Result};
use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use rustix::process::{Pid, PidfdFlags, Signal, kill_process, kill_process_group, pidfd_open};
use std::io::{self, Read};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Stops work from another thread. Clones stop the same work.
#[derive(Debug, Clone)]
pub struct Cancel(Arc<State>);

#[derive(Debug)]
struct State {
    cancelled: AtomicBool,
    /// Readable from the moment of cancelling, for everybody who waits.
    signal: Option<OwnedFd>,
}

impl Default for Cancel {
    fn default() -> Self {
        // Without a signal, cancelling still works between two programs, only not in the middle of one.
        let signal = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).ok();
        Cancel(Arc::new(State {
            cancelled: AtomicBool::new(false),
            signal,
        }))
    }
}

impl Cancel {
    pub fn new() -> Cancel {
        Cancel::default()
    }

    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        if let Some(signal) = &self.0.signal {
            let _ = rustix::io::write(signal, &1u64.to_ne_bytes());
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(())
    }

    pub(crate) fn signal(&self) -> Option<&OwnedFd> {
        self.0.signal.as_ref()
    }
}

/// How long something may take.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deadline {
    end: Instant,
    limit: Duration,
}

impl Deadline {
    pub(crate) fn after(limit: Duration) -> Deadline {
        Deadline {
            end: Instant::now() + limit,
            limit,
        }
    }

    fn left(&self) -> Duration {
        self.end.saturating_duration_since(Instant::now())
    }

    fn passed(&self) -> Error {
        Error::Timeout(self.limit.as_secs().div_ceil(60).max(1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stream {
    Out,
    Err,
}

/// Longer lines arrive in pieces, so that a program can't fill the memory.
const LONGEST_LINE: usize = 32 * 1024 * 1024;

/// Runs a program to its end and passes on every line it prints. When it is cancelled or takes too long, the program is
/// killed, and this returns once everything it had started is gone.
pub(crate) fn run(
    mut command: Command,
    cancel: &Cancel,
    deadline: Deadline,
    on_line: &mut dyn FnMut(Stream, &str),
) -> Result<ExitStatus> {
    cancel.check()?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let program = command.get_program().to_owned();
    let starting = || Error::starting(Path::new(&program));
    let mut child = command.spawn().map_err(starting())?;
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let result = follow(&child, out, err, cancel, deadline, on_line);
    if result.is_err() {
        let _ = kill_process_group(Pid::from_child(&child), Signal::KILL);
    }
    let status = child.wait().map_err(starting())?;
    result.map(|()| status)
}

/// Waits for a program that has the terminal. When it is cancelled or takes too long, it is killed.
pub(crate) fn wait(
    child: &mut Child,
    cancel: &Cancel,
    deadline: Option<Deadline>,
) -> Result<ExitStatus> {
    let nothing = None::<std::process::ChildStdout>;
    let deadline = deadline.unwrap_or(Deadline::after(Duration::from_secs(u64::from(u32::MAX))));
    let result = follow(
        child,
        nothing,
        None::<std::process::ChildStderr>,
        cancel,
        deadline,
        &mut |_, _| {},
    );
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|error| Error::Io {
        what: "Can't wait for a program".into(),
        error,
    })?;
    result.map(|()| status)
}

fn follow(
    child: &Child,
    out: Option<impl Read + AsFd>,
    err: Option<impl Read + AsFd>,
    cancel: &Cancel,
    deadline: Deadline,
    on_line: &mut dyn FnMut(Stream, &str),
) -> Result<()> {
    let ended = pidfd_open(Pid::from_child(child), PidfdFlags::empty()).map_err(waiting)?;
    let mut out = out.map(|from| Lines::new(from, Stream::Out));
    let mut err = err.map(|from| Lines::new(from, Stream::Err));
    let mut stopped = None;
    let mut running = true;
    // Until the program has ended and nobody can print any more, which also means that nobody is left.
    while running || out.is_some() || err.is_some() {
        let mut fds = Vec::with_capacity(4);
        if let Some(lines) = &out {
            fds.push(PollFd::new(&lines.from, PollFlags::IN));
        }
        if let Some(lines) = &err {
            fds.push(PollFd::new(&lines.from, PollFlags::IN));
        }
        if running {
            fds.push(PollFd::new(&ended, PollFlags::IN));
        }
        let watching = stopped.is_none();
        if watching && let Some(signal) = cancel.signal() {
            fds.push(PollFd::new(signal, PollFlags::IN));
        }
        // Whoever was killed gets a moment to disappear. A program that escaped its group isn't waited for.
        let left = if watching { deadline.left() } else { GRACE };
        let timeout = Timespec::try_from(left).ok();
        let ready = match poll(&mut fds, timeout.as_ref()) {
            Ok(ready) => ready,
            Err(rustix::io::Errno::INTR) => continue,
            Err(error) => return Err(waiting(error)),
        };
        let events: Vec<bool> = fds.iter().map(|fd| !fd.revents().is_empty()).collect();
        drop(fds);
        if ready == 0 && !watching {
            break;
        }
        let mut events = events.into_iter();
        if out.is_some() && events.next() == Some(true) {
            read(&mut out, on_line);
        }
        if err.is_some() && events.next() == Some(true) {
            read(&mut err, on_line);
        }
        if running && events.next() == Some(true) {
            running = false;
        }
        if watching {
            stopped = if cancel.is_cancelled() {
                Some(Error::Cancelled)
            } else if deadline.left().is_zero() {
                Some(deadline.passed())
            } else {
                None
            };
            if stopped.is_some() {
                let pid = Pid::from_child(child);
                // One without a group of its own is killed alone.
                if kill_process_group(pid, Signal::KILL).is_err() {
                    let _ = kill_process(pid, Signal::KILL);
                }
            }
        }
    }
    match stopped {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

const GRACE: Duration = Duration::from_secs(5);

fn waiting(error: rustix::io::Errno) -> Error {
    Error::Io {
        what: "Can't wait for a program".into(),
        error: error.into(),
    }
}

struct Lines<R> {
    from: R,
    stream: Stream,
    rest: Vec<u8>,
}

impl<R: Read> Lines<R> {
    fn new(from: R, stream: Stream) -> Lines<R> {
        Lines {
            from,
            stream,
            rest: Vec::new(),
        }
    }
}

/// Reads what is there. At the end, `lines` becomes `None`.
fn read<R: Read>(lines: &mut Option<Lines<R>>, on_line: &mut dyn FnMut(Stream, &str)) {
    let Some(open) = lines else { return };
    let mut buffer = [0u8; 64 * 1024];
    let ended = match open.from.read(&mut buffer) {
        Ok(0) => true,
        Ok(read) => {
            let start = open.rest.len();
            open.rest.extend_from_slice(&buffer[..read]);
            let mut begin = 0;
            let mut search = start;
            while let Some(at) = open.rest[search..].iter().position(|&b| b == b'\n') {
                on_line(open.stream, &text(&open.rest[begin..search + at]));
                begin = search + at + 1;
                search = begin;
            }
            open.rest.drain(..begin);
            if open.rest.len() > LONGEST_LINE {
                on_line(open.stream, &text(&open.rest));
                open.rest.clear();
            }
            false
        }
        Err(error) => error.kind() != io::ErrorKind::Interrupted,
    };
    if ended {
        if !open.rest.is_empty() {
            on_line(open.stream, &text(&open.rest));
        }
        *lines = None;
    }
}

fn text(line: &[u8]) -> String {
    String::from_utf8_lossy(line).trim_end_matches('\r').into()
}

/// Finds a program the way a shell does.
pub(crate) fn which(name: &Path, path: &str) -> Option<std::path::PathBuf> {
    if name.components().count() > 1 {
        return name.is_file().then(|| name.to_path_buf());
    }
    std::env::split_paths(path)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(name))
        .find(|file| {
            rustix::fs::access(file, rustix::fs::Access::EXEC_OK).is_ok() && file.is_file()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.arg("-c").arg(script);
        command
    }

    fn minute() -> Deadline {
        Deadline::after(Duration::from_secs(60))
    }

    #[test]
    fn passes_on_every_line_of_both_streams() {
        let mut lines = Vec::new();
        let script = "echo one; echo two >&2; printf three; exit 3";
        let status = run(
            shell(script),
            &Cancel::new(),
            minute(),
            &mut |stream, line| {
                lines.push((stream, line.to_string()));
            },
        );
        assert_eq!(status.unwrap().code(), Some(3));
        lines.sort_by_key(|(stream, _)| *stream == Stream::Err);
        let expected = [
            (Stream::Out, "one"),
            (Stream::Out, "three"),
            (Stream::Err, "two"),
        ];
        assert_eq!(lines.len(), 3);
        for ((stream, line), wanted) in lines.iter().zip(expected) {
            assert_eq!((*stream, line.as_str()), wanted);
        }
    }

    #[test]
    fn cancelling_stops_a_program_and_its_children() {
        let cancel = Cancel::new();
        let started = Instant::now();
        // The child holds the output open for as long as it lives.
        let result = run(
            shell("sleep 1000 & echo ready; wait"),
            &cancel,
            minute(),
            &mut |_, line| {
                assert_eq!(line, "ready");
                cancel.cancel();
            },
        );
        assert!(matches!(result, Err(Error::Cancelled)));
        assert!(started.elapsed() < GRACE);
        // What was cancelled before it began doesn't begin.
        let result = run(shell("echo no"), &cancel, minute(), &mut |_, _| panic!());
        assert!(matches!(result, Err(Error::Cancelled)));
    }

    #[test]
    fn a_deadline_stops_it_too() {
        let deadline = Deadline::after(Duration::from_millis(50));
        let result = run(
            shell("sleep 1000"),
            &Cancel::new(),
            deadline,
            &mut |_, _| {},
        );
        assert!(matches!(result, Err(Error::Timeout(1))));
    }
}
