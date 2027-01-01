//! Click the real drop-downs with a stand-in for the taskbar and a profile in a temporary folder.

use super::tests::Screen;
use crate::testing::Fake;
use doma_taskbar::model::{apps::Icon, tray::Picture};
use doma_taskbar::tray_icons::{Place, Row};

const APP: &str = "settings.tray-icons.choice.app.TelegramDesktop";
const KEYS: &str = "settings.tray-icons.choice.app.KeePassXC";
const CUP: &str = "settings.tray-icons.choice.tray.awake";
const BLUETOOTH: &str = "settings.tray-icons.choice.tray.bluetooth";
const BELL: &str = "settings.tray-icons.choice.taskbar.missed";
const BATTERY: &str = "settings.tray-icons.choice.tray.battery";
const OK: &str = "settings.tray-icons.ok";
const DEFAULTS: &str = "settings.tray-icons.defaults";
const CANCEL: &str = "settings.sheet.close";

fn with_apps() -> Fake {
    let fake = Fake::new();
    fake.world().tray_icons = [
        ("app.TelegramDesktop", "Telegram", "telegram"),
        ("app.KeePassXC", "KeePassXC", "keepassxc"),
    ]
    .map(|(key, name, icon)| Row {
        key: key.into(),
        name: name.into(),
        picture: Picture::Icon(Icon::look(icon)),
        place: Place::Tray,
    })
    .into();
    fake
}

#[test]
fn app_and_system_icons_are_saved_together_only_on_ok() {
    let fake = with_apps();
    let mut screen = Screen::at(fake.clone(), "doma:settings/tray-icons");
    assert_eq!(screen.app.windows()[0].title, "Tray Icons");
    assert_eq!(screen.name(APP), "Telegram");
    assert_eq!(screen.value(APP), "In the tray");
    screen.choose(KEYS, &format!("{KEYS}.2"));
    screen.choose(CUP, &format!("{CUP}.1"));
    screen.choose(BLUETOOTH, &format!("{BLUETOOTH}.1"));
    assert_eq!(screen.value(KEYS), "Hidden");
    assert_eq!(screen.value(CUP), "Behind the arrow");
    screen.pictures("tray-icons");
    screen.choose(APP, &format!("{APP}.2"));
    screen.choose(BELL, &format!("{BELL}.2"));
    screen.app.scroll("settings.tray-icons.list", 10000.0);
    screen.choose(BATTERY, &format!("{BATTERY}.2"));
    assert!(fake.sent("apply").is_empty());
    screen.click(OK);
    assert!(screen.app.has_quit());
    assert_eq!(fake.sent("apply").len(), 1);

    // Control Panel can still bring a hidden app back after it has stopped.
    fake.world().tray_icons.clear();
    let mut screen = Screen::new(fake.clone());
    screen.go("tray-icons");
    screen.app.wait();
    assert_eq!(screen.value(APP), "Hidden");
    assert_eq!(screen.value(CUP), "Behind the arrow");
    assert_eq!(screen.value(BELL), "Hidden");
    screen.app.scroll("settings.tray-icons.list", 10000.0);
    assert_eq!(screen.value(BATTERY), "Hidden");
    screen.click(DEFAULTS);
    assert_eq!(screen.value(BATTERY), "In the tray");
    screen.click(CANCEL);
    assert_eq!(fake.sent("apply").len(), 1);
    screen.go("tray-icons");
    screen.app.wait();
    assert_eq!(screen.value(APP), "Hidden");
    screen.click(DEFAULTS);
    screen.click(OK);
    assert_eq!(fake.sent("apply").len(), 2);
    assert!(
        fake.world()
            .profile
            .setup(None)
            .unwrap()
            .tray_icons
            .is_empty()
    );
}

#[test]
fn a_refused_change_keeps_the_draft_until_cancel() {
    let fake = with_apps();
    let mut screen = Screen::at(fake.clone(), "doma:settings/tray-icons");
    screen.choose(APP, &format!("{APP}.1"));
    fake.refuse("apply", "The disk is full.");
    screen.click(OK);
    assert_eq!(screen.name("settings.trouble"), "The disk is full.");
    assert_eq!(screen.value(APP), "Behind the arrow");
    screen.press("Escape");
    assert!(screen.app.has_quit());
    assert!(
        fake.world()
            .profile
            .setup(None)
            .unwrap()
            .tray_icons
            .is_empty()
    );
}
