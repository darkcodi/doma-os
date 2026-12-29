//! The owner's folders as an isolated app sees them: a FUSE folder that asks before it lets something through.
//!
//! `doma-room` mounts it in a namespace of its own, serves it from outside of the room, and binds what is in it to the places where
//! the app expects it:
//!
//! ```text
//! <at>/home        the owner's Home, put together with the app's own
//! <at>/others/0    the first of `Folders::others`, and so on
//! ```
//!
//! ```no_run
//! # use std::{path::Path, sync::Arc};
//! # fn it(at: &Path, folders: doma_room_files::Folders, gate: Arc<dyn doma_permissions::Gate>) -> std::io::Result<()> {
//! let fuse = doma_room_files::mount(at)?; // In the namespace of the room
//! let served = doma_room_files::serve(fuse, folders, gate, Default::default())?; // Anywhere, as the owner
//! # drop(served); Ok(()) }
//! ```

use doma_permissions::{Everywhere, Gate};
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What is put together.
#[derive(Debug, Clone, Default)]
pub struct Folders {
    /// The owner's.
    pub home: PathBuf,
    /// The app's own home, `~/.local/share/doma/rooms/<id>/home`. It is made if it isn't there, with `.config`, `.cache` and
    /// `.local`. The empty folders that the app sees in place of the owner's are beside it, in `empty`.
    pub own: PathBuf,
    /// Places of the owner outside of Home, such as `/run/media/<name>`. They needn't be there yet.
    pub others: Vec<PathBuf>,
}

impl Folders {
    /// What to bind where, for a folder that is mounted at `at`: Home first, then the others.
    pub fn places(&self, at: &Path) -> Vec<(PathBuf, PathBuf)> {
        let home = (at.join("home"), self.home.clone());
        let others = self.others.iter().enumerate();
        let others = others.map(|(n, path)| (at.join("others").join(n.to_string()), path.clone()));
        std::iter::once(home).chain(others).collect()
    }
}

/// Opens `/dev/fuse` and mounts it. Needs a user and mount namespace of its own, and the same PID namespace as the one who serves it.
/// The mount is gone when that namespace is, also after a crash.
pub fn mount(_at: &Path) -> io::Result<OwnedFd> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Serves a mounted folder in threads of its own, until the mount is gone or [`Served`] is dropped. Call it inside of a tokio runtime:
/// the questions wait there.
pub fn serve(
    _fuse: OwnedFd,
    _folders: Folders,
    _gate: Arc<dyn Gate>,
    _everywhere: Everywhere,
) -> io::Result<Served> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Ends with it: whoever still has something open in there gets an error, and open questions are dropped.
pub struct Served {}

impl Served {
    /// The closed folders have changed. Counts from the next look at a name.
    pub fn everywhere(&self, _everywhere: Everywhere) {}

    /// Waits until the mount is gone.
    pub async fn ended(&self) {}
}
