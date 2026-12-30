//! Clicks and keys through Power Options, on a laptop with two batteries, on one with a single one, and on a computer without.

use super::tests::Screen;
use crate::pages::devices::tests::system::Computer;
use crate::testing::{Fake, PROFILE};
use doma_platform::Error;
use doma_platform::power::{Battery, Charge, FakePower, Level, Turn};
use doma_profile::PowerMode;
use std::sync::Arc;

const PAGE: &str = "doma:settings/power";
const LISTS: [&str; 4] = [
    "displays-off",
    "displays-off-on-battery",
    "sleep",
    "sleep-on-battery",
];

fn on(power: FakePower, address: &str) -> Screen {
    let computer = Computer {
        power: Arc::new(power),
        ..Computer::default()
    };
    Screen::on(Fake::with(PROFILE, &["thinkpad"]), address, computer)
}

fn laptop() -> Screen {
    on(FakePower::laptop(), PAGE)
}

impl Screen {
    /// Waits until a control says this, after the battery or the session manager has.
    fn until(&mut self, id: &str, says: &str) {
        let id = format!("settings.power.{id}");
        self.app.wait_until(&format!("{id}: {says}"), |app| {
            app.has(&id) && app.node(&id).name == says
        });
    }

    fn tab(&mut self, at: usize) {
        self.click(&format!("settings.sheet.{at}"));
    }

    fn power(&self, id: &str) -> String {
        self.value(&format!("settings.power.{id}"))
    }

    fn values(&self) -> Vec<String> {
        LISTS.map(|list| self.power(list)).into()
    }

    /// The mode that is chosen in a column, by the end of its ID.
    fn mode(&self, column: &str) -> Vec<&'static str> {
        let id = |mode: PowerMode| format!("settings.power.{column}.{}", mode.name());
        let mut modes = PowerMode::ALL.to_vec();
        modes.retain(|mode| self.app.node(&id(*mode)).checked == Some(true));
        modes.into_iter().map(PowerMode::name).collect()
    }

    /// Everything that can be read in the window.
    fn all_words(&self) -> String {
        fn collect(node: &doma_screens::protocol::Node, words: &mut String) {
            words.push_str(&format!("{} {:?}\n", node.name, node.value));
            node.children.iter().for_each(|child| collect(child, words));
        }
        let mut words = String::new();
        collect(&self.app.tree_of("power"), &mut words);
        words.to_lowercase()
    }
}

#[test]
fn modes_and_times_count_at_once_and_each_by_itself() {
    let mut screen = laptop();
    let before = screen.profile();
    assert_eq!(screen.mode("mode"), ["balanced"]);
    assert_eq!(screen.mode("mode-on-battery"), ["power-saver"]);
    let times = ["15 minutes", "10 minutes", "Never", "20 minutes"];
    assert_eq!(screen.values(), times);
    assert!(!screen.app.has("settings.power.mode.note"));
    screen.picture("power-mode");

    screen.click("settings.power.mode.performance");
    assert_eq!(screen.mode("mode"), ["performance"]);
    assert_eq!(screen.mode("mode-on-battery"), ["power-saver"]);
    assert_eq!(screen.values(), times, "a mode has no times of its own");
    assert!(screen.profile().contains("[power]\nmode = \"performance\""));
    // With the keyboard, as everywhere: the arrows stay in their column.
    screen.press("Up");
    screen.press("Up");
    assert_eq!(screen.mode("mode"), ["power-saver"]);
    screen.click("settings.power.mode-on-battery.balanced");
    screen.choose("settings.power.sleep", "settings.power.sleep.9");
    assert_eq!(screen.power("sleep"), "1 hour");
    let profile = screen.profile();
    assert!(
        profile.contains("[power-on-battery]\nmode = \"balanced\""),
        "{profile}"
    );

    // Whoever has only tried something has nothing to commit.
    screen.click("settings.power.mode.balanced");
    screen.click("settings.power.mode-on-battery.power-saver");
    screen.choose("settings.power.sleep", "settings.power.sleep.12");
    assert_eq!(screen.profile(), before);
}

#[test]
fn a_time_that_is_not_in_the_list_joins_it() {
    let profile = format!("{PROFILE}\n[away]\ndisplays-off = 7\nsleep = 90\n");
    let computer = Computer {
        power: Arc::new(FakePower::laptop()),
        ..Computer::default()
    };
    let mut screen = Screen::on(Fake::with(&profile, &["thinkpad"]), PAGE, computer);
    assert_eq!(screen.power("displays-off"), "7 minutes");
    assert_eq!(screen.power("sleep"), "1:30 hours");
    screen.choose("settings.power.sleep", "settings.power.sleep.0");
    assert_eq!(screen.power("sleep"), "1 minute");
}

#[test]
fn alarms_are_set_with_the_keyboard_and_written_once() {
    let mut screen = laptop();
    screen.tab(1);
    screen.picture("power-alarms");
    assert_eq!(screen.name("settings.power.low.percent"), "10%");
    assert_eq!(
        screen.name("settings.power.low.message"),
        "Message: a balloon above the tray"
    );
    assert_eq!(
        screen.name("settings.power.nearly-empty.then"),
        "Then: sleep, one minute later"
    );
    screen.app.click("settings.power.low.on");
    screen.app.click("settings.power.low.on");
    screen.app.wait();
    assert_eq!(screen.name("settings.power.low.percent"), "10%");
    screen.press("Tab");
    assert!(screen.app.node("settings.power.low.level").focused);
    screen.press("Right");
    screen.press("Right");
    assert_eq!(screen.name("settings.power.low.percent"), "12%");
    screen.press("Home");
    // At 2% the computer turns itself off, so no alarm comes there.
    assert_eq!(screen.name("settings.power.low.percent"), "3%");
    assert!(
        screen.profile().contains("low-battery = 3\n"),
        "{}",
        screen.profile()
    );

    // With the pointer, nothing is written before the knob is let go.
    let before = screen.fake.sent("apply").len();
    screen.app.point_at("settings.power.low.level", 0.4, 0.5);
    screen.app.press_button(doma_toolkit::MouseButton::Left);
    screen.app.point_at("settings.power.low.level", 0.6, 0.5);
    screen.app.wait();
    assert_eq!(screen.name("settings.power.low.percent"), "30%");
    assert_eq!(screen.fake.sent("apply").len(), before);
    screen.app.release_button(doma_toolkit::MouseButton::Left);
    screen.app.wait();
    assert_eq!(screen.fake.sent("apply").len(), before + 1);
    assert!(screen.profile().contains("low-battery = 30\n"));

    screen.click("settings.power.low.on");
    assert!(screen.profile().contains("low-battery = \"never\""));
    assert!(screen.app.node("settings.power.low.level").disabled);
    assert!(screen.app.node("settings.power.low.action").disabled);
    assert_eq!(screen.name("settings.power.low.message"), "Message: none");
    screen.picture("power-alarms-off");
    screen.click("settings.power.low.on");
    assert_eq!(
        screen.name("settings.power.low.percent"),
        "30%",
        "where it was"
    );
}

#[test]
fn an_alarm_says_what_it_does() {
    let mut screen = laptop();
    screen.tab(1);
    screen.click("settings.power.low.action");
    assert_eq!(screen.value("settings.power.then"), "Do nothing");
    screen.picture("power-action-low");
    screen.choose("settings.power.then", "settings.power.then.2");
    assert!(
        screen
            .name("settings.power.does")
            .contains("What isn't saved is lost")
    );
    assert!(
        screen
            .name("settings.power.shows")
            .contains("counts the seconds")
    );
    screen.picture("power-action-low-off");
    screen.press("Escape");
    assert_eq!(
        screen.name("settings.power.low.then"),
        "Then: shut down, one minute later"
    );
    assert!(screen.profile().contains("when-low = \"shut-down\""));

    screen.click("settings.power.nearly-empty.action");
    screen.picture("power-action-nearly-empty");
    screen.choose("settings.power.then", "settings.power.then.0");
    screen.picture("power-action-nothing");
    screen.click("settings.power.close");
    assert_eq!(
        screen.name("settings.power.nearly-empty.message"),
        "Message: a warning in front of everything"
    );
}

#[test]
fn show_each_battery_follows_the_profile_and_ignores_old_window_choices() {
    use serde_json::json;

    let mut screen = laptop();
    screen.tab(2);
    assert!(screen.all_words().contains("battery 1"));
    screen.click("settings.power.each");
    assert_eq!(screen.app.preferences()["show-each-battery"], false);
    let mut saved = screen.app.saved();
    let power = &mut saved["app"]["pages"]["power"];
    assert!(power.get("each").is_none());
    assert_eq!(power["battery"], true);
    power["each"] = json!(true);
    screen.app.restart_with(saved);
    screen.app.wait();
    assert!(!screen.all_words().contains("battery 1"));
    screen
        .app
        .set_preferences(json!({"show-each-battery":true}));
    assert!(screen.all_words().contains("battery 1"));
    screen
        .app
        .set_preferences(json!({"show-each-battery":false}));
    assert!(!screen.all_words().contains("battery 1"));
    screen.app.set_preferences(json!({}));
    assert!(screen.all_words().contains("battery 1"));
}

#[test]
fn the_meter_follows_the_battery() {
    let mut screen = laptop();
    screen.tab(2);
    assert_eq!(screen.name("settings.power.source"), "Battery");
    assert_eq!(screen.name("settings.power.left"), "62%, 3:10 hours");
    for words in ["80%, not in use yet", "46%, in use", "still holds 74%"] {
        assert!(screen.all_words().contains(words), "{words}");
    }
    screen.picture("power-meter");
    screen.click("settings.power.each");
    assert!(!screen.all_words().contains("battery 1"));
    screen.picture("power-meter-short");
    screen.click("settings.power.each");

    screen.power.change(|state| {
        state.plugged_in = true;
        state.battery = Some(Battery {
            percent: 71,
            charge: Charge::Charging,
            minutes: Some(20),
            level: Level::Fine,
        });
        state.batteries[0].turn = Turn::Charged;
        state.batteries[1].turn = Turn::Charging;
    });
    screen.until("left", "71%, charged in 20 minutes");
    assert_eq!(screen.name("settings.power.source"), "Plugged in");
    screen.picture("power-meter-charging");

    screen.power.change(|state| {
        state.plugged_in = false;
        let battery = state.battery.as_mut().unwrap();
        (battery.percent, battery.charge, battery.minutes) = (4, Charge::Discharging, None);
        (state.batteries[0].percent, state.batteries[0].turn) = (0, Turn::Empty);
        (state.batteries[1].percent, state.batteries[1].turn) = (8, Turn::InUse);
    });
    screen.until("left", "4%");
    screen.picture("power-meter-empty");

    // Out of sight, nobody listens.
    screen.press("Escape");
    assert!(screen.app.has_quit());
}

#[test]
fn charging_stops_early_and_once_it_does_not() {
    let mut screen = laptop();
    screen.tab(2);
    let limit = "settings.power.stop-charging";
    assert_eq!(screen.app.node(limit).checked, Some(false));
    assert!(!screen.app.has("settings.power.charge-fully"));
    screen.click(limit);
    assert!(screen.profile().contains("stop-charging-at-80 = true"));
    assert_eq!(
        screen.name("settings.power.charge-fully"),
        "Charge fully once"
    );
    screen.picture("power-limit");
    screen.click("settings.power.charge-fully");
    screen.until("charge-fully", "Stop at 80% again");
    screen.picture("power-fully");
    screen.click("settings.power.charge-fully");
    screen.until("charge-fully", "Charge fully once");
    let calls = screen.power_control.script().calls();
    assert_eq!(calls, ["charge-fully:on", "charge-fully:off"]);

    let refused = Error::Unavailable("The battery doesn't listen.".into());
    screen.power_control.script().fail(refused);
    screen.click("settings.power.charge-fully");
    assert_eq!(
        screen.name("settings.trouble"),
        "The battery doesn't listen."
    );
    assert_eq!(
        screen.name("settings.power.charge-fully"),
        "Charge fully once"
    );

    // Another system has set another number, and this computer keeps it.
    screen
        .power
        .change(|state| state.charge_limit.as_mut().unwrap().stops_at = 85);
    screen.until("stop-charging", "Stop charging at 85%");

    screen.power.change(|state| state.charge_limit = None);
    screen.until("no-limit", "This computer can't stop charging at 80%.");
    assert!(!screen.app.has(limit));
    screen.picture("power-no-limit");
}

#[test]
fn lid_and_buttons_do_what_is_chosen() {
    let mut screen = laptop();
    screen.tab(3);
    screen.picture("power-advanced");
    assert_eq!(screen.power("power-button"), "Ask me what to do");
    screen.choose("settings.power.lid", "settings.power.lid.3");
    screen.choose(
        "settings.power.power-button",
        "settings.power.power-button.3",
    );
    screen.choose("settings.power.moon-key", "settings.power.moon-key.2");
    screen.click("settings.power.darker");
    let profile = screen.profile();
    assert_eq!(profile.matches("lid = \"nothing\"").count(), 2, "{profile}");
    for line in [
        "power-button = \"shut-down\"",
        "moon-key = \"lock\"",
        "darker = false",
    ] {
        assert!(profile.contains(line), "{line} in {profile}");
    }

    let profile = format!("{PROFILE}\n[power]\nlid = \"nothing\"\n");
    let computer = Computer {
        power: Arc::new(FakePower::laptop()),
        ..Computer::default()
    };
    let address = "doma:settings/power/lid";
    let mut screen = Screen::on(Fake::with(&profile, &["thinkpad"]), address, computer);
    assert_eq!(screen.power("lid"), "", "one list can't say both");
    screen.picture("power-lid-differs");
    screen.choose("settings.power.lid", "settings.power.lid.0");
    assert_eq!(screen.power("lid"), "Sleep");
}

#[test]
fn a_computer_without_a_battery_says_nothing_about_one() {
    let mut screen = on(FakePower::new(), PAGE);
    assert!(!screen.app.has("settings.sheet.2"));
    for tab in 0..2 {
        screen.tab(tab);
        let words = screen.all_words();
        for word in ["battery", "laptop", "lid", "plugged", "hibern"] {
            let found = words.lines().filter(|line| line.contains(word));
            assert_eq!(found.collect::<Vec<_>>(), [""; 0], "{word} on tab {tab}");
        }
        screen.picture(&format!("power-desktop-{tab}"));
    }
    screen.tab(0);
    screen.choose("settings.power.sleep", "settings.power.sleep.9");
    assert_eq!(screen.power("sleep"), "1 hour");
    screen.click("settings.power.mode.performance");
    assert!(screen.profile().contains("mode = \"performance\""));
    assert!(!screen.app.has("settings.power.mode-on-battery"));

    // An address for a tab that isn't there leads to the first one, and one for the buttons to theirs.
    let screen = on(FakePower::new(), "doma:settings/power/power-button");
    assert!(screen.app.node("settings.power.power-button").focused);
    assert!(screen.app.node("settings.sheet.1").selected);
    // The next time, it is known from the start.
    let mut screen = on(FakePower::new(), PAGE);
    assert_eq!(
        screen.app.saved()["app"]["pages"]["power"]["battery"],
        false
    );
}

#[test]
fn a_laptop_with_one_battery_has_no_list_of_them() {
    let power = FakePower::laptop();
    power.change(|state| state.batteries.truncate(1));
    let mut screen = on(power, PAGE);
    screen.tab(2);
    assert!(!screen.app.has("settings.power.each"));
    assert!(screen.all_words().contains("left in the battery:"));
    assert_eq!(
        screen.name("settings.power.holds"),
        "91% of what it held when it was new"
    );
    screen.picture("power-meter-one");
}

#[test]
fn a_mode_that_the_computer_does_not_have_says_so() {
    let mut screen = laptop();
    let performance = "settings.power.mode.performance";
    let saver = "settings.power.mode.power-saver";
    screen.power_control.change(|now| {
        now.modes.retain(|mode| *mode != PowerMode::Performance);
    });
    screen.until("mode.note", "This computer has no mode Performance.");
    assert!(screen.app.node(performance).disabled);
    assert!(!screen.app.node(saver).disabled);
    screen.picture("power-mode-missing");
    screen.power_control.change(|now| now.modes.clear());
    screen.until(
        "mode.note",
        "This computer always runs the same way, so there is no mode to choose.",
    );
    assert!(screen.app.node(saver).disabled);
    // What the profile says stays to be seen.
    assert_eq!(screen.mode("mode"), ["balanced"]);
    screen.picture("power-no-modes");
}

#[test]
fn a_mode_that_counts_for_now_is_no_secret() {
    let mut screen = laptop();
    let before = screen.profile();
    screen.power_control.change(|now| {
        now.for_now = Some(PowerMode::Performance);
    });
    screen.until(
        "mode.note",
        "Performance counts until you sign out. It was chosen in the taskbar.",
    );
    assert_eq!(screen.mode("mode"), ["balanced"]);
    assert_eq!(screen.profile(), before);
    screen.picture("power-mode-for-now");
}

#[test]
fn every_tab_works_with_the_keyboard_alone() {
    let mut screen = laptop();
    for (tab, stops) in [(0, 12), (1, 8), (2, 4), (3, 6)] {
        screen.tab(tab);
        let mut seen = std::collections::BTreeSet::new();
        let first = screen.app.node(&format!("settings.sheet.{tab}"));
        assert!(first.selected);
        for _ in 0..stops {
            screen.press("Tab");
            let tree = screen.app.tree_of("power");
            seen.extend(focused(&tree));
        }
        let ours = seen.iter().filter(|id| id.starts_with("settings.power."));
        let least = [7, 6, 2, 4][tab];
        assert!(ours.count() >= least, "{tab}: {seen:?}");
    }
}

fn focused(node: &doma_screens::protocol::Node) -> Option<String> {
    match node.focused {
        true => Some(node.id.clone()),
        false => node.children.iter().find_map(focused),
    }
}

#[test]
fn staying_awake_says_that_the_times_do_not_count() {
    let mut screen = on(FakePower::laptop(), "doma:settings/power/awake");
    let awake = "settings.power.awake";
    assert!(screen.app.node(awake).focused);
    assert!(!screen.app.has("settings.power.awake.note"));
    screen.picture("power-not-awake");
    screen.click(awake);
    screen.until(
        "awake.note",
        "The times above don't count until you turn it off.",
    );
    assert_eq!(screen.app.node(awake).checked, Some(true));
    screen.picture("power-awake");
    screen.click(awake);
    screen.app.wait_until("nothing is said", |app| {
        !app.has("settings.power.awake.note")
    });
    let calls = screen.power_control.script().calls();
    assert_eq!(calls, ["stay-awake:on", "stay-awake:off"]);
    // 14:05 on the day of the design.
    let now = 1_798_117_500;
    for (minutes, end) in [(60, "15:05"), (24 * 60, "tomorrow, 14:05")] {
        let awake = Some(doma_bus::types::StaysAwake::since(now, minutes));
        screen.power_control.change(|now| now.awake = awake);
        let says = format!("The times above don't count until {end}.");
        screen.until("awake.note", &says);
    }
}

#[test]
fn a_ups_has_its_own_tab_and_keeps_the_desktop_times() {
    let power = FakePower::new();
    let ups = Battery {
        percent: 100,
        charge: Charge::Full,
        minutes: None,
        level: Level::Fine,
    };
    power.change(|state| state.ups = Some(ups));
    let mut screen = on(power, PAGE);
    assert!(!screen.all_words().contains("battery"));
    assert_eq!(screen.power("sleep"), "Never");
    screen.tab(1);
    screen.until("ups.source", "Mains power");
    screen.until("ups.charge", "100%");
    screen.picture("ups-tab");
    screen.power.change(|state| {
        state.plugged_in = false;
        state.ups = Some(Battery {
            percent: 73,
            charge: Charge::Discharging,
            ..ups
        });
    });
    screen.until("ups.source", "UPS");
    screen.until("ups.charge", "73%");
    screen.tab(0);
    assert_eq!(screen.power("sleep"), "Never");
    assert!(!screen.all_words().contains("battery"));
    screen.tab(2);
    assert!(screen.app.has("settings.power.power-button"));
    screen.power.change(|state| state.ups = None);
    screen
        .app
        .wait_until("UPS unplugged", |app| !app.has("settings.sheet.2"));
    assert!(screen.app.has("settings.power.power-button"));

    let power = FakePower::laptop();
    power.change(|state| state.ups = Some(ups));
    let mut screen = on(power, PAGE);
    assert!(screen.app.has("settings.power.sleep-on-battery"));
    screen.tab(3);
    screen.until("ups.charge", "100%");
    screen.until("ups.source", "Battery");
    screen.tab(4);
    assert!(screen.app.has("settings.power.lid"));
}
