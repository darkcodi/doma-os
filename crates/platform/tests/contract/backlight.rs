use crate::bus::Bus;
use crate::login::logind;
use crate::mock::Mock;
use crate::{PATIENCE, contract, until};
use doma_platform::Error;
use doma_platform::backlight::{Backlight, BacklightState, FakeBacklight, Screen, SystemBacklight};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

trait World: Sync {
    fn backlight(&self) -> &dyn Backlight;
    /// Somebody uses the keys on the computer.
    fn keys(&self, percent: u8);
    fn deny(&self);
    fn never(&self);
}

contract!(
    changes_the_brightness,
    follows_the_keys,
    never_goes_dark,
    a_refusal_changes_nothing,
    gives_up_on_an_answer_that_never_comes,
);

fn at(percent: u8) -> BacklightState {
    BacklightState {
        screens: vec![Screen {
            id: "fake_backlight".into(),
            percent,
        }],
    }
}

async fn changes_the_brightness(world: &dyn World) {
    let state = world.backlight().state();
    assert_eq!(*state.borrow(), at(60));
    for percent in [35, 100, 1, 99] {
        world
            .backlight()
            .set("fake_backlight", percent)
            .await
            .unwrap();
        assert_eq!(*state.borrow(), at(percent));
    }
    let absent = world.backlight().set("../fake_backlight", 10).await;
    assert!(matches!(absent, Err(Error::NotFound(_))), "{absent:?}");
}

async fn follows_the_keys(world: &dyn World) {
    let mut state = world.backlight().state();
    for percent in [65, 70, 20] {
        world.keys(percent);
        until(&mut state, |s| *s == at(percent)).await;
    }
}

async fn never_goes_dark(world: &dyn World) {
    world.backlight().set("fake_backlight", 0).await.unwrap();
    assert_eq!(*world.backlight().state().borrow(), at(1));
}

async fn a_refusal_changes_nothing(world: &dyn World) {
    world.deny();
    let answer = world.backlight().set("fake_backlight", 20).await;
    assert!(matches!(answer, Err(Error::Denied(_))), "{answer:?}");
    assert_eq!(*world.backlight().state().borrow(), at(60));
}

async fn gives_up_on_an_answer_that_never_comes(world: &dyn World) {
    world.never();
    let answer = world.backlight().set("fake_backlight", 20).await;
    assert!(matches!(answer, Err(Error::Timeout(_))), "{answer:?}");
}

struct Fake(FakeBacklight);

impl Fake {
    async fn new() -> Fake {
        Fake(FakeBacklight::new().patience(PATIENCE))
    }
}

impl World for Fake {
    fn backlight(&self) -> &dyn Backlight {
        &self.0
    }
    fn keys(&self, percent: u8) {
        self.0.keys(percent);
    }
    fn deny(&self) {
        self.0.script().deny();
    }
    fn never(&self) {
        self.0.script().never();
    }
}

/// The adapter with a folder that looks like the kernel's.
struct Real {
    _bus: Bus,
    mock: Mock,
    folder: TempDir,
    backlight: SystemBacklight,
}

fn screen(folder: &Path, name: &str, kind: &str, now: u32, max: u32) {
    let place = folder.join(name);
    fs::create_dir(&place).unwrap();
    for (file, text) in [
        ("type", kind.to_owned()),
        ("max_brightness", max.to_string()),
        ("brightness", now.to_string()),
        ("actual_brightness", now.to_string()),
    ] {
        fs::write(place.join(file), text + "\n").unwrap();
    }
}

impl Real {
    async fn new() -> Real {
        let folder = tempfile::tempdir().unwrap();
        screen(folder.path(), "fake_backlight", "platform", 900, 1500);
        // The same screen, by way of the graphics chip.
        screen(folder.path(), "amdgpu_bl1", "raw", 10, 255);
        Real::with(folder).await
    }

    async fn with(folder: TempDir) -> Real {
        let bus = Bus::start();
        let (mock, _) = logind(Some(folder.path().to_owned())).await;
        mock.start(&bus).await;
        let backlight =
            SystemBacklight::with(&bus.connect().await, Some("3"), folder.path(), PATIENCE).await;
        Real {
            _bus: bus,
            mock,
            folder,
            backlight,
        }
    }
}

impl World for Real {
    fn backlight(&self) -> &dyn Backlight {
        &self.backlight
    }
    fn keys(&self, percent: u8) {
        // The kernel changes both numbers and announces the second one.
        let place = self.folder.path().join("fake_backlight");
        let text = (u32::from(percent) * 15).to_string();
        fs::write(place.join("brightness"), &text).unwrap();
        fs::write(place.join("actual_brightness"), text).unwrap();
    }
    fn deny(&self) {
        self.mock.fail(
            "org.freedesktop.DBus.Error.AccessDenied",
            "Only owner of session may change brightness.",
        );
    }
    fn never(&self) {
        self.mock.never();
    }
}

#[tokio::test]
async fn a_computer_without_a_built_in_screen_has_nothing_to_set() {
    let empty = Real::with(tempfile::tempdir().unwrap()).await;
    assert_eq!(*empty.backlight.state().borrow(), BacklightState::default());

    let broken = tempfile::tempdir().unwrap();
    screen(broken.path(), "zero", "raw", 0, 0);
    fs::create_dir(broken.path().join("empty")).unwrap();
    let broken = Real::with(broken).await;
    assert_eq!(
        *broken.backlight.state().borrow(),
        BacklightState::default()
    );
}

#[tokio::test]
async fn a_virtual_screen_does_not_show_the_real_one() {
    let folder = tempfile::tempdir().unwrap();
    screen(folder.path(), "intel_backlight", "raw", 500, 1000);
    // The bus of a virtual screen has no logind on it.
    let bus = Bus::start();
    let backlight =
        SystemBacklight::with(&bus.connect().await, None, folder.path(), PATIENCE).await;
    assert_eq!(*backlight.state().borrow(), BacklightState::default());
    assert!(backlight.set("intel_backlight", 10).await.is_err());
}
