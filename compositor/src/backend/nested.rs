//! Doma in windows of another desktop, for development and for watching a virtual screen. Not written yet.
//!
//! # What goes here
//!
//! A struct that implements [`Backend`], and [`start`], which makes it. [`headless`](super::headless) is the
//! example to follow: the drawing is the same, only the last step differs.
//!
//! - One window is one display. Make an [`Output`](smithay::output::Output), set it up with
//!   [`displays::configure`](crate::displays::configure) and hand it over with `state.add_display(output)`. A new size of the
//!   window is `configure` and `state.display_changed(&output)`. A window that was closed is `state.remove_display(&output)`,
//!   and after the last one `state.stop()`.
//! - The connection to the outer desktop is a source in `state.loop_handle`. Its callback turns events of pointer, keyboard
//!   and touch into [`Input`](crate::seat::Input) with [`crate::input`], and calls `state.input(…)`. Positions count on the
//!   whole desktop, so add `output.current_location()`. When the window loses the keyboard, call `state.release_keys()`.
//! - The outer desktop's frame callback is the tick. Answer `true` from [`Backend::ticks`], and call
//!   `state.tick(&output, state.clock.now(), Kind::empty())` when it comes. Ask for a callback only together with a picture,
//!   or it never rests.
//! - Close button and shortcuts of the outer desktop stay with the outer desktop.
//!
//! **Never test it on the owner's desktop.** Start a headless Doma, take its `state.app_socket`, and open the window there.

use super::{Backend, BackendError};
use crate::{options::Options, state::State};

pub(super) fn start(_: &mut State, _: &Options) -> Result<Box<dyn Backend>, BackendError> {
    Err(BackendError::Start(
        "This build can't open Doma in a window yet. Start it with --backend headless.".into(),
    ))
}
