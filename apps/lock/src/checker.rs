//! Runs `doma-check-password` and passes on what it says.
//!
//! PAM loads modules that others wrote into the process that calls it, and they may wait, crash or end the process. The lock
//! screen therefore never calls it. A small program of its own does, once for each attempt, and speaks the lines of [`talk`]
//! over a pipe.
//!
//! **Anything but a clear yes is a no.** A yes takes two things: the line, and an end of the program with 0. A crash after the
//! line, a program that only ends with 0 or one that says something unknown all leave the session covered.
//!
//! [`talk`]: crate::talk

use crate::secret::Secret;
use crate::talk::{Answer, LONGEST_LINE, Say};
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::process::{ChildStdin, Command, Stdio};
use zeroize::Zeroize;

/// The name of the program, beside the lock screen's own.
pub const PROGRAM: &str = "doma-check-password";

/// The argument with which a development build of the lock screen is its own checker, see [`Program::here`].
pub const FAKE: &str = "fake-checker";

const GONE: &str = "The program that checks your password stopped. Try again.";

/// One attempt. Dropping it ends the program.
#[derive(Debug)]
pub struct Check {
    /// Not its number, which could belong to another program by the time it is needed.
    process: OwnedFd,
    stdin: Option<ChildStdin>,
}

impl Check {
    /// Starts `program`. Everything it says goes to `tell`, on a thread of its own. The last thing is always
    /// [`Say::Granted`], [`Say::Denied`] or [`Say::Failed`], unless the attempt is dropped before.
    pub fn begin(program: &Program, tell: impl Fn(Say) + Send + 'static) -> Result<Check, String> {
        let mut child = Command::new(&program.path)
            .args(&program.arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{} can't be started: {e}.", program.path.display()))?;
        let process = Pid::from_raw(child.id().cast_signed())
            .ok_or(rustix::io::Errno::SRCH)
            .and_then(|pid| pidfd_open(pid, PidfdFlags::empty()));
        let (Ok(process), Some(stdout)) = (process, child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(GONE.into());
        };
        let check = Check {
            process,
            stdin: child.stdin.take(),
        };
        std::thread::Builder::new()
            .name("check".into())
            .spawn(move || {
                let last = listen(stdout, &tell);
                // Its pipe is closed, so it has ended or is about to. If it hangs instead, dropping the attempt kills it.
                let ended = child.wait().is_ok_and(|status| status.success());
                tell(match last {
                    Some(Say::Granted) if !ended => Say::Failed { text: GONE.into() },
                    Some(last) => last,
                    None => Say::Failed { text: GONE.into() },
                });
            })
            .map_err(|e| format!("Your password can't be checked right now: {e}."))?;
        Ok(check)
    }

    /// Hands over the answer to the last [`Say::Ask`]. If nobody is there to take it, the thread says so.
    pub fn answer(&mut self, secret: &Secret) {
        let Some(stdin) = &mut self.stdin else {
            return;
        };
        let answer = Answer {
            answer: secret.expose().to_owned(),
        };
        // Text always turns into JSON.
        if let Ok(mut line) = serde_json::to_vec(&answer) {
            line.push(b'\n');
            let _ = stdin.write_all(&line);
            line.zeroize();
        }
    }
}

impl Drop for Check {
    fn drop(&mut self) {
        // It reads an end of its input as "never mind". A module that hangs doesn't read, so it is killed too.
        self.stdin = None;
        let _ = pidfd_send_signal(&self.process, Signal::KILL);
    }
}

/// What checks a password: a program and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub path: PathBuf,
    pub arguments: Vec<String>,
}

impl Program {
    pub fn new(path: PathBuf) -> Program {
        Program {
            path,
            arguments: Vec::new(),
        }
    }

    /// `doma-check-password`, beside this program in `bin/` of its build. In the store, each is in a folder of its own.
    ///
    /// On a virtual screen it is another one: the passwords of the computer that the screen runs on are nobody's business
    /// there, and some systems lock an account after a few wrong ones. `DOMA_CHECKER` names it, or else a development build
    /// brings one along that knows the password `amber`. The programs of a real system don't have that one in them.
    pub fn here() -> Result<Program, String> {
        let own =
            doma_beside::program().map_err(|e| format!("Doma can't find its own folder: {e}."))?;
        if std::env::var_os("DOMA_SCREEN").is_none() {
            return Ok(Program::new(own.with_file_name(PROGRAM)));
        }
        match std::env::var_os("DOMA_CHECKER") {
            Some(named) => Ok(Program::new(named.into())),
            None if cfg!(debug_assertions) => Ok(Program {
                path: own,
                arguments: vec![FAKE.into()],
            }),
            None => {
                Err("A virtual screen needs DOMA_CHECKER, a program that checks passwords.".into())
            }
        }
    }
}

/// Passes on what the program says, up to its verdict. Returns the verdict.
fn listen(stdout: impl Read, tell: &impl Fn(Say)) -> Option<Say> {
    let mut lines = BufReader::new(stdout);
    let mut verdict = None;
    loop {
        let mut line = Vec::new();
        let read = lines
            .by_ref()
            .take(LONGEST_LINE as u64)
            .read_until(b'\n', &mut line)
            .ok()?;
        if read == 0 {
            return verdict;
        }
        match serde_json::from_slice::<Say>(&line) {
            // A program that goes on after a verdict isn't to be trusted with one.
            _ if verdict.is_some() => return None,
            Ok(say @ (Say::Granted | Say::Denied | Say::Failed { .. })) => verdict = Some(say),
            Ok(say) => tell(say),
            Err(e) => {
                tracing::warn!("{PROGRAM} said something unknown: {e}");
                return None;
            }
        }
    }
}
