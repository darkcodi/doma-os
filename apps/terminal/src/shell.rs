//! A program in a terminal of its own: how it starts, where it is, and what runs in it.

use std::{
    ffi::OsStr,
    fs, io,
    os::{
        fd::{AsFd, OwnedFd},
        unix::{fs::PermissionsExt, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use crate::who::{Facts, Seen};
use rustix::{
    fs::{Mode, OFlags},
    process::{Pid, PidfdFlags, Signal},
    pty::OpenptFlags,
    termios::Winsize,
};

/// What to run, and where.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Order {
    /// The program and its arguments. The person's own shell if there is none.
    pub command: Vec<String>,
    pub folder: Option<PathBuf>,
}

/// How many cells there are, and how large one is in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Room {
    pub columns: usize,
    pub rows: usize,
    pub cell: (u16, u16),
}

impl Room {
    fn for_kernel(self) -> Winsize {
        let count = |cells: usize| cells.min(u16::MAX.into()) as u16;
        Winsize {
            ws_row: count(self.rows),
            ws_col: count(self.columns),
            ws_xpixel: count(self.columns).saturating_mul(self.cell.0),
            ws_ypixel: count(self.rows).saturating_mul(self.cell.1),
        }
    }
}

/// The program, and our end of its terminal.
pub struct Shell {
    pub terminal: OwnedFd,
    /// Can be read once the program has ended.
    pub ended: OwnedFd,
    child: Child,
}

/// What the program is told about this terminal.
///
/// `xterm-256color` is known on every computer that somebody can sign in to with SSH, and this terminal does what is
/// written there. One of our own would do a little more, and break `vim`, `less` and `htop` wherever nobody has
/// installed it. What goes beyond it, such as all colors, programs ask for in other ways.
const TERM: &str = "xterm-256color";

impl Shell {
    pub fn start(order: &Order, room: Room) -> io::Result<Shell> {
        let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
        let terminal = rustix::pty::openpt(flags)?;
        rustix::pty::grantpt(&terminal)?;
        rustix::pty::unlockpt(&terminal)?;
        rustix::termios::tcsetwinsize(&terminal, room.for_kernel())?;
        let name = rustix::pty::ptsname(&terminal, Vec::new())?;
        let flags = OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC;
        let inside = rustix::fs::open(name, flags, Mode::empty())?;
        let mut modes = rustix::termios::tcgetattr(&inside)?;
        // Backspace deletes a whole letter and not one byte of it.
        modes.input_modes |= rustix::termios::InputModes::IUTF8;
        rustix::termios::tcsetattr(&inside, rustix::termios::OptionalActions::Now, &modes)?;

        let own = shell_of_person();
        let mut command = match order.command.split_first() {
            Some((program, rest)) => {
                let mut command = Command::new(program);
                command.args(rest);
                command
            }
            None => Command::new(&own),
        };
        let home = std::env::home_dir();
        let folder = order
            .folder
            .iter()
            .chain(&home)
            .find(|folder| folder.is_dir());
        if let Some(folder) = folder {
            command.current_dir(folder).env("PWD", folder);
        }
        command
            .env("TERM", TERM)
            .env("COLORTERM", "truecolor")
            .env("SHELL", &own)
            .stdin(Stdio::from(inside.try_clone()?))
            .stdout(Stdio::from(inside.try_clone()?))
            .stderr(Stdio::from(inside));
        // They belong to this window, or to a terminal that this one was started from.
        for name in [
            "XDG_ACTIVATION_TOKEN",
            "DESKTOP_STARTUP_ID",
            "TERMINFO",
            "TERMCAP",
            "COLUMNS",
            "LINES",
            "WINDOWID",
            "TERM_PROGRAM",
            "TERM_PROGRAM_VERSION",
            "TERM_SESSION_ID",
            "VTE_VERSION",
            "TMUX",
            "STY",
        ] {
            command.env_remove(name);
        }
        // SAFETY: Between fork and exec, only these system calls are made, which are allowed there.
        unsafe {
            command.pre_exec(|| {
                // Whoever started this window may ignore some, and programs would inherit it: `Ctrl+C` would do nothing.
                for signal in [
                    libc::SIGHUP,
                    libc::SIGINT,
                    libc::SIGQUIT,
                    libc::SIGPIPE,
                    libc::SIGALRM,
                    libc::SIGTERM,
                    libc::SIGCHLD,
                    libc::SIGCONT,
                    libc::SIGTSTP,
                    libc::SIGTTIN,
                    libc::SIGTTOU,
                ] {
                    libc::signal(signal, libc::SIG_DFL);
                }
                // When memory runs out, what runs in here ends before other apps, and those before the desktop. Whoever fills it is
                // usually a build.
                let mark = c"/proc/self/oom_score_adj";
                let mark = rustix::fs::open(mark, OFlags::WRONLY | OFlags::CLOEXEC, Mode::empty());
                let _ = mark.and_then(|mark| rustix::io::write(&mark, b"400"));
                rustix::process::setsid()?;
                rustix::process::ioctl_tiocsctty(rustix::stdio::stdin())?;
                Ok(())
            });
        }
        let child = command.spawn()?;
        let ended = rustix::process::pidfd_open(Pid::from_child(&child), PidfdFlags::NONBLOCK)?;
        let flags = rustix::fs::fcntl_getfl(&terminal)?;
        rustix::fs::fcntl_setfl(&terminal, flags | OFlags::NONBLOCK)?;
        Ok(Shell {
            terminal,
            ended,
            child,
        })
    }

    pub fn resize(&self, room: Room) {
        if let Err(error) = rustix::termios::tcsetwinsize(&self.terminal, room.for_kernel()) {
            tracing::debug!("the terminal keeps its size: {error}");
        }
    }

    /// How it ended. `None` if a signal stopped it, or if it hasn't ended.
    pub fn code(&mut self) -> Option<i32> {
        self.child.try_wait().ok()??.code()
    }

    pub fn inside(&self) -> io::Result<Inside> {
        Ok(Inside {
            terminal: self.terminal.try_clone()?,
            first: Pid::from_child(&self.child),
        })
    }
}

impl Drop for Shell {
    /// As when a window closes: everybody in there hears of it, and nobody is left behind as a zombie.
    fn drop(&mut self) {
        // Whoever stays in spite of that writes to nobody, and is told so. Otherwise it would wait for ever.
        if let Ok(nothing) = fs::File::open("/dev/null") {
            self.terminal = nothing.into();
        }
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        let _ = rustix::process::kill_process_group(Pid::from_child(&self.child), Signal::HUP);
        let _ = self.child.wait();
    }
}

/// Asks the kernel what is going on in a terminal.
#[derive(Debug)]
pub struct Inside {
    terminal: OwnedFd,
    first: Pid,
}

impl Inside {
    /// The program that was started here, usually a shell.
    pub fn first(&self) -> u32 {
        self.first.as_raw_nonzero().get() as u32
    }

    /// The program that has the keyboard, if that isn't a shell that waits for a command.
    pub fn busy_with(&self) -> Option<String> {
        let front = self.front();
        let name = name_of(front)?;
        if front == self.first && is_shell(&name) {
            // One that runs a script or a line does so with programs of its own.
            return name_of(last_child(front)?);
        }
        Some(name)
    }

    /// Whether it is root, or on another computer.
    pub fn who(&self, facts: &Facts) -> Seen {
        let raw = |pid: Pid| pid.as_raw_nonzero().get();
        facts.who(raw(self.first), raw(self.front()))
    }

    /// The folder in which the program in front works.
    pub fn folder(&self) -> Option<PathBuf> {
        let folder = |pid: Pid| fs::read_link(format!("/proc/{}/cwd", pid.as_raw_nonzero())).ok();
        // Nobody may ask that about a program of somebody else, such as one that `sudo` started.
        let folder = folder(self.front()).or_else(|| folder(self.first))?;
        folder.is_dir().then_some(folder)
    }

    fn front(&self) -> Pid {
        rustix::termios::tcgetpgrp(self.terminal.as_fd()).unwrap_or(self.first)
    }
}

/// As `/proc` writes it. While a process ends, its group is already -1.
fn pid(text: &str) -> Option<Pid> {
    Pid::from_raw(text.parse().ok().filter(|pid| *pid > 0)?)
}

/// Follows a shell to what it runs. A shell without a prompt doesn't give its programs a group of their own.
fn last_child(of: Pid) -> Option<Pid> {
    let mut last = None;
    let mut at = of;
    // Deeper than that, nobody can say what the person means.
    for _ in 0..4 {
        let own = at.as_raw_nonzero();
        let children = fs::read_to_string(format!("/proc/{own}/task/{own}/children")).ok()?;
        let front = |child: &Pid| {
            let stat = fs::read_to_string(format!("/proc/{}/stat", child.as_raw_nonzero())).ok()?;
            let rest = stat.rsplit_once(')')?.1;
            // The state, the parent, the group.
            pid(rest.split_whitespace().nth(2)?)
        };
        let next = children
            .split_whitespace()
            .filter_map(pid)
            .rfind(|child| front(child) == Some(of));
        let Some(next) = next else { break };
        last = Some(next);
        at = next;
    }
    last
}

fn name_of(pid: Pid) -> Option<String> {
    let place = format!("/proc/{}", pid.as_raw_nonzero());
    let short = fs::read_to_string(format!("{place}/comm")).ok()?;
    let line = fs::read(format!("{place}/cmdline")).unwrap_or_default();
    Some(called(short.trim_end(), &line)).filter(|name| !name.is_empty())
}

/// The kernel cuts names after 15 letters. How it was called has all of them.
pub fn called(short: &str, line: &[u8]) -> String {
    let called = line.split(|byte| *byte == 0).next().unwrap_or_default();
    let called = String::from_utf8_lossy(called);
    let called = called
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .trim_start_matches('-');
    let name = if called.starts_with(short) {
        called
    } else {
        short
    };
    crate::words::plain(name, 40)
}

/// Whether a program in front may have a shell in it that gets what somebody types: on another computer, as somebody else, or
/// in a container.
pub fn leads_to_shell(name: &str) -> bool {
    is_shell(name)
        || is_many(name)
        || [
            "ssh",
            "mosh",
            "mosh-client",
            "sudo",
            "su",
            "doas",
            "run0",
            "pkexec",
            "docker",
            "podman",
            "distrobox",
            "toolbox",
            "machinectl",
            "nsenter",
            "script",
        ]
        .contains(&name)
}

/// Whether it has several terminals in it, and so always looks like a program that fills the screen.
pub fn is_many(name: &str) -> bool {
    ["tmux", "tmux: client", "screen", "zellij"].contains(&name)
}

pub fn is_shell(name: &str) -> bool {
    let known = [
        "sh", "bash", "zsh", "fish", "dash", "ash", "ksh", "mksh", "nu", "elvish", "xonsh",
        "brush", "tcsh", "csh",
    ];
    known.contains(&name) || shell_of_person().file_name() == Some(OsStr::new(name))
}

/// What the person has chosen for this account.
fn shell_of_person() -> PathBuf {
    let usable = |path: &PathBuf| {
        let is_program = |path: &Path| {
            fs::metadata(path)
                .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
        };
        path.is_absolute() && is_program(path)
    };
    let named = std::env::var_os("SHELL").map(PathBuf::from).filter(usable);
    let of_account = || {
        let own = rustix::process::getuid().as_raw().to_string();
        let accounts = fs::read_to_string("/etc/passwd").ok()?;
        let account = accounts
            .lines()
            .find(|line| line.split(':').nth(2) == Some(&own))?;
        account.rsplit(':').next().map(PathBuf::from).filter(usable)
    };
    named
        .or_else(of_account)
        .unwrap_or_else(|| "/bin/sh".into())
}
