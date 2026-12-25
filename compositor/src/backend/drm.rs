//! Doma on this computer's displays. Not written yet. A folder `drm/` with this file as its `mod.rs` is fine, too.
//!
//! # What goes here
//!
//! A struct that implements [`Backend`], and [`start`], which opens the session, the graphics card, the
//! displays and the devices.
//!
//! - **Displays.** For each connector make an [`Output`](smithay::output::Output), named by maker, model and serial number as
//!   in the profile. Set it up with [`displays::configure`](crate::displays::configure) and hand it over with
//!   `state.add_display(output)`. Unplugged: `state.remove_display(&output)`. Windows find another display and come back by
//!   themselves.
//! - **Drawing.** `draw` gives `state.elements(renderer, &View::of(output))` to the `DrmCompositor`, with `state.backdrop()`
//!   behind it, and queues the frame unless it is empty. It returns the states from the result. It tells no app anything.
//! - **Ticks.** Answer `true` from [`Backend::ticks`]. On every vblank call `frame_submitted()` and then
//!   `state.tick(&output, time, Kind::Vsync | Kind::HwClock | Kind::HwCompletion)`. When nothing was queued, the core arms a
//!   timer itself if an app waits.
//! - **Devices.** libinput is another source in `state.loop_handle`, see [`crate::input`].
//! - **Pause** (another console, sleep): `state.cancel_input()`, `state.release_keys()`, and return
//!   [`BackendError::Gone`] from `draw`, or remove the displays. **Resume:** `state.redraw_all()`.
//! - **Pictures.** [`picture::take`](crate::picture::take) with the same renderer.
//! - `set_leds`, `switch_console`, `import` and `stop` are part of the trait and only make sense here.
//!
//! Without a graphics card the same list can be drawn with `PixmanRenderer`: everything in [`crate::scene`] is generic over the
//! renderer. The features of Smithay that this needs go into `Cargo.toml`.
//!
//! **Never start it on the owner's computer**, because it would take over the displays. Test it in a virtual machine.

use super::{Backend, BackendError};
use crate::{options::Options, state::State};

pub(super) fn start(_: &mut State, _: &Options) -> Result<Box<dyn Backend>, BackendError> {
    Err(BackendError::Start(
        "This build can't use the displays of this computer yet. Start it with --backend headless."
            .into(),
    ))
}
