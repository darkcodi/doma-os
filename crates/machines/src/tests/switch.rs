//! Installing an app the way its owner does it, on a computer that gets apps, builds and switches by itself: Software, Install,
//! and the app opens. The system stays as it is, and so does the menu before the start. Then a service, which is a part of the
//! system: it is built, and Activate switches to it. Nothing is made up here. The profile service has Nix make the set of apps,
//! the activation helper has it build the system, and both do it without a network.
//!
//! It is a terminal, because Blender needs 4.8 GB. The files of the app itself are on the disk already, in place of a package
//! cache. What is put together from them, the set of apps and the system, is made during the test.
//!
//! It also says how long an app takes, from the click to its window: as the first one, and beside 19 others.
//!
//! At the end, somebody else's profile whose lock file names another source of Doma: first on the owner's build, and then on
//! the one of its author.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use doma_machines::*;

const NIX: &str = "nix --extra-experimental-features nix-command";
const PROFILE: &str = ".config/doma/doma.toml";

/// Installs foot in Software and opens it from the Start menu. Says how long each part took. Nothing else may change: not the
/// system, and not the menu before the start.
fn install_foot(picture: &str) {
    let (system, versions, menu) = (running(), generations(), boot_menu());
    let clicked = install_app("foot");
    let after = |what: &str| {
        let seconds = clicked.elapsed().as_secs_f32();
        log(&format!(
            "TIME {what} {seconds:.1} s after the click on Install"
        ));
    };
    app_is_installed("foot", APP);
    after("foot is installed");
    open_app("foot");
    wait_for_window("foot");
    after("its window is there");
    photo(picture);
    after("a picture of it is there");
    assert_eq!(
        (running(), generations(), boot_menu()),
        (system, versions, menu)
    );
    assert_eq!(pending(), [""; 0]);
}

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

    subtest("Install in Software, and the app is there, without a build and without Activate");
    // The system has brought a set along, with nothing in it.
    let empty = app_set();
    assert_eq!(
        empty,
        machine()
            .succeed(format!("readlink -f {first}/doma/apps"))
            .trim()
    );
    has_program("foot", false, PATIENCE);
    menu_has("foot", false, PATIENCE);
    install_foot("01-the-first-app");
    machine().send_chars("cat /etc/hostname > typed-here\n");
    machine().wait_until_succeeds_within("grep -x vm /home/amber/typed-here", PATIENCE);
    press("meta_l-q");
    photo("02-software");
    machine().succeed(format!(r#"grep -F '"foot"' /home/amber/{PROFILE}"#));
    has_program("foot", true, PATIENCE);
    assert_eq!(apps_there(), ["foot"]);
    // Nix keeps it, and the menu has it.
    let set = app_set();
    assert_ne!(set, empty);
    machine().succeed(format!(
        "nix-store --query --roots {set} | grep -F /per-user/amber/"
    ));
    close("software", id("software.search"));
    menu_has("foot", true, PATIENCE);

    subtest("A service is built, and nothing changes until Activate");
    let session = machine().succeed("loginctl list-sessions --no-legend");
    open_page("Services");
    click("settings", id("settings.service.ssh"));
    shows("settings", id("settings.service.ssh").is("checked", true));
    close_page();
    click("taskbar", id("taskbar.changes"));
    shows(
        "changes",
        id("changes.activate").is("disabled", false).patience(BUILD),
    );
    photo("03-built");
    assert_eq!(running(), first);
    machine().succeed("! systemctl is-active sshd.service");

    subtest("Activate switches the running system, and the apps stay as they are");
    close("changes", id("changes.message"));
    activate();
    let second = running();
    assert_ne!(second, first);
    machine().succeed("systemctl is-active sshd.service");
    let expected = BTreeMap::from([(2, (true, false)), (1, (false, true))]);
    assert_eq!(generations(), expected);
    assert_eq!(pending(), [""; 0]);
    assert_eq!(app_set(), set);
    // It has no apps in it, and would make the same sets.
    machine().fail(format!(
        "test -e {second}/sw/bin/foot || test -e {second}/doma/apps"
    ));
    let maker =
        |system: &str| machine().succeed(format!("readlink -f {system}/doma/make-apps.nix"));
    assert_eq!(maker(&second), maker(&first));
    // The version says what it was made from, and the menu at the start of the computer offers both.
    let setup = json(&machine().succeed(format!("cat {second}/doma/setup.json")));
    assert_eq!(setup["services"]["remote-sign-in"], true);
    let tries = counters();
    assert_eq!(tries[&2], "+3", "{tries:?}");
    assert_eq!(
        machine().succeed("loginctl list-sessions --no-legend"),
        session,
        "somebody was signed out"
    );

    subtest("After a restart, the computer has this version, and it counts as good");
    machine().succeed("sync");
    restart_and_connect();
    started();
    assert_eq!(running(), second);
    sign_in();
    marked_good(2);
    assert_eq!(app_set(), set);
    open_app("foot");
    wait_for_window("foot");
    photo("04-after-a-restart");
    press("meta_l-q");

    subtest("Somebody writes 19 other apps into the profile instead, and all of them come");
    let others: Vec<String> = fact("others").split(' ').map(String::from).collect();
    assert_eq!(others.len(), 19);
    let list = Regex::new(r"(?s)apps = \[.*?\]").expect("a mistake");
    let profile = amber(format!("cat {PROFILE}"));
    assert_eq!(list.find_iter(&profile).count(), 1, "{profile}");
    let profile = list.replace(&profile, format!("apps = {}", json!(others)));
    let begin = Instant::now();
    amber(format!(
        "echo {} | base64 -d > new && mv new {PROFILE}",
        BASE64_STANDARD.encode(&*profile)
    ));
    has_program("foot", false, APP);
    let seconds = begin.elapsed().as_secs_f32();
    log(&format!(
        "TIME foot is gone {seconds:.1} s after the profile has changed"
    ));
    wait_until(BUILD, "not all apps are there", || {
        apps_there().len() == others.len()
    });
    let seconds = begin.elapsed().as_secs_f32();
    log(&format!(
        "TIME 19 apps are there {seconds:.1} s after the profile has changed"
    ));
    assert_eq!(apps_there(), others);
    wait_until(PATIENCE, "something is still under way", || {
        pending().is_empty()
    });
    assert_eq!(running(), second);

    subtest("One more app beside those 19, on a computer that has just started");
    machine().succeed("sync");
    restart_and_connect();
    started();
    assert_eq!(running(), second);
    sign_in();
    assert_eq!(apps_there(), others);
    install_foot("05-one-more-app");
    press("meta_l-q");
    close("software", id("software.search"));
    assert_eq!(apps_there().len(), others.len() + 1);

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
    let changed = list.replace(&changed, r#"apps = ["tree"]"#);
    // With another service, so that there is a system to build.
    let ssh = "remote-sign-in = true";
    let changed = changed
        .replace("bluetooth = false\n", "")
        .replace(ssh, &format!("{ssh}\nbluetooth = true"));
    assert!(
        changed.contains(r#""Theirs""#)
            && changed.contains("bluetooth")
            && !changed.contains("foot"),
        "{changed}"
    );
    for (name, content) in [("flake.lock", theirs.to_string()), ("doma.toml", changed)] {
        let content = BASE64_STANDARD.encode(content);
        amber(format!("echo {content} | base64 -d > theirs/{name}"));
    }

    subtest("On the owner's build, the system is made from the owner's source");
    let setup = json(&machine().succeed(format!("cat {second}/doma/setup.json")));
    let made_from = use_theirs(&format!("--build {}", text(&setup["build"])));
    assert_eq!(source_in(&made_from), my_source);
    // The apps have come with it.
    assert_eq!(apps_there(), ["tree"]);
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
    photo("06-shows-at-the-next-start");
    assert_eq!(pending(), ["What starts the computer"]);
}
