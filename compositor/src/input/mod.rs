//! Real devices: what libinput reports becomes [`Input`](crate::seat::Input).
//!
//! Only translation and settings of devices. What an event *means* is decided in [`crate::seat`], which is the same for
//! devices, for the nested mode and for `doma screen`.
//!
//! | File | Job |
//! | --- | --- |
//! | [`translate`] | One event becomes one [`Input`](crate::seat::Input), or a few |
//! | [`devices`] | Speed, tapping, direction of scrolling, the lights on keyboards |
//!
//! [`crate::backend::drm`] opens libinput, because devices belong to the same session as displays. The nested mode gets its
//! events from the desktop around it and speaks [`Input`](crate::seat::Input) itself.

pub mod devices;
pub mod translate;
