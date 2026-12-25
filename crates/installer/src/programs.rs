//! Runs other programs. None of them goes through a shell, and all of them end when the job is stopped.

use crate::error::{Error, Kind, Result};
use crate::job::Job;
use crate::places::Places;
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

/// Lines kept for **Show details**.
const LAST_LINES: usize = 40;
const LONGEST_LINE: u64 = 16 * 1024;
const LONGEST_ANSWER: u64 = 64 * 1024 * 1024;

/// The only variables that get through: how to find programs and the network.
const PASSED_ON: &[&str] = &[
    "PATH",
    "TMPDIR",
    "NIX_PATH",
    "NIX_SSL_CERT_FILE",
    "SSL_CERT_FILE",
    "http_proxy",
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "no_proxy",
    "NO_PROXY",
];

/// One run of a program.
pub(crate) struct Call {
    name: &'static str,
    arguments: Vec<OsString>,
    environment: Vec<(&'static str, OsString)>,
}

/// How it ended.
pub(crate) struct Finished {
    pub success: bool,
    /// Everything on its standard output.
    pub answer: Vec<u8>,
    /// The last lines of its messages.
    pub messages: Vec<String>,
}

impl Finished {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.answer).trim().to_owned()
    }
}

impl Call {
    pub fn new(name: &'static str) -> Call {
        Call {
            name,
            arguments: Vec::new(),
            environment: Vec::new(),
        }
    }

    pub fn arg(mut self, argument: impl AsRef<OsStr>) -> Call {
        self.arguments.push(argument.as_ref().to_owned());
        self
    }

    pub fn args<A: AsRef<OsStr>>(mut self, arguments: impl IntoIterator<Item = A>) -> Call {
        self.arguments
            .extend(arguments.into_iter().map(|a| a.as_ref().to_owned()));
        self
    }

    pub fn env(mut self, name: &'static str, value: impl AsRef<OsStr>) -> Call {
        self.environment.push((name, value.as_ref().to_owned()));
        self
    }

    /// Runs it to its end. `doing` completes the sentence "Doma couldn't …".
    pub fn run(self, places: &Places, job: &Job, doing: &str) -> Result<Finished> {
        self.follow(places, job, doing, |_| {})
    }

    /// Like [`run`](Call::run), and passes on each line of its messages.
    pub fn follow(
        self,
        places: &Places,
        job: &Job,
        doing: &str,
        line: impl FnMut(&str),
    ) -> Result<Finished> {
        let name = self.name;
        let finished = self.output(places, job, line)?;
        if finished.success {
            return Ok(finished);
        }
        job.check()?;
        let details = finished.messages.join("\n");
        Err(Error::other(format!("Doma couldn't {doing}: {name} failed.")).with_details(details))
    }

    /// Runs it to its end, whatever that is.
    pub fn output(
        self,
        places: &Places,
        job: &Job,
        mut line: impl FnMut(&str),
    ) -> Result<Finished> {
        job.check()?;
        let program = match &places.programs {
            Some(folder) => folder.join(self.name),
            None => self.name.into(),
        };
        let mut command = Command::new(&program);
        command
            .args(&self.arguments)
            .env_clear()
            .envs(
                PASSED_ON
                    .iter()
                    .filter_map(|name| Some((name, std::env::var_os(name)?))),
            )
            .env("LC_ALL", "C.UTF-8")
            .env("HOME", places.work.join("home"))
            .envs(self.environment)
            .current_dir("/")
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|error| cannot_start(&program, &error))?;
        job.watch(&child);
        let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
        let mut messages = VecDeque::new();
        let answer = std::thread::scope(|scope| {
            let answer = scope.spawn(move || {
                let mut answer = Vec::new();
                if let Some(mut stdout) = stdout {
                    let _ = (&mut stdout).take(LONGEST_ANSWER).read_to_end(&mut answer);
                    // Whatever comes after that is dropped, or the program would wait for it forever.
                    let _ = std::io::copy(&mut stdout, &mut std::io::sink());
                }
                answer
            });
            let mut stderr = stderr.map(BufReader::new);
            while let Some(text) = stderr.as_mut().and_then(next_line) {
                line(&text);
                if messages.len() == LAST_LINES {
                    messages.pop_front();
                }
                messages.push_back(text);
            }
            answer.join().unwrap_or_default()
        });
        let status = job.wait(&mut child).map_err(crate::error::at(&program))?;
        job.check()?;
        Ok(Finished {
            success: status.success(),
            answer,
            messages: messages.into(),
        })
    }
}

fn cannot_start(program: &Path, error: &std::io::Error) -> Error {
    let name = program
        .file_name()
        .unwrap_or(program.as_os_str())
        .to_string_lossy();
    Error::new(
        Kind::Other,
        format!("{name} can't be started: {error}."),
        "Write the image to the drive again, or use a newer one.",
    )
}

/// The next line without its end, or `None` after the last one. Longer lines are cut.
fn next_line(reader: &mut impl BufRead) -> Option<String> {
    let mut line = Vec::new();
    let read = reader
        .take(LONGEST_LINE)
        .read_until(b'\n', &mut line)
        .ok()?;
    if read == 0 {
        return None;
    }
    if !line.ends_with(b"\n") && read as u64 == LONGEST_LINE {
        // Skips the rest of it.
        loop {
            let mut rest = Vec::new();
            match reader.take(LONGEST_LINE).read_until(b'\n', &mut rest) {
                Ok(0) | Err(_) => break,
                Ok(_) if rest.ends_with(b"\n") => break,
                Ok(_) => {}
            }
        }
    }
    Some(plain(&String::from_utf8_lossy(&line)).trim_end().to_owned())
}

/// Text without the control sequences that color it in a terminal.
fn plain(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(char) = chars.next() {
        match char {
            '\u{1b}' => {
                // `ESC [ … letter`
                if chars.next() == Some('[') {
                    let _ = chars.by_ref().find(char::is_ascii_alphabetic);
                }
            }
            '\t' => plain.push(' '),
            char if char.is_control() => {}
            char => plain.push(char),
        }
    }
    plain
}

/// A file with a secret in it, for programs that can only read one from a file. Lies in memory, only root can read it,
/// and it is gone when this is dropped.
pub(crate) struct SecretFile(std::path::PathBuf);

impl SecretFile {
    pub fn new(places: &Places, name: &str, secret: &[u8]) -> Result<SecretFile> {
        use std::os::unix::fs::OpenOptionsExt;
        let path = places.work.join(name);
        let _ = std::fs::remove_file(&path);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(crate::error::at(&path))?;
        let made = SecretFile(path);
        file.write_all(secret).map_err(crate::error::at(&made.0))?;
        Ok(made)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for SecretFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn shell(script: &str) -> Call {
        Call::new("sh").args(["-c", script])
    }

    fn places() -> Places {
        Places {
            programs: Some("/bin".into()),
            ..Places::inside(Path::new("/nonexistent"))
        }
    }

    #[test]
    fn answer_and_messages_stay_apart() {
        let mut seen = Vec::new();
        let finished =
            shell("echo answer; printf '\\033[31mone\\033[0m\\n' >&2; printf two >&2; exit 3")
                .output(&places(), &Job::quiet(), |line| seen.push(line.to_owned()))
                .unwrap();
        assert!(!finished.success);
        assert_eq!(finished.text(), "answer");
        assert_eq!(seen, ["one", "two"]);
    }

    #[test]
    fn endless_output_neither_blocks_nor_fills_the_memory() {
        let script = "i=0; while [ $i -lt 500 ]; do echo $i >&2; i=$((i+1)); done; head -c 100000 /dev/zero | tr '\\0' x >&2";
        let finished = shell(script).run(&places(), &Job::quiet(), "test").unwrap();
        assert_eq!(finished.messages.len(), LAST_LINES);
        assert_eq!(finished.messages.last().unwrap().len() as u64, LONGEST_LINE);
    }

    #[test]
    fn a_failure_brings_the_last_lines_along() {
        let error = shell("echo 'I/O error' >&2; exit 1")
            .run(&places(), &Job::quiet(), "copy the system")
            .err()
            .unwrap();
        assert_eq!(error.message, "Doma couldn't copy the system: sh failed.");
        assert_eq!(error.details, "I/O error");
    }

    #[test]
    fn stopping_ends_the_program_and_what_it_has_started() {
        let job = Job::quiet();
        let (started, wait) = mpsc::channel();
        let other = job.clone();
        let worker = std::thread::spawn(move || {
            shell("echo ready >&2; sleep 300 & wait").output(&places(), &other, |_| {
                let _ = started.send(());
            })
        });
        wait.recv_timeout(Duration::from_secs(20)).unwrap();
        let before = Instant::now();
        job.stop();
        let error = worker.join().unwrap().err().unwrap();
        assert!(error.is_cancelled());
        assert!(before.elapsed() < Duration::from_secs(9));
        // And nothing new starts.
        assert!(
            shell("true")
                .run(&places(), &job, "test")
                .err()
                .unwrap()
                .is_cancelled()
        );
    }

    #[test]
    fn only_the_named_environment_gets_through() {
        let finished = shell("env").run(&places(), &Job::quiet(), "test").unwrap();
        for line in finished.text().lines() {
            let name = line.split('=').next().unwrap();
            assert!(
                PASSED_ON.contains(&name)
                    || ["LC_ALL", "HOME", "PWD", "SHLVL", "_"].contains(&name),
                "{name}"
            );
        }
    }

    #[test]
    fn a_secret_file_is_private_and_goes_away() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let places = Places {
            work: folder.path().into(),
            ..places()
        };
        let secret = SecretFile::new(&places, "passphrase", b"-n \n x").unwrap();
        let path = secret.path().to_owned();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"-n \n x");
        drop(secret);
        assert!(!path.exists());
    }
}
