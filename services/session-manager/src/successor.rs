//! Another session manager takes over while the session runs.
//!
//! When the desktop is replaced, there is a moment in which nothing of it runs but the app proxy ([`Phase::Keeping`]). If the
//! build that comes next has another session manager, this process becomes that program then: the same process for whoever
//! started it, with the same children, sockets and connection to the bus. What it knows goes along as [`Notes`].
//!
//! Before that, the other program is started once beside this one and has to say that it understands the notes. If it doesn't,
//! or is too old to know the question, everything goes on in this one, and the rest of the update waits for the next sign-in.
//!
//! If the other program fails after all, before it has the session in its hands, this process becomes the one from before
//! again: see [`go_back`].
//!
//! **An older or a newer session manager reads the notes.** So fields may be added, everything has a meaning if it is missing,
//! and [`VERSION`] goes up only when an older one couldn't go on from them.
//!
//! [`Phase::Keeping`]: crate::machine::Machine::between

use crate::awake;
use crate::bus::Caller;
use crate::darker::Darkened;
use crate::machine::{Between, Machine, Signal, Ticket};
use crate::power;
use crate::process::{self, Environment, Program, Rank, Started};
use crate::setup::{Keyboard, Setup};
use crate::sockets;
use crate::surroundings::PATIENCE;
use anyhow::{Context, Result, bail};
use rustix::fs::{MemfdFlags, OFlags, fcntl_getfl, fcntl_setfl, memfd_create};
use rustix::io::{FdFlags, fcntl_dupfd_cloexec, fcntl_setfd};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::{CString, OsString};
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

/// The newest notes that this session manager understands.
pub const VERSION: u32 = 1;

const PROGRAM: &str = "bin/doma-session-manager";

/// The options for the next one. Their names stay as they are, because every version has to know them.
pub const TAKE_OVER: &str = "--take-over";
pub const ANSWER: &str = "--answer-fd";

/// What a session manager knows. Descriptors are the numbers they have in this process.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Notes {
    pub version: u32,
    pub session: Between,
    pub mode: Mode,
    pub store: Option<PathBuf>,
    pub system: PathBuf,
    pub persistent: PathBuf,
    pub compositor_arguments: Vec<String>,
    /// Whether it writes to the journal.
    pub journal: bool,

    pub sockets: sockets::Notes,
    pub ready: Option<RawFd>,
    pub screen: Option<RawFd>,
    pub screen_owner: Option<RawFd>,
    /// What holds up logind.
    pub sleep: Option<RawFd>,
    pub shutdown: Option<RawFd>,
    /// What keeps logind from acting on the power button.
    pub button: Option<RawFd>,
    /// The same for the lid and the key with the moon. An older session manager keeps both held, which is what the owner wanted.
    pub lid: Option<RawFd>,
    pub moon_key: Option<RawFd>,

    pub bus: Option<RawFd>,
    pub bus_guid: String,
    pub private_bus: Option<PrivateBus>,

    /// What the session adds to the environment of apps, and what systemd had in place of it.
    pub variables: BTreeMap<String, String>,
    pub systemd_before: BTreeMap<String, Option<String>>,
    /// systemd knows that there is a desktop.
    pub announced: bool,
    /// Third-party apps and commands, by process ID.
    pub launched: BTreeMap<u32, String>,
    pub waiting: Vec<Waits>,
    pub next_ticket: Ticket,

    pub setup: Setup,
    /// Programs that keep the computer awake, by what they have asked for on the bus.
    pub awake: Vec<awake::Asked>,
    pub keyboard: Keyboard,
    pub player: Option<String>,
    pub power: power::Notes,
    pub darkened: Darkened,

    /// The program that wrote this. It can go on again if the next one can't.
    pub program: Option<PathBuf>,
    /// Every descriptor that goes along.
    pub luggage: Vec<RawFd>,
}

/// See [`crate::session::Mode`]. Without a folder, it isn't a virtual screen.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Mode {
    pub window: bool,
    pub folder: Option<PathBuf>,
}

/// The message bus of a virtual screen.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct PrivateBus {
    pub address: String,
    pub pid: u32,
}

/// Somebody who waits for an answer. Without a caller, a refusal becomes a notification with this title.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Waits {
    pub ticket: Ticket,
    pub caller: Option<Caller>,
    pub title: String,
}

/// The descriptors that go along.
#[derive(Default)]
pub struct Luggage<'a>(Vec<BorrowedFd<'a>>);

impl<'a> Luggage<'a> {
    /// Takes one along, and returns its number for the notes.
    pub fn add(&mut self, descriptor: &'a impl AsFd) -> RawFd {
        let descriptor = descriptor.as_fd();
        self.0.push(descriptor);
        descriptor.as_raw_fd()
    }

    pub fn maybe(&mut self, descriptor: Option<&'a impl AsFd>) -> Option<RawFd> {
        descriptor.map(|descriptor| self.add(descriptor))
    }

    pub fn numbers(&self) -> Vec<RawFd> {
        self.0.iter().map(AsRawFd::as_raw_fd).collect()
    }
}

impl Notes {
    /// Reads what the session manager before has written down.
    pub fn read(number: RawFd) -> Result<Notes> {
        Self::parse(&Self::text(number)?)
    }

    /// The same for the one that takes over, with a way back from here on: see [`go_back`].
    pub fn take_over(number: RawFd) -> Result<Notes> {
        let text = Self::text(number)?;
        if let Err(e) = WayBack::prepare(&text) {
            tracing::warn!("there is no way back to the session manager before: {e:#}");
        }
        Self::parse(&text)
    }

    fn text(number: RawFd) -> Result<Vec<u8>> {
        let file = File::from(process::take(number).context("There are no notes.")?);
        let mut text = vec![0; file.metadata()?.len() as usize];
        // The one that asks and the one that takes over read the same file.
        file.read_exact_at(&mut text, 0)?;
        Ok(text)
    }

    fn parse(text: &[u8]) -> Result<Notes> {
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        let Version { version } =
            serde_json::from_slice(text).context("The notes can't be read.")?;
        if version == 0 || version > VERSION {
            bail!(
                "The notes have version {version}, and only versions up to {VERSION} are known here."
            );
        }
        serde_json::from_slice(text).context("The notes can't be read.")
    }

    fn write(&self) -> Result<File> {
        in_memory(&serde_json::to_vec(self)?)
    }
}

fn in_memory(text: &[u8]) -> Result<File> {
    let file = File::from(memfd_create("doma-session", MemfdFlags::CLOEXEC)?);
    file.write_all_at(text, 0)?;
    Ok(file)
}

/// The session manager of this build, if it is another program than this one.
pub fn other(build: &Path) -> Option<PathBuf> {
    let program = build.join(PROGRAM);
    let itself = std::env::current_exe().ok()?;
    (program.canonicalize().ok()? != itself).then_some(program)
}

/// What the other session manager says about the notes.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Says {
    can: bool,
    why: String,
}

/// Another session manager that was asked whether it can go on from here.
pub struct Asked {
    program: PathBuf,
    started: Started,
    answer: File,
}

/// Starts the other session manager beside this one, only to ask it. Call this on the main thread, like [`process::start`].
pub fn ask(program: PathBuf, notes: &Notes, environment: &Environment) -> Result<Asked> {
    let notes = notes.write()?;
    let (answer, writes) = io::pipe()?;
    let answer = File::from(OwnedFd::from(answer));
    fcntl_setfl(&answer, fcntl_getfl(&answer)? | OFlags::NONBLOCK)?;
    let number = |fd: BorrowedFd<'_>| OsString::from(fd.as_raw_fd().to_string());
    let started = process::start(&Program {
        path: &program,
        arguments: &[
            TAKE_OVER.into(),
            number(notes.as_fd()),
            ANSWER.into(),
            number(writes.as_fd()),
        ],
        environment,
        folder: Path::new("/"),
        descriptors: &[notes.as_fd(), writes.as_fd()],
        belongs_to_us: true,
        rank: Rank::Part,
    })?;
    Ok(Asked {
        program,
        started,
        answer,
    })
}

impl Asked {
    /// The program, if it can.
    pub async fn agrees(self) -> Option<PathBuf> {
        let Started { pid, end } = self.started;
        let mut ended = std::pin::pin!(process::end_of(end));
        let late = tokio::time::timeout(PATIENCE, &mut ended).await.is_err();
        if late {
            process::signal(pid, Signal::Kill);
            ended.await;
        }
        let exit = process::collect(pid);
        // Shorter than a pipe holds, and all of it is there.
        let mut text = [0; 4096];
        let length = rustix::io::read(&self.answer, &mut text).unwrap_or(0);
        let says: Says = serde_json::from_slice(&text[..length]).unwrap_or_default();
        if says.can && !late {
            return Some(self.program);
        }
        let why = match says.why {
            why if !why.is_empty() => why,
            _ if late => "It didn't answer in time.".into(),
            // An older one doesn't know the options.
            _ => exit.to_string(),
        };
        tracing::warn!("the session manager of the other build waits for the next sign-in: {why}");
        None
    }
}

/// The other side of [`ask`].
pub fn answer(notes: Result<Notes>, answer: OwnedFd) -> Result<()> {
    // Everything that could go wrong later, but nothing that the session could notice.
    let could = notes.and_then(|notes| Machine::go_on(notes.session, Instant::now()));
    let says = Says {
        can: could.is_ok(),
        why: could.err().map(|e| format!("{e:#}")).unwrap_or_default(),
    };
    let mut line = serde_json::to_string(&says)?;
    line.truncate(line.floor_char_boundary(4000));
    rustix::io::write(&answer, line.as_bytes())?;
    Ok(())
}

/// Becomes the other session manager. Returns only if that doesn't work, and then nothing has changed.
pub fn become_it(
    program: &Path,
    notes: &Notes,
    luggage: &Luggage<'_>,
    environment: &Environment,
) -> anyhow::Error {
    let turn = || -> Result<io::Error> {
        let file = notes.write()?;
        for fd in &luggage.0 {
            fcntl_setfd(fd, FdFlags::empty())?;
        }
        let problem = exec(program, &file, environment);
        for fd in &luggage.0 {
            fcntl_setfd(fd, FdFlags::CLOEXEC)?;
        }
        problem
    };
    match turn() {
        Ok(problem) => problem.into(),
        Err(e) => e,
    }
}

/// Becomes this program, which finds everything in the notes. Returns only if that doesn't work.
fn exec(program: &Path, notes: &File, environment: &Environment) -> Result<io::Error> {
    let text = |text: &[u8]| CString::new(text).context("There is a zero in the environment.");
    let program = text(program.as_os_str().as_bytes())?;
    let arguments = [
        program.clone(),
        text(TAKE_OVER.as_bytes())?,
        text(notes.as_raw_fd().to_string().as_bytes())?,
    ];
    let environment = environment
        .iter()
        .map(|(name, value)| {
            let mut line = name.clone().into_vec();
            line.push(b'=');
            line.extend_from_slice(value.as_bytes());
            text(&line)
        })
        .collect::<Result<Vec<_>>>()?;
    let list = |texts: &[CString]| -> Vec<*const libc::c_char> {
        let texts = texts.iter().map(|text| text.as_ptr());
        texts.chain([std::ptr::null()]).collect()
    };
    let (argv, envp) = (list(&arguments), list(&environment));
    fcntl_setfd(notes, FdFlags::empty())?;
    // Not `std::process::Command`, because that changes how this process takes signals, also if it fails.
    // SAFETY: both lists end with a null pointer, and their texts live until the end of this function.
    unsafe { libc::execve(program.as_ptr(), argv.as_ptr(), envp.as_ptr()) };
    Ok(io::Error::last_os_error())
}

static WAY_BACK: Mutex<Option<WayBack>> = Mutex::new(None);

/// What the session manager before needs to go on again.
struct WayBack {
    program: PathBuf,
    /// Its own words, also those that this one doesn't know.
    notes: Vec<u8>,
    /// Everything that it left open, with the number that it had. This one may have closed it by then.
    luggage: Vec<(RawFd, OwnedFd)>,
}

impl WayBack {
    fn prepare(notes: &[u8]) -> Result<()> {
        let mut notes: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(notes)?;
        // Without this in the notes, the one before doesn't come back here.
        let Some(program) = notes.remove("program") else {
            return Ok(());
        };
        let numbers = notes.get("luggage").cloned().unwrap_or_default();
        let numbers: Vec<RawFd> = serde_json::from_value(numbers)?;
        let above = numbers.iter().max().map_or(3, |most| most + 1);
        let twice = |number: RawFd| {
            // SAFETY: only asks for another number. If this one isn't open, that is an error and nothing else.
            let fd = unsafe { BorrowedFd::borrow_raw(number) };
            Ok((number, fcntl_dupfd_cloexec(fd, above)?))
        };
        let way = WayBack {
            program: serde_json::from_value(program)?,
            notes: serde_json::to_vec(&notes)?,
            luggage: numbers.into_iter().map(twice).collect::<Result<_>>()?,
        };
        *way_back() = Some(way);
        let usual = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic| {
            usual(panic);
            go_back("It panicked.");
        }));
        Ok(())
    }
}

fn way_back() -> MutexGuard<'static, Option<WayBack>> {
    WAY_BACK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// This one has the session in its hands. From here on there is no way back.
pub fn has_arrived() {
    *way_back() = None;
}

pub fn can_go_back() -> bool {
    way_back().is_some()
}

/// Becomes the session manager from before again, which starts the new desktop then. Returns if there is no way back.
pub fn go_back(why: &str) {
    // The programs of the session belong to the main thread, and the kernel would end them if another one did this.
    if rustix::thread::gettid() != rustix::process::getpid() {
        return;
    }
    let Some(way) = way_back().take() else {
        return;
    };
    tracing::error!("the session manager from before goes on: {why}");
    for (number, fd) in &way.luggage {
        // SAFETY: whatever has the number by now belongs to this program, and that ends here. The copy stays open.
        unsafe { libc::dup2(fd.as_raw_fd(), *number) };
    }
    let environment = std::env::vars_os().collect();
    let problem = in_memory(&way.notes).and_then(|notes| exec(&way.program, &notes, &environment));
    let problem = problem.map_or_else(|e| e, Into::into);
    tracing::error!("there was no way back: {problem:#}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_of_another_version_are_read_as_far_as_possible() {
        let notes = Notes::parse(br#"{"version": 1, "color": "red", "sockets": {"smell": 1}}"#);
        let notes = notes.unwrap();
        assert!(notes.session.locked, "nobody said that it is open");
        assert!(notes.session.started_up && notes.session.careful);
        // The shortcuts that Doma has from the start.
        assert_eq!(notes.setup, Setup::default());
        for (text, why) in [
            (r#"{"version": 2}"#, "version 2"),
            ("{}", "can't be read"),
            ("nonsense", "can't be read"),
        ] {
            let e = format!("{:#}", Notes::parse(text.as_bytes()).unwrap_err());
            assert!(e.contains(why), "{e}");
        }
    }
}
