use crate::bus::Bus;
use crate::login::logind;
use crate::mock::Mock;
use crate::{PATIENCE, contract, until};
use doma_platform::Error;
use doma_platform::keyboard_light::{FakeKeyboardLight, KeyboardLight, Light, SystemKeyboardLight};
use std::fs;
use tempfile::TempDir;

trait World: Sync {
    fn light(&self) -> &dyn KeyboardLight;
    /// The keyboard changes it by itself, as with `Fn+Space` on a ThinkPad.
    fn keys(&self, level: u32);
    fn deny(&self);
}

contract!(
    changes_the_light,
    follows_the_keyboard,
    a_refusal_changes_nothing
);

fn at(level: u32) -> Option<Light> {
    Some(Light { level, most: 2 })
}

async fn changes_the_light(world: &dyn World) {
    let state = world.light().state();
    assert_eq!(*state.borrow(), at(0));
    for (wanted, level) in [(1, 1), (2, 2), (9, 2), (0, 0)] {
        world.light().set(wanted).await.unwrap();
        assert_eq!(*state.borrow(), at(level));
    }
}

async fn follows_the_keyboard(world: &dyn World) {
    let mut state = world.light().state();
    for level in [1, 2, 0] {
        world.keys(level);
        until(&mut state, |s| *s == at(level)).await;
    }
}

async fn a_refusal_changes_nothing(world: &dyn World) {
    world.deny();
    let answer = world.light().set(1).await;
    assert!(matches!(answer, Err(Error::Denied(_))), "{answer:?}");
    assert_eq!(*world.light().state().borrow(), at(0));
}

struct Fake(FakeKeyboardLight);

impl Fake {
    async fn new() -> Fake {
        Fake(FakeKeyboardLight::new())
    }
}

impl World for Fake {
    fn light(&self) -> &dyn KeyboardLight {
        &self.0
    }
    fn keys(&self, level: u32) {
        self.0.keys(level);
    }
    fn deny(&self) {
        self.0.script().deny();
    }
}

/// The adapter with a folder that looks like the kernel's.
struct Real {
    _bus: Bus,
    mock: Mock,
    folder: TempDir,
    light: SystemKeyboardLight,
}

const NAME: &str = "tpacpi::kbd_backlight";

impl Real {
    async fn new() -> Real {
        let folder = tempfile::tempdir().unwrap();
        // The second one is a sign on a key and no light to type by.
        for (name, most) in [(NAME, 2), ("platform::micmute", 1)] {
            let place = folder.path().join(name);
            fs::create_dir(&place).unwrap();
            fs::write(place.join("max_brightness"), format!("{most}\n")).unwrap();
            for file in ["brightness", "brightness_hw_changed"] {
                fs::write(place.join(file), "0\n").unwrap();
            }
        }
        let bus = Bus::start();
        let (mock, _) = logind(Some(folder.path().to_owned())).await;
        mock.start(&bus).await;
        let system = bus.connect().await;
        let light = SystemKeyboardLight::with(&system, Some("3"), folder.path(), PATIENCE).await;
        Real {
            _bus: bus,
            mock,
            folder,
            light,
        }
    }
}

impl World for Real {
    fn light(&self) -> &dyn KeyboardLight {
        &self.light
    }
    fn keys(&self, level: u32) {
        // This driver knows nothing of it in `brightness`.
        let place = self.folder.path().join(NAME);
        fs::write(place.join("brightness_hw_changed"), format!("{level}\n")).unwrap();
    }
    fn deny(&self) {
        self.mock.fail(
            "org.freedesktop.DBus.Error.AccessDenied",
            "Only owner of session may change brightness.",
        );
    }
}
