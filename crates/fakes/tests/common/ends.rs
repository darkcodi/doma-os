//! What a test starts is gone once the test is over, also if it fails or if somebody kills the program with the tests. Nobody
//! could clear up after that. So everything in here ends by itself as soon as that program doesn't hold a pipe open any more.
//!
//! The tests of the activation helper and of the profile service use this, too.

// Each of them uses its own part.
#![allow(dead_code)]

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// A temporary folder, which is gone afterwards with everything in it.
pub struct Temporary(tempfile::TempDir);

impl Temporary {
    pub fn new() -> Temporary {
        Temporary(tempfile::tempdir().unwrap())
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        // Nobody can write to a snapshot, so it couldn't be removed either.
        let mut chmod = Command::new("chmod");
        chmod.args(["-R", "u+rwX"]).arg(self.path());
        let _ = chmod.stderr(Stdio::null()).status();
    }
}

/// A message bus. Doma's services end when theirs is gone.
pub struct Bus {
    shell: Child,
    pub address: String,
}

/// Runs a program until the input ends. The kernel could do that (`PR_SET_PDEATHSIG`), but it forgets about it where SELinux gives
/// the program another domain, as Fedora does with `dbus-daemon`.
const UNTIL_THE_END: &str = r#""$@" & read -r _; kill $!; wait"#;

impl Bus {
    /// `more` can add to its environment.
    pub fn start(config: &Path, more: impl FnOnce(&mut Command)) -> Bus {
        let mut shell = Command::new("sh");
        shell
            .args(["-c", UNTIL_THE_END, "sh", "dbus-daemon", "--config-file"])
            .arg(config)
            .args(["--nofork", "--nopidfile", "--print-address"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        more(&mut shell);
        let mut shell = shell.spawn().unwrap();
        let mut address = String::new();
        let mut said = BufReader::new(shell.stdout.take().unwrap());
        said.read_line(&mut address).unwrap();
        assert!(!address.is_empty(), "these tests need dbus-daemon");
        let address = address.trim().to_owned();
        Bus { shell, address }
    }

    /// Ends it, and returns once it is gone.
    pub fn end(&mut self) {
        // That closes its input first.
        let _ = self.shell.wait();
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        self.end();
    }
}

/// A pipe with a name. A stand-in that reads a line from it waits there, until the test lets it go on. If there is no line but
/// only the end, the test is over.
pub struct Gate {
    path: PathBuf,
    open: File,
}

impl Gate {
    pub fn at(path: PathBuf) -> Gate {
        let mode = rustix::fs::Mode::from_raw_mode(0o600);
        rustix::fs::mkfifoat(rustix::fs::CWD, &path, mode).unwrap();
        // For writing alone, this would wait until somebody reads.
        let both = File::options().read(true).write(true).open(&path).unwrap();
        let open = File::options().write(true).open(&path).unwrap();
        drop(both);
        Gate { path, open }
    }

    /// Waits until somebody is there.
    pub async fn reached(&self) {
        let path = self.path.clone();
        let opens = move || drop(File::options().write(true).open(path).unwrap());
        tokio::task::spawn_blocking(opens).await.unwrap();
    }

    /// Waits until nobody is there any more, because it was ended.
    pub async fn left(&self) {
        let open = self.open.try_clone().unwrap();
        let gone = move || {
            let minute = Timespec {
                tv_sec: 60,
                tv_nsec: 0,
            };
            // Without a reader, that is an error, and those are always told.
            poll(&mut [PollFd::new(&open, PollFlags::empty())], Some(&minute))
        };
        let gone = tokio::task::spawn_blocking(gone).await.unwrap();
        assert_eq!(gone, Ok(1), "somebody still waits there");
    }

    /// Waits until somebody is there, and lets it go on. Whoever comes later doesn't find anything to wait at.
    pub fn lets_go(&self) {
        fs::write(&self.path, "go on\n").unwrap();
        fs::remove_file(&self.path).unwrap();
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        // If a test fails in `reached`, that would still wait.
        let _ = File::options().read(true).write(true).open(&self.path);
    }
}
