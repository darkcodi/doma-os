//! Other programs: holding each one before it starts, and noting what was started. Owned by the worker `programs`.

use crate::{Extras, Room};
use anyhow::Result;
use std::io;
use std::os::fd::OwnedFd;
use std::sync::Arc;

/// Lives as long as the room does.
#[derive(Default)]
pub struct Programs {}

/// Before the room is made. Adds the programs that stand in for others to [`Extras::path`], and the socket that they talk to.
pub async fn open(_room: &Arc<Room>, _extras: &mut Extras) -> Result<Programs> {
    Ok(Programs::default())
}

/// In the process that is about to become bubblewrap, right before that. It has only one thread, and no rights outside of its own
/// namespaces. Puts the filter for `execve` on it and returns the listener, which goes to [`Programs::listen`].
///
/// `no_new_privs` is set already.
pub fn before_bubblewrap() -> io::Result<Option<OwnedFd>> {
    Ok(None)
}

impl Programs {
    /// Answers for the listener. The first programs that it hears of are bubblewrap and `doma-room inside`, see [`crate::inside`].
    /// Bubblewrap doesn't go on before somebody answers.
    pub fn listen(&self, _room: Arc<Room>, _listener: OwnedFd) {}
}
