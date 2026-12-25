//! Real devices: what libinput and the outer desktop report becomes [`Input`](crate::seat::Input). Not written yet.
//!
//! # What goes here
//!
//! Only translation and settings of devices. What an event *means* is decided in [`crate::seat`], which is the same for
//! devices, for the nested mode and for `doma screen`.
//!
//! - `libinput.rs`: a function `state, InputEvent<LibinputInputBackend>` that calls `state.input(…)` for every event. Keys are
//!   the kernel's numbers, 8 less than Smithay's `Keycode`. Positions of touch and tablets are on the display the device
//!   belongs to: `event.position_transformed(size)` plus `output.current_location()`.
//! - `devices.rs`: speed, tapping, natural scrolling and so on for each device, and `cursor.visible = false` once there is
//!   no pointer.
//! - Tablets with a pen need `Input::Pen…` in [`crate::seat`], and Smithay's `TabletManagerState` in [`crate::thirdparty`]. The
//!   trait it asks for is there already, in `protocols/cursor.rs`.
//!
//! A device that goes away while a key is held leaves it down: call `state.release_keys()`.
