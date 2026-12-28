//! A new password for whoever sits here, in five steps, so that one that works is always there.
//!
//! 1. The old one is checked, in the same way as on the lock screen. If it is wrong, nothing has changed.
//! 2. The new one was typed twice. That is up to the window.
//! 3. `passwd` swaps the two. It goes through PAM, which writes the new list of accounts beside the old one and then puts it in
//!    its place, so at every moment one of the two counts. The passwords that apps have saved follow in the same step.
//! 4. The new one is checked like the old one before. If it doesn't sign its owner in, the old one is put back.
//! 5. The service `doma-keep-password` (`nix/modules/session.nix`) stores it for the next start. That is over only when the disk
//!    has it. If the power fails before, the old one counts after the restart.
//!
//! **What another program says is never believed alone.** After every step that could have changed something, [`change`] asks PAM
//! which of the two counts now, and [`Outcome`] says that.
//!
//! The passwords go through pipes to `doma-check-password` and to `passwd`, and nowhere else.

use crate::card::{PATIENCE, readable};
use crate::checker::{Check, PROGRAM, Program};
use crate::saved::Saved;
use crate::secret::Secret;
use crate::talk::Say;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// The arguments with which a development build of the lock screen stands in for `passwd` and for the service that stores a
/// password, on virtual screens.
pub const FAKE_SWAP: &str = "fake-passwd";
pub const FAKE_STORE: &str = "fake-keep-password";

/// The service that stores a password for the next start.
const SERVICE: &str = "doma-keep-password.service";

/// How long the passwords that apps have saved may take to follow. Most of the time, they have before anybody looks.
const FOLLOWING: Duration = Duration::from_secs(5);

/// Where the change is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Checking,
    Swapping,
    Trying,
    PuttingBack,
    Storing,
}

/// How it ended. Each of them says which password counts now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The new one, and also after a restart. `behind`: the passwords that apps have saved may still open only with the old one.
    Done { behind: bool },
    /// The old one. What was typed as the old one is another.
    WrongOld,
    /// The old one, because it couldn't be checked, and why.
    Unchecked(String),
    /// The old one. The system didn't take the new one, and says why.
    Refused(String),
    /// The old one again. The new one didn't sign its owner in. `stored`: the old one also counts after a restart. Otherwise
    /// nobody knows.
    PutBack { stored: bool },
    /// The new one until the next restart, and why it isn't stored.
    NotStored(String),
    /// Nobody knows. Neither of them could be checked.
    Unclear,
}

/// Whether a password signs its owner in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Yes,
    No,
    /// It couldn't be found out, and why.
    Unknown(String),
}

/// What the computer does for it. Tests let each of them fail.
pub trait Ways {
    fn check(&mut self, password: &Secret) -> Verdict;
    /// Puts `new` in the place of `old`.
    fn swap(&mut self, old: &Secret, new: &Secret) -> Result<(), String>;
    /// Returns once the disk has the password that counts now.
    fn store(&mut self) -> Result<(), String>;
    /// Whether the passwords that apps have saved open with the new one now. `passwd` doesn't say if they don't.
    fn followed(&mut self) -> bool;
}

/// See the [module](self). It waits for other programs, so it needs a thread of its own.
pub fn change(
    ways: &mut (impl Ways + ?Sized),
    old: &Secret,
    new: &Secret,
    tell: &impl Fn(Step),
) -> Outcome {
    tell(Step::Checking);
    match ways.check(old) {
        Verdict::Yes => {}
        Verdict::No => return Outcome::WrongOld,
        Verdict::Unknown(why) => return Outcome::Unchecked(why),
    }

    tell(Step::Swapping);
    let swapped = ways.swap(old, new);
    if let Err(why) = &swapped {
        tracing::warn!("passwd: {why}");
    }

    tell(Step::Trying);
    if ways.check(new) != Verdict::Yes {
        // It is the usual case after a no: nothing has changed.
        if let Err(why) = swapped
            && ways.check(old) == Verdict::Yes
        {
            return Outcome::Refused(why);
        }
        tell(Step::PuttingBack);
        if let Err(why) = ways.swap(new, old) {
            tracing::warn!("passwd, on the way back: {why}");
        }
        return match ways.check(old) {
            // The new one may have been stored in the meantime.
            Verdict::Yes => Outcome::PutBack {
                stored: ways.store().is_ok(),
            },
            _ if ways.check(new) == Verdict::Yes => finish(ways, true, tell),
            _ => Outcome::Unclear,
        };
    }
    finish(ways, swapped.is_err(), tell)
}

/// The new one counts, and now the next start has to know it.
fn finish(ways: &mut (impl Ways + ?Sized), complained: bool, tell: &impl Fn(Step)) -> Outcome {
    tell(Step::Storing);
    match ways.store() {
        Ok(()) => Outcome::Done {
            behind: complained || !ways.followed(),
        },
        Err(why) => {
            tracing::warn!("The new password isn't stored for the next start: {why}");
            Outcome::NotStored(why)
        }
    }
}

/// The programs of this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Programs {
    /// See [`crate::checker`].
    pub check: Program,
    /// `passwd`
    pub swap: Program,
    /// Ends with 0 once the disk has the password.
    pub store: Program,
    /// What apps have saved, see [`crate::saved`].
    pub saved: Saved,
    pub patience: Duration,
}

impl Programs {
    /// Those of this computer. `beside` is a program in the same build: this one.
    ///
    /// On a virtual screen, a development build has others, which know the password `amber` until it is changed. The passwords of
    /// the computer that the screen runs on are nobody's business there.
    pub fn here(beside: &Path) -> Result<Programs, String> {
        let patience = PATIENCE;
        if std::env::var_os("DOMA_SCREEN").is_some() {
            if !cfg!(debug_assertions) {
                return Err("A virtual screen has no passwords to change.".into());
            }
            let lock = beside.with_file_name("doma-lock");
            let fake = |argument: &str| Program {
                path: lock.clone(),
                arguments: vec![argument.into()],
            };
            return Ok(Programs {
                check: fake(crate::checker::FAKE),
                swap: fake(FAKE_SWAP),
                store: fake(FAKE_STORE),
                saved: Saved::default(),
                patience,
            });
        }
        // NixOS has the one that may write the list of accounts at the first place.
        let first = |places: &[&str]| {
            let there = places.iter().map(PathBuf::from).find(|path| path.exists());
            there.unwrap_or_else(|| places[0].into())
        };
        let systemctl = first(&["/run/current-system/sw/bin/systemctl", "/usr/bin/systemctl"]);
        Ok(Programs {
            check: Program::new(beside.with_file_name(PROGRAM)),
            swap: Program::new(first(&["/run/wrappers/bin/passwd", "/usr/bin/passwd"])),
            store: Program {
                path: systemctl,
                // Again and not just started: a run that began before the change doesn't know the new one.
                arguments: ["--no-ask-password", "restart", SERVICE]
                    .map(String::from)
                    .into(),
            },
            saved: Saved::here(),
            patience,
        })
    }
}

impl Ways for Programs {
    fn check(&mut self, password: &Secret) -> Verdict {
        let (tell, heard) = channel();
        let begun = Check::begin(&self.check, move |say| drop(tell.send(say)));
        let mut check = match begun {
            Ok(check) => check,
            Err(why) => return Verdict::Unknown(why),
        };
        let until = Instant::now() + self.patience;
        let mut answered = false;
        loop {
            match heard.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(Say::Ask { hidden: true, .. }) if !answered => {
                    answered = true;
                    check.answer(password);
                }
                // Such as a code from a phone, which this window has no field for.
                Ok(Say::Ask { .. }) => {
                    return Verdict::Unknown(
                        "This computer asks for more than a password. Use passwd in Terminal."
                            .into(),
                    );
                }
                Ok(Say::Tell { .. }) => {}
                Ok(Say::Granted) => return Verdict::Yes,
                Ok(Say::Denied) => return Verdict::No,
                Ok(Say::Failed { text }) => return Verdict::Unknown(readable(&text)),
                Err(_) => return Verdict::Unknown("Checking it takes too long.".into()),
            }
        }
    }

    fn swap(&mut self, old: &Secret, new: &Secret) -> Result<(), String> {
        self.saved.remember();
        swap(&self.swap, self.patience, old, new)
    }

    fn store(&mut self) -> Result<(), String> {
        let mut child = Command::new(&self.store.path)
            .args(&self.store.arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{} can't be started: {e}.", self.store.path.display()))?;
        let mut said = Pieces::of(child.stderr.take(), self.patience);
        let mut words = Vec::new();
        while let Ok(piece) = said.next() {
            words.extend(piece);
        }
        if said.is_late() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("The computer didn't answer in time.".into());
        }
        match child.wait() {
            Ok(status) if status.success() => Ok(()),
            _ => Err(last_words(&String::from_utf8_lossy(&words))
                .unwrap_or_else(|| "The computer didn't say why.".into())),
        }
    }

    fn followed(&mut self) -> bool {
        self.saved.have_followed(FOLLOWING)
    }
}

/// What a program says, piece by piece, until it has ended or its time is over.
struct Pieces {
    heard: std::sync::mpsc::Receiver<Vec<u8>>,
    until: Instant,
    late: bool,
}

impl Pieces {
    fn of(from: Option<impl Read + Send + 'static>, patience: Duration) -> Pieces {
        let (tell, heard) = channel();
        if let Some(mut from) = from {
            std::thread::spawn(move || {
                let mut piece = [0; 1024];
                while let Ok(read @ 1..) = from.read(&mut piece) {
                    if tell.send(piece[..read].to_vec()).is_err() {
                        return;
                    }
                }
            });
        }
        Pieces {
            heard,
            until: Instant::now() + patience,
            late: false,
        }
    }

    /// `Err` at the end.
    fn next(&mut self) -> Result<Vec<u8>, ()> {
        let left = self.until.saturating_duration_since(Instant::now());
        self.heard.recv_timeout(left).map_err(|why| {
            self.late = why == RecvTimeoutError::Timeout;
        })
    }

    fn is_late(&self) -> bool {
        self.late
    }
}

/// What `passwd` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Question {
    Old,
    New,
}

/// `Current password: `, `New password: ` and `Retype new password: `, as PAM says them in English. Anything else gets no
/// answer: a password goes only to who asks for it.
fn question(prompt: &str) -> Option<Question> {
    let prompt = prompt.to_ascii_lowercase();
    if !prompt.contains("password") {
        return None;
    }
    let has = |words: &[&str]| words.iter().any(|word| prompt.contains(word));
    if has(&["current", "old"]) {
        Some(Question::Old)
    } else if has(&["new", "retype"]) {
        Some(Question::New)
    } else {
        None
    }
}

/// Runs `passwd`. Without a terminal, it asks on its output and reads each answer as a line.
fn swap(program: &Program, patience: Duration, old: &Secret, new: &Secret) -> Result<(), String> {
    let cant = |e: std::io::Error| format!("{} can't be started: {e}.", program.path.display());
    let (output, input) = std::io::pipe().map_err(cant)?;
    let mut child = Command::new(&program.path)
        .args(&program.arguments)
        // Its questions are compared with English words.
        .env("LC_ALL", "C")
        .env_remove("LANGUAGE")
        .stdin(Stdio::piped())
        .stdout(input.try_clone().map_err(cant)?)
        .stderr(input)
        .spawn()
        .map_err(cant)?;
    let mut stdin = child.stdin.take();
    let mut pieces = Pieces::of(Some(output), patience);
    let (mut said, mut open) = (String::new(), Vec::new());
    let mut left = [1, 2];
    while let Ok(piece) = pieces.next() {
        open.extend(piece);
        if let Some(end) = open.iter().rposition(|byte| *byte == b'\n') {
            let lines: Vec<u8> = open.drain(..=end).collect();
            said.push_str(&String::from_utf8_lossy(&lines));
        }
        let prompt = String::from_utf8_lossy(&open).trim_end().to_owned();
        if !prompt.ends_with(':') {
            continue;
        }
        open.clear();
        let asked = question(&prompt);
        let (secret, left) = match asked {
            Some(Question::Old) => (old, &mut left[0]),
            Some(Question::New) => (new, &mut left[1]),
            None => {
                tracing::warn!("passwd asked something unknown: {prompt}");
                stdin = None;
                continue;
            }
        };
        // It asks again if it doesn't like an answer, and there is no other one.
        if *left == 0 {
            stdin = None;
            continue;
        }
        *left -= 1;
        if let Some(stdin) = &mut stdin {
            // From where it is into the pipe, without a copy in between.
            let _ = stdin
                .write_all(secret.expose().as_bytes())
                .and_then(|()| stdin.write_all(b"\n"));
        }
    }
    drop(stdin);
    if pieces.is_late() {
        end(child);
        return Err("It took too long.".into());
    }
    match child.wait() {
        Ok(status) if status.success() => Ok(()),
        _ => Err(last_words(&said).unwrap_or_else(|| "The system didn't say why.".into())),
    }
}

/// It runs as root, but for whoever started it, so they may end it.
fn end(mut child: Child) {
    if child.kill().is_ok() {
        let _ = child.wait();
    }
}

/// The last line that isn't about `passwd` itself.
fn last_words(said: &str) -> Option<String> {
    let lines = said.lines().rev().map(str::trim);
    let mut lines = lines.filter(|line| !line.is_empty() && !line.starts_with("passwd:"));
    let line = lines.find(|line| !line.starts_with("Changing password"))?;
    let line = readable(line);
    Some(match line.ends_with(['.', '!', '?']) {
        true => line,
        false => line + ".",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A computer in which each step can fail.
    #[derive(Default)]
    struct Computer {
        counts: String,
        /// What the disk has for the next start.
        stored: String,
        /// The numbers of the checks, from 1 on, that don't come to an answer.
        no_answer: Vec<u32>,
        checks: u32,
        /// For each swap, what goes wrong. After the last one, nothing does.
        swaps: Vec<Goes>,
        full: bool,
        /// What apps have saved doesn't follow, and nobody says so.
        behind: bool,
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Goes {
        Well,
        /// Says no, and nothing has changed.
        Refused,
        /// Says no, although it has happened.
        Complains,
        /// Says yes, and what counts now is neither of the two.
        Broken,
    }

    impl Ways for Computer {
        fn check(&mut self, password: &Secret) -> Verdict {
            self.checks += 1;
            if self.no_answer.contains(&self.checks) {
                return Verdict::Unknown("no answer".into());
            }
            match password.expose() == self.counts {
                true => Verdict::Yes,
                false => Verdict::No,
            }
        }

        fn swap(&mut self, old: &Secret, new: &Secret) -> Result<(), String> {
            let goes = match self.swaps.is_empty() {
                true => Goes::Well,
                false => self.swaps.remove(0),
            };
            // One that is broken takes any password as the old one: that is the best that can happen on the way back.
            let fits = old.expose() == self.counts || self.counts == "broken";
            if goes == Goes::Refused || !fits {
                return Err("no".into());
            }
            self.counts = match goes {
                Goes::Broken => "broken".into(),
                _ => new.expose().into(),
            };
            if goes == Goes::Complains {
                return Err("half".into());
            }
            Ok(())
        }

        fn store(&mut self) -> Result<(), String> {
            if self.full {
                return Err("no room".into());
            }
            self.stored.clone_from(&self.counts);
            Ok(())
        }

        fn followed(&mut self) -> bool {
            !self.behind
        }
    }

    fn computer() -> Computer {
        Computer {
            counts: "old".into(),
            stored: "old".into(),
            ..Computer::default()
        }
    }

    fn run(computer: &mut Computer, typed: &str) -> (Outcome, Vec<Step>) {
        let steps = RefCell::new(Vec::new());
        let (old, new) = (Secret::new(typed), Secret::new("new"));
        let outcome = change(computer, &old, &new, &|step| steps.borrow_mut().push(step));
        (outcome, steps.into_inner())
    }

    #[test]
    fn all_five_steps() {
        let mut one = computer();
        let (outcome, steps) = run(&mut one, "old");
        assert_eq!(outcome, Outcome::Done { behind: false });
        let order = [Step::Checking, Step::Swapping, Step::Trying, Step::Storing];
        assert_eq!(steps, order);
        assert_eq!((&*one.counts, &*one.stored), ("new", "new"));
    }

    #[test]
    fn a_wrong_old_one_changes_nothing() {
        let mut one = computer();
        let (outcome, steps) = run(&mut one, "odl");
        assert_eq!(outcome, Outcome::WrongOld);
        assert_eq!(steps, [Step::Checking]);
        assert_eq!((&*one.counts, &*one.stored), ("old", "old"));

        let mut one = computer();
        one.no_answer = vec![1];
        let (outcome, _) = run(&mut one, "old");
        assert_eq!(outcome, Outcome::Unchecked("no answer".into()));
        assert_eq!(one.counts, "old");
    }

    #[test]
    fn a_no_of_the_system_leaves_the_old_one() {
        let mut one = computer();
        one.swaps = vec![Goes::Refused];
        let (outcome, _) = run(&mut one, "old");
        assert_eq!(outcome, Outcome::Refused("no".into()));
        assert_eq!((&*one.counts, &*one.stored), ("old", "old"));
    }

    #[test]
    fn what_has_happened_counts_and_not_what_passwd_says() {
        let mut one = computer();
        one.swaps = vec![Goes::Complains];
        let (outcome, _) = run(&mut one, "old");
        assert_eq!(outcome, Outcome::Done { behind: true });
        assert_eq!((&*one.counts, &*one.stored), ("new", "new"));
    }

    #[test]
    fn passwords_of_apps_that_stay_behind_are_told() {
        let mut one = computer();
        one.behind = true;
        assert_eq!(run(&mut one, "old").0, Outcome::Done { behind: true });
    }

    #[test]
    fn one_that_doesnt_sign_in_goes_back_to_the_old_one() {
        let mut one = computer();
        one.swaps = vec![Goes::Broken];
        let (outcome, steps) = run(&mut one, "old");
        assert_eq!(outcome, Outcome::PutBack { stored: true });
        assert!(steps.contains(&Step::PuttingBack) && !steps.contains(&Step::Storing));
        assert_eq!((&*one.counts, &*one.stored), ("old", "old"));

        // Nobody could tell whether the new one is right. The old one is what its owner knows for sure.
        let mut one = computer();
        one.no_answer = vec![2];
        let (outcome, _) = run(&mut one, "old");
        assert_eq!(outcome, Outcome::PutBack { stored: true });
        assert_eq!(one.counts, "old");

        let mut one = computer();
        (one.swaps, one.full) = (vec![Goes::Broken], true);
        let (outcome, _) = run(&mut one, "old");
        assert_eq!(outcome, Outcome::PutBack { stored: false });
    }

    #[test]
    fn a_way_back_that_is_closed_says_what_counts() {
        // The new one was right after all, and stays.
        let mut one = computer();
        (one.no_answer, one.swaps) = (vec![2], vec![Goes::Well, Goes::Refused]);
        let (outcome, _) = run(&mut one, "old");
        assert_eq!(outcome, Outcome::Done { behind: true });
        assert_eq!((&*one.counts, &*one.stored), ("new", "new"));

        let mut one = computer();
        one.swaps = vec![Goes::Broken, Goes::Refused];
        let (outcome, _) = run(&mut one, "old");
        assert_eq!(outcome, Outcome::Unclear);
    }

    #[test]
    fn a_full_disk_says_that_the_new_one_wont_last() {
        let mut one = computer();
        one.full = true;
        let (outcome, _) = run(&mut one, "old");
        assert_eq!(outcome, Outcome::NotStored("no room".into()));
        assert_eq!((&*one.counts, &*one.stored), ("new", "old"));
    }

    #[test]
    fn a_password_goes_only_to_who_asks_for_it() {
        for (prompt, asked) in [
            ("Current password:", Some(Question::Old)),
            ("(current) UNIX password:", Some(Question::Old)),
            ("Old Password:", Some(Question::Old)),
            ("New password:", Some(Question::New)),
            ("Retype new password:", Some(Question::New)),
            ("Verification code:", None),
            ("Password:", None),
            ("New PIN:", None),
        ] {
            assert_eq!(question(prompt), asked, "{prompt}");
        }
    }

    #[test]
    fn the_reason_is_the_last_line_that_says_one() {
        let said = "Changing password for ana.\nYou must choose a longer password\n\
                    passwd: Authentication token manipulation error\npasswd: password unchanged\n";
        let words = last_words(said);
        assert_eq!(words.as_deref(), Some("You must choose a longer password."));
        assert_eq!(last_words("passwd: password unchanged\n"), None);
    }
}
