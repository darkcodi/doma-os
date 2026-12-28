//! Displays, for Control Panel and the profile. Trying a layout and the countdown are in [`crate::backend`].

use doma_desktop::ToProgram;
use doma_screens::protocol::Display;

use crate::state::State;

/// The displays that should be on, and the names of the others. The profile knows both, the backend only those that are on.
pub(super) fn split(displays: Vec<doma_profile::Display>) -> (Vec<Display>, Vec<String>) {
    let (on, off): (Vec<_>, Vec<_>) = displays.into_iter().partition(|display| display.on);
    let on = on
        .into_iter()
        .map(|display| Display {
            name: display.name,
            width: display.width,
            height: display.height,
            scale: display.scale,
            rotation: display.rotation,
            refresh: display.refresh,
            x: display.x,
            y: display.y,
        })
        .collect();
    (on, off.into_iter().map(|display| display.name).collect())
}

fn in_the_profile(display: Display) -> doma_profile::Display {
    doma_profile::Display {
        name: display.name,
        on: true,
        x: display.x,
        y: display.y,
        width: display.width,
        height: display.height,
        refresh: display.refresh,
        scale: display.scale,
        rotation: display.rotation,
    }
}

impl State {
    /// The displays that are on, and everything that is plugged in.
    pub(super) fn describe_displays(&mut self) -> ToProgram {
        let left = self.displays_on_trial();
        ToProgram::Displays {
            list: self
                .displays
                .described()
                .into_iter()
                .map(in_the_profile)
                .collect(),
            unconfirmed: left.is_some(),
            // Rounded up: nobody should be shown a zero while there is time.
            seconds: left.map(|left| left.as_secs_f64().ceil() as u32),
            screens: self.screens(),
            projection: self.projection(),
            copies: self.displays.copies().map(|copy| copy.name()).collect(),
            was: self.projection_before_trial(),
        }
    }
}
