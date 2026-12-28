//! **Everything that can end programs or load a kernel.** Nothing else in this app does.
//!
//! - It takes a [`Consent`], and there is only one after the tick at "I have saved my work" and the click on **Start Doma**.
//! - [`Real`] is only made by `main.rs`, in a packaged app and never on a virtual screen. Tests have the stand-ins in
//!   `fake.rs`. **Never run it on a computer that somebody works on.**

use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

/// Somebody has saved their work and wants this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Consent(());

impl Consent {
    pub fn given(has_saved: bool, clicked_start: bool) -> Option<Consent> {
        (has_saved && clicked_start).then_some(Consent(()))
    }
}

/// What only root can do.
pub trait Power: Send + Sync {
    /// Shows the image in a file, which begins `offset` bytes after the start, as a folder. It can only be read.
    fn mount(&self, file: &Path, offset: u64, size: u64, at: &Path) -> io::Result<()>;
    fn unmount(&self, at: &Path) -> io::Result<()>;
    /// Puts Doma into memory. From then on, the next restart starts it.
    fn load(&self, yes: &Consent, kernel: &Path, archive: &Path, words: &str) -> io::Result<()>;
    /// Takes it out again, so that a restart is a restart.
    fn unload(&self) -> io::Result<()>;
    /// Waits until this process has ended. The first one of a session ends with it, whatever else goes on.
    fn wait_for_end(&self, process: u32) -> io::Result<()>;
    /// Ends all programs and starts what was loaded.
    fn hand_over(&self, yes: &Consent) -> io::Result<()>;
}

/// What the person at the computer can do.
pub trait Session: Send + Sync {
    /// Whether this desktop can sign out in its normal way, in which programs may ask about unsaved work. Then this is the
    /// first process of the session, which ends when all of that is over.
    fn can_sign_out(&self) -> Option<u32>;
    fn sign_out(&self, yes: &Consent) -> io::Result<()>;
    /// Restarts into the settings of the firmware. It was asked before.
    fn restart_into_settings(&self, yes: &Consent) -> io::Result<()>;
}

/// This computer.
pub struct Real(());

impl Real {
    /// `None` on a virtual screen, and in anything that no package was made of.
    pub fn new() -> Option<Real> {
        let is_packaged = std::env::var_os("DOMA_TRY").is_some();
        let is_pretended = std::env::var_os("DOMA_SCREEN").is_some();
        (is_packaged && !is_pretended && !cfg!(test)).then_some(Real(()))
    }
}

/// Runs a program to its end. What it says is the error.
fn run(command: &mut Command) -> io::Result<String> {
    let name = command.get_program().display().to_string();
    let done = command.stdin(Stdio::null()).output();
    let done = done.map_err(|error| io::Error::new(error.kind(), format!("{name}: {error}")))?;
    if done.status.success() {
        return Ok(String::from_utf8_lossy(&done.stdout).trim().to_owned());
    }
    let said = String::from_utf8_lossy(&done.stderr);
    let said = said.lines().last().unwrap_or("it says nothing");
    Err(io::Error::other(format!("{name}: {said}")))
}

impl Power for Real {
    fn mount(&self, file: &Path, offset: u64, size: u64, at: &Path) -> io::Result<()> {
        let options = format!("ro,loop,nosuid,nodev,noexec,offset={offset},sizelimit={size}");
        let mut mount = Command::new("mount");
        mount
            .args(["-t", "iso9660", "-o", &options])
            .arg(file)
            .arg(at);
        run(&mut mount).map(drop)
    }

    fn unmount(&self, at: &Path) -> io::Result<()> {
        run(Command::new("umount").arg(at)).map(drop)
    }

    fn load(&self, _: &Consent, kernel: &Path, archive: &Path, words: &str) -> io::Result<()> {
        let mut initrd = std::ffi::OsString::from("--initrd=");
        initrd.push(archive);
        let mut kexec = Command::new("kexec");
        kexec.args(["--kexec-file-syscall", "--load"]).arg(kernel);
        kexec.arg(initrd).arg(format!("--command-line={words}"));
        run(&mut kexec).map(drop)
    }

    fn unload(&self) -> io::Result<()> {
        run(Command::new("kexec").args(["--kexec-file-syscall", "--unload"])).map(drop)
    }

    fn wait_for_end(&self, process: u32) -> io::Result<()> {
        let none = || io::Error::from(io::ErrorKind::InvalidInput);
        let process = i32::try_from(process).ok().and_then(Pid::from_raw);
        let process = match pidfd_open(process.ok_or_else(none)?, PidfdFlags::empty()) {
            Ok(process) => process,
            Err(Errno::SRCH) => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        // It can be read from once it has ended.
        let mut ended = [PollFd::new(&process, PollFlags::IN)];
        while let Err(error) = poll(&mut ended, None) {
            if error != Errno::INTR {
                return Err(error.into());
            }
        }
        Ok(())
    }

    fn hand_over(&self, _: &Consent) -> io::Result<()> {
        run(Command::new("systemctl").arg("kexec")).map(drop)
    }
}

/// How a desktop signs out: a name on the bus that says that it is there, and what to call.
struct Way {
    is_there: &'static str,
    call: &'static [&'static str],
}

const WAYS: [Way; 2] = [
    // KDE asks every window to close.
    Way {
        is_there: "org.kde.ksmserver",
        call: &[
            "org.kde.Shutdown",
            "/Shutdown",
            "org.kde.Shutdown",
            "logout",
        ],
    },
    // GNOME and its relatives. 1: without a question of their own, but programs with unsaved work can still say so.
    Way {
        is_there: "org.gnome.SessionManager",
        call: &[
            "org.gnome.SessionManager",
            "/org/gnome/SessionManager",
            "org.gnome.SessionManager",
            "Logout",
            "u",
            "1",
        ],
    },
];

fn way() -> Option<&'static Way> {
    WAYS.iter().find(|way| {
        let mut busctl = Command::new("busctl");
        busctl.args(["--user", "call", "org.freedesktop.DBus"]);
        busctl.args(["/org/freedesktop/DBus", "org.freedesktop.DBus"]);
        busctl.args(["NameHasOwner", "s", way.is_there]);
        run(&mut busctl).is_ok_and(|said| said == "b true")
    })
}

impl Session for Real {
    fn can_sign_out(&self) -> Option<u32> {
        way()?;
        // The session with the display, whatever this program was started from.
        let show = |what: &str, which: &str, property: &str| {
            let mut loginctl = Command::new("loginctl");
            run(loginctl.args([what, which, "--value", "--property", property])).ok()
        };
        let user = rustix::process::getuid().as_raw().to_string();
        let session = show("show-user", &user, "Display").filter(|name| !name.is_empty())?;
        show("show-session", &session, "Leader")?.parse().ok()
    }

    fn sign_out(&self, _: &Consent) -> io::Result<()> {
        let way = way().ok_or(io::ErrorKind::NotFound)?;
        // Nobody waits for the answer: it may only come once every program has closed.
        let mut busctl = Command::new("busctl");
        busctl.args(["--user", "--expect-reply=no", "call"]);
        run(busctl.args(way.call)).map(drop)
    }

    fn restart_into_settings(&self, _: &Consent) -> io::Result<()> {
        run(Command::new("systemctl").args(["reboot", "--firmware-setup"])).map(drop)
    }
}
