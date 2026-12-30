//! The only process outside each sandbox is Bubblewrap. Stop that exact child and
//! the private PID namespace goes with it. Never signal by a name.

use crate::{Cancellation, Event, Report, Span, Usage, usage};
use anyhow::{Context, Result};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use rustix::time::{ClockId, clock_gettime};
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Instant;

pub(crate) fn clock_ms() -> u64 {
    let now = clock_gettime(ClockId::Monotonic);
    now.tv_sec as u64 * 1000 + now.tv_nsec as u64 / 1_000_000
}

pub(crate) fn elapsed_ms(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

fn resources(usage: &libc::rusage) -> (u64, u64) {
    let time = |t: libc::timeval| t.tv_sec as u64 * 1_000_000 + t.tv_usec as u64;
    (
        (time(usage.ru_utime) + time(usage.ru_stime)) / 1000,
        usage.ru_maxrss.max(0) as u64,
    )
}

/// Called *inside* the job's private supervisor, once Cargo and any cache
/// daemon have been reaped. Linux includes their own reaped descendants.
/// In the server process this would also count children of unrelated jobs.
pub(crate) fn children() -> io::Result<(u64, u64)> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: getrusage initializes the writable buffer on success.
    if unsafe { libc::getrusage(libc::RUSAGE_CHILDREN, usage.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: getrusage succeeded.
    Ok(resources(unsafe { usage.assume_init_ref() }))
}

pub(crate) fn measure(child: &mut Child, mut span: Span, start: Instant) -> Result<Span> {
    let mut status = 0;
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    loop {
        // SAFETY: child is still ours to reap. Both outputs are writable and wait4
        // initializes them on a successful blocking wait for this child's exact PID.
        let waited = unsafe { libc::wait4(child.id() as _, &mut status, 0, usage.as_mut_ptr()) };
        if waited > 0 {
            break;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error.into());
        }
    }
    // SAFETY: wait4 succeeded above.
    let usage = unsafe { usage.assume_init() };
    span.elapsed_ms = elapsed_ms(start);
    (span.cpu_ms, span.peak_kib) = resources(&usage);
    let status = ExitStatus::from_raw(status);
    span.status = status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    Ok(span)
}

pub(super) enum Update {
    Line(bool, Vec<u8>, Option<u64>),
    Usage(Option<Usage>),
}

pub(crate) fn run(
    command: &mut Command,
    stop: &Cancellation,
    span: Span,
    update: impl FnMut(Update) -> Result<()>,
) -> Result<Span> {
    run_with_stdout(command, Stdio::piped(), stop, span, update)
}

/// Finish the server's Bubblewrap command with the installed worker and the
/// program and arguments of one Folder step. As for a fetch, there is no
/// compiler cache to supervise. Only the supervisor sees the sampling socket.
/// The JSON and binary archives on stdout go straight to the caller's file.
pub fn run_folder_command(
    sandbox: &mut Command,
    program: &Command,
    stdout: Stdio,
    stop: &Cancellation,
    mut emit: impl FnMut(Event) -> Result<()>,
) -> Result<Report> {
    let measurements = tempfile::tempdir()?;
    sandbox
        .arg("--bind")
        .arg(measurements.path())
        .args(["/measure", "--ro-bind"])
        .arg(crate::tools::worker(&None)?)
        .args(["/tools/fetch-in-sandbox", "--", "/tools/fetch-in-sandbox"])
        .arg(program.get_program())
        .args(program.get_args());
    // This is the worker's existing cache-free entry point. It collects
    // child resource usage inside the PID namespace and writes /measure/fetch.
    let span = Span {
        kind: "fetch".into(),
        ..Default::default()
    };
    let span = run_with_stdout(sandbox, stdout, stop, span, |update| {
        emit(match update {
            Update::Usage(sample) => Event::Usage(sample),
            Update::Line(true, bytes, _) => Event::Stderr(bytes),
            Update::Line(false, bytes, _) => Event::Stdout(bytes),
        })
    })?;
    let mut output = crate::output::Output::default();
    output.account(span, measurements.path());
    Ok(output.report)
}

fn run_with_stdout(
    command: &mut Command,
    stdout: Stdio,
    stop: &Cancellation,
    span: Span,
    mut update: impl FnMut(Update) -> Result<()>,
) -> Result<Span> {
    if stop.cancelled() {
        return Ok(Span {
            status: 130,
            ..span
        });
    }
    let start = Instant::now();
    let (samples, input) = match usage::channel() {
        Ok((server, worker)) => (Some(server), Stdio::from(worker)),
        Err(_) => (None, Stdio::null()),
    };
    let mut child = command
        .stdin(input)
        .stdout(stdout)
        .stderr(Stdio::piped())
        .spawn()
        .context("Could not start the isolated build. Check that Bubblewrap is installed.")?;
    let streamed = follow(&mut child, stop, samples, &mut update);
    if streamed.is_err() || stop.cancelled() {
        let _ = child.kill();
    }
    let mut measured = measure(&mut child, span, start)?;
    streamed?;
    update(Update::Usage(None))?;
    if stop.cancelled() {
        measured.status = 130;
    }
    Ok(measured)
}

fn follow(
    child: &mut Child,
    stop: &Cancellation,
    mut samples: Option<OwnedFd>,
    update: &mut impl FnMut(Update) -> Result<()>,
) -> Result<()> {
    update(Update::Usage(Some(Usage::default())))?;
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let mut pending = [Vec::new(), Vec::new()];
    let mut test_started = None;
    let ended = pidfd_open(Pid::from_child(child), PidfdFlags::empty())?;
    let mut running = true;
    let mut bytes = [0; 16 * 1024];
    while running || out.is_some() || err.is_some() {
        let mut fds = vec![PollFd::new(stop.fd()?, PollFlags::IN)];
        if let Some(fd) = &out {
            fds.push(PollFd::new(fd, PollFlags::IN));
        }
        if let Some(fd) = &err {
            fds.push(PollFd::new(fd, PollFlags::IN));
        }
        if running {
            fds.push(PollFd::new(&ended, PollFlags::IN));
        }
        if let Some(fd) = &samples {
            fds.push(PollFd::new(fd, PollFlags::IN));
        }
        // Once the sandbox has exited, drain everything already written, then
        // stop. A duplicate pipe writer outside the job can delay EOF even
        // though there are no processes left inside the sandbox.
        let now = rustix::time::Timespec::default();
        match poll(&mut fds, (!running).then_some(&now)) {
            Err(Errno::INTR) => continue,
            Ok(0) => {
                for (index, tail) in pending.into_iter().enumerate() {
                    if !tail.is_empty() {
                        update(Update::Line(index == 1, tail, None))?;
                    }
                }
                return Ok(());
            }
            result => result?,
        };
        if stop.cancelled() {
            return Ok(());
        }
        let mut ready = fds.iter().skip(1).map(|fd| !fd.revents().is_empty());
        let stdout = out.is_some() && ready.next().unwrap();
        let stderr = err.is_some() && ready.next().unwrap();
        if running && ready.next().unwrap() {
            running = false;
        }
        let sample = samples.is_some() && ready.next().unwrap();
        drop(fds);
        if !running {
            samples = None;
        } else if sample && let Some(fd) = &samples {
            if let Some(reading) = usage::receive(fd) {
                update(Update::Usage(Some(reading)))?;
            } else {
                samples = None;
            }
        }

        for (index, readable) in [stdout, stderr].into_iter().enumerate() {
            if !readable {
                continue;
            }
            let stream: &mut dyn Read = if index == 0 {
                out.as_mut().unwrap()
            } else {
                err.as_mut().unwrap()
            };
            let size = match stream.read(&mut bytes) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                result => result?,
            };
            let tail = &mut pending[index];
            if size == 0 {
                if !tail.is_empty() {
                    update(Update::Line(index == 1, std::mem::take(tail), None))?;
                }
                if index == 0 {
                    out = None;
                } else {
                    err = None;
                }
            }
            // Cargo refreshes the progress line on stderr with a carriage return.
            // The test harness on stdout still needs complete, newline-ended lines.
            let ends = |b: &u8| *b == b'\n' || (index == 1 && *b == b'\r');
            for part in bytes[..size].split_inclusive(ends) {
                tail.extend_from_slice(part);
                if part.last().is_some_and(ends) || tail.len() >= 8 * 1024 * 1024 {
                    let measured = if index == 0 {
                        test_started.take().map(elapsed_ms)
                    } else {
                        None
                    };
                    update(Update::Line(index == 1, std::mem::take(tail), measured))?;
                } else if index == 0 && tail.starts_with(b"test ") && tail.ends_with(b" ... ") {
                    // Serial libtest flushes the name before entering the test. Never
                    // infer an individual duration from the order of parallel results.
                    test_started = Some(Instant::now());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn folder_stdout_stays_binary_and_diagnostics_reach_the_observer() -> Result<()> {
        let mut out = tempfile::tempfile()?;
        let mut child = Command::new("sh");
        child.args(["-c", "printf 'a\\000b'; printf 'one\\ntwo' >&2; exit 7"]);
        let mut diagnostics = Vec::new();
        let mut usage = Vec::new();
        let span = run_with_stdout(
            &mut child,
            out.try_clone()?.into(),
            &Cancellation::default(),
            Span::default(),
            |update| {
                match update {
                    Update::Usage(sample) => usage.push(sample),
                    Update::Line(true, bytes, _) => diagnostics.push(bytes),
                    Update::Line(false, ..) => panic!("stdout went through the line reader"),
                }
                Ok(())
            },
        )?;
        assert_eq!(span.status, 7);
        assert_eq!(usage, [Some(Usage::default()), None]);
        assert_eq!(diagnostics, [b"one\n".as_slice(), b"two"]);
        std::io::Seek::rewind(&mut out)?;
        let mut bytes = Vec::new();
        out.read_to_end(&mut bytes)?;
        assert_eq!(bytes, b"a\0b");
        Ok(())
    }

    #[test]
    #[ignore = "requires a fresh Bubblewrap namespace outside the build server's sandbox"]
    fn live_usage_reaches_the_server_during_a_silent_job_and_ends_on_cancel() -> Result<()> {
        // Use this test binary inside a real private /proc, first as the
        // supervisor, then as a silent build. No nested Rust toolchain.
        let name =
            "process::tests::live_usage_reaches_the_server_during_a_silent_job_and_ends_on_cancel";
        let exe = std::env::current_exe()?;
        if exe == std::path::Path::new("/probe") {
            if usage::Meter::new().is_some() {
                return crate::broker::supervise(
                    &["/probe", "--ignored", "--exact", name].map(Into::into),
                    "cargo",
                );
            }
            assert_eq!(io::stdin().read(&mut [0])?, 0);
            loop {
                std::thread::park();
            }
        }
        let mut command = Command::new("bwrap");
        command.args(["--die-with-parent", "--unshare-all", "--clearenv"]);
        crate::sandbox::system_files(&mut command, std::path::Path::exists);
        command
            .args([
                "--proc",
                "/proc",
                "--dev",
                "/dev",
                "--tmpfs",
                "/measure",
                "--ro-bind",
            ])
            .arg(exe)
            .args(["/probe", "--", "/probe", "--ignored", "--exact", name]);
        let stop = Cancellation::default();
        let (tx, rx) = mpsc::channel();
        std::thread::scope(|scope| -> Result<()> {
            let cancel = stop.clone();
            let task = scope.spawn(move || {
                let mut active = false;
                let result = run(&mut command, &cancel, Span::default(), |event| {
                    match event {
                        Update::Usage(sample) => {
                            active = sample.is_some();
                            if let Some(sample) = sample
                                && sample.cpu_hundredths.is_some()
                            {
                                let _ = tx.send(sample);
                            }
                        }
                        Update::Line(true, bytes, _) => {
                            eprint!("{}", String::from_utf8_lossy(&bytes))
                        }
                        _ => {}
                    }
                    Ok(())
                });
                (result, active)
            });
            let sample = rx.recv_timeout(Duration::from_secs(10));
            stop.cancel();
            let (span, active) = task.join().unwrap();
            assert_eq!(span?.status, 130);
            assert!(sample?.memory_bytes.is_some_and(|bytes| bytes > 0));
            assert!(!active);
            Ok(())
        })
    }

    #[test]
    fn build_time_ends_at_child_exit_even_if_someone_keeps_the_pipe_open() -> Result<()> {
        let mut child = Command::new("true")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        // Keep a writer open as if an unrelated process had inherited it.
        let pipe = child.stdout.as_ref().unwrap().as_raw_fd();
        let mut writer = File::options()
            .write(true)
            .open(format!("/proc/self/fd/{pipe}"))?;
        writer.write_all(b"one line\ntail without newline")?;
        let stop = Cancellation::default();
        let mut output = Vec::new();
        let (done, wait) = mpsc::channel();
        let finished = std::thread::scope(|scope| {
            scope.spawn(|| {
                let result = follow(&mut child, &stop, None, &mut |event| {
                    if let Update::Line(_, bytes, _) = event {
                        output.push(bytes);
                    }
                    Ok(())
                });
                let _ = done.send(result);
            });
            let finished = wait.recv_timeout(Duration::from_secs(5));
            stop.cancel();
            drop(writer);
            finished
        });
        child.wait()?;
        finished.context("Build waited for an unrelated pipe writer")??;
        assert_eq!(output, [b"one line\n".as_slice(), b"tail without newline"]);
        Ok(())
    }
}
