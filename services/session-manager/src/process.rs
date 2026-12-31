//! Child processes: starting them with the right descriptors, ending them, and noticing how they ended.

use crate::journal;
use crate::machine::{Exit, Signal};
use crate::plan::Role;
use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::fs::{Mode, OFlags};
use rustix::io::{FdFlags, fcntl_setfd};
use rustix::process::{Pid, PidfdFlags, Resource, Rlimit, WaitOptions, pidfd_open, setrlimit};
use std::collections::BTreeMap;
use std::ffi::{CStr, OsString};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

/// The environment of a program. Nothing comes from this process unless it is in here.
pub type Environment = BTreeMap<OsString, OsString>;

/// What to start.
#[derive(Debug)]
pub struct Program<'a> {
    pub path: &'a Path,
    pub arguments: &'a [OsString],
    pub environment: &'a Environment,
    pub folder: &'a Path,
    /// Descriptors that the program inherits, at the same numbers.
    pub descriptors: &'a [BorrowedFd<'a>],
    /// It makes no sense without the session manager, and gets `SIGTERM` if that dies.
    pub belongs_to_us: bool,
    pub rank: Rank,
}

/// Whom the kernel ends first when memory runs out: whatever holds much, and these before others. What a program starts has the same
/// rank, and can only give itself a worse one. Behind them come tabs of Terminal (`apps/terminal/src/shell.rs`) and what Nix builds
/// (`nix/modules/nix.nix`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rank {
    /// A part of the desktop, and the only program that may put itself before all others on the processors
    /// (`compositor/src/on_time.rs`).
    Compositor,
    /// A part of the desktop, which ends last.
    #[default]
    Part,
    /// One of Doma's own apps.
    Own,
    /// An app that somebody has installed.
    App,
    /// The same, but another program has opened it, and not the owner.
    Unasked,
}

impl Rank {
    pub fn of(role: Role) -> Rank {
        match role {
            Role::App => Rank::Own,
            Role::Compositor => Rank::Compositor,
            Role::Part | Role::Proxy | Role::Lock | Role::Greeter => Rank::Part,
        }
    }

    /// For `oom_score_adj`: so many thousandths of all memory count on top of what a program really holds.
    ///
    /// Task Manager tells apps from parts of the desktop by this. On a virtual screen the session can inherit a minimum
    /// from the builder (500 for Nix). The kernel refuses a better rank, so keep the same order above that minimum.
    fn mark(self, ours: i32) -> Option<String> {
        let (usual, offset) = match self {
            Rank::Compositor | Rank::Part => return None,
            Rank::Own => (200, 1),
            Rank::App | Rank::Unasked => (300, 2),
        };
        // 1000 is reserved for helpers.
        Some((ours + offset).clamp(usual, 999).to_string())
    }
}

/// A program that was started.
#[derive(Debug)]
pub struct Started {
    pub pid: u32,
    /// Names this process, also when its number belongs to another one. For [`end_of`].
    pub end: OwnedFd,
}

/// Starts a program. Wait for [`end_of`] it, and then [`collect`] it.
///
/// Call this on the main thread only. The kernel ties `belongs_to_us` to the thread that started the program.
pub fn start(program: &Program) -> io::Result<Started> {
    let mut command = Command::new(program.path);
    command
        .args(program.arguments)
        .env_clear()
        .envs(program.environment)
        .current_dir(program.folder)
        .stdin(Stdio::null())
        // A group of its own, so that what it starts can be ended together with it.
        .process_group(0);
    let name = program.path.file_name().unwrap_or_default();
    if let Some(journal) = journal::stream_for(&name.to_string_lossy()) {
        command
            .stdout(journal.try_clone()?)
            .stderr(Stdio::from(journal));
    }
    let descriptors: Vec<RawFd> = program
        .descriptors
        .iter()
        .map(|fd| fd.as_raw_fd())
        .collect();
    let belongs_to_us = program.belongs_to_us;
    let ours = std::fs::read_to_string("/proc/self/oom_score_adj").unwrap_or_default();
    let mark = program.rank.mark(ours.trim().parse().unwrap_or(0));
    let may_be_on_time = program.rank == Rank::Compositor;
    let limit = match program.rank {
        Rank::App => Some(doma_who::MARK),
        Rank::Unasked => Some(doma_who::UNASKED),
        _ => None,
    };
    let us = rustix::process::getpid();
    let prepare = move || {
        for &fd in &descriptors {
            // SAFETY: the descriptor is borrowed in `program`, which outlives the call to `spawn` below, and this process is
            // a copy of ours from that moment.
            let fd = unsafe { BorrowedFd::borrow_raw(fd) };
            fcntl_setfd(fd, FdFlags::empty())?;
        }
        if !may_be_on_time {
            // Sound asks `rtkit` for it. With this right, it would take the little that the compositor may have.
            let none = Rlimit {
                current: Some(0),
                maximum: Some(0),
            };
            let _ = setrlimit(Resource::Rtprio, none);
        }
        if let Some(most) = limit {
            // The guard believes parts of Doma that the owner has clicked. An app could turn into one, after somebody else got its
            // connections. This stays with it (`crates/who`).
            let limit = marked(rustix::process::getrlimit(Resource::Msgqueue), most);
            setrlimit(Resource::Msgqueue, limit)?;
        }
        if let Some(mark) = &mark {
            put(c"/proc/self/oom_score_adj", mark.as_bytes());
        }
        if belongs_to_us {
            rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::TERM))?;
            // The session manager may have died before that took effect.
            if rustix::process::getppid() != Some(us) {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
        }
        Ok(())
    };
    // SAFETY: between fork and exec, only system calls are allowed. `prepare` makes nothing else: `rustix` calls the kernel
    // directly, the vector is only read, and an error without a message allocates nothing.
    unsafe { command.pre_exec(prepare) };
    let pid = command.spawn()?.id();
    let known = to_pid(pid).ok_or(io::ErrorKind::NotFound)?;
    // The number can't have been given away yet, because nobody has collected the process.
    match pidfd_open(known, PidfdFlags::NONBLOCK) {
        Ok(end) => Ok(Started { pid, end }),
        Err(e) => {
            // Without this nobody would notice its end. It is better not to have it.
            signal(pid, Signal::Kill);
            collect(pid);
            Err(e.into())
        }
    }
}

fn marked(limit: Rlimit, most: u64) -> Rlimit {
    let lower = |now: Option<u64>| Some(now.map_or(most, |now| now.min(most)));
    Rlimit {
        current: lower(limit.current),
        maximum: lower(limit.maximum),
    }
}

/// The same for an app that runs already, because an older session manager has started it.
pub fn is_no_part(pid: u32) {
    let Some(pid) = to_pid(pid) else { return };
    let none = Rlimit {
        current: None,
        maximum: None,
    };
    let limit = marked(none, doma_who::MARK);
    match rustix::process::prlimit(Some(pid), Resource::Msgqueue, limit) {
        // It has a lower one already (`Rank::Unasked`), and only root can raise it.
        Ok(_) | Err(rustix::io::Errno::PERM) => {}
        Err(e) => {
            tracing::warn!("an app that ran before could be taken for a part of Doma: {e}");
        }
    }
}

/// Writes into a file of the kernel's, if that is possible. Makes nothing but system calls.
fn put(file: &CStr, text: &[u8]) {
    let file = rustix::fs::open(file, OFlags::WRONLY | OFlags::CLOEXEC, Mode::empty());
    let _ = file.and_then(|file| rustix::io::write(&file, text));
}

/// Takes over a descriptor that whoever started this program has left open. Each number once, and before this program opens
/// anything that it keeps.
pub fn take(number: RawFd) -> io::Result<OwnedFd> {
    if number < 3 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // SAFETY: only asks the kernel whether the number is in use. An unused one is an error and nothing else.
    let borrowed = unsafe { BorrowedFd::borrow_raw(number) };
    fcntl_setfd(borrowed, FdFlags::CLOEXEC)?;
    // SAFETY: it is open, and it came from outside, so nobody else in here knows the number.
    Ok(unsafe { OwnedFd::from_raw_fd(number) })
}

/// For [`end_of`] a program that was started before. `None` if it has ended and was collected.
pub fn watch(pid: u32) -> Option<OwnedFd> {
    pidfd_open(to_pid(pid)?, PidfdFlags::NONBLOCK).ok()
}

/// Whoever asks this process to end has to wait from now on, even while it becomes another program. Only for this thread.
pub fn hold_signals() {
    mask_signals(libc::SIG_BLOCK);
}

/// The opposite of [`hold_signals`]. What has waited comes now.
pub fn take_signals() {
    mask_signals(libc::SIG_UNBLOCK);
}

fn mask_signals(how: libc::c_int) {
    let mut signals = MaybeUninit::uninit();
    // SAFETY: the first call fills the set, and the others only change or read it.
    unsafe {
        libc::sigemptyset(signals.as_mut_ptr());
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaddset(signals.as_mut_ptr(), signal);
        }
        libc::pthread_sigmask(how, signals.as_ptr(), std::ptr::null_mut());
    }
}

/// Whether there is something to read right now.
pub fn is_readable(fd: &impl AsFd) -> bool {
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let mut poll = [PollFd::new(fd, PollFlags::IN)];
    rustix::event::poll(&mut poll, Some(&now)).is_ok_and(|ready| ready > 0)
}

/// Waits until a program has ended with all of its threads.
///
/// `SIGCHLD` isn't enough for this. It can come before the last thread is gone, when there is nothing to collect yet, and it
/// doesn't come again.
pub async fn end_of(end: OwnedFd) {
    // SAFETY: the descriptor belongs to the `AsyncFd` from here on, and an `OwnedFd` always names the same one.
    let end = unsafe { AsyncFd::register_with_interest(end, Interest::READABLE) };
    match end {
        Ok(end) => {
            let _ = end.readable().await;
        }
        Err(e) => {
            let (end, problem) = e.into_parts();
            tracing::warn!("a thread has to wait for a program: {problem}");
            let wait = move || rustix::event::poll(&mut [PollFd::new(&end, PollFlags::IN)], None);
            let _ = tokio::task::spawn_blocking(wait).await;
        }
    }
}

/// Tells how a program ended, and lets the kernel forget it. Only after [`end_of`] it, or this waits.
pub fn collect(pid: u32) -> Exit {
    let status = loop {
        match rustix::process::waitpid(to_pid(pid), WaitOptions::empty()) {
            Ok(Some((_, status))) => break status,
            Ok(None) => {}
            Err(rustix::io::Errno::INTR) => {}
            Err(_) => return Exit::NeverRan,
        }
    };
    match (status.exit_status(), status.terminating_signal()) {
        (Some(code), _) => Exit::Code(code),
        (None, signal) => Exit::Signal(signal.unwrap_or_default()),
    }
}

/// Sends a signal to one process. Not after [`collect`], or the number may belong to another one.
pub fn signal(pid: u32, signal: Signal) {
    if let Some(pid) = to_pid(pid) {
        // It may just have ended, which is what the signal is for.
        let _ = rustix::process::kill_process(pid, to_signal(signal));
    }
}

/// Sends a signal to a program and everything it started that hasn't moved to a group of its own.
pub fn signal_group(pid: u32, signal: Signal) {
    if let Some(pid) = to_pid(pid) {
        let _ = rustix::process::kill_process_group(pid, to_signal(signal));
    }
}

fn to_pid(pid: u32) -> Option<Pid> {
    // 0 and 1 would mean something else than one process.
    i32::try_from(pid)
        .ok()
        .filter(|pid| *pid > 1)
        .and_then(Pid::from_raw)
}

fn to_signal(signal: Signal) -> rustix::process::Signal {
    match signal {
        Signal::Terminate => rustix::process::Signal::TERM,
        Signal::Kill => rustix::process::Signal::KILL,
        Signal::Retire => rustix::process::Signal::USR1,
    }
}

/// A program and what it has started, as far as they are in one of these groups of the kernel's. What has gone into a group of its
/// own, as browsers do, isn't among them.
pub fn started_by(pid: u32, groups: &[String]) -> Vec<u32> {
    let mut reader = doma_processes::Reader::default();
    let look = reader.look();
    let group = |pid| doma_processes::group(reader.proc(), pid);
    let all = look
        .below(pid as i32)
        .into_iter()
        .map(|process| process.pid);
    all.filter(|pid| group(*pid).is_some_and(|group| groups.contains(&group)))
        .map(|pid| pid as u32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn sh(script: &str) -> Started {
        let environment = Environment::from([("PATH".into(), "/usr/bin:/bin".into())]);
        start(&Program {
            path: Path::new("/bin/sh"),
            arguments: &["-c".into(), script.into()],
            environment: &environment,
            folder: Path::new("/"),
            descriptors: &[],
            belongs_to_us: false,
            rank: Rank::Part,
        })
        .unwrap()
    }

    #[tokio::test]
    async fn every_end_is_noticed_and_told_apart() {
        for (script, exit) in [
            ("exit 0", Exit::Code(0)),
            ("exit 7", Exit::Code(7)),
            ("kill -TERM $$", Exit::Signal(15)),
            ("kill -KILL $$", Exit::Signal(9)),
        ] {
            let started = sh(script);
            tokio::time::timeout(Duration::from_secs(20), end_of(started.end))
                .await
                .unwrap();
            assert_eq!(collect(started.pid), exit, "{script}");
        }
    }

    /// The guard tells apps from parts of Doma by it (`crates/who`), also after they have turned into something else.
    #[tokio::test]
    async fn an_app_never_gets_rid_of_its_mark() {
        let folder = tempfile::tempdir().unwrap();
        let environment = Environment::new();
        let limit = async |rank: Rank| {
            let script = r#"ulimit -Hq unlimited 2>/dev/null || true
exec /bin/sh -c 'while read -r line; do case $line in "Max msgqueue"*) echo "$line" >limit ;; esac; done </proc/self/limits'"#;
            let started = start(&Program {
                path: Path::new("/bin/sh"),
                arguments: &["-c".into(), script.into()],
                environment: &environment,
                folder: folder.path(),
                descriptors: &[],
                belongs_to_us: false,
                rank,
            })
            .unwrap();
            end_of(started.end).await;
            collect(started.pid);
            let line = std::fs::read_to_string(folder.path().join("limit")).unwrap();
            line.split_whitespace().nth(4).unwrap().to_owned()
        };
        assert_eq!(limit(Rank::App).await, doma_who::MARK.to_string());
        assert_eq!(limit(Rank::Unasked).await, doma_who::UNASKED.to_string());
        let own = rustix::process::getrlimit(Resource::Msgqueue).maximum;
        for ours in [Rank::Own, Rank::Part, Rank::Compositor] {
            let kept = limit(ours).await;
            assert_eq!(kept.parse().ok(), own, "{kept}");
        }
    }

    #[test]
    fn an_app_from_before_an_update_gets_its_mark_and_a_lower_one_stays() {
        let limit = |rank: Rank| {
            let environment = Environment::from([("PATH".into(), "/usr/bin:/bin".into())]);
            let started = start(&Program {
                path: Path::new("/bin/sh"),
                arguments: &["-c".into(), "exec sleep 1000".into()],
                environment: &environment,
                folder: Path::new("/"),
                descriptors: &[],
                belongs_to_us: true,
                rank,
            })
            .unwrap();
            is_no_part(started.pid);
            let limits = std::fs::read_to_string(format!("/proc/{}/limits", started.pid)).unwrap();
            signal(started.pid, Signal::Kill);
            collect(started.pid);
            let line = limits.lines().find(|line| line.starts_with("Max msgqueue"));
            let most = line.unwrap().split_whitespace().nth(4).unwrap();
            most.parse::<u64>().unwrap()
        };
        assert_eq!(limit(Rank::Part), doma_who::MARK, "from an older Doma");
        assert_eq!(limit(Rank::App), doma_who::MARK);
        assert_eq!(limit(Rank::Unasked), doma_who::UNASKED);
    }

    #[tokio::test]
    async fn a_group_ends_together() {
        let (read, write) = std::io::pipe().unwrap();
        let environment = Environment::from([("PATH".into(), "/usr/bin:/bin".into())]);
        let fd = std::os::fd::AsFd::as_fd(&write);
        let started = start(&Program {
            path: Path::new("/bin/sh"),
            arguments: &["-c".into(), "sleep 1000 & sleep 1000".into()],
            environment: &environment,
            folder: Path::new("/"),
            descriptors: &[fd],
            belongs_to_us: false,
            rank: Rank::Part,
        })
        .unwrap();
        drop(write);
        signal_group(started.pid, Signal::Terminate);
        end_of(started.end).await;
        assert_eq!(collect(started.pid), Exit::Signal(15));
        // Both held the other end of this. It closes with the last of them.
        let closed = tokio::task::spawn_blocking(move || {
            std::io::Read::read_to_end(&mut { read }, &mut Vec::new())
        });
        let closed = tokio::time::timeout(Duration::from_secs(20), closed).await;
        assert_eq!(closed.unwrap().unwrap().unwrap(), 0);
    }

    #[test]
    fn a_program_that_isnt_there_is_an_error() {
        let e = start(&Program {
            path: Path::new("/nothing/here"),
            arguments: &[],
            environment: &Environment::new(),
            folder: Path::new("/"),
            descriptors: &[],
            belongs_to_us: true,
            rank: Rank::Part,
        })
        .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn never_everybody() {
        for not_one_process in [0, 1, u32::MAX, i32::MAX as u32 + 1] {
            assert_eq!(to_pid(not_one_process), None);
        }
    }

    #[test]
    fn apps_keep_their_order_even_under_the_nix_builder() {
        for (ours, own, app) in [(0, "200", "300"), (500, "501", "502")] {
            assert_eq!(Rank::Part.mark(ours), None);
            assert_eq!(Rank::Own.mark(ours).as_deref(), Some(own));
            assert_eq!(Rank::App.mark(ours).as_deref(), Some(app));
        }
    }

    /// Task Manager hides what the session manager starts by itself. A new part in `session.toml` has to be hidden, too.
    #[test]
    fn a_part_never_looks_like_something_that_somebody_has_opened() {
        #[derive(serde::Deserialize)]
        struct Session {
            part: Vec<Entry>,
            app: Vec<Entry>,
        }
        #[derive(serde::Deserialize)]
        struct Entry {
            name: String,
            role: Option<Role>,
        }
        let session: Session = toml::from_str(include_str!("../session.toml")).unwrap();
        assert!(session.part.len() > 5 && session.app.len() > 10);
        let mut reader = doma_processes::Reader::default();
        let us = reader.process(std::process::id() as i32).unwrap();
        let desktop = doma_processes::Desktop::of(&us);
        let parts = session.part.into_iter().map(|part| (part, Role::Part));
        let apps = session.app.into_iter().map(|app| (app, Role::App));
        for (entry, usual) in parts.chain(apps) {
            let role = entry.role.unwrap_or(usual);
            let started = start(&Program {
                path: Path::new("/bin/sh"),
                arguments: &["-c".into(), "sleep 1000".into()],
                environment: &Environment::from([("PATH".into(), "/usr/bin:/bin".into())]),
                folder: Path::new("/"),
                descriptors: &[],
                belongs_to_us: true,
                rank: Rank::of(role),
            })
            .unwrap();
            let process = reader.process(started.pid as i32);
            signal(started.pid, Signal::Kill);
            collect(started.pid);
            let is_opened = desktop.has_opened(&process.unwrap());
            assert_eq!(is_opened, usual == Role::App, "{}", entry.name);
        }
    }
}
