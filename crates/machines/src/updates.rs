//! Versions that are on the disk already, and what the boot menu knows about them. `nix/tests/lib/updates.nix` has the computers
//! for tests that are only about starting.

use crate::boots::PATIENCE;
use crate::run::machine;
use crate::versions::{boot_menu, counters};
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

/// Writes down what is known about the starts of a version, as if it had been through them. Nothing is a good version, and
/// `+1-2` has one try left.
pub fn set_tries(generation: u32, tries: &str) {
    let (id, now) = &boot_menu()[&generation];
    if now != tries {
        machine().succeed(format!(
            "cd /boot/loader/entries && mv {id}{now}.conf {id}{tries}.conf && sync"
        ));
    }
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

/// Goes to a version whose build is done, `now` or at the `next-boot`. Doma's helper does that, as it does for Activate. Root asks for
/// it here, because a program of the owner would need a click first (`tests/guard.rs`).
/// Returns its number.
pub fn install(system: &str, when: &str) -> u32 {
    let before = chosen();
    machine().succeed(format!("nix-env -p {PROFILE} --set {system}"));
    let number = chosen();
    machine().succeed(format!("nix-env -p {PROFILE} --switch-generation {before}"));
    machine().succeed_within(
        format!(
            "busctl --system --timeout=600 call os.doma.Activation /os/doma/Activation os.doma.Activation1 \
             GoTo ts {number} {when}"
        ),
        PATIENCE,
    );
    assert_eq!(
        machine().succeed(format!("readlink -f {PROFILE}")).trim(),
        system
    );
    number
}

/// Waits until no version in the boot menu has to prove itself any more. Before that, its entry must not be written anew.
pub fn all_marked_good() {
    machine().wait_for_unit("boot-complete.target");
    machine().wait_until_succeeds_within("! ls /boot/loader/entries | grep -F -- +", PATIENCE);
}
