//! The first stage of a room: a process that gives itself a network and a view of the disk of its own, and then becomes bubblewrap.
//!
//! Its user namespace has only the owner in it. In there it may make a network card and mount, and nowhere else. Bubblewrap makes
//! another user namespace inside of this one, and the app has no rights over anything that was made here.

use crate::lines::{self, Lines};
use crate::{programs, seccomp, store};
use anyhow::{Context, Result, bail};
use rustix::fs::MemfdFlags;
use rustix::process::Signal;
use rustix::thread::UnshareFlags;
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::ffi::OsString;
use std::fs;
use std::io::{Seek, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where the first stage has its socket to the process outside.
pub const SOCKET: RawFd = 3;
/// Where the first program inside of the room has its own. It comes along through bubblewrap.
pub const INSIDE: RawFd = 4;

/// What [`take`] gets, by the byte in front.
pub const MADE: u8 = b'M';
pub const LISTENER: u8 = b'L';
/// The rest is a sentence about what went wrong.
pub const FAILED: u8 = b'F';

/// What the process outside wants.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Order {
    /// The room has no way out but through the descriptor that this makes.
    pub own_network: bool,
    /// What shows in `/nix/store`. Empty: all of it.
    pub store: Vec<PathBuf>,
    /// Where to put the store together.
    pub store_at: PathBuf,
    /// Where to mount the folder with the owner's files, if there is one.
    pub files_at: Option<PathBuf>,
    /// The kernel refuses what no app needs.
    pub filter: bool,
    /// Other programs are held before they start.
    pub hold: bool,
    pub bubblewrap: PathBuf,
    pub arguments: Vec<OsString>,
}

/// Which descriptors come with [`MADE`], in this order.
#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "kebab-case", default)]
pub struct Made {
    pub network: bool,
    pub files: bool,
}

/// The whole life of the first stage. Returns only if something goes wrong, and has said so to the other side then.
pub fn main() -> i32 {
    // SAFETY: whoever starts this has put a socket there, and nobody else in here knows the number.
    let socket = unsafe { UnixStream::from_raw_fd(SOCKET) };
    let Err(problem) = go(&socket);
    let text = format!("{problem:#}");
    let _ = lines::send_descriptors(&socket, FAILED, &[]);
    let _ = (&socket).write_all(text.as_bytes());
    1
}

fn go(socket: &UnixStream) -> Result<Infallible> {
    close_on_exec(SOCKET, true)?;
    let mut incoming = Lines::default();
    let order: Order = incoming.wait(socket)?.context("Nobody says what to do.")?;
    enter(order.own_network)?;

    let mut made = Made::default();
    let mut descriptors = Vec::new();
    if order.own_network {
        let card = doma_room_net::inside::set_up("room0");
        descriptors.push(card.context("The app can't get a network of its own.")?);
        made.network = true;
    }
    if !order.store.is_empty() {
        fs::create_dir_all(&order.store_at)?;
        let paths = order.store.iter().map(PathBuf::as_path).collect();
        store::lay_out(&paths, &order.store_at)?;
    }
    if let Some(at) = &order.files_at {
        fs::create_dir_all(at)?;
        match doma_room_files::mount(at) {
            Ok(fuse) => {
                descriptors.push(fuse);
                made.files = true;
            }
            // Until that crate can do it.
            Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {}
            Err(e) => return Err(e).context("The app can't get a home folder of its own."),
        }
    }
    lines::send_descriptors(socket, MADE, &descriptors.iter().collect::<Vec<_>>())?;
    lines::send(socket, &made)?;
    drop(descriptors);
    // Somebody has to serve the files before bubblewrap looks at them.
    let arguments: Vec<OsString> = incoming
        .wait(socket)?
        .context("The app isn't wanted any more.")?;

    rustix::thread::set_no_new_privs(true)?;
    let mut command = Command::new(&order.bubblewrap);
    let filter = order.filter.then(filter).transpose()?;
    if let Some(filter) = &filter {
        close_on_exec(filter.as_raw_fd(), false)?;
        command.arg("--seccomp").arg(filter.as_raw_fd().to_string());
    }
    command.args(&order.arguments).args(arguments).env_clear();
    // Nothing but the start of bubblewrap comes after this, because the listener hears of it.
    if order.hold {
        let listener =
            programs::before_bubblewrap().context("Other programs can't be held back.")?;
        if let Some(listener) = listener {
            lines::send_descriptors(socket, LISTENER, &[&listener])?;
        }
    }
    let problem = command.exec();
    bail!("{} doesn't start: {problem}", order.bubblewrap.display());
}

/// Makes the namespaces, and goes there.
fn enter(own_network: bool) -> Result<()> {
    let (uid, gid) = (rustix::process::getuid(), rustix::process::getgid());
    let parent = rustix::process::getppid();
    let mut wanted = UnshareFlags::NEWUSER | UnshareFlags::NEWNS;
    if own_network {
        wanted |= UnshareFlags::NEWNET;
    }
    // SAFETY: this process has one thread, and no descriptor of it is shared.
    unsafe { rustix::thread::unshare_unsafe(wanted) }
        .context("Linux doesn't let the app have a room of its own.")?;
    // The kernel has forgotten this together with the old rights.
    rustix::process::set_parent_process_death_signal(Some(Signal::KILL))?;
    if rustix::process::getppid() != parent {
        bail!("Whoever wanted the app is gone.");
    }
    let (uid, gid) = (uid.as_raw(), gid.as_raw());
    for (file, text) in [
        ("setgroups", "deny".to_owned()),
        ("uid_map", format!("{uid} {uid} 1")),
        ("gid_map", format!("{gid} {gid} 1")),
    ] {
        fs::write(Path::new("/proc/self").join(file), text)
            .with_context(|| format!("The app's room doesn't know its owner ({file})."))?;
    }
    use rustix::mount::{MountPropagationFlags, mount_change};
    // Nothing that is mounted from here on shows outside.
    mount_change(
        "/",
        MountPropagationFlags::REC | MountPropagationFlags::PRIVATE,
    )?;
    Ok(())
}

fn filter() -> Result<OwnedFd> {
    let mut file = fs::File::from(rustix::fs::memfd_create("filter", MemfdFlags::CLOEXEC)?);
    file.write_all(&seccomp::bytes())?;
    file.rewind()?;
    Ok(file.into())
}

pub fn close_on_exec(number: RawFd, on: bool) -> std::io::Result<()> {
    let flags = if on { libc::FD_CLOEXEC } else { 0 };
    // SAFETY: changes a flag of a descriptor, or fails if there is none.
    match unsafe { libc::fcntl(number, libc::F_SETFD, flags) } {
        -1 => Err(std::io::Error::last_os_error()),
        _ => Ok(()),
    }
}
