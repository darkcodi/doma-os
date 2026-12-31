//! Acceptance test 31 in docs/TESTING.md, the way its owner does it: Software, Install, and the app opens. The system stays as it
//! is, and so does the menu before the start. Nothing is made up here: the profile service has Nix make the set of apps, without a
//! network. The files of the app itself are on the disk already, in place of a package cache. It is a terminal, because Blender
//! needs 4.8 GB.
//!
//! Then another version of the system takes over, one with a service. It is finished before the test begins. The app stays open,
//! and it stays installed. `apps.rs` lets the power fail.

use doma_machines::updates::install;
use doma_machines::*;

pub fn test() {
    machine().start_and_let_it_restart();
    started_after(1);
    let (first, second) = (fact("first"), fact("second"));
    assert_eq!(running(), first);
    start_fresh();
    assert_eq!(pending(), [""; 0]);

    subtest("Install in Software, and the app is there, without a build and without Activate");
    let (empty, versions, menu) = (app_set(), generations(), boot_menu());
    has_program("foot", false, PATIENCE);
    let clicked = install_app("foot");
    app_is_installed("foot", APP);
    log(&format!(
        "TIME foot is installed {:.1} s after the click on Install",
        clicked.elapsed().as_secs_f32()
    ));
    open_new_app("foot");
    wait_for_window("foot");
    machine().send_chars("cat /etc/hostname > typed-here\n");
    machine().wait_until_succeeds_within("grep -x vm /home/amber/typed-here", PATIENCE);
    photo("01-the-app");
    assert_eq!(
        (running(), generations(), boot_menu()),
        (first, versions, menu)
    );
    assert_eq!(pending(), [""; 0]);
    assert_eq!(apps_there(), ["foot"]);
    amber(format!("grep -F '\"foot\"' {}/doma.toml", profile_folder()));
    // Nix keeps it.
    let set = app_set();
    assert_ne!(set, empty);
    machine().succeed(format!(
        "nix-store --query --roots {set} | grep -F /per-user/amber/"
    ));

    subtest("Another version of the system takes over, and the session and the apps stay");
    greeter_is_over();
    is_online();
    let sessions = || machine().succeed("loginctl list-sessions --no-legend");
    let session = sessions();
    machine().fail("systemctl is-active tailscaled.service");
    install(&second, "now");
    machine().wait_until_succeeds_within("systemctl is-active tailscaled.service", PATIENCE);
    in_session("doma profile set services.tailscale true");
    assert_eq!(pending(), [""; 0]);
    assert_eq!((running(), app_set()), (second, set));
    let expected = BTreeMap::from([(2, (true, false)), (1, (false, true))]);
    assert_eq!(generations(), expected);
    // The next start is the first of its three tries.
    let tries = counters();
    assert_eq!(tries[&2], "+3", "{tries:?}");
    assert_eq!(sessions(), session, "somebody was signed out");
    wait_for_window("foot");
}
