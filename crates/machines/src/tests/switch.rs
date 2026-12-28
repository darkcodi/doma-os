//! Installing an app the way its owner does it, on a computer that builds and switches by itself: Software, Install, Activate,
//! and the app opens. Nothing is made up here. The profile service freezes the profile, the activation helper works out what
//! it leads to and has Nix build it, without a network, and the running system becomes that version.
//!
//! It is a terminal, because Blender needs 4.8 GB. The files of the app itself are on the disk already, in place of a package
//! cache. The system around it is built during the test.

use doma_machines::*;

pub fn test() {
    machine().start_and_let_it_restart();
    started_after(1);
    let first = fact("first");
    assert_eq!(running(), first);

    subtest("After Start fresh, the profile says what the computer runs already");
    start_fresh();
    assert_eq!(pending(), [""; 0]);

    subtest("Software finds the app, and Install puts one line into the profile");
    open_app("software");
    shows("software", id("software.search").is("focused", true));
    machine().send_chars("foot");
    click("software", id("software.app.foot"));
    shows("software", id("software.title").is("name", "foot"));
    photo("01-software");
    click("software", id("software.install"));
    shows("software", id("software.state"));
    // The window says that it is being installed as soon as it has asked.
    machine().wait_until_succeeds_within(
        r#"grep -F '"foot"' /home/amber/.config/doma/doma.toml"#,
        PATIENCE,
    );

    subtest("It is built, and nothing changes until Activate");
    photo("02-building");
    shows(
        "software",
        id("software.state").is("value", "built").patience(BUILD),
    );
    photo("03-built");
    assert_eq!(running(), first);
    machine().fail("test -e /run/current-system/sw/bin/foot");

    subtest("Activate switches the running system");
    let session = machine().succeed("loginctl list-sessions --no-legend");
    click("software", id("software.activate"));
    shows(
        "software",
        id("software.app.foot")
            .is("value", "Installed")
            .patience(BUILD),
    );
    photo("04-installed");
    let second = running();
    assert_ne!(second, first);
    machine().succeed(format!("test -x {second}/sw/bin/foot"));
    let expected = BTreeMap::from([(2, (true, false)), (1, (false, true))]);
    assert_eq!(generations(), expected);
    assert_eq!(pending(), [""; 0]);
    // The version says what it was made from, and the menu at the start of the computer offers both.
    let setup = json(&machine().succeed(format!("cat {second}/doma/setup.json")));
    assert_eq!(setup["software"]["apps"], json!(["foot"]));
    let tries = counters();
    assert_eq!(tries[&2], "+3", "{tries:?}");
    assert_eq!(
        machine().succeed("loginctl list-sessions --no-legend"),
        session,
        "somebody was signed out"
    );

    subtest("The app is in the menu and opens");
    open_app("foot");
    wait_for_window("foot");
    machine().send_chars("cat /etc/hostname > typed-here\n");
    machine().wait_until_succeeds_within("grep -x vm /home/amber/typed-here", PATIENCE);
    photo("05-the-app");

    subtest("After a restart, the computer has this version, and it counts as good");
    machine().succeed("sync");
    restart_and_connect();
    started();
    assert_eq!(running(), second);
    sign_in();
    marked_good(2);
    open_app("foot");
    wait_for_window("foot");
    photo("06-after-a-restart");
    press("meta_l-q");

    subtest(
        "Your changes says so if the computer was started with something else than what it would start with now",
    );
    // Putting another initrd together takes tools that this computer doesn't have. So it gets another past instead.
    machine().succeed(
        "cp -a $(readlink -f /run/booted-system) /run/before && chmod u+w /run/before && rm /run/before/initrd",
    );
    machine().succeed(
        "cd /tmp && touch more && (cat /run/booted-system/initrd; echo more | cpio -o -H newc) > /run/before/initrd",
    );
    machine().succeed("ln -sfn /run/before /run/booted-system");
    click("taskbar", id("taskbar.changes"));
    shows(
        "changes",
        id("changes.state.next-start-initrd").is("name", "Starts after a restart"),
    );
    shows("changes", id("changes.restart").is("disabled", false));
    photo("07-shows-at-the-next-start");
    assert_eq!(pending(), ["What starts the computer"]);
}
