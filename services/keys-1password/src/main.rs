//! See `lib.rs`. systemd starts it when the service of Doma Keys connects, and it ends with that connection.

use doma_keys_1password::{Op, Program};
use doma_one_password::app::{App, Ways};
use doma_one_password::serve;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::net::UnixListener;

fn main() -> io::Result<()> {
    // Everything that is at 1Password goes through here.
    let _ = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable);
    doma_log::start("warn,doma=info");
    let listener = from_systemd()?;
    let folder = std::env::var_os("RUNTIME_DIRECTORY");
    let folder = folder.ok_or_else(|| io::Error::other("systemd makes its folder"))?;
    // One service, and one connection. The next one starts this anew, and nothing of the last one is left.
    let (stream, _) = listener.accept()?;
    let op = Op::new(Program::of_the_unit(), folder.into(), Some(&stream));
    let done = serve(&stream, &mut Ways::new(App::new(&stream), op));
    if let Err(why) = done {
        tracing::info!("The service has hung up: {why}");
    }
    // systemd ends what `op` has left behind, and takes the folder away.
    Ok(())
}

fn from_systemd() -> io::Result<UnixListener> {
    if std::env::var("LISTEN_FDS").as_deref() != Ok("1") {
        return Err(io::Error::other("systemd starts it, with its socket"));
    }
    // SAFETY: systemd hands over this one, and nothing else in this program has touched it yet.
    let listener = unsafe { OwnedFd::from_raw_fd(3) };
    rustix::io::fcntl_setfd(&listener, rustix::io::FdFlags::CLOEXEC)?;
    Ok(listener.into())
}
