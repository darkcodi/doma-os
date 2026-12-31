//! How a hook that runs as root asks whether a program may have root: over a socket, line by line, without a message bus. `sudo` loads
//! this into its own process, so it uses little, waits for nothing without a limit, and never panics.
//!
//! The service knows the asking process from the kernel. It answers with [`Step::Heard`] at once, and with [`Step::Over`] once it is
//! decided.

use crate::{Answer, Verdict};
use doma_who::Chain;
use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::net::sockopt::{Timeout, set_socket_timeout};
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with};
use rustix::time::Timespec;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

/// Only root gets to it.
pub const SOCKET: &str = "/run/doma-guard/root.sock";

/// Longer than any command that Linux starts.
pub const LONGEST: u64 = 8 << 20;

/// The service answers at once, or it is stuck.
pub const AT_ONCE: Duration = Duration::from_secs(5);
/// Longer than any question is open.
pub const AT_LAST: Duration = Duration::from_secs(10 * 60);

/// What wants to run as root.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Request {
    /// The file that starts.
    pub file: String,
    /// Its words, beginning with its own name.
    pub words: Vec<String>,
    /// Where it starts.
    pub folder: String,
    /// As whom. Empty for root.
    pub user: String,
    /// `sudoedit`: the words are the files, and no command starts.
    pub is_edit: bool,
    /// What the caller has set beside what every command gets: `LD_PRELOAD=/tmp/x.so`.
    pub environment: Vec<String>,
    /// The hook has seen a click in a part of Doma, see [`free`]. Then this is only for the log.
    pub free: Option<Answer>,
}

/// What the service says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "step")]
pub enum Step {
    /// `asks`: the owner has to click, which can take some minutes. `changed`: this looks typed, and why that isn't enough.
    Heard {
        asks: bool,
        #[serde(default)]
        changed: String,
    },
    Over(Verdict),
}

#[derive(Debug)]
pub enum Trouble {
    /// The service isn't there or doesn't answer.
    Silent(String),
    /// Somebody has pressed Ctrl+C.
    Stopped,
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::Silent(why) => write!(f, "{why}"),
            Trouble::Stopped => write!(f, "it was stopped"),
        }
    }
}

fn silent(why: impl fmt::Display) -> Trouble {
    Trouble::Silent(why.to_string())
}

/// Whether the first process of the chain, such as `sudo`, may go on without a question, and why. **If it is typed, only the guard knows
/// whether that is enough:** it also looks at what the shell has read.
pub fn free(chain: &Chain) -> Option<Answer> {
    if chain.typed() {
        return Some(Answer::Typed);
    }
    // A part of Doma has started it by itself. It has the owner's click, or has asked.
    chain.part_of_doma_at(1).map(|_| Answer::Click)
}

/// Asks and waits. `waiting` is called if the owner has to click first, with the reason if this looks typed.
pub fn ask(
    socket: &Path,
    request: &Request,
    at_once: Duration,
    waiting: impl FnOnce(&str),
) -> Result<Verdict, Trouble> {
    let mut line = serde_json::to_vec(request).map_err(silent)?;
    line.push(b'\n');
    let mut stream = open(socket, at_once)?;
    stream.write_all(&line).map_err(silent)?;
    let mut lines = Lines {
        stream,
        read: Vec::new(),
    };
    let mut waiting = Some(waiting);
    let mut end = Instant::now() + at_once;
    loop {
        match lines.next(end)? {
            Step::Over(verdict) => return Ok(verdict),
            Step::Heard { asks, changed } => {
                end = Instant::now() + if asks { AT_LAST } else { at_once };
                if let Some(waiting) = waiting.take().filter(|_| asks) {
                    waiting(&changed);
                }
            }
        }
    }
}

/// With a limit for all that follows, too. Without one, a service that is stuck would hold up everybody.
fn open(socket: &Path, at_once: Duration) -> Result<UnixStream, Trouble> {
    let place = SocketAddrUnix::new(socket).map_err(silent)?;
    let fd = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC,
        None,
    );
    let fd = fd.map_err(silent)?;
    set_socket_timeout(&fd, Timeout::Send, Some(at_once)).map_err(silent)?;
    connect(&fd, &place).map_err(silent)?;
    Ok(fd.into())
}

struct Lines {
    stream: UnixStream,
    read: Vec<u8>,
}

impl Lines {
    fn next(&mut self, end: Instant) -> Result<Step, Trouble> {
        loop {
            if let Some(at) = self.read.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.read.drain(..=at).collect();
                return serde_json::from_slice(&line).map_err(silent);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() || self.read.len() > 1 << 16 {
                return Err(silent("it doesn't answer"));
            }
            let left = Timespec {
                tv_sec: left.as_secs() as _,
                tv_nsec: left.subsec_nanos() as _,
            };
            // Unlike reading, this always ends when a signal comes, also with the handlers that sudo has.
            match poll(&mut [PollFd::new(&self.stream, PollFlags::IN)], Some(&left)) {
                Ok(0) => continue,
                Ok(_) => {}
                Err(Errno::INTR) => return Err(Trouble::Stopped),
                Err(error) => return Err(silent(error)),
            }
            let mut some = [0; 4096];
            match self.stream.read(&mut some) {
                Ok(0) => return Err(silent("it has ended")),
                Ok(count) => self.read.extend_from_slice(&some[..count]),
                Err(error) => return Err(silent(error)),
            }
        }
    }
}

/// What a caller has set for the command, without what every command gets. With some of these, `ls` does something else than `ls`.
pub fn unusual(environment: impl IntoIterator<Item = String>) -> Vec<String> {
    const USUAL: [&str; 36] = [
        "COLORFGBG",
        "COLORS",
        "COLORTERM",
        "COLUMNS",
        "DISPLAY",
        "EDITOR",
        "HISTSIZE",
        "HOME",
        "HOSTNAME",
        "INPUTRC",
        "KRB5CCNAME",
        "XDG_CURRENT_DESKTOP",
        "KDEDIR",
        "LANG",
        "LANGUAGE",
        "LINES",
        "LINGUAS",
        "LOGNAME",
        "LS_COLORS",
        "MAIL",
        "PATH",
        "PS1",
        "PS2",
        "PWD",
        "QTDIR",
        "SHELL",
        "SSH_AUTH_SOCK",
        "TERM",
        "TERMINFO",
        "TERMINFO_DIRS",
        "TZ",
        "USER",
        "USERNAME",
        "XAUTHORITY",
        "XAUTHORIZATION",
        "_",
    ];
    environment
        .into_iter()
        .filter(|line| {
            let name = line.split('=').next().unwrap_or_default();
            !(USUAL.contains(&name) || name.starts_with("SUDO_") || name.starts_with("LC_"))
        })
        .take(50)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;

    const SOON: Duration = Duration::from_millis(200);

    /// A service that says these lines, and then goes on listening until the caller has gone.
    fn service(says: &'static [&'static str], stays: bool) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("root.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            lines.read_line(&mut line).unwrap();
            let request: Request = serde_json::from_str(&line).unwrap();
            assert_eq!(request.words, ["systemctl"]);
            for line in says {
                writeln!(stream, "{line}").unwrap();
            }
            if stays {
                let _ = lines.read_line(&mut line);
            }
        });
        (folder, socket)
    }

    fn request() -> Request {
        Request {
            words: vec!["systemctl".into()],
            ..Request::default()
        }
    }

    #[test]
    fn it_says_that_the_owner_is_asked_and_waits() {
        let says = &[
            r#"{"step":"heard","asks":true}"#,
            r#"{"step":"over","answer":"once"}"#,
        ];
        let (_folder, socket) = service(says, true);
        let mut told = false;
        let verdict = ask(&socket, &request(), SOON, |_| told = true).unwrap();
        assert!(told && verdict.answer == Answer::Once);
    }

    #[test]
    fn nobody_waits_for_a_service_that_is_missing_or_stuck() {
        let nowhere = Path::new("/nowhere/at/all");
        let missing = ask(nowhere, &request(), SOON, |_| {}).unwrap_err();
        assert!(matches!(missing, Trouble::Silent(_)));
        for (says, stays) in [(&[][..], true), (&[], false), (&["nonsense"], true)] {
            let (_folder, socket) = service(says, stays);
            let trouble = ask(&socket, &request(), SOON, |_| {}).unwrap_err();
            assert!(matches!(trouble, Trouble::Silent(_)), "{says:?}");
        }
        // Nobody takes the call, and the line of those who wait is full.
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("root.sock");
        let _listener = UnixListener::bind(&socket).unwrap();
        let mut waiting = Vec::new();
        loop {
            match open(&socket, SOON) {
                Ok(stream) => waiting.push(stream),
                Err(trouble) => break assert!(matches!(trouble, Trouble::Silent(_))),
            }
            assert!(waiting.len() < 100_000);
        }
    }

    #[test]
    fn what_changes_a_command_is_seen() {
        let lines = [
            "HOME=/root",
            "LC_ALL=C",
            "SUDO_USER=sam",
            "LD_PRELOAD=/tmp/x.so",
            "PATH=/bin",
            "BASH_ENV=/tmp/y",
        ];
        let odd = unusual(lines.map(String::from));
        assert_eq!(odd, ["LD_PRELOAD=/tmp/x.so", "BASH_ENV=/tmp/y"]);
    }
}
