//! A menu before the start that hangs (`crates/boot-menu`): the watchdog of the firmware ends it, and the next start goes without
//! it. Nobody has to switch the computer off.
//!
//! The menu of this test has the watchdog after 5 seconds and not after 30 (`nix/boot-menu/default.nix`).

use doma_machines::menu::*;
use doma_machines::*;

pub fn test() {
    has_a_menu_with("hang");

    subtest("The menu hangs, and the computer starts all the same");
    restart_into_the_firmware();
    machine().reconnect();
    started();
    assert_eq!(running(), fact("good"));
    assert_eq!(began_with(), "Doma");
    let state = menu_state();
    assert!(state.starts_with("stuck 1 rested"), "{state}");
}
