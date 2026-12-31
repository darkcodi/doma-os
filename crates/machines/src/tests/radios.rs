//! Wi-Fi and Bluetooth that the owner has turned off are off after a restart, with the real BlueZ and NetworkManager, and weren't
//! on for a moment in between. Both would turn theirs on again.
//!
//! Keys, a radio that comes later and what other programs turn off are in `services/radio-keeper/tests`.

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

/// What the kernel says about the only Bluetooth radio.
fn bluetooth_is_blocked() {
    let switches = machine().succeed("rfkill --noheadings --output SOFT list bluetooth");
    assert_eq!(switches.trim(), "blocked");
}

pub fn test() {
    machine().start();
    folders_shown();

    subtest("A new computer has both on");
    radios("On", "enabled");

    subtest("Both are off after a restart, although that comes at once");
    // Only somebody who sits in front of the computer may turn the switch of the kernel.
    machine().wait_until_succeeds_within("runuser -u amber -- test -w /dev/rfkill", PATIENCE);
    amber("use-bluetooth off");
    bluetooth_is_blocked();
    amber("nmcli radio wifi off");
    machine().shutdown();
    machine().start();
    radios("Off", "disabled");
    // BlueZ wanted to turn it on, and couldn't.
    wait_for_line("bluetooth.service", "Blocked through rfkill");
    bluetooth_is_blocked();
}
