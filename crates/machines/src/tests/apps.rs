//! Acceptance test 31 in docs/TESTING.md, "An app at once, or not at all": the power fails in the moment in which a new app is
//! there. Nix doesn't wait for the files of what it makes, so this is when a link could lead to empty ones. Whatever happens, the
//! link leads to one whole set, and the computer has the apps of the profile soon after its owner has signed in.
//!
//! What a kill leaves behind is in `services/profile-service/tests/interrupted.rs`. How Nix finds files that a power cut has taken
//! is in `nix/checks/store.nix`.

use doma_machines::*;

/// Everything that the set leads to is on the disk, letter by letter as Nix knows it.
fn is_whole(set: &str) {
    machine().succeed_within(
        format!("nix --extra-experimental-features nix-command store verify --no-trust --recursive {set}"),
        PATIENCE,
    );
}

pub fn test() {
    machine().start_and_let_it_restart();
    started_after(1);
    start_fresh();
    let before = app_set();
    assert_eq!(apps_there(), ["hello"]);

    subtest("The power fails in the moment in which the app is there");
    write_apps(&["foot", "hello"]);
    has_program("foot", true, APP);
    machine().crash();
    machine().start_and_let_it_restart();
    started();
    let (set, there) = (app_set(), apps_there());
    machine().log(&format!("after the power cut: {there:?}"));
    // The one from before is just as good, but nothing in between.
    if set != before {
        assert_eq!(there, ["foot", "hello"]);
    }
    is_whole(&set);

    subtest("After the sign-in, the computer has all apps of the profile");
    sign_in();
    has_apps(&["foot", "hello"], APP);
    is_whole(&app_set());
    amber(format!("{APPS}/bin/foot --version"));
    // Meanwhile, Doma has looked for what the power cut has taken from the Nix store.
    machine().wait_for_unit("doma-whole-store.service");
}
