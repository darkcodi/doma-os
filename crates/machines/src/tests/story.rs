//! Acceptance test 3 in docs/TESTING.md, "Rebuild from Git", with the example of README.md: a computer that was just installed gets
//! its app, its shortcut and its wallpaper from nothing but a commit. None of that needs another system, so nothing is built.
//!
//! The repository is a folder, as on a USB drive. The way to a Git host, with a key, is in `services/profile-service/tests/others.rs`.

use doma_machines::*;

const DRIVE: &str = "/run/drive";
const MESSAGE: &str = "Set up my animation studio";

/// Whatever needs a build is as in `nix/checks/setup.json`, which the system was made from.
const PROFILE: &str = r#"schema = 1
name = "Animation studio"
build = "1.0"

[account]
name = "amber"
full-name = "Amber"

[appearance]
wallpaper = { file = "doma:harbor" }

[software]
apps = ["foot"]

[services]
bluetooth = false

[system]
time-zone = "Europe/Lisbon"

[[shortcut]]
keys = "Super+B"
open = "foot"
"#;

/// What was pushed before this computer was installed anew, in a folder for the computer with its name.
fn push() {
    machine().succeed(format!("install -d -o amber {DRIVE}"));
    machine().write_file("/run/profile.toml", PROFILE.as_bytes());
    let git = "git -c user.name=Amber -c user.email=amber@example.org";
    amber(format!(
        "mkdir -p {DRIVE}/work/hosts/laptop; cd {DRIVE}/work; cat /run/profile.toml > hosts/laptop/doma.toml; \
         cat /run/current-system/doma/flake.lock > hosts/laptop/flake.lock; \
         cat /proc/sys/kernel/random/uuid > hosts/laptop/installation; \
         git init --quiet --initial-branch=main; git add --all; {git} commit --quiet --message '{MESSAGE}'; \
         git clone --quiet --bare . {DRIVE}/profile.git; rm -rf {DRIVE}/work"
    ));
}

/// `Super+B`, until the app asks whether it may start. The session hears of a new shortcut a moment after it is there.
fn shortcut_opens_the_app() {
    let asks = || windows().iter().any(|window| window["app"] == "ask");
    for _ in 0..4 {
        press("meta_l-b");
        let begin = Instant::now();
        while begin.elapsed() < SOON / 4 {
            if asks() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    panic!("Super+B opens nothing");
}

pub fn test() {
    machine().start();
    greeter();
    push();
    let before = running();

    subtest("A new computer has no profile, and asks for the repository");
    sign_in();
    has_program("foot", false, SOON);
    click("welcome", id("welcome.open-profile"));
    let repository = format!("{DRIVE}/profile.git");
    write_into("about", id("source.address"), &repository);
    click("about", id("source.go"));
    shows("about", id("use.confirm").is("disabled", false));
    photo("01-review");

    subtest("Restore brings the app, and the system stays the same");
    click("about", id("use.confirm"));
    shows("about", id("use.show-changes").patience(PATIENCE));
    assert_eq!(running(), before);
    assert_eq!(pending(), [""; 0]);
    assert_eq!(apps_there(), ["foot"]);
    let last = amber("git -C .config/doma log -1 --format=%s");
    assert_eq!(last.trim(), MESSAGE);

    subtest("The wallpaper is the one from the commit, and the shortcut opens the app");
    let wallpaper = id("desktop.wallpaper").is("value", "doma:harbor");
    shows("desktop", wallpaper);
    shortcut_opens_the_app();
    // It is new here. What an app may do in a room is in `rooms.rs`.
    allow_everything();
    wait_for_window("foot");
    photo("02-restored");
}
