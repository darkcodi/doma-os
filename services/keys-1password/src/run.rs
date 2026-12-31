//! One start of `op`: with a pipe, until its end, or at a terminal that nobody sees, where it asks for the password and the code.
//!
//! **Whatever runs ends with the connection to the service,** and after its time. Nothing that it says is written down anywhere.

use crate::program::has_hung_up;
use doma_keys::Secret;
use doma_keys::one_password::Trouble;
use doma_one_password::hidden::Hidden;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};
use serde_json::Value;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// More than any account has.
const LONGEST: usize = 256 << 20;
/// Of its sentences.
const LONGEST_WORDS: usize = 64 * 1024;

/// Kills it if nobody waits for its end any more.
struct Runs(Child);

impl Drop for Runs {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Runs {
    /// Becomes readable with its end. A daemon that it leaves behind can keep the pipes open.
    fn end(&self) -> io::Result<OwnedFd> {
        let pid = i32::try_from(self.0.id()).ok().and_then(Pid::from_raw);
        let pid = pid.ok_or(io::ErrorKind::NotFound)?;
        Ok(pidfd_open(pid, PidfdFlags::empty())?)
    }
}

fn dont_block(file: &impl AsFd) -> io::Result<()> {
    Ok(fcntl_setfl(file, fcntl_getfl(file)? | OFlags::NONBLOCK)?)
}

/// Everything that is there right now. `false` once there is no more to come.
fn reads(from: &mut impl Read, into: &mut Vec<u8>, most: usize) -> bool {
    let mut piece = Zeroizing::new([0; 16 * 1024]);
    loop {
        match from.read(&mut piece[..]) {
            // A terminal says so with an error.
            Ok(0) => return false,
            Ok(got) => {
                // A larger one takes a new place, and the old one would keep what was in it.
                if into.len() + got > into.capacity() {
                    let mut larger = Vec::with_capacity((into.len() + got) * 2);
                    larger.extend_from_slice(into);
                    let mut old = Zeroizing::new(std::mem::replace(into, larger));
                    old.clear();
                }
                into.extend_from_slice(&piece[..got]);
                if into.len() > most {
                    return false;
                }
            }
            Err(why) if why.kind() == io::ErrorKind::WouldBlock => return true,
            Err(why) if why.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
}

fn is_ready(file: &PollFd<'_>) -> bool {
    !file.revents().is_empty()
}

/// Waits for one of these. `Err` if the time is over or the service has hung up.
fn waits(
    files: &mut [PollFd<'_>],
    until: Instant,
    stops: Option<&UnixStream>,
) -> Result<(), Trouble> {
    let left = until.saturating_duration_since(Instant::now());
    let left = Timespec {
        tv_sec: left.as_secs() as i64,
        tv_nsec: i64::from(left.subsec_nanos()),
    };
    match poll(files, Some(&left)) {
        // The server says nothing, and `op` would go on waiting.
        Ok(0) => Err(Trouble::NoNetwork),
        Ok(_) | Err(Errno::INTR) if stops.is_some_and(has_hung_up) => Err(Trouble::Stopped),
        Ok(_) | Err(Errno::INTR) => Ok(()),
        Err(why) => Err(odd(&why.into())),
    }
}

fn odd(why: &io::Error) -> Trouble {
    tracing::error!("The program of 1Password can't be heard: {why}");
    Trouble::Other("The program of 1Password can’t be started.".into())
}

/// Until somebody says something on this connection, or hangs up.
pub(crate) fn waits_for_words(stream: &UnixStream) -> io::Result<()> {
    loop {
        match poll(&mut [PollFd::new(stream, PollFlags::IN)], None) {
            Err(Errno::INTR) => {}
            done => return Ok(done.map(drop)?),
        }
    }
}

/// What came of it.
pub(crate) struct Done {
    /// `None` if it was killed.
    code: Option<i32>,
    said: Zeroizing<Vec<u8>>,
    why: String,
}

/// Runs it until its end.
pub(crate) fn run(
    op: &mut Hidden,
    input: Option<&[u8]>,
    patience: Duration,
    stops: Option<&UnixStream>,
) -> Result<Done, Trouble> {
    // Something else than a pipe is never read, and an empty one is an error.
    let stdin = || {
        if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        }
    };
    op.command()
        .stdin(stdin())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = Runs(op.spawn().map_err(|why| odd(&why))?);
    let until = Instant::now() + patience;
    let end = child.end().map_err(|why| odd(&why))?;
    let (mut to, mut left) = (child.0.stdin.take(), input.unwrap_or_default());
    let (Some(mut out), Some(mut err)) = (child.0.stdout.take(), child.0.stderr.take()) else {
        return Err(Trouble::Stopped);
    };
    let blocks = [dont_block(&out), dont_block(&err)];
    let blocks = blocks.into_iter().chain(to.as_ref().map(dont_block));
    blocks
        .collect::<io::Result<()>>()
        .map_err(|why| odd(&why))?;
    let (mut said, mut words) = (Zeroizing::new(Vec::new()), Zeroizing::new(Vec::new()));
    let (mut has_out, mut has_err) = (true, true);
    let status = loop {
        let mut files = vec![PollFd::new(&end, PollFlags::IN)];
        let mut add = |file| {
            files.push(file);
            files.len() - 1
        };
        let at_out = has_out.then(|| add(PollFd::new(&out, PollFlags::IN)));
        let at_err = has_err.then(|| add(PollFd::new(&err, PollFlags::IN)));
        if let Some(to) = &to {
            add(PollFd::new(to, PollFlags::OUT));
        }
        if let Some(stops) = stops {
            add(PollFd::new(stops, PollFlags::RDHUP));
        }
        waits(&mut files, until, stops)?;
        let ready = |at: Option<usize>| at.is_some_and(|at| is_ready(&files[at]));
        let (is_over, reads_out, reads_err) = (is_ready(&files[0]), ready(at_out), ready(at_err));
        drop(files);
        if reads_out || is_over {
            has_out = reads(&mut out, &mut said, LONGEST) && has_out;
        }
        if reads_err || is_over {
            has_err = reads(&mut err, &mut words, LONGEST_WORDS) && has_err;
        }
        if said.len() > LONGEST {
            return Err(Trouble::Other("1Password said too much at once.".into()));
        }
        if let Some(pipe) = &mut to {
            match pipe.write(left) {
                Ok(wrote) => left = &left[wrote..],
                Err(why) if why.kind() == io::ErrorKind::WouldBlock => {}
                // It doesn't want it. Its number at the end says why.
                Err(_) => left = &[],
            }
            if left.is_empty() {
                to = None;
            }
        }
        if is_over {
            break child.0.wait().map_err(|why| odd(&why))?;
        }
    };
    Ok(Done {
        code: status.code(),
        said,
        why: words_of(&words),
    })
}

/// Its last sentence, without the time and *[ERROR]*.
fn words_of(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let at = text.rfind("[ERROR]").map_or(0, |at| at + "[ERROR]".len());
    let text = text[at..].trim();
    let mut parts = text.splitn(3, ' ');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(day), Some(time), Some(rest)) if day.contains('/') && time.contains(':') => {
            rest.trim().into()
        }
        _ => text.into(),
    }
}

/// `op` says most things with the number 1, and then only the sentence tells what it is.
fn trouble(code: Option<i32>, why: &str) -> Trouble {
    let lower = why.to_lowercase();
    let has = |all: &[&str]| all.iter().any(|words| lower.contains(words));
    if has(&["too many requests", "rate limit", "(429)"]) {
        return Trouble::TooMany;
    }
    if code == Some(7)
        || has(&[
            "not currently signed in",
            "not signed in",
            "session expired",
            "no active session",
            "no accounts configured",
            "enter your full sign-in address",
            "session token",
            "(401)",
        ])
    {
        return Trouble::WrongSignIn;
    }
    if has(&["doesn't support password authentication", "single sign-on"]) {
        return Trouble::OtherSignIn;
    }
    let is_away = has(&[
        "dial tcp",
        "no such host",
        "network is unreachable",
        "connection refused",
        "connection reset",
        "i/o timeout",
        "deadline exceeded",
        "tls handshake",
        "proxyconnect",
        // At a sign-in, without a network.
        "check the address and your network connection",
        "unexpected eof",
    ]);
    match code {
        // Its server is broken, or somebody has ended it. The next try can be fine.
        Some(9) => Trouble::NoNetwork,
        _ if is_away => Trouble::NoNetwork,
        Some(3) => Trouble::Faster,
        Some(6 | 8) => Trouble::NotAllowed,
        Some(1) if has(&["not yet supported", "aren't supported yet"]) => Trouble::NotAllowed,
        None => Trouble::Other("The program of 1Password has stopped in the middle.".into()),
        _ if why.is_empty() => {
            Trouble::Other("The program of 1Password has stopped without a word.".into())
        }
        _ => Trouble::Other(doma_guard::clean(why, 200)),
    }
}

impl Done {
    pub fn trouble(&self) -> Option<Trouble> {
        (self.code != Some(0)).then(|| trouble(self.code, &self.why))
    }

    pub fn is_signed_out(&self) -> bool {
        self.trouble() == Some(Trouble::WrongSignIn)
    }

    /// *unable to process line 3*: the ones before were fine.
    pub fn is_about_a_line(&self) -> bool {
        self.why.contains("unable to process line")
    }

    /// **Only this sentence says that something isn't there,** and never an error of the network.
    pub fn is_no_item(&self) -> bool {
        let is_it = self.why.contains("isn't an item");
        self.code == Some(1) && is_it && matches!(self.trouble(), Some(Trouble::Other(_)))
    }

    pub fn json(&self) -> Result<Value, Trouble> {
        if let Some(why) = self.trouble() {
            return Err(why);
        }
        let odd = "The program of 1Password said something that Doma doesn’t understand.";
        serde_json::from_slice(&self.said).map_err(|_| Trouble::Other(odd.into()))
    }

    /// One after the other, as far as they came.
    pub fn all_json(&self) -> Vec<Value> {
        let all = serde_json::Deserializer::from_slice(&self.said);
        all.into_iter::<Value>().map_while(Result::ok).collect()
    }
}

// ---- At a terminal ----

/// What comes of a sign-in.
pub(crate) enum Ends {
    WantsCode,
    /// It is in, and this opens the session.
    Word(Secret),
}

/// A sign-in in the middle. **It asks where a person would type,** because only there it asks for everything. Nobody sees that terminal.
pub(crate) struct Terminal {
    child: Runs,
    end: OwnedFd,
    /// Our side of the terminal: its questions come out, and the answers go in.
    screen: File,
    out: std::process::ChildStdout,
    seen: Zeroizing<Vec<u8>>,
    said: Zeroizing<Vec<u8>>,
    /// Up to here, its questions have an answer.
    answered: usize,
    password: Option<Secret>,
    has_code: bool,
    patience: Duration,
}

impl Terminal {
    pub fn start(op: &mut Hidden, password: Secret, patience: Duration) -> io::Result<Terminal> {
        let screen = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
        grantpt(&screen)?;
        unlockpt(&screen)?;
        let name = ptsname(&screen, Vec::new())?;
        let name = std::ffi::OsStr::from_bytes(name.to_bytes());
        // Not as the terminal of this program: systemd starts it without one, and the end of that terminal would end it, too.
        let other = File::options()
            .read(true)
            .write(true)
            .custom_flags(OFlags::NOCTTY.bits() as i32)
            .open(name)?;
        // What goes in must not come out again.
        let mut modes = tcgetattr(&other)?;
        modes.local_modes.remove(LocalModes::ECHO);
        tcsetattr(&other, OptionalActions::Now, &modes)?;
        op.command()
            .stdin(other.try_clone()?)
            .stdout(Stdio::piped())
            .stderr(other);
        // SAFETY: two calls to the kernel between fork and exec, which take no memory and no lock.
        unsafe {
            op.command().pre_exec(|| {
                // It may look for its terminal by the name /dev/tty.
                rustix::process::setsid()?;
                rustix::process::ioctl_tiocsctty(rustix::stdio::stdin())?;
                Ok(())
            });
        }
        let mut child = Runs(op.spawn()?);
        // Our own copies of its end have to go, or nobody notices that it has gone.
        op.command().stdin(Stdio::null()).stderr(Stdio::null());
        let out = child.0.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let screen = File::from(screen);
        dont_block(&screen)?;
        dont_block(&out)?;
        Ok(Terminal {
            end: child.end()?,
            child,
            screen,
            out,
            seen: Zeroizing::default(),
            said: Zeroizing::default(),
            answered: 0,
            password: Some(password),
            has_code: false,
            patience,
        })
    }

    /// Its next question, if there is one that nobody has answered.
    fn asks(&self) -> Option<Asks> {
        let new = String::from_utf8_lossy(&self.seen[self.answered..]).to_lowercase();
        // A question ends where somebody types.
        let line = new.trim_end_matches(' ').rsplit('\n').next()?.to_owned();
        if !line.ends_with(':') {
            return None;
        }
        if line.contains("authentication code") || line.contains("one-time") {
            return Some(Asks::Code);
        }
        line.contains("password").then_some(Asks::Password)
    }

    fn types(&mut self, text: &Secret) -> Result<(), Trouble> {
        self.answered = self.seen.len();
        let mut line = Zeroizing::new(Vec::with_capacity(text.reveal().len() + 1));
        line.extend_from_slice(text.reveal().as_bytes());
        // More than one line would be the answer to the next question, too.
        if line.contains(&b'\n') {
            return Err(Trouble::WrongSignIn);
        }
        line.push(b'\n');
        self.screen.write_all(&line).map_err(|why| odd(&why))
    }

    /// Answers until it is over or wants the code.
    pub fn goes_on(
        &mut self,
        code: Option<Secret>,
        stops: Option<&UnixStream>,
    ) -> Result<Ends, Trouble> {
        let until = Instant::now() + self.patience;
        if let Some(code) = code {
            self.has_code = true;
            self.types(&code)?;
        }
        loop {
            match self.asks() {
                // The same question again means that the answer was wrong.
                Some(Asks::Password) => match self.password.take() {
                    Some(password) => self.types(&password)?,
                    None => return Err(Trouble::WrongSignIn),
                },
                Some(Asks::Code) if self.has_code => return Err(Trouble::WrongCode),
                Some(Asks::Code) => return Ok(Ends::WantsCode),
                None => {}
            }
            let mut files = vec![
                PollFd::new(&self.end, PollFlags::IN),
                PollFd::new(&self.screen, PollFlags::IN),
            ];
            files.extend(stops.map(|stops| PollFd::new(stops, PollFlags::RDHUP)));
            waits(&mut files, until, stops)?;
            let is_over = is_ready(&files[0]);
            drop(files);
            reads(&mut self.screen, &mut self.seen, LONGEST_WORDS);
            if self.seen.len() > LONGEST_WORDS {
                return Err(Trouble::WrongSignIn);
            }
            if is_over {
                break;
            }
        }
        reads(&mut self.out, &mut self.said, LONGEST_WORDS);
        let status = self.child.0.wait().map_err(|why| odd(&why))?;
        if !status.success() {
            let why = words_of(&self.seen);
            return Err(match trouble(status.code(), &why) {
                Trouble::WrongSignIn if self.has_code => Trouble::WrongCode,
                why => why,
            });
        }
        let word = std::str::from_utf8(&self.said).unwrap_or_default().trim();
        match word.is_empty() || word.contains(['\n', ' ']) {
            true => Err(Trouble::Other(
                "1Password’s program has signed in and didn’t say so.".into(),
            )),
            false => Ok(Ends::Word(Secret::new(word))),
        }
    }
}

enum Asks {
    Password,
    Code,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Hidden {
        let mut op = Hidden::new("/bin/sh");
        op.args(["-c", script]);
        op
    }

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn it_reads_and_writes_more_than_a_pipe_holds_and_waits_for_no_daemon() {
        let input = "x".repeat(300_000);
        let mut op =
            sh("sleep 60 & cat; echo '[ERROR] 2026/12/30 23:25:17 no such thing' >&2; exit 1");
        let begun = Instant::now();
        let done = run(&mut op, Some(input.as_bytes()), LONG, None).unwrap();
        assert!(begun.elapsed() < LONG);
        assert_eq!(done.said.len(), input.len());
        assert_eq!(done.trouble(), Some(Trouble::Other("no such thing".into())));
    }

    #[test]
    fn nobody_waits_longer_than_somebody_is_there() {
        let quiet = run(
            &mut sh("exec sleep 60"),
            None,
            Duration::from_millis(50),
            None,
        );
        assert_eq!(quiet.err(), Some(Trouble::NoNetwork));
        let (own, other) = UnixStream::pair().unwrap();
        std::thread::scope(|scope| {
            let runs = scope.spawn(|| run(&mut sh("exec sleep 60"), None, LONG, Some(&own)).err());
            drop(other);
            assert_eq!(runs.join().unwrap(), Some(Trouble::Stopped));
        });
        let killed = run(&mut sh("kill -9 $$"), None, LONG, None).unwrap();
        assert!(matches!(killed.trouble(), Some(Trouble::Other(_))));
    }

    #[test]
    fn its_sentences_say_what_to_do() {
        for (code, why, expected) in [
            (
                1,
                "Get \"/api\": dial tcp: lookup my.1password.com: no such host",
                Trouble::NoNetwork,
            ),
            (
                1,
                "Couldn't connect to the sign-in address you provided. Check the address and your network connection, then try again.",
                Trouble::NoNetwork,
            ),
            (
                1,
                "You are not currently signed in. Please run `op signin --help`",
                Trouble::WrongSignIn,
            ),
            (7, "", Trouble::WrongSignIn),
            (
                1,
                "(429) Too Many Requests: You've reached the limit",
                Trouble::TooMany,
            ),
            (
                3,
                "(409) Conflict: Internal server conflict.",
                Trouble::Faster,
            ),
            (
                6,
                "(403) Forbidden: You aren't authorized",
                Trouble::NotAllowed,
            ),
            (8, "validateVaultItem failed", Trouble::NotAllowed),
            (9, "(500) Internal Server Error", Trouble::NoNetwork),
            (
                1,
                "SSH Key item editing in the CLI is not yet supported.",
                Trouble::NotAllowed,
            ),
            (
                1,
                "strange\u{202e} words",
                Trouble::Other(doma_guard::clean("strange\u{202e} words", 200)),
            ),
        ] {
            assert_eq!(trouble(Some(code), why), expected, "{why}");
        }
    }
}
