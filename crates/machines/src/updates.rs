//! What a test of updates asks and does. Only for the computer in `updates.nix`, whose facts are the systems `good`, `bad`
//! and `newer`.

use crate::boots::{PATIENCE, activation, started, started_after};
use crate::run::{fact, machine};
use crate::versions::{counters, restart_and_connect, running};
use std::collections::BTreeMap;

pub const PROFILE: &str = "/nix/var/nix/profiles/system";

pub fn tries_are(expected: &[(u32, &str)]) {
    let expected: BTreeMap<u32, String> = expected
        .iter()
        .map(|(number, tries)| (*number, (*tries).into()))
        .collect();
    assert_eq!(
        counters(),
        expected,
        "what the boot menu has, and what it should have"
    );
}

/// `now` or at the `next-boot`.
pub fn go_to(generation: u32, when: &str) {
    activation("GoTo", "ts", &[&generation.to_string(), when]);
}

/// The number of the version that the profile leads to.
fn chosen() -> u32 {
    let link = machine().succeed(format!("readlink {PROFILE}"));
    let number = link
        .trim()
        .split('-')
        .nth(1)
        .and_then(|number| number.parse().ok());
    number.unwrap_or_else(|| panic!("{PROFILE} leads to {link}"))
}

/// A version whose build is done. Doma's helper makes it the one for the next start.
pub fn install(system: &str) {
    let before = chosen();
    machine().succeed(format!("nix-env -p {PROFILE} --set {system}"));
    let number = chosen();
    machine().succeed(format!("nix-env -p {PROFILE} --switch-generation {before}"));
    go_to(number, "next-boot");
    assert_eq!(
        machine().succeed(format!("readlink -f {PROFILE}")).trim(),
        system
    );
}

/// Waits until no version in the boot menu has to prove itself any more.
pub fn all_marked_good() {
    machine().wait_for_unit("boot-complete.target");
    machine().wait_until_succeeds_within("! ls /boot/loader/entries | grep -F -- +", PATIENCE);
}

/// The first start of the computer, up to a boot menu with one good version in it.
pub fn first_version_proves_itself() {
    machine().start_and_let_it_restart();
    started_after(1);
    assert_eq!(running(), fact("good"));
    all_marked_good();
    // The entry was written while the disk was made, and names the ID that the machine had there. The first change of the
    // menu writes it again, as a version that has to prove itself once more.
    go_to(1, "next-boot");
    restart_and_connect();
    started();
    all_marked_good();
    tries_are(&[(1, "")]);
}

/// Restarts into a version without a greeter and waits until the first version is back. Nobody is at the computer.
pub fn gives_way(generation: u32, others: &[(u32, &str)]) {
    machine().succeed("sync");
    restart_and_connect();
    for counter in ["+2-1", "+1-2", "+0-3"] {
        assert_eq!(running(), fact("bad"), "with {counter}");
        tries_are(&[others, &[(generation, counter)]].concat());
        machine().wait_for_console_text("The greeter didn't start with this version", PATIENCE);
        machine().reconnect();
    }
    started_after(3);
    assert_eq!(running(), fact("good"), "after three tries");
}
