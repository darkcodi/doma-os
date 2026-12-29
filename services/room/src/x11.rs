//! An X server of its own for each app that needs one. Owned by the worker `desktop`.

use crate::{Extras, Room};
use anyhow::Result;
use std::sync::Arc;

/// Lives as long as the room does.
#[derive(Default)]
pub struct X11 {}

/// Before the room is made. Adds the socket and `DISPLAY`.
///
/// `wayland` is a socket for apps in a room, outside of it. See [`crate::wayland`].
pub async fn open(
    _room: &Arc<Room>,
    _wayland: Option<&std::path::Path>,
    _extras: &mut Extras,
) -> Result<X11> {
    Ok(X11::default())
}
