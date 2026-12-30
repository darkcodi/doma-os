//! Connects to the session bus of its owner and hands the open connection to Doma Keys, which is another user and couldn't get
//! there. From then on, the service answers apps by itself, and no program of the owner has a password in its memory that it
//! didn't ask for.
//!
//! With the bus go the files of oo7, which the service can't open either. This program stays until the session ends, and hands over
//! another connection if the service was replaced.

use doma_keys_service::OWNER;
use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags};
use std::fs::File;
use std::io::{IoSlice, Read};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    loop {
        match hand_over() {
            // The service was replaced.
            Ok(true) => {}
            Ok(false) => return ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        }
    }
}

fn hand_over() -> std::io::Result<bool> {
    let missing = |what: &str| std::io::Error::other(format!("There is no {what}."));
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").map_err(|_| missing("session bus"))?;
    let path = address
        .split([';', ','])
        .find_map(|part| part.strip_prefix("unix:path="));
    let bus = UnixStream::connect(path.ok_or_else(|| missing("path to the session bus"))?)?;
    let old: Vec<File> = old()
        .iter()
        .filter_map(|path| File::open(path).ok())
        .take(15)
        .collect();
    let mut service = UnixStream::connect(OWNER)?;
    let files: Vec<BorrowedFd<'_>> = [bus.as_fd()]
        .into_iter()
        .chain(old.iter().map(File::as_fd))
        .collect();
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(16))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    control.push(SendAncillaryMessage::ScmRights(&files));
    rustix::net::sendmsg(
        &service,
        &[IoSlice::new(b"bus\n")],
        &mut control,
        SendFlags::empty(),
    )?;
    service.shutdown(std::net::Shutdown::Write)?;
    drop((bus, old));
    let mut answer = [0; 64];
    let said = service.read(&mut answer)?;
    if !answer[..said].starts_with(b"taken") {
        return Err(std::io::Error::other(
            "Doma Keys didn't take the session bus.",
        ));
    }
    if let Some(socket) = std::env::var_os("NOTIFY_SOCKET") {
        let to = std::os::unix::net::UnixDatagram::unbound()?;
        to.send_to(b"READY=1", socket)?;
    }
    // Nothing more comes, so this is the end of one of the two.
    let _ = service.read(&mut answer);
    Ok(UnixStream::connect(path.unwrap_or_default()).is_ok())
}

fn old() -> Vec<PathBuf> {
    let named = |name| std::env::var_os(name).map(PathBuf::from);
    let data = named("XDG_DATA_HOME").filter(|path| path.is_absolute());
    let data = data.or_else(|| Some(named("HOME")?.join(".local/share")));
    let folder = data
        .map(|data| data.join("keyrings/v1"))
        .unwrap_or_default();
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let files = files.map(|file| file.path());
    files
        .filter(|path| path.extension().is_some_and(|kind| kind == "keyring"))
        .collect()
}
