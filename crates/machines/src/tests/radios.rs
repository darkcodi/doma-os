//! What the owner has chosen last for Wi-Fi and Bluetooth is so after a restart, whether it was in Doma, with a key or with
//! another program. A radio that is plugged in later gets the same.

use doma_machines::*;

/// Waits until Doma shows this, and NetworkManager, too.
fn radios(bluetooth: &str, wifi: &str) {
    let ask = format!(
        "use-bluetooth state | grep -x {bluetooth} || {{ use-bluetooth state >&2; false; }}"
    );
    let seen = format!("runuser -u amber -- bash -c {}", quote(&ask));
    machine().wait_until_succeeds_within(seen, SOON);
    machine().wait_until_succeeds_within(format!("nmcli radio wifi | grep -x {wifi}"), SOON);
}

/// The switches of the kernel for one sort of radio, one letter each.
fn switches(sort: &str) -> String {
    let command = format!("rfkill --noheadings --output SOFT list {sort}");
    let all = machine().succeed(command);
    all.lines()
        .map(|line| if line.trim() == "blocked" { '-' } else { '+' })
        .collect()
}

fn press(key: &str) {
    let device = "$(grep -l 'Keys for radios' /sys/class/input/event*/device/name | cut -d/ -f5)";
    for value in [1, 0] {
        machine().succeed(format!(
            "evemu-event /dev/input/{device} --type EV_KEY --code {key} --value {value} --sync"
        ));
    }
}

/// BlueZ wanted to turn it on at the start, and couldn't. So it wasn't on for a moment either.
fn never_was_on() {
    wait_for_line("bluetooth.service", "Blocked through rfkill");
    assert_eq!(switches("bluetooth"), "-");
}

pub fn test() {
    machine().start();
    started();

    subtest("A new computer has both on");
    radios("On", "enabled");
    let properties = machine().succeed("udevadm info --query=property --name=/dev/rfkill");
    assert!(
        !properties.contains("systemd-rfkill.socket"),
        "{properties}"
    );

    // It waits for as long as the computer runs.
    let private =
        "grep RssAnon /proc/$(systemctl show -P MainPID doma-radio-keeper.service)/status";
    let private = machine().succeed(private);
    log(&private);
    let kilobytes = private
        .split_whitespace()
        .nth(1)
        .and_then(|number| number.parse().ok());
    assert!(
        kilobytes.is_some_and(|number: u32| number < 4096),
        "{private}"
    );

    subtest("What Doma has turned off is off after a restart, also if that comes at once");
    amber("use-bluetooth off");
    // The person in front of the computer may turn the switch, so nothing else had to help.
    assert_eq!(switches("bluetooth"), "-");
    amber("nmcli radio wifi off");
    restart();
    radios("Off", "disabled");
    never_was_on();

    subtest("A radio that is plugged in later is off, too");
    machine().succeed("systemctl start radio-stick.service");
    machine().wait_until_succeeds_within("test -e /sys/class/bluetooth/hci1", SOON);
    machine().wait_until_succeeds_within(
        "busctl tree --list org.bluez | grep -x /org/bluez/hci1",
        SOON,
    );
    assert_eq!(switches("bluetooth"), "--");
    radios("Off", "disabled");
    machine().succeed("systemctl stop radio-stick.service");

    subtest("Doma turns Bluetooth on again, and a key does it with Wi-Fi");
    assert_eq!(amber("use-bluetooth on").trim(), "On");
    press("KEY_WLAN");
    radios("On", "enabled");

    subtest("What keys have turned off is off after a restart");
    press("KEY_BLUETOOTH");
    press("KEY_WLAN");
    radios("Off", "disabled");
    restart();
    radios("Off", "disabled");
    never_was_on();
    press("KEY_RFKILL");
    radios("On", "enabled");
    restart();
    radios("On", "enabled");

    subtest(
        "An update from a Doma that remembered nothing keeps what is off, and so does the restart after it",
    );
    machine()
        .succeed("/run/current-system/specialisation/before/bin/switch-to-configuration test >&2");
    machine().succeed("rm -r /persistent/doma/radios");
    // Doma turned it off like this then, and `bluetoothctl` still does.
    machine().succeed("bluetoothctl power off");
    machine().succeed("nmcli radio wifi off");
    machine().succeed("/run/booted-system/bin/switch-to-configuration test >&2");
    machine().succeed("systemctl is-active doma-radio-keeper.service doma-keep-bluetooth.service");
    machine().succeed("systemctl restart NetworkManager.service");
    radios("Off", "disabled");
    restart();
    radios("Off", "disabled");
    never_was_on();

    subtest("After a power cut, too");
    amber("use-bluetooth on");
    amber("nmcli radio wifi on");
    radios("On", "enabled");
    amber("use-bluetooth off");
    machine().wait_until_succeeds_within("grep -x off /persistent/doma/radios/bluetooth", SOON);
    cut_the_power();
    radios("Off", "enabled");
    never_was_on();
}
