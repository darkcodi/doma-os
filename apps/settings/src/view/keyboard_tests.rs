//! Clicks and keys through Keyboard Properties and Regional Options.

use super::tests::Screen;
use crate::pages::devices::tests::system::Computer;
use crate::testing::{Fake, PROFILE};
use doma_hardware::devices::{Beside, Devices, Group};
use doma_platform::keyboard_light::{FakeKeyboardLight, KeyboardLight as _};
use std::sync::Arc;

const PAGE: &str = "doma:settings/keyboard";

fn with(more: &str, page: &str) -> Screen {
    let profile = format!("{PROFILE}\n{more}");
    let folder = tempfile::tempdir().unwrap();
    let files = doma_hardware::fake::thinkpad(folder.path()).unwrap();
    let mut keyboards = Devices::read(&files, &Beside::default()).all;
    keyboards.retain(|device| device.group == Group::Keyboards);
    let computer = Computer {
        keyboards,
        ..Computer::default()
    };
    Screen::on(Fake::with(&profile, &["thinkpad"]), page, computer)
}

fn layouts(system: &str) -> Screen {
    with(system, &format!("{PAGE}/layouts"))
}

impl Screen {
    fn keyboard(&self, id: &str) -> String {
        self.value(&format!("settings.keyboard.{id}"))
    }

    fn has_line(&self, line: &str) -> bool {
        self.profile().lines().any(|one| one == line)
    }
}

#[test]
fn held_keys_repeat_as_the_sliders_say() {
    let light = Arc::new(FakeKeyboardLight::new());
    let computer = Computer {
        keyboard_light: light.clone(),
        ..Computer::default()
    };
    let mut screen = Screen::on(Fake::with(PROFILE, &["thinkpad"]), PAGE, computer);
    screen.pictures("keyboard-speed");
    assert_eq!(screen.keyboard("repeat-after"), "400 milliseconds");
    assert_eq!(screen.keyboard("repeats-per-second"), "30 times a second");
    screen.app.click("settings.keyboard.repeat-after");
    screen.press("End");
    assert_eq!(screen.keyboard("repeat-after"), "200 milliseconds");
    assert!(
        screen.has_line("repeat-after = 200"),
        "{}",
        screen.profile()
    );
    screen.click("settings.keyboard.num-lock");
    assert!(screen.has_line("num-lock = true"), "{}", screen.profile());
    screen.app.click("settings.keyboard.try");
    screen.app.type_text("aaa");
    screen.app.settle();
    assert_eq!(screen.keyboard("try"), "aaa");
    // The first Esc empties the field, and the window stays.
    screen.press("Escape");
    assert_eq!(screen.keyboard("try"), "");
    // The light isn't in the profile, because the keys change it, too.
    let before = screen.profile();
    screen.click("settings.keyboard.light.2");
    screen.app.wait_until("the keys shine", |_| {
        light.state().borrow().is_some_and(|light| light.level == 2)
    });
    light.keys(0);
    screen.app.wait_until("they are dark", |app| {
        app.node("settings.keyboard.light.0").checked == Some(true)
    });
    assert_eq!(screen.profile(), before);
}

#[test]
fn a_layout_is_looked_for_and_added() {
    let mut screen = with("", &format!("{PAGE}/add"));
    assert!(screen.app.node("settings.keyboard.add").focused);
    assert_eq!(screen.name("settings.keyboard.layout.us"), "English (US)");
    assert!(screen.app.node("settings.keyboard.remove").disabled);
    screen.click("settings.keyboard.add");
    assert!(screen.app.node("settings.keyboard.add.ok").disabled);
    screen.app.type_text("german");
    screen.app.wait();
    let legend = "Yellow keys are different from English (US). Blue is what AltGr writes.";
    assert_eq!(screen.name("settings.keyboard.add.legend"), legend);
    screen.pictures("keyboard-add");
    screen.press("Return");
    assert!(
        screen.has_line("keyboard = \"us,de\""),
        "{}",
        screen.profile()
    );
    assert!(!screen.app.has("settings.keyboard.add.ok"));
    screen.pictures("keyboard-layouts");
    // Once is enough.
    screen.click("settings.keyboard.add");
    screen.app.type_text("germany");
    screen.app.wait();
    assert_eq!(
        screen.name("settings.keyboard.add.legend"),
        "You have German already."
    );
    assert!(screen.app.node("settings.keyboard.add.ok").disabled);
    screen.press("Escape");
    // What was added is selected, and can be the first.
    screen.click("settings.keyboard.make-first");
    assert!(
        screen.has_line("keyboard = \"de,us\""),
        "{}",
        screen.profile()
    );
    assert!(screen.app.node("settings.keyboard.make-first").disabled);
    screen.click("settings.keyboard.remove");
    assert!(screen.has_line("keyboard = \"us\""), "{}", screen.profile());
}

#[test]
fn the_window_warns_about_a_first_layout_without_latin_letters() {
    let mut screen = layouts("[system]\nkeyboard = \"us,gr,de(nodeadkeys),fr\"");
    let about = |screen: &Screen| screen.name("settings.keyboard.disk");
    assert!(about(&screen).starts_with("The passphrase of the disk is typed with the first one."));
    // There is no room for a fifth.
    assert!(screen.app.node("settings.keyboard.add").disabled);
    screen.click("settings.keyboard.layout.gr");
    screen.click("settings.keyboard.make-first");
    assert!(about(&screen).starts_with("Greek has no Latin letters."));
    screen.pictures("keyboard-greek-first");
    assert!(screen.has_line("keyboard = \"gr,us,de(nodeadkeys),fr\""));
    let screen = layouts("[system]\nkeyboard = \"gr\"");
    assert!(about(&screen).contains("so English (US) is there, too, for passwords."));
}

#[test]
fn what_changes_over_and_what_caps_lock_does() {
    let own = "[[shortcut]]\nkeys = \"Super+Space\"\nopen = \"calculator\"\n\n[system]\nkeyboard = \"us,de\"";
    let mut screen = layouts(own);
    assert_eq!(screen.keyboard("next-layout"), "Super+Space");
    assert_eq!(
        screen.name("settings.keyboard.taken"),
        "Super+Space belongs to"
    );
    screen.pictures("keyboard-own-shortcut");
    assert_eq!(screen.keyboard("caps-lock"), "Writes capitals");
    screen.choose(
        "settings.keyboard.caps-lock",
        "settings.keyboard.caps-lock.1",
    );
    assert!(
        screen.has_line("caps-lock = \"ctrl\""),
        "{}",
        screen.profile()
    );
    screen.choose(
        "settings.keyboard.next-layout",
        "settings.keyboard.next-layout.3",
    );
    assert!(screen.has_line("next-layout = \"caps-lock\""));
    assert!(!screen.app.has("settings.keyboard.taken"));
    let caps_lock = screen.app.node("settings.keyboard.caps-lock");
    assert!(caps_lock.disabled);
    screen.picture("keyboard-caps-lock-changes-over");
    screen.click("settings.keyboard.show-layout");
    assert!(
        screen.has_line("show-layout = false"),
        "{}",
        screen.profile()
    );
}

#[test]
fn the_other_window_is_a_click_away_and_so_is_device_manager() {
    let mut screen = layouts("");
    screen.click("settings.keyboard.region");
    screen.click("settings.sheet.2");
    assert_eq!(
        screen.name("settings.keyboard.device.0"),
        "Built-in keyboard"
    );
    screen.pictures("keyboard-hardware");
    screen.click("settings.keyboard.device-manager");
    let mut region = with("", "doma:settings/region");
    region.click("settings.region.keyboard");
    let mut opened = screen.opened();
    opened.extend(region.opened());
    assert_eq!(
        opened,
        [
            "settings doma:settings/region",
            "devices ",
            "settings doma:settings/keyboard/layouts"
        ]
    );
}

#[test]
fn numbers_and_dates_can_be_those_of_another_country() {
    let mut screen = with("", "doma:settings/region");
    let sample = |screen: &Screen| {
        ["number", "time", "date", "week", "paper"]
            .map(|one| screen.name(&format!("settings.region.sample.{one}")))
    };
    assert_eq!(
        screen.value("settings.region.language"),
        "English (United States)"
    );
    assert_eq!(
        screen.value("settings.region.formats"),
        "As in the language"
    );
    let american = [
        "123,456,789.00",
        "02:26 PM",
        "12/27/2026",
        "Sunday",
        "Letter",
    ];
    assert_eq!(sample(&screen), american);
    // Galician, Georgian, and German in Austria and Belgium come before the one of Germany.
    let fifth_with_g = |screen: &mut Screen, id: &str| {
        screen.app.click(id);
        screen.app.press("Escape");
        for _ in 0..5 {
            screen.press("G");
        }
    };
    fifth_with_g(&mut screen, "settings.region.formats");
    assert!(
        screen.has_line("formats = \"de_DE.UTF-8\""),
        "{}",
        screen.profile()
    );
    assert_eq!(
        sample(&screen),
        ["123.456.789,00", "14:26", "27.12.2026", "Monday", "A4"]
    );
    screen.pictures("region");
    screen.app.click("settings.region.formats");
    screen.picture("region-list");
    screen.app.press("Home");
    screen.press("Return");
    assert!(
        !screen.profile().contains("formats"),
        "{}",
        screen.profile()
    );
    assert_eq!(sample(&screen), american);
    fifth_with_g(&mut screen, "settings.region.language");
    assert!(screen.has_line("language = \"de_DE.UTF-8\""));
    assert_eq!(sample(&screen)[2], "27.12.2026");
}
