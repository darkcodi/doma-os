//! Installing an app the way its owner does it, on a computer that builds and switches by itself: Software, Install, Activate,
//! and the app opens. Nothing is made up here. The profile service freezes the profile, the activation helper works out what
//! it leads to and has Nix build it, without a network, and the running system becomes that version.
//!
//! It is a terminal, because Blender needs 4.8 GB. The files of the app itself are on the disk already, in place of a package
//! cache. The system around it is built during the test.
//!
//! At the end, somebody else's profile whose lock file names another source of Doma: first on the owner's build, and then on
//! the one of its author.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use doma_machines::*;

const NIX: &str = "nix --extra-experimental-features nix-command";

/// Use on This Machine, for the profile in `~/theirs`. Returns the lock file that the running system was made with.
fn use_theirs(build: &str) -> Value {
    let bus = "HOME=/home/amber XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus";
    let doma = format!("cd /home/amber && runuser -u amber -- env {bus} doma --json profile");
    let opened = json(
        &machine().succeed_within(format!("{doma} open /home/amber/theirs {build}"), PATIENCE),
    );
    machine().log(&format!("the differences: {:#}", opened["differences"]));
    let before = running();
    let use_it = format!("{doma} use {}", text(&opened["snapshot"]));
    machine().succeed(format!(
        "rm -f /tmp/code; (code=0; {use_it} > /tmp/said 2>&1 || code=$?; echo $code > /tmp/code) >&2 &"
    ));
    click("confirm", id("confirm.allow"));
    machine().wait_until_succeeds_within("test -s /tmp/code", BUILD);
    let code = machine().succeed("cat /tmp/code");
    assert_eq!(code.trim(), "0", "{}", machine().succeed("cat /tmp/said"));
    assert_ne!(running(), before);
    let setup = json(&machine().succeed("cat /run/current-system/doma/setup.json"));
    assert_eq!(setup["name"], "Theirs");
    json(&machine().succeed("cat /run/current-system/doma/flake.lock"))
}

/// The source of Doma in a lock file, by its hash.
fn source_in(lock: &Value) -> &str {
    text(&lock["nodes"]["doma"]["locked"]["narHash"])
}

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
        "Somebody's profile comes with a Doma of its author's, which is on this computer as well",
    );
    amber("cp -r .config/doma theirs && rm -rf theirs/.git theirs/hosts");
    let mine = json(&amber("cat .config/doma/flake.lock"));
    // It leaves a mark in every system that is made with it. Nix finds it by its hash and needs no network.
    machine().succeed(format!(
        "cp -r --no-preserve=ownership {} /tmp/source && chmod -R u+w /tmp/source",
        fact("source")
    ));
    let module = "/tmp/source/nix/tests/lib/in-a-test.nix";
    machine().succeed(format!(
        r#"sed -i '$ s|^}}|  environment.etc.made-with.text = "the author";\n}}|' {module}"#
    ));
    machine().succeed(format!("grep made-with {module}"));
    machine().succeed(format!("{NIX} store add --name source /tmp/source"));
    let their_source = machine().succeed(format!("{NIX} hash path /tmp/source"));
    let their_source = their_source.trim();
    let my_source = source_in(&mine);
    assert_ne!(their_source, my_source);
    let mut theirs = mine.clone();
    for node in ["doma", "doma_itself"] {
        let locked = &mut theirs["nodes"][node]["locked"];
        assert!(locked.is_object(), "{node} isn't in the lock file: {mine}");
        locked["narHash"] = their_source.into();
        locked["rev"] = "2".repeat(40).into();
    }
    let profile = amber("cat theirs/doma.toml");
    let name = Regex::new("(?m)^name = .*$").expect("a mistake");
    let changed = name.replace(&profile, r#"name = "Theirs""#);
    // Without the app, so that there is a system to build.
    let app = Regex::new(r#""foot",?"#).expect("a mistake");
    let changed = app.replace_all(&changed, "");
    assert!(
        changed.contains(r#""Theirs""#) && !changed.contains("foot"),
        "{changed}"
    );
    for (name, content) in [
        ("flake.lock", theirs.to_string()),
        ("doma.toml", changed.into_owned()),
    ] {
        let content = BASE64_STANDARD.encode(content);
        amber(format!("echo {content} | base64 -d > theirs/{name}"));
    }

    subtest("On the owner's build, the system is made from the owner's source");
    let setup = json(&machine().succeed(format!("cat {second}/doma/setup.json")));
    let made_from = use_theirs(&format!("--build {}", text(&setup["build"])));
    assert_eq!(source_in(&made_from), my_source);
    assert!(!made_from.to_string().contains(their_source), "{made_from}");
    assert_eq!(pending(), [""; 0]);
    machine().fail("test -e /run/current-system/etc/made-with");

    subtest("On the author's build it is the other one, so the test can tell them apart");
    let made_from = use_theirs("");
    assert_eq!(source_in(&made_from), their_source);
    machine().succeed("grep -Fx 'the author' /run/current-system/etc/made-with");
    assert_eq!(pending(), [""; 0]);

    subtest(
        "Your changes says so if the computer was started with something else than what it would start with now",
    );
    // Putting another initrd together takes tools that this computer doesn't have. So it gets another past instead.
    machine().succeed(
        "cp -a $(readlink -f /run/booted-system) /run/before && chmod u+w /run/before && rm /run/before/initrd",
    );
    machine().succeed(
        "cd /tmp && (cat /run/booted-system/initrd; echo source/flake.nix | cpio -o -H newc) > /run/before/initrd",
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
