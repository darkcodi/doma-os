//! Clicks, keys and plugs through Mouse Properties, on a ThinkPad and on a computer that has only a mouse.

use crate::pages::devices::tests::system::Computer;
use crate::testing::{Fake, PROFILE};
use crate::view::tests::Screen;
use doma_hardware::devices::{Device, Devices};
use doma_hardware::fake;

const PAGE: &str = "doma:settings/mouse";

fn devices(change: impl FnOnce(&std::path::Path)) -> Vec<Device> {
    let folder = tempfile::tempdir().unwrap();
    let files = fake::thinkpad(folder.path()).unwrap();
    change(folder.path());
    Devices::inputs(&files)
}

/// A touchpad and a TrackPoint, and maybe a mouse beside them.
fn laptop(has_mouse: bool) -> Vec<Device> {
    devices(|folder| {
        if has_mouse {
            fake::mouse(folder).unwrap();
        }
    })
}

fn only_a_mouse() -> Vec<Device> {
    let mut devices = laptop(true);
    devices.retain(|device| device.name.starts_with("Logitech"));
    devices
}

fn on(devices: Vec<Device>, address: &str) -> (Screen, Computer) {
    let computer = Computer::default();
    computer.inputs.send_replace(devices);
    let fake = Fake::with(PROFILE, &["thinkpad"]);
    (Screen::on(fake, address, computer.clone()), computer)
}

impl Screen {
    fn names_of_tabs(&self) -> Vec<String> {
        let at = (0..).map(|at| format!("settings.sheet.{at}"));
        let there = at.take_while(|id| self.app.has(id));
        there.map(|id| self.app.node(&id).name).collect()
    }

    fn front(&self) -> String {
        let tabs = (0..self.names_of_tabs().len()).map(|at| format!("settings.sheet.{at}"));
        let front = tabs.map(|id| self.app.node(&id)).find(|tab| tab.selected);
        front.map(|tab| tab.name).unwrap_or_default()
    }

    fn mouse(&mut self, id: &str) {
        self.click(&format!("settings.mouse.{id}"));
    }

    fn is_on(&self, id: &str) -> Option<bool> {
        self.app.node(&format!("settings.mouse.{id}")).checked
    }

    fn says(&self, line: &str) {
        let profile = self.profile();
        assert!(profile.contains(line), "no {line} in\n{profile}");
    }
}

#[test]
fn every_tab_shows_what_counts_and_changes_it_at_once() {
    let (mut screen, _) = on(laptop(true), PAGE);
    let all = [
        "Buttons",
        "Pointers",
        "Motion",
        "Touchpad",
        "TrackPoint",
        "Hardware",
    ];
    assert_eq!(screen.names_of_tabs(), all);
    screen.picture("mouse-buttons");
    assert_eq!(screen.is_on("hand.0"), Some(true));
    screen.mouse("hand.1");
    screen.mouse("opens.0");
    screen.picture("mouse-buttons-left-handed");
    screen.says("[mouse]\nleft-handed = true\none-click = true");

    screen.click("settings.sheet.2");
    screen.picture("mouse-motion");
    screen.mouse("acceleration.0");
    screen.mouse("wheel");
    screen.says("acceleration = false\nreverse-wheel = true");

    screen.click("settings.sheet.3");
    screen.picture("mouse-touchpad");
    screen.mouse("off-with-mouse");
    screen.mouse("typing");
    screen.mouse("tap");
    screen.choose(
        "settings.mouse.right-button",
        "settings.mouse.right-button.1",
    );
    screen.mouse("scrolling.1");
    screen.says("[touchpad]\noff-with-mouse = true\nignore-while-typing = false\ntap = false\nright-button = \"two-fingers\"\npage-follows-fingers = false");
    screen.picture("mouse-touchpad-other");
    // What it does can't be chosen while it is off.
    screen.mouse("touchpad");
    screen.says("on = false");
    assert!(screen.app.node("settings.mouse.tap").disabled);
    screen.picture("mouse-touchpad-off");
    screen.mouse("touchpad");

    screen.click("settings.sheet.4");
    screen.picture("mouse-trackpoint");
    screen.mouse("middle-button.1");
    screen.says("[trackpoint]\nmiddle-button = \"button\"");
    screen.mouse("trackpoint");
    screen.picture("mouse-trackpoint-off");
    screen.says("on = false");

    screen.click("settings.sheet.5");
    screen.picture("mouse-hardware");
    screen.mouse("device.0");
    screen.mouse("device-manager");
    assert_eq!(screen.opened(), ["devices "]);
}

#[test]
fn a_slider_writes_when_it_is_let_go_and_goes_the_way_that_its_words_say() {
    let (mut screen, _) = on(laptop(false), "doma:settings/mouse/speed");
    assert_eq!(screen.front(), "Motion");
    // The address has given it the keyboard.
    screen.press("Right");
    screen.press("Right");
    screen.says("speed = 2");
    assert_eq!(screen.value("settings.mouse.speed"), "+2");
    screen.press("Home");
    screen.says("speed = -10");

    let (mut screen, _) = on(laptop(false), "doma:settings/mouse/double-click");
    assert_eq!(
        screen.value("settings.mouse.double-click"),
        "400 milliseconds"
    );
    // To the right, it has to be faster.
    screen.press("Right");
    screen.says("double-click = 350");
    screen.press("Home");
    assert_eq!(
        screen.value("settings.mouse.double-click"),
        "900 milliseconds"
    );
}

#[test]
fn a_double_click_switches_the_lights_in_the_houses_and_one_click_does_not() {
    let (mut screen, _) = on(laptop(false), PAGE);
    let name = |screen: &Screen| screen.name("settings.mouse.houses");
    screen.mouse("houses");
    assert_eq!(name(&screen), "Houses with their lights off");
    screen.app.double_click("settings.mouse.houses");
    assert_eq!(name(&screen), "Houses with their lights on");
    screen.picture("mouse-houses-lit");
}

#[test]
fn tabs_come_and_go_with_the_devices() {
    let (mut screen, computer) = on(only_a_mouse(), PAGE);
    assert_eq!(
        screen.names_of_tabs(),
        ["Buttons", "Pointers", "Motion", "Hardware"]
    );
    screen.picture("mouse-only-buttons");
    screen.click("settings.sheet.2");
    screen.picture("mouse-only-motion");
    screen.click("settings.sheet.3");
    screen.picture("mouse-only-hardware");

    // A keyboard with a TrackPoint is plugged in. The tab in front stays the same.
    let mut more = only_a_mouse();
    more.extend(
        laptop(false)
            .into_iter()
            .filter(|one| one.name == "TrackPoint"),
    );
    computer.inputs.send_replace(more);
    screen.app.wait_until("there is a tab for it", |app| {
        app.has("settings.sheet.4") && app.node("settings.sheet.3").name == "TrackPoint"
    });
    assert_eq!(screen.front(), "Hardware");
    screen.click("settings.sheet.3");
    computer.inputs.send_replace(only_a_mouse());
    screen
        .app
        .wait_until("the tab is gone", |app| !app.has("settings.sheet.4"));
    assert_eq!(screen.front(), "Buttons");
}

#[test]
fn other_programs_and_the_key_of_the_touchpad_change_what_shows() {
    let (mut screen, _) = on(laptop(false), "doma:settings/mouse/touchpad");
    assert_eq!(screen.front(), "Touchpad");
    assert_eq!(screen.is_on("touchpad"), Some(true));
    // What has the keyboard can be used with it, also while the pointer doesn't move any more.
    screen.press("Space");
    assert_eq!(screen.is_on("touchpad"), Some(false));
    screen.press("Space");
    assert_eq!(screen.is_on("touchpad"), Some(true));
}

/// The compositor doesn't turn off the last one, and the window says so.
#[test]
fn the_last_one_that_moves_the_pointer_stays_on() {
    const WHY: &str = "settings.mouse.stays-on";
    let (mut screen, computer) = on(laptop(false), "doma:settings/mouse/touchpad");
    screen.mouse("touchpad");
    assert_eq!(screen.is_on("touchpad"), Some(false));
    assert!(!screen.app.has(WHY), "there is the TrackPoint");
    screen.click("settings.sheet.3");
    screen.mouse("trackpoint");
    assert_eq!(screen.is_on("trackpoint"), Some(false));
    assert!(!screen.app.has(WHY), "it is off, and the touchpad isn't");
    screen.click("settings.sheet.2");
    assert!(screen.app.node(WHY).name.contains("touchpad stays on"));
    computer.inputs.send_replace(laptop(true));
    screen
        .app
        .wait_until("there is a mouse", |app| !app.has(WHY));
}

#[test]
fn each_computer_has_its_own_speed_and_the_owner_has_the_same_hands_everywhere() {
    let fake = Fake::with(PROFILE, &["thinkpad", "studio"]);
    let computer = Computer::default();
    computer.inputs.send_replace(laptop(false));
    let mut screen = Screen::on(fake, PAGE, computer);
    screen.mouse("hand.1");
    screen.click("settings.sheet.3");
    screen.mouse("tap");
    screen.says("left-handed = true");
    assert!(!screen.profile().contains("tap"));
    let own = screen.fake.file("hosts/thinkpad/doma.toml");
    assert!(
        own.contains("tap = false") && !own.contains("left-handed"),
        "{own}"
    );
}

/// The ID of what has the keyboard.
fn focused(node: &doma_screens::protocol::Node) -> Option<String> {
    let within = node.children.iter().find_map(focused);
    within.or_else(|| (node.focused && !node.id.is_empty()).then(|| node.id.clone()))
}

#[test]
fn everything_can_be_reached_with_the_keyboard() {
    let (mut screen, _) = on(laptop(true), PAGE);
    let tabs: [&[&str]; 6] = [
        &["hand", "opens", "double-click", "houses"],
        &["pointer-size", "pointers", "ctrl"],
        &["speed", "acceleration", "wheel"],
        &[
            "touchpad",
            "off-with-mouse",
            "typing",
            "touchpad.speed",
            "tap",
            "right-button",
            "scrolling",
        ],
        &["trackpoint", "trackpoint.speed", "middle-button"],
        &["devices", "device-manager"],
    ];
    for (at, wanted) in tabs.into_iter().enumerate() {
        screen.click(&format!("settings.sheet.{at}"));
        let mut met = Vec::new();
        for _ in 0..14 {
            screen.press("Tab");
            met.extend(focused(&screen.app.tree_of("mouse")));
        }
        for id in wanted {
            let id = format!("settings.mouse.{id}");
            assert!(
                met.iter().any(|met| met.starts_with(&id)),
                "{id} in {met:?}"
            );
        }
    }
}

#[test]
fn the_layout_is_right_at_every_scale() {
    for scale in [1.0, 1.5, 2.0] {
        for (devices, tabs) in [(laptop(true), 6), (only_a_mouse(), 4)] {
            let (mut screen, _) = on(devices, PAGE);
            screen.app.set_scale(scale);
            for tab in 0..tabs {
                screen.click(&format!("settings.sheet.{tab}"));
                screen.picture(&format!("mouse-{tabs}-{tab}-at-{scale}"));
            }
        }
    }
}

#[test]
fn the_pointers_show_in_the_size_that_counts() {
    let (mut screen, _) = on(laptop(false), "doma:settings/mouse/pointers");
    assert_eq!(screen.front(), "Pointers");
    screen.app.set_scale(1.5);
    assert_eq!(screen.is_on("pointer-size.0"), Some(true));
    let height = |screen: &Screen| screen.app.node("settings.mouse.pointer.0").bounds.height;
    let normal = height(&screen);
    screen.picture("mouse-pointers-normal");
    screen.mouse("pointer.3");
    screen.mouse("pointer-size.1");
    screen.says("[mouse]\npointer-size = \"large\"");
    let large = height(&screen);
    screen.picture("mouse-pointers-large");
    screen.mouse("pointer-size.2");
    screen.says("pointer-size = \"very-large\"");
    assert!(normal < large && large < height(&screen));
    screen.picture("mouse-pointers-very-large");
    screen.mouse("ctrl");
    screen.says("ctrl-shows-pointer = true");
    screen.mouse("pointer-size.0");
    screen.says("pointer-size = \"normal\"");

    let (screen, _) = on(only_a_mouse(), "doma:settings/mouse/ctrl");
    assert_eq!(screen.front(), "Pointers");
}
