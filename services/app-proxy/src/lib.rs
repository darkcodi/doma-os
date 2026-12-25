//! The app proxy: third-party apps connect to it, and it connects to the compositor for them. When the compositor is
//! replaced, their connections stay, and their windows are made again on the next one.

pub mod link;
pub mod model;
pub mod protocol;
pub mod wire;
