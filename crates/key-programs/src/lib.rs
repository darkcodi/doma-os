//! How programs use what Doma Keys keeps, without seeing it where that is possible.
//!
//! - [`agent`]: `ssh`, `git push` and signing of commits. They never see a key. [`look`] says what they are about to do, [`hosts`] who a server
//!   is, and [`move_in`] takes the keys out of the files where they are now.
//! - [`github`]: `gh`, which never sees its token either.
//! - [`cargo`]: `cargo publish`, which gets the token.
//! - [`run`]: any command with the values of a project, which it and all that it starts can read.
//!
//! None of it decides anything. That is up to the traits [`agent::Store`] and [`github::Tokens`].

pub mod agent;
pub mod cargo;
#[cfg(feature = "fake")]
pub mod fake;
pub mod git;
mod git_host;
pub mod github;
pub mod hosts;
pub mod keys;
pub mod look;
pub mod move_in;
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
