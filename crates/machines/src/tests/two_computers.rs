//! Acceptance tests 29 and 30 in docs/TESTING.md, "One profile, two computers" and "Files that follow you", and what 20 says
//! about secrets without the installer.

use doma_machines::*;
use image::{ImageFormat, RgbImage};
use std::io::Cursor;

const REPOSITORY: &str = "ssh://git@192.168.1.1/srv/profile.git";
const SECRET: &str = "only-for-my-computers";
const SECOND_SECRET: &str = "changed-after-the-attic";

/// The system on an installed disk knows nothing of the test, so it gets its address like on a desk.
fn join_the_network(number: usize) {
    machine().wait_for_unit("NetworkManager.service");
    let mac = format!("52:54:00:12:01:{number:02x}");
    let found = machine().succeed(format!("grep -l {mac} /sys/class/net/*/address"));
    let device = found.split('/').nth(4).expect("no device has this address");
    machine().succeed(format!(
        "nmcli connection add type ethernet ifname {device} con-name lan ipv4.method manual \
         ipv4.addresses 192.168.1.{number}/24 ipv6.method disabled && nmcli connection up lan"
    ));
}

// --- The doma command, as amber types it

fn terminal(words: &str) -> String {
    let bus = "HOME=/home/amber XDG_RUNTIME_DIR=/run/user/1000 \
               DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus";
    format!("cd /home/amber && runuser -u amber -- env {bus} doma --json {words}")
}

fn doma(words: &str) -> Value {
    doma_within(words, PATIENCE)
}

fn doma_within(words: &str, patience: Duration) -> Value {
    let answer = machine().succeed_within(terminal(words), patience);
    if answer.trim().is_empty() {
        return Value::Null;
    }
    json(&answer)
}

fn doma_says_no(words: &str) -> String {
    machine().fail_within(format!("{} 2>&1", terminal(words)), PATIENCE)
}

/// The same, for something that Doma asks about before a program from outside may do it.
fn doma_asks(words: &str, patience: Duration) -> Value {
    let command = terminal(words);
    machine().succeed(format!(
        "rm -f /tmp/said /tmp/code; ({command} > /tmp/said 2> /tmp/why; echo $? > /tmp/code) >&2 &"
    ));
    click("confirm", id("confirm.allow"));
    machine().wait_until_succeeds_within("test -s /tmp/code", patience);
    let code = machine().succeed("cat /tmp/code");
    if code.trim() != "0" {
        panic!("{}", machine().succeed("cat /tmp/said /tmp/why"));
    }
    json(&machine().succeed("cat /tmp/said"))
}

/// What people do on the page of their Git host.
fn show_git_host_the_key() {
    let key = profile_says("GitKey");
    machine_named("attic").succeed(format!("echo {} >> /run/git-keys", quote(&key)));
}

fn save_and_push(message: &str) {
    doma(&format!("profile commit -m {}", quote(message)));
    doma("profile push");
}

/// The same, if apps are among them. They are there at once, so Doma asks first.
fn get_changes_with_apps() {
    doma("profile look");
    doma_asks("profile get-changes", PATIENCE);
}

fn get_changes(answers: &[String]) {
    doma("profile look");
    let answers: String = answers
        .iter()
        .map(|answer| format!(" --answer {answer}"))
        .collect();
    doma(&format!("profile get-changes{answers}"));
}

fn in_profile(path: &str) -> String {
    machine().succeed(format!("cat /home/amber/.config/doma/{path}"))
}

fn has(path: &str, content: &str) {
    let found = machine().succeed(format!("cat /home/amber/{path}"));
    assert_eq!(found, format!("{content}\n"), "{path}");
}

fn access() -> Value {
    profile_service("Access")
}

/// Everything that can be read in a window, from top to bottom.
fn words_in(window: &str) -> Vec<String> {
    fn read(node: &Value, found: &mut Vec<String>) {
        if let Some(name) = node["name"].as_str().filter(|name| !name.is_empty()) {
            found.push(name.into());
        }
        match node {
            Value::Object(parts) => parts.values().for_each(|part| read(part, found)),
            Value::Array(parts) => parts.iter().for_each(|part| read(part, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    read(&screen(json!({"do": "tree", "window": window})), &mut found);
    found
}

fn wait_until_gone(window: &str, target: Target) {
    shows(window, target.is("gone", true));
}

/// A picture with a few hundred colors.
fn paint(path: &str) {
    let picture = RgbImage::from_fn(64, 64, |x, y| [x as u8 * 4, y as u8 * 4, 128].into());
    let mut png = Cursor::new(Vec::new());
    picture
        .write_to(&mut png, ImageFormat::Png)
        .unwrap_or_else(|error| panic!("{error}"));
    machine().write_file("/tmp/picture", png.get_ref());
    amber(format!(
        "mkdir -p $(dirname {path}) && cat /tmp/picture > {path}"
    ));
}

pub fn test() {
    let (desktop, thinkpad, attic) = (
        machine_named("desktop"),
        machine_named("thinkpad"),
        machine_named("attic"),
    );
    start_all();
    for (number, computer) in (1..).zip([&attic, &desktop, &thinkpad]) {
        at(computer);
        folders_shown();
        if *computer != attic {
            join_the_network(number);
        }
    }
    attic.succeed(
        "install -d -o git -g git /srv && \
         runuser -u git -- git init --quiet --bare --initial-branch=main /srv/profile.git",
    );
    attic.succeed("touch /run/git-keys");
    attic.wait_for_unit("sshd.service");

    subtest("The desktop starts a profile and pushes it");
    at(&desktop);
    start_fresh();
    doma(&format!("profile set git.private {REPOSITORY}"));
    show_git_host_the_key();
    save_and_push("Where the profile is");
    let status = doma("status");
    assert_eq!(status["unpushed"], json!([]), "{status}");

    subtest("The desktop gets a recovery key, so that it can keep secrets");
    open_page("Computers");
    click("settings", id("settings.computer.recovery-key"));
    click("settings", id("settings.recovery.next"));
    shows(
        "settings",
        id("settings.recovery.step").is("name", "Write these words down, in this order."),
    );
    photo("01-recovery-key");
    let read = words_in("settings");
    let word = |number: u32| {
        let number = number.to_string();
        let at = read.iter().position(|word| *word == number);
        read[at.unwrap_or_else(|| panic!("no word {number}: {read:?}")) + 1].clone()
    };
    let recovery_key = (1..=24).map(word).collect::<Vec<_>>().join(" ");
    click("settings", id("settings.recovery.next"));
    shows(
        "settings",
        id("settings.recovery.typed").is("focused", true),
    );
    machine().send_chars(format!("{recovery_key}\n"));
    click("settings", id("settings.recovery.done"));
    assert_eq!(access(), json!({"state": "allowed"}));
    save_and_push("A recovery key");

    subtest("The thinkpad joins with the same profile");
    at(&thinkpad);
    sign_in();
    show_git_host_the_key();
    let opened = doma(&format!("profile open {REPOSITORY}"));
    doma_asks(&format!("profile use {}", text(&opened["snapshot"])), BUILD);
    let computers = list(&profile_service("Computers"));
    let names: Vec<&str> = computers.iter().map(|found| text(&found["name"])).collect();
    assert_eq!(names, ["desktop", "thinkpad"]);
    assert_eq!(access()["state"], "asking");
    save_and_push("The thinkpad");

    subtest("The desktop shows the code of the thinkpad, and Allow lets it in");
    open_page("Computers");
    let own = shows("settings", id("settings.computer.own-code"));
    let code = text(&own["value"]);
    photo("02-thinkpad-asks");
    at(&desktop);
    get_changes(&[]);
    open_page("Computers");
    assert_eq!(
        shows("settings", id("settings.computer.code"))["value"],
        code
    );
    photo("03-desktop-is-asked");
    click("settings", id("settings.computer.allow"));
    wait_until_gone("settings", id("settings.computer.code"));
    save_and_push("Let the thinkpad in");
    at(&thinkpad);
    get_changes(&[]);
    assert_eq!(access(), json!({"state": "allowed"}));

    subtest("On the desktop: apps, a shortcut, files and a folder");
    at(&desktop);
    // Both apps are there without a build, so Doma asks before a program from outside may get them. The service is for later.
    doma_asks("profile add software.apps tree --here", PATIENCE);
    doma_asks("profile add software.apps foot", PATIENCE);
    doma_asks("profile set services.remote-sign-in true", PATIENCE);
    doma("profile add shortcut Super+B --open foot");
    amber(
        "mkdir -p .aws Projects/film Sample && echo 'buy milk' > notes.txt && echo 'first cut' > Projects/film/a.txt",
    );
    amber(format!(
        "echo {SECRET} > .aws/credentials && chmod 600 .aws/credentials && echo hello > Sample/kept.txt"
    ));
    doma("include notes.txt");
    doma("include --encrypted .aws/credentials");
    doma("include --here Projects/film");
    doma("profile keep Sample");
    save_and_push("What the desktop has");

    subtest(
        "On the thinkpad: another wallpaper, only there. Its push finds the newer versions first",
    );
    at(&thinkpad);
    paint("/home/amber/.config/doma/assets/harbor.png");
    doma(
        r#"profile set --here appearance.wallpaper '{ file = "assets/harbor.png", fit = "fill" }'"#,
    );
    doma("profile commit -m Harbor");
    let said = doma_says_no("profile push");
    assert!(said.contains("newer"), "{said}");
    get_changes_with_apps();
    doma("profile push");
    at(&desktop);
    get_changes(&[]);

    subtest("Both have what is for both, and each has its own");
    for (computer, apps, wallpaper) in [
        (&desktop, vec!["foot", "tree"], None),
        (&thinkpad, vec!["foot"], Some("assets/harbor.png")),
    ] {
        at(computer);
        let setup = doma("profile show");
        let mut found = texts(&setup["software"]["apps"]);
        found.sort();
        assert_eq!(found, apps);
        let shortcuts = list(&setup["shortcut"]);
        let keys: Vec<&str> = shortcuts.iter().map(|one| text(&one["keys"])).collect();
        assert_eq!(keys, ["Super+B"]);
        has("notes.txt", "buy milk");
        has(".aws/credentials", SECRET);
        assert_eq!(
            machine().succeed("stat -c %U:%a /home/amber/.aws/credentials"),
            "amber:600\n"
        );
        assert_eq!(setup["appearance"]["wallpaper"]["file"].as_str(), wallpaper);
    }
    machine().fail("test -e /home/amber/Projects/film");
    // The helper moves a folder that came with the changes on its own time.
    let keeps_sample = || {
        wait_until(PATIENCE, "~/Sample isn't kept", || {
            kept().contains(&"~/Sample".into())
        });
    };
    keeps_sample();

    subtest("The repository has the text as it is, and nobody can read the credentials in it");
    let everything = "runuser -u git -- git -C /srv/profile.git cat-file --batch-all-objects \
         --batch-check='%(objectname)' | runuser -u git -- git -C /srv/profile.git cat-file --batch";
    attic.succeed(format!("{everything} | grep -aF 'buy milk'"));
    attic.fail(format!("{everything} | grep -aF {SECRET}"));

    subtest("The apps are where they should be, and each computer builds its own system");
    for (computer, apps) in [(&desktop, vec!["foot", "tree"]), (&thinkpad, vec!["foot"])] {
        at(computer);
        let before = running();
        doma_within("profile build", BUILD);
        assert_eq!(apps_there(), apps);
        machine().succeed("! systemctl is-active sshd.service");
        doma_asks("profile activate", BUILD);
        assert_ne!(running(), before);
        machine().succeed("systemctl is-active sshd.service");
        assert_eq!(apps_there(), apps);
        assert_eq!(pending(), Vec::<String>::new());
    }
    has_program("tree", false, PATIENCE);
    press("meta_l-b");
    wait_for_window("foot");
    photo("04-thinkpad");

    subtest("Both change the same setting and the same file, and Doma asks which one to keep");
    at(&desktop);
    doma("profile set night-light.warmth 3000");
    amber("echo 'buy bread' > notes.txt");
    save_and_push("Warm");
    at(&thinkpad);
    doma("profile set night-light.warmth 5000");
    amber("echo 'buy oats' > notes.txt");
    doma("profile commit -m Cold");
    doma("profile look");
    let questions = list(&doma("profile incoming")["questions"]);
    let different: BTreeSet<String> = questions
        .iter()
        .map(|question| question["here"].to_string())
        .collect();
    assert_eq!(different.len(), 2, "{questions:?}");
    assert!(
        questions
            .iter()
            .all(|question| question["from"] == "desktop"),
        "{questions:?}"
    );
    let before = in_profile("doma.toml");
    let said = doma_says_no("profile get-changes");
    assert!(said.contains("both computers"), "{said}");
    assert_eq!(in_profile("doma.toml"), before);
    let answer = |question: &Value| {
        let notes = text(&question["about"]).contains("notes");
        let side = if notes { "here" } else { "there" };
        format!("{}={side}", text(&question["id"]))
    };
    get_changes(&questions.iter().map(answer).collect::<Vec<_>>());
    assert_eq!(doma("profile get night-light.warmth"), 3000);
    has("notes.txt", "buy oats");
    doma("profile push");
    at(&desktop);
    get_changes(&[]);
    has("notes.txt", "buy oats");

    subtest("The desktop stops keeping a folder, and the thinkpad still has it, with its files");
    at(&thinkpad);
    amber("echo mine > Sample/here.txt");
    at(&desktop);
    doma("profile stop-keeping Sample");
    save_and_push("Without Sample");
    at(&thinkpad);
    get_changes(&[]);
    assert!(in_profile("hosts/thinkpad/doma.toml").contains("~/Sample"));
    assert!(!in_profile("doma.toml").contains("~/Sample"));
    keeps_sample();
    has("Sample/here.txt", "mine");
    save_and_push("Sample stays here");

    subtest("A share from the thinkpad has the setup of that computer, and no names of computers");
    doma_asks(
        "profile share --form folder --to /home/amber/shared --yes",
        SOON,
    );
    let shared = machine().succeed("cat /home/amber/shared/doma.toml");
    assert!(
        shared.contains(r#""foot""#)
            && !shared.contains(r#""tree""#)
            && shared.contains("assets/harbor.png"),
        "{shared}"
    );
    machine().fail("grep -rwiE 'thinkpad|attic|hosts' /home/amber/shared");
    machine().fail("find /home/amber/shared | grep -E 'hosts|secrets|credentials'");
    machine().fail(format!("grep -rF {SECRET} /home/amber/shared"));

    subtest("A third computer has the profile, and can't read the credentials");
    at(&attic);
    sign_in();
    show_git_host_the_key();
    let opened = doma(&format!("profile open {REPOSITORY}"));
    let started = doma_asks(
        &format!("profile use {} --no-wait", text(&opened["snapshot"])),
        SOON,
    );
    machine().wait_until_succeeds_within("test -e /home/amber/notes.txt", PATIENCE);
    // This one has nothing on its disk to build a system from.
    let job = text(&started["job"]);
    in_session(format!(
        "busctl --user call os.doma.Profile /os/doma/Profile os.doma.Profile1 Cancel s {job}"
    ));
    has("notes.txt", "buy oats");
    machine().fail("test -e /home/amber/.aws/credentials");
    let waiting = access();
    let code = text(&waiting["code"]);
    save_and_push("The attic");
    get_changes(&[]);
    machine().fail("test -e /home/amber/.aws/credentials");

    subtest("The thinkpad compares the code and allows it");
    at(&thinkpad);
    get_changes(&[]);
    open_page("Computers");
    assert_eq!(
        shows("settings", id("settings.computer.code"))["value"],
        code
    );
    click("settings", id("settings.computer.allow"));
    wait_until_gone("settings", id("settings.computer.code"));
    save_and_push("Let the attic in");
    at(&attic);
    get_changes(&[]);
    has(".aws/credentials", SECRET);

    subtest("The desktop removes the third computer, which can't read what is written after that");
    at(&desktop);
    get_changes(&[]);
    open_page("Computers");
    click("settings", id("settings.computer.attic"));
    click("settings", id("settings.computer.remove"));
    photo("05-remove-a-computer");
    click("settings", id("settings.computer.remove.confirm"));
    wait_until_gone("settings", id("settings.computer.attic"));
    machine().fail("test -e /home/amber/.config/doma/hosts/attic");
    amber(format!("echo {SECOND_SECRET} > .aws/credentials"));
    save_and_push("Without the attic");
    at(&attic);
    get_changes(&[]);
    assert_eq!(access(), json!({"state": "not-allowed"}));
    has(".aws/credentials", SECRET);
    at(&thinkpad);
    get_changes(&[]);
    has(".aws/credentials", SECOND_SECRET);

    subtest("The recovery key opens the secrets without another computer");
    at(&attic);
    open_page("Computers");
    click("settings", id("settings.computer.recovery-key"));
    shows(
        "settings",
        id("settings.recovery.typed").is("focused", true),
    );
    machine().send_chars(format!("{recovery_key}\n"));
    click("settings", id("settings.recovery.done"));
    assert_eq!(access(), json!({"state": "allowed"}));
    machine().wait_until_succeeds_within(
        format!("grep -Fx {SECOND_SECRET} /home/amber/.aws/credentials"),
        PATIENCE,
    );
}
