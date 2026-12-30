//! How programs use what Doma Keys keeps, without seeing it where that is possible.
//!
//! - [`agent`]: `ssh`, `git push` and signing of commits. They never see a key.
//! - [`github`]: `gh`, which never sees its token either.
//! - [`cargo`]: `cargo publish`, which gets the token.
//! - [`credential`]: Git over https, which gets it, too.
//! - [`run`]: any command with the values of a project, which it and all that it starts can read.
//! - [`moving`]: the token of `gh`, those of Cargo and a [`.env`](env) go into Doma Keys, and back again.
//! - [`prompt`]: asks somebody at a terminal for something secret.
//!
//! None of it decides anything. That is up to the service, which knows who asks. **Only [`agent`] and [`github`] run beside the service. The
//! others are in programs of the owner,** and everything that they say is only said.

pub mod agent;
pub mod cargo;
pub mod credential;
pub mod env;
#[cfg(feature = "fake")]
pub mod fake;
mod files;
pub mod git;
pub mod github;
pub mod hosts;
pub mod keys;
pub mod moving;
pub mod prompt;
mod proxy;
pub mod run;
pub mod wire;

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;

/// The process at the other end of a socket, held so that its number can't go to another one (Linux 6.5).
pub fn caller(stream: &UnixStream) -> io::Result<OwnedFd> {
    let mut held: libc::c_int = -1;
    let mut size = size_of::<libc::c_int>() as libc::socklen_t;
    let into = std::ptr::from_mut(&mut held).cast();
    // SAFETY: the kernel writes one number of the size that it is told, and a new file descriptor that belongs to nobody else.
    unsafe {
        if libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERPIDFD,
            into,
            &mut size,
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedFd::from_raw_fd(held))
    }
}
