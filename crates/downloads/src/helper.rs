//! Reading a stranger's file in a process of its own. It can take all of its memory, or end with a mistake in a library, and then
//! only this process ends.

use crate::{Error, Found, Progress, unpack};
use rustix::process::{Resource, Rlimit, Signal};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// The argument with which a program does nothing but unpack one file.
pub const HELPER: &str = "--unpack";
const MEMORY: u64 = 3 << 30;
/// How long a stop takes at most. Nothing wakes up for it unless a file is being unpacked.
pub(crate) const LOOK: Duration = Duration::from_millis(100);

#[derive(Debug, Serialize, Deserialize)]
enum Said {
    Progress(u64, u64),
    Done(Result<Box<Found>, Error>),
}

/// The arguments after [`HELPER`] are the file and an empty folder. For a set of Debian packages, the first argument is
/// their private staging folder and the third is `--debian`.
pub fn help(arguments: impl IntoIterator<Item = std::ffi::OsString>) -> ExitCode {
    // Without whoever asked for it, nobody wants it.
    let _ = rustix::process::set_parent_process_death_signal(Some(Signal::KILL));
    let limit = |most| Rlimit {
        current: Some(most),
        maximum: Some(most),
    };
    let _ = rustix::process::setrlimit(Resource::As, limit(MEMORY));
    let _ = rustix::process::setrlimit(Resource::Core, limit(0));
    let mut arguments = arguments.into_iter().map(PathBuf::from);
    let (Some(file), Some(into)) = (arguments.next(), arguments.next()) else {
        return ExitCode::FAILURE;
    };
    let say = |said: &Said| {
        let line = serde_json::to_string(said).unwrap_or_default();
        let mut out = std::io::stdout().lock();
        if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
            std::process::exit(1);
        }
    };
    let mut told: Option<Instant> = None;
    let mut tell = |progress: &doma_archives::Progress| {
        if told.is_none_or(|told| told.elapsed() >= LOOK) {
            told = Some(Instant::now());
            say(&Said::Progress(progress.bytes, progress.bytes_done));
        }
    };
    let result = match arguments.next() {
        None => unpack(&file, &into, &mut tell),
        Some(mode) if mode.as_os_str() == "--debian" => {
            crate::debian::unpack(&file, &into, &mut tell)
        }
        Some(_) => Err(Error::Unknown),
    };
    say(&Said::Done(result.map(Box::new)));
    ExitCode::SUCCESS
}

pub(crate) fn run(
    file: &Path,
    into: &Path,
    program: &Path,
    tell: &mut dyn FnMut(Progress),
    is_stopped: &dyn Fn() -> bool,
    debian: bool,
) -> Result<Found, Error> {
    let mut child = Command::new(program)
        .arg(HELPER)
        .args([file, into])
        .args(debian.then_some("--debian"))
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let Some(output) = child.stdout.take() else {
        return Err(Error::Damaged);
    };
    let (say, heard) = channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            let Ok(said) = serde_json::from_str::<Said>(&line) else {
                break;
            };
            if say.send(said).is_err() {
                break;
            }
        }
    });
    let result = loop {
        if is_stopped() {
            break Err(Error::Stopped);
        }
        match heard.recv_timeout(LOOK) {
            Ok(Said::Progress(bytes, bytes_done)) => tell(Progress { bytes, bytes_done }),
            Ok(Said::Done(result)) => break result.map(|found| *found),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break Err(Error::Damaged),
        }
    };
    let _ = child.kill();
    // A process that waits for a drive that doesn't answer ends only when that does. Nobody else has to wait for it.
    std::thread::spawn(move || {
        let _ = child.wait();
        let _ = reader.join();
    });
    result
}
