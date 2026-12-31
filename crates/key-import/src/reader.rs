//! A program of its own for each file, `doma-key-reader`. It gives up everything but memory and what is open before it looks at the first
//! byte, and then it ends. So a file that takes it over finds nothing else to take, and what was in the file is nowhere in memory any more.
//!
//! ```text
//! the window                                       doma-key-reader
//! ──────────                                       ───────────────
//! opens the file      ── the question, the file ─▶ gives up everything
//! waits a minute      ◀─ the entries, or why not ─ reads, and ends
//! ```

use crate::{Import, Question, Trouble, read_here};
use doma_keys::door;
use doma_limits::Call;
use rustix::process::{DumpableBehavior, Resource};
use std::fs::File;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

const NAME: &str = "doma-key-reader";

/// An export with thousands of entries takes about a second.
const PATIENCE: Duration = Duration::from_secs(60);
/// The text of an export several times over, as its parts.
const MEMORY: u64 = 2 << 30;

/// The program, and the words that it starts with. Only tests say something here.
static READER: OnceLock<(PathBuf, Vec<String>)> = OnceLock::new();

/// Has a file read. It takes as long as it takes, so it belongs into `Cx::work`.
pub fn read(file: &File, question: &Question) -> Result<Import, Trouble> {
    let missing = |_| Trouble::Other("A part of Doma is missing, so no file can be read.".into());
    let mut command = match READER.get() {
        Some((program, words)) => {
            let mut command = Command::new(program);
            command.args(words);
            command
        }
        None => Command::new(
            doma_beside::program()
                .map_err(missing)?
                .with_file_name(NAME),
        ),
    };
    let (own, its) = UnixStream::pair().map_err(missing)?;
    command
        .env_clear()
        .stdin(OwnedFd::from(its))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut reader = command.spawn().map_err(missing)?;
    // Its end of the socket is only there now, so ours hears it when it ends.
    drop(command);
    let answer = || -> std::io::Result<Result<Import, Trouble>> {
        own.set_read_timeout(Some(PATIENCE))?;
        door::send(&own, question, &[file.as_fd()])?;
        let answer = door::receive(&own, door::LONGEST)?;
        answer
            .map(|(answer, _)| answer)
            .ok_or_else(|| std::io::ErrorKind::UnexpectedEof.into())
    };
    let answer = answer();
    let _ = reader.kill();
    let _ = reader.wait();
    answer.unwrap_or_else(|_| {
        Err(Trouble::Other(
            "This file is damaged, or far too large.".into(),
        ))
    })
}

/// The whole program.
pub fn run() -> ExitCode {
    let done = || -> std::io::Result<()> {
        doma_limits::inherit_nothing()?;
        // Another program of the owner could look into it otherwise.
        rustix::process::set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
        let window = UnixStream::from(std::io::stdin().as_fd().try_clone_to_owned()?);
        let asked = door::receive::<Question>(&window, door::LONGEST)?;
        let Some((question, mut files)) = asked else {
            return Ok(());
        };
        let Some(file) = files.pop() else {
            return Ok(());
        };
        doma_limits::at_most(&[
            (Resource::As, MEMORY),
            (Resource::Cpu, PATIENCE.as_secs()),
            (Resource::Core, 0),
        ])?;
        // The answer goes out with it. Never to an address, which would be the fifth of what it gets.
        doma_limits::only(&[Call::Without(libc::SYS_sendto, 4)])?;
        door::send(&window, &read_here(File::from(file), &question), &[])
    };
    match done() {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

/// For the tests of windows. They have no such program beside them, so a test program is its own reader.
#[doc(hidden)]
pub mod testing {
    use super::*;

    const MARK: &str = "--read-a-file-with-keys";

    /// Has this test program read the files of its tests. `name` is that of a test in it that does nothing but call [`reader`], with its
    /// modules.
    pub fn read_here(name: &str) {
        let own = std::env::current_exe().expect("a test program has a path");
        let words = [
            "--exact",
            name,
            "--nocapture",
            "--test-threads=1",
            "--",
            MARK,
        ];
        let _ = READER.set((own, words.map(String::from).to_vec()));
    }

    /// Reads a file, if that is what this program was started for. In a test run it does nothing.
    pub fn reader() {
        if std::env::args().any(|word| word == MARK) {
            let done = run();
            std::process::exit(i32::from(done != ExitCode::SUCCESS));
        }
    }

    /// Names the program itself, for the tests of the package that has it.
    pub fn read_with(program: PathBuf) {
        let _ = READER.set((program, Vec::new()));
    }
}
