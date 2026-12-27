//! A stock Doma, used as its owner does: Firefox, the terminal and Control Panel. Nothing of what they write into the home folder
//! is gone after a restart if somebody would miss it, so nobody is warned. First with the profile that the image of 0.1.0 made,
//! which keeps six folders and nothing of apps, and then with a new one.
//!
//! The log has everything that is in the home folder and in no kept folder. Whoever adds an app to `nix/starter` finds there
//! what it writes.

use doma_machines::*;
use std::thread::sleep;

/// `nix/starter/doma.toml` of 0.1.0, with the account that its installer added.
const FIRST: &str = r#"schema = 1
name = "Doma"
build = "0.1.0"

[software]
apps = ["firefox", "foot"]

[keep]
folders = [
  "~/Desktop",
  "~/Documents",
  "~/Downloads",
  "~/Music",
  "~/Pictures",
  "~/Videos",
]

[account]
name = "amber"
"#;

/// What 0.1.0 made of that profile: the folders of apps go at every restart.
const AS_BEFORE: &str = r#"[keep]
temporary = ["~/.config", "~/.local/share", "~/.local/state", "~/.ssh", "~/.gnupg"]
"#;

const HISTORY: &str = "/home/amber/.bash_history";
const FIREFOX: &str = "/home/amber/.config/mozilla/firefox/profiles.ini";

/// The list before a restart. The tests have a file of their own in the home folder, which is none of Doma's.
fn at_risk() -> Vec<String> {
    let witness = amber("cat witness; rm witness");
    let service = "os.doma.Profile /os/doma/Profile os.doma.Profile1";
    let answer = json(&in_session(format!(
        "busctl --user --json=short call {service} AtRisk"
    )));
    let left = machine().succeed(
        "find /home/amber -xdev -type f -printf '%P\\n' | grep -v '^\\.cache/' | sort | head -50",
    );
    machine().log(&format!("in no kept folder:\n{left}"));
    amber(format!("printf %s {} > witness", quote(&witness)));
    texts(&answer["data"][0])
}

fn use_the_apps() {
    open_app("firefox");
    wait_until(PATIENCE, "there is no window of Firefox", || {
        apps(&windows()).iter().any(|app| app.contains("firefox"))
    });
    machine().wait_for_file(FIREFOX, PATIENCE);
    // It writes some of its files only after a while.
    sleep(Duration::from_secs(10));
    open_app("terminal");
    wait_for_window("terminal");
    machine().send_chars("less /etc/os-release\n");
    sleep(Duration::from_secs(1));
    machine().send_chars("qexit\n");
    machine().wait_for_file(HISTORY, PATIENCE);
    open_app("settings");
    wait_for_window("settings");
}

fn nothing_is_at_risk() {
    let none: [&str; 0] = [];
    assert_eq!(at_risk(), none);
}

fn write_profile(text: &str) {
    machine().write_file("/run/profile.toml", text.as_bytes());
    amber("cat /run/profile.toml > .config/doma/doma.toml");
}

pub fn test() {
    machine().start();
    started();
    write_profile(FIRST);
    let git = "git -C .config/doma -c user.name=Amber -c user.email=amber@example.org";
    amber(format!(
        "{git} init -q -b main && {git} add . && {git} commit -q -m 'Install Doma'"
    ));

    subtest("An update comes while the apps are open, and the next restart loses nothing any more");
    write_profile(&FIRST.replace("[keep]\n", AS_BEFORE));
    sign_in();
    use_the_apps();
    let profiles = machine().succeed(format!("cat {FIREFOX}"));
    machine().fail("findmnt /home/amber/.config");
    write_profile(FIRST);
    // Firefox has files open in there, so it is noted for the next start.
    machine().wait_until_succeeds_within(
        "findmnt /home/amber/.config || grep -rqF '~/.config' /persistent/doma/moves",
        PATIENCE,
    );
    nothing_is_at_risk();
    restart();
    machine().succeed("findmnt /home/amber/.config");
    assert_eq!(machine().succeed(format!("cat {FIREFOX}")), profiles);

    subtest("With the profile of 0.1.0, nothing is at risk after using the apps");
    sign_in();
    use_the_apps();
    nothing_is_at_risk();
    assert_eq!(
        amber("cat .config/doma/doma.toml"),
        FIRST,
        "nobody asked for a change of the profile"
    );

    subtest("Control Panel has nothing to list");
    let witness = amber("cat witness; rm witness");
    for page in ["services", "storage"] {
        in_session(format!(
            "busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass settings 1 doma:settings/{page} ''",
        ));
    }
    shows(
        "settings",
        id("settings.storage.nothing").name("Nothing that you would miss"),
    );
    photo("01-storage");
    amber(format!("printf %s {} > witness", quote(&witness)));

    subtest("After a restart, Firefox and the terminal know what they knew");
    restart();
    sign_in();
    assert_eq!(machine().succeed(format!("cat {FIREFOX}")), profiles);
    assert!(amber("cat .bash_history").contains("less /etc/os-release"));
    amber("test ! -e .cache/mozilla");
    nothing_is_at_risk();

    subtest("What nobody knows is named before a restart, and one click keeps it");
    let witness = amber("cat witness; rm witness");
    amber("mkdir Scratch .strange; echo mine > Scratch/a; echo app > .strange/b");
    click("taskbar", id("taskbar.start"));
    click("taskbar", id("menu.shut-down"));
    shows("taskbar", id("alert.keep"));
    photo("02-asked");
    click("taskbar", id("alert.keep"));
    shows("taskbar", id("alert.keep").is("gone", true));
    photo("03-kept");
    click("taskbar", id("alert.cancel"));
    amber(format!("printf %s {} > witness", quote(&witness)));
    restart();
    assert_eq!(amber("cat Scratch/a .strange/b"), "mine\napp\n");
    sign_in();
    nothing_is_at_risk();

    subtest("A new profile has nothing at risk either");
    machine().succeed("find /home/amber/.config/doma -mindepth 1 -delete");
    restart();
    start_fresh();
    use_the_apps();
    nothing_is_at_risk();
}
