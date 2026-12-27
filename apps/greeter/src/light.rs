//! The keys for the brightness, before anybody has signed in. Nobody types a password on a screen that is too dark to see. The
//! session has the taskbar for this. There is no sound yet, and the kernel turns the radios by itself.

use doma_platform::backlight::{Backlight, SystemBacklight, next_brightness};
use doma_platform::keyboard_light::{KeyboardLight, SystemKeyboardLight};
use doma_toolkit::{Key, KeyPress};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Screen {
        up: bool,
    },
    Keyboard {
        up: bool,
    },
    /// The only key for the light of the keyboard: brighter each time, and then off.
    NextKeyboard,
}

impl Step {
    /// By the X symbol of the key.
    pub fn of(press: &KeyPress) -> Option<Step> {
        Some(match press.key {
            Key::Other(0x1008_ff02) => Step::Screen { up: true },
            Key::Other(0x1008_ff03) => Step::Screen { up: false },
            Key::Other(0x1008_ff05) => Step::Keyboard { up: true },
            Key::Other(0x1008_ff06) => Step::Keyboard { up: false },
            // It would only blink while it is held.
            Key::Other(0x1008_ff04) if !press.repeat => Step::NextKeyboard,
            _ => return None,
        })
    }
}

/// Without such a light, or without the right to change it, nothing happens. The next press tries again.
pub async fn go(step: Step) {
    let Ok(bus) = zbus::Connection::system().await else {
        return;
    };
    let session = std::env::var("XDG_SESSION_ID").ok();
    match step {
        Step::Screen { up } => {
            screens(&SystemBacklight::start(&bus, session.as_deref()).await, up).await
        }
        step => {
            keyboard(
                &SystemKeyboardLight::start(&bus, session.as_deref()).await,
                step,
            )
            .await
        }
    }
}

async fn screens(light: &dyn Backlight, up: bool) {
    let screens = light.state().borrow().screens.clone();
    for screen in screens {
        if let Some(next) = next_brightness(screen.percent, up)
            && let Err(e) = light.set(&screen.id, next).await
        {
            tracing::warn!("{e}");
        }
    }
}

async fn keyboard(light: &dyn KeyboardLight, step: Step) {
    let Some(now) = *light.state().borrow() else {
        return;
    };
    let next = match step {
        Step::Keyboard { up } => now.beside(up),
        _ => now.next(),
    };
    if let Err(e) = light.set(next).await {
        tracing::warn!("{e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_platform::backlight::FakeBacklight;
    use doma_platform::keyboard_light::FakeKeyboardLight;
    use doma_toolkit::Mods;

    #[tokio::test]
    async fn keys_change_the_light_one_step_at_a_time() {
        let press = |symbol| KeyPress::new(Key::Other(symbol), Mods::NONE);
        assert_eq!(
            Step::of(&press(0x1008_ff02)),
            Some(Step::Screen { up: true })
        );
        assert_eq!(Step::of(&press(0x1008_ff1b)), None, "nothing opens here");
        let screen = FakeBacklight::new();
        screens(&screen, true).await;
        assert_eq!(screen.state().borrow().screens[0].percent, 70);
        let keys = FakeKeyboardLight::new();
        for level in [1, 2, 0] {
            keyboard(&keys, Step::NextKeyboard).await;
            assert_eq!(keys.state().borrow().unwrap().level, level);
        }
    }
}
