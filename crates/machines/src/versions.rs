//! For tests that build versions and go from one to another, on a computer from `installed.nix`.

use crate::boots::{PATIENCE, activation, amber, json, list, text, texts};
use crate::hands::{
    SOON, bring_window, click, close, id, press, screen_settles, shows, sign_in, windows,
    write_into,
};
use crate::machine::quote;
use crate::run::{machine, wait_until};
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// For working out a version and building it, on two slow processors.
pub const BUILD: Duration = Duration::from_secs(600);

// --- The system

/// Where the running system is in the store.
pub fn running() -> String {
    machine()
        .succeed("readlink -f /run/current-system")
        .trim()
        .into()
}

/// Where every session of the owner finds the apps that need no part of the system.
pub const APPS: &str = "/etc/profiles/per-user/amber";

/// The set of apps that counts, in the store.
pub fn app_set() -> String {
    let set = machine().succeed(format!("readlink -f {APPS}"));
    let set = set.trim();
    assert!(set.ends_with("-doma-apps"), "{APPS} leads to {set}");
    set.into()
}

/// The apps in the set that counts, as it says itself.
pub fn apps_there() -> Vec<String> {
    texts(&json(&machine().succeed(format!("cat {APPS}/doma/apps.json")))["apps"])
}

/// Waits until sessions find this program of an app, or don't find it any more.
pub fn has_program(name: &str, there: bool, patience: Duration) {
    let not = if there { "" } else { "! " };
    machine().wait_until_succeeds_within(format!("{not}test -x {APPS}/bin/{name}"), patience);
}

/// Waits until the computer has these apps and no others, and does nothing about them any more.
pub fn has_apps(apps: &[&str], patience: Duration) {
    let mut wanted = apps.to_vec();
    wanted.sort_unstable();
    let begin = Instant::now();
    while apps_there() != wanted || !pending().is_empty() {
        assert!(
            begin.elapsed() < patience,
            "there is {:?} and not {wanted:?} after {} seconds: {:#}",
            apps_there(),
            patience.as_secs(),
            status()["pending"]
        );
        sleep(Duration::from_millis(100));
    }
}

/// By generation: the ID of its entry, and what the name says about its starts. `+3` has three tries left, `+1-2` has one
/// left and failed twice, and an entry without anything is good.
pub fn boot_menu() -> BTreeMap<u32, (String, String)> {
    let entry = Regex::new(r"^([^+:]+?)(\+[0-9-]+)?\.conf:version .*?Generation ?(\d+)")
        .expect("a mistake");
    let lines = machine().succeed("cd /boot/loader/entries && grep -H '^version ' *.conf");
    let read = |line: &str| {
        let found = entry
            .captures(line)
            .unwrap_or_else(|| panic!("a strange entry: {line}"));
        let part = |number| {
            found
                .get(number)
                .map_or("", |part| part.as_str())
                .to_owned()
        };
        (part(3).parse().unwrap_or_default(), (part(1), part(2)))
    };
    lines.lines().map(read).collect()
}

/// What the firmware has begun with at this start: `Doma`, which is the menu with the versions, or `Linux Boot Manager`, which
/// is systemd-boot.
pub fn began_with() -> String {
    let list = machine().succeed("efibootmgr");
    let line = |begin: &str| list.lines().find_map(|line| line.strip_prefix(begin));
    let number = line("BootCurrent: ").unwrap_or_else(|| panic!("no entry: {list}"));
    let entry = line(&format!("Boot{number}* ")).unwrap_or_default();
    entry.split('\t').next().unwrap_or_default().into()
}

/// Only what the names say about the starts.
pub fn counters() -> BTreeMap<u32, String> {
    boot_menu()
        .into_iter()
        .map(|(generation, (_, counter))| (generation, counter))
        .collect()
}

/// What Doma lists as versions: whether each is the running one, and the one that was started.
pub fn generations() -> BTreeMap<u32, (bool, bool)> {
    let found = json(text(&activation("Generations", "", &[])));
    let read = |entry: &Value| {
        let number = entry["number"]
            .as_u64()
            .unwrap_or_else(|| panic!("no number: {entry}"));
        (
            number as u32,
            (entry["current"] == true, entry["booted"] == true),
        )
    };
    list(&found).iter().map(read).collect()
}

/// Restarts the system, without switching the computer off.
pub fn restart_and_connect() {
    // The line to the machine can be gone before there is an answer.
    machine().send_command("systemctl --no-block reboot");
    machine().reconnect();
}

/// Waits until this version has shown its greeter, and will never have to prove itself again.
pub fn marked_good(generation: u32) {
    machine().wait_for_unit("boot-complete.target");
    machine()
        .wait_until_succeeds_within("systemctl is-active systemd-bless-boot.service", PATIENCE);
    let counters = counters();
    assert_eq!(counters[&generation], "", "{counters:?}");
}

// --- The profile, through its owner's session

pub fn in_session(command: impl AsRef<str>) -> String {
    let bus =
        "XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus";
    let command = command.as_ref();
    machine().succeed_within(
        format!("cd /home/amber && runuser -u amber -- env {bus} {command}"),
        PATIENCE,
    )
}

/// The text that the profile service answers to a method without values.
pub fn profile_says(method: &str) -> String {
    let service = "os.doma.Profile /os/doma/Profile os.doma.Profile1";
    let answer = json(&in_session(format!(
        "busctl --user --json=short call {service} {method}"
    )));
    text(&answer["data"][0]).into()
}

/// The same for a method that answers with JSON.
pub fn profile_service(method: &str) -> Value {
    json(&profile_says(method))
}

pub fn status() -> Value {
    profile_service("Status")
}

/// The computer whose setup this one uses, as Doma has noted it down in `local.toml`.
fn own_setup(local: &str) -> Option<&str> {
    let mut lines = local.lines();
    lines.find_map(|line| line.strip_prefix("computer = \"")?.strip_suffix('"'))
}

/// The folder with the setup of this computer. The repository can have those of other computers beside it (docs/PROFILES.md, "What is in the
/// repository").
pub fn profile_folder() -> String {
    let local = amber("cat .local/state/doma/local.toml");
    let name = own_setup(&local);
    let name = name.unwrap_or_else(|| panic!("nobody has said whose setup this is: {local}"));
    format!("/home/amber/.config/doma/hosts/{name}")
}

/// The file with the apps and settings of this computer.
pub fn profile_file() -> String {
    format!("{}/doma.toml", profile_folder())
}

/// What is in that file.
pub fn profile_text() -> String {
    amber(format!("cat {}", profile_file()))
}

/// What is in the profile and not in the running system yet, in Doma's words.
pub fn pending() -> Vec<String> {
    let entries = list(&status()["pending"]);
    entries
        .iter()
        .map(|entry| text(&entry["difference"]["text"]).to_owned())
        .collect()
}

// --- Things that people do

pub fn start_fresh() {
    sign_in();
    click("welcome", id("welcome.start-fresh"));
    shows("explorer", id("explorer.list"));
}

/// The folder of Programs that an app of somebody else is in, if it isn't below the folders. foot alone brings three lines.
fn folder_of(name: &str) -> Option<&'static str> {
    (name == "foot").then_some("menu.folder.Accessories")
}

/// Waits for so long until Programs in the Start menu has this app, or doesn't have it any more.
pub fn menu_has(name: &str, there: bool, patience: Duration) {
    click("taskbar", id("taskbar.start"));
    click("taskbar", id("menu.apps"));
    shows("taskbar", id("menu.folder.System apps"));
    let line = folder_of(name).map_or_else(|| format!("menu.{name}"), String::from);
    shows("taskbar", id(line).is("gone", !there).patience(patience));
    press("esc");
    press("esc");
    shows("taskbar", id("menu.settings").is("gone", true));
}

/// From the Start menu. Doma's own apps are in a folder there.
pub fn open_app(name: &str) {
    click("taskbar", id("taskbar.start"));
    click("taskbar", id("menu.apps"));
    let own = [
        "explorer",
        "software",
        "settings",
        "search",
        "history",
        "updates",
        "about",
        "events",
        "printers",
        "services",
        "changes",
        "builds",
        "mail",
        "calculator",
        "notepad",
        "paint",
        "terminal",
        "viewer",
        "snipping",
    ];
    if own.contains(&name) {
        click("taskbar", id("menu.folder.System apps"));
        click("taskbar", id(format!("menu.system.{name}")));
    } else {
        if let Some(folder) = folder_of(name) {
            click("taskbar", id(folder));
        }
        click("taskbar", id(format!("menu.{name}")));
    }
}

/// Every row in the window of the first start of an app.
pub const RIGHTS: [&str; 7] = [
    "internet",
    "home",
    "folders",
    "programs",
    "screen",
    "camera",
    "microphone",
];

/// Waits until the window of a first start takes clicks. For a moment, it leaves them out, so that nobody answers by accident, and each one
/// makes that longer. Only its buttons say so: its rows look as always.
pub fn first_start_is_ready() {
    shows("ask", id("ask.start").is("disabled", false));
}

/// Says that an app may do everything, in the window of its first start. It runs as every app did before there were rooms.
pub fn allow_everything() {
    first_start_is_ready();
    for right in RIGHTS {
        click("ask", id(format!("ask.{right}.yes")));
    }
    click("ask", id("ask.start"));
}

/// The same as [`open_app`] for one that wasn't opened on this computer yet, in a test that isn't about what apps may do.
pub fn open_new_app(name: &str) {
    open_app(name);
    allow_everything();
}

/// Finds an app in Software and clicks **Install**. The window stays open.
pub fn install_app(name: &str) -> Instant {
    open_app("software");
    shows("software", id("software.search").is("focused", true));
    machine().send_chars(name);
    click("software", id(format!("software.app.{name}")));
    shows("software", id("software.title").is("name", name));
    click("software", id("software.install"));
    Instant::now()
}

/// Waits until Software says that an app is there. Nobody has to activate it.
pub fn app_is_installed(name: &str, patience: Duration) {
    let line = id(format!("software.app.{name}")).is("value", "Installed");
    shows("software", line.patience(patience));
}

/// Writes into the profile by hand which apps there should be, all at once. It is on the disk then.
pub fn write_apps(apps: &[&str]) {
    let list = Regex::new(r"(?s)\napps = \[.*?\]").expect("a mistake");
    let folder = profile_folder();
    let profile = profile_text();
    assert_eq!(list.find_iter(&profile).count(), 1, "{profile}");
    let changed = list.replace(&profile, format!("\napps = {}", Value::from(apps)));
    machine().write_file("/tmp/doma.toml", changed.as_bytes());
    // The draft is on the disk of the profile, or the last step would be a copy and not a move. After a power cut, the profile can
    // still have the name of the draft as well.
    let draft = ".config/doma/.git/draft";
    amber(format!(
        "rm -f {draft} && cp /tmp/doma.toml {draft} && sync {draft} && mv {draft} {folder}/doma.toml && sync {folder}"
    ));
}

/// A page of Control Panel, by its name there. The address leads to it from wherever that window is.
///
/// Control Panel remembers its windows until somebody closes them. After a power cut it opens with all of them, and then a page
/// can be in front of the window with the address, also the one that is asked for.
pub fn open_page(name: &str) {
    open_app("settings");
    let has_address =
        |window: &Value| window["app"] == "settings" && window["title"] == "Control Panel";
    wait_until(SOON, "Control Panel doesn't open", || {
        windows().iter().any(has_address)
    });
    // Its other windows come right after it.
    screen_settles();
    bring_window("Control Panel", has_address);
    write_into("settings", id("settings.address"), name);
    machine().send_chars("\n");
    // This is looked for in the window in front, so a page that was open before has to come there again.
    shows("settings", id("settings.sheet.close"));
}

/// Closes the window of a page, and Control Panel behind it.
pub fn close_page() {
    // An answer that comes in this moment, such as that of a Git host, can need one more line and move the button away.
    screen_settles();
    click("settings", id("settings.sheet.close"));
    close("settings", id("settings.address"));
}

/// Turns on a service that a switch of the profile brings, in the window Services. `unit` is systemd's name for it.
pub fn turn_on(unit: &str) {
    open_app("services");
    click("services", id(format!("services.row.{unit}")));
    press("ret");
    click("services", id("service.starts.by-itself"));
    click("services", id("service.ok"));
    // Its properties have closed, and the list is in front again.
    shows("services", id("services.pending"));
    close("services", id("services.list"));
}

/// Your changes, with everything in it.
pub fn commit(message: &str) {
    click("taskbar", id("taskbar.changes"));
    write_into("changes", id("changes.message"), message);
    click("changes", id("changes.commit"));
    // The first commit in a profile asks who makes it.
    let author = "runuser -u amber -- git -C /home/amber/.config/doma config user.email";
    if machine().execute(author).0 != 0 {
        write_into("changes", id("author.name"), "Amber");
        write_into("changes", id("author.email"), "amber@example.org");
        click("changes", id("author.save"));
    }
    let subject = "runuser -u amber -- git -C /home/amber/.config/doma log -1 --format=%s";
    machine()
        .wait_until_succeeds_within(format!("{subject} | grep -Fx {}", quote(message)), PATIENCE);
    // Nothing is left to commit. The window keeps a message that it hasn't heard the end of, for the next time.
    shows("changes", id("changes.commit").is("disabled", true));
    // In Doma 0.2.1, a window that closes before that has the same words the next time.
    shows("changes", id("changes.message").is("value", ""));
    close("changes", id("changes.message"));
}

/// For an app whose files are on the disk already.
pub const APP: Duration = Duration::from_secs(120);

/// Waits for the build that began by itself, and switches to what came out of it.
pub fn activate() {
    click("taskbar", id("taskbar.changes"));
    shows(
        "changes",
        id("changes.activate").is("disabled", false).patience(BUILD),
    );
    click("changes", id("changes.activate"));
    shows(
        "changes",
        id("changes.waiting")
            .is("name", "Everything is active.")
            .patience(BUILD),
    );
    close("changes", id("changes.message"));
}

#[cfg(test)]
mod tests {
    use super::own_setup;

    #[test]
    fn the_setup_is_the_one_that_doma_has_noted() {
        let local = "computer = \"desktop\"\ninstallation = \"computer = \"\n";
        assert_eq!(own_setup(local), Some("desktop"));
        assert_eq!(own_setup("installation = \"desktop\"\n"), None);
    }
}
