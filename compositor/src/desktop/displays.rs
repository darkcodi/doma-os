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
        main: false,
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
                .map(|d| {
                    let mut display = in_the_profile(d);
                    display.main = self.displays.main.as_ref() == Some(&display.name);
                    display
                })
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

#[test]
fn startup_keeps_the_main_panel_off_until_the_external_display_is_unplugged() {
    use crate::backend::drm::layout::{Mode, Plugged, Wish};

    let screen = |name: &str| {
        in_the_profile(Display {
            name: name.into(),
            ..Display::default()
        })
    };
    let mut panel = screen("eDP-1");
    panel.main = true;
    panel.on = false;
    let mut hardware = doma_profile::Hardware {
        displays: vec![panel, screen("DP-3")],
        ..Default::default()
    };
    hardware.for_startup();
    let (on, off) = split(hardware.displays);
    let mut wish = Wish::default();
    wish.replace(on, off, None);
    let plugged = ["eDP-1", "DP-3"].map(|name| Plugged {
        name: name.into(),
        built_in: name == "eDP-1",
        size: (0, 0),
        modes: vec![Mode {
            width: 1920,
            height: 1080,
            refresh: 60_000,
            preferred: true,
            interlaced: false,
        }],
    });
    for (screens, expected) in [(&plugged[..], "DP-3"), (&plugged[..1], "eDP-1")] {
        let placed = wish.resolve(screens, false, false);
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].display.name, expected);
    }
}
