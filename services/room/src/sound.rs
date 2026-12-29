//! Sound, the microphone and the camera, over PipeWire. Owned by the worker `desktop`.

use crate::{Extras, Room};
use anyhow::Result;
use std::sync::Arc;

/// Lives as long as the room does.
#[derive(Default)]
pub struct Sound {}

/// Before the room is made. Puts its sockets into [`Room::own_runtime`], or adds them.
pub async fn open(_room: &Arc<Room>, _extras: &mut Extras) -> Result<Sound> {
    Ok(Sound::default())
}
