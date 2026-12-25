//! `wp_presentation`: when a picture was on the screen. Used by video players to keep sound and picture together.
//!
//! There is nothing to handle here. [`State::tick`] answers with the times of the display, which Smithay's
//! `PresentationState` has announced as `CLOCK_MONOTONIC`.
//!
//! [`State::tick`]: crate::state::State::tick
