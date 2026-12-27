//! Each commit is a line of the menu before the start, and whoever chooses one there has all of that version after signing in:
//! its system, its apps and its settings. Three versions, an app, a wallpaper and a service, and every one of them is chosen
//! with the keys. Then a start without a choice, changes that aren't committed, Return, and an update that doesn't start.
//!
//! Two of the three have the same system. What the menu does with systems is in `boot_menu.rs`.

use doma_machines::menu::*;
use doma_machines::*;

const CONF: &str = "/boot/EFI/doma/menu.conf";
const HARBOR: &str = "doma:harbor";
/// The picture that comes with Doma.
const LAKE: &str = "doma:lake";
/// The line for the computer as it was left, if that is no version.
const NOT_COMMITTED: &str = "Not committed yet";

/// A line of the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    number: u32,
    generation: u32,
    name: String,
}

/// The number of the line that a start without a choice leads to, and all lines of commits.
fn offered() -> (u32, Vec<Line>) {
    let conf = machine().succeed(format!("cat {CONF}"));
    let line = Regex::new(r"(?m)^commit (\d+) (\d+) \S+ \S+ ?(.*)$").expect("a mistake");
    let lines = line.captures_iter(&conf).map(|line| {
        let [number, generation, name] = line.extract().1;
        // As the menu calls it.
        let name = match name {
            "" if number == "0" => NOT_COMMITTED,
            name => name,
        };
        Line {
            number: number.parse().expect("a number"),
            generation: generation.parse().expect("a number"),
            name: name.into(),
        }
    });
    let here = conf.lines().find_map(|line| line.strip_prefix("here "));
    let here = here.and_then(|here| here.parse().ok()).unwrap_or(u32::MAX);
    (here, lines.collect())
}

/// Waits until the menu has exactly these lines, and would start with the one of this name.
fn menu_offers(here: &str, names: &[&str]) {
    let begin = Instant::now();
    loop {
        let (number, lines) = offered();
        let start = lines.iter().find(|line| line.number == number);
        let found: Vec<&str> = lines.iter().map(|line| &*line.name).collect();
        if found == names && start.is_some_and(|line| line.name == here) {
            return;
        }
        assert!(
            begin.elapsed() < APP,
            "the menu starts with {number} of {lines:?}, and not with {here} of {names:?}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Restarts, opens the menu, goes to a commit with the arrows, and starts it. Waits until somebody can sign in.
fn choose(name: &str, picture: &str) {
    let (here, lines) = offered();
    let place = |wanted: &dyn Fn(&Line) -> bool| {
        lines
            .iter()
            .position(wanted)
            .unwrap_or_else(|| panic!("{name} isn't one of {lines:?}"))
    };
    let (from, to) = (
        place(&|line| line.number == here),
        place(&|line| line.name == name),
    );
    let wanted = lines[to].clone();
    restart_into_the_firmware();
    wait_for(Shows::Houses(100));
    press("spc");
    wait_for(Shows::Menu(100));
    for _ in from.min(to)..from.max(to) {
        press(if from < to { "down" } else { "up" });
    }
    settled(picture);
    press("ret");
    machine().reconnect();
    started();
    assert_eq!(chosen_commit(), Some(wanted.number.to_string()));
    let system = format!(
        "readlink -f /nix/var/nix/profiles/system-{}-link",
        wanted.generation
    );
    assert_eq!(running(), machine().succeed(system).trim());
}

/// A restart that nobody has anything to do with.
fn start_without_a_choice() {
    restart_into_the_firmware();
    machine().reconnect();
    started();
    assert_eq!(chosen_commit(), None);
}

/// What is true of the computer once somebody has signed in, and not only of its profile.
fn has(app: bool, wallpaper: &str, service: bool) {
    has_program("foot", app, PATIENCE);
    shows("desktop", id("desktop.wallpaper").is("value", wallpaper));
    let state = if service { "active" } else { "inactive" };
    machine().wait_until_succeeds_within(
        format!("systemctl show -P ActiveState sshd.service | grep -x {state}"),
        PATIENCE,
    );
    menu_has("foot", app, PATIENCE);
}

/// The version of a visit, as the owner sees it.
fn visiting() -> Option<String> {
    let version = &status()["visiting"];
    version["message"].as_str().map(String::from)
}

/// What the computer has at the greeter, before anybody has signed in.
fn before_the_sign_in(app: bool) {
    greeter();
    let not = if app { "" } else { "! " };
    machine().succeed(format!("{not}test -x {APPS}/bin/foot"));
    let said = "journalctl -b -o cat -u doma-arrival.service; cat /home/amber/.local/state/doma/arrival.json";
    machine().log(&machine().succeed(said));
}

/// Waits until the next start without a choice leads to this system.
fn comes_back_to(system: &str) {
    let profile = doma_machines::updates::PROFILE;
    machine().wait_until_succeeds_within(
        format!("[ \"$(readlink -f {profile})\" = {system} ]"),
        PATIENCE,
    );
}

pub fn test() {
    machine().start_and_let_it_restart();
    started_after(1);
    // As the installer does it. A disk that was made without a firmware has only what every firmware starts.
    machine()
        .succeed("NIXOS_INSTALL_BOOTLOADER=1 /run/current-system/bin/switch-to-configuration boot");
    start_fresh();
    let one = running();

    subtest("Three versions: an app, a wallpaper and a service");
    install_app("foot");
    app_is_installed("foot", APP);
    close("software", id("software.search"));
    commit("Terminal");
    open_page("Appearance");
    click("settings", id("settings.wallpaper.harbor"));
    shows(
        "settings",
        id("settings.wallpaper.harbor").is("checked", true),
    );
    close_page();
    commit("Harbor");
    assert_eq!(running(), one);
    open_page("Services");
    click("settings", id("settings.service.ssh"));
    shows("settings", id("settings.service.ssh").is("checked", true));
    close_page();
    activate();
    commit("Remote sign-in");
    let two = running();
    assert_ne!(two, one);
    has(true, HARBOR, true);
    machine().log(&machine().succeed(format!("cat {CONF}")));
    // The last one is that of the profile itself, as it was before.
    let versions = ["Remote sign-in", "Harbor", "Terminal", "Start"];
    menu_offers("Remote sign-in", &versions);
    let (_, lines) = offered();
    let generations: Vec<u32> = lines.iter().map(|line| line.generation).collect();
    assert_eq!(generations, [2, 1, 1, 1]);

    subtest("The second one: the system before the service, with the app and the wallpaper");
    let profile = amber("cat .config/doma/doma.toml");
    choose("Harbor", "01-the-second");
    assert_eq!(running(), one);
    before_the_sign_in(true);
    sign_in();
    has(true, HARBOR, false);
    assert_eq!(visiting().as_deref(), Some("Harbor"));
    comes_back_to(&one);
    photo("02-on-the-second");

    subtest("The first one, from there. It has the same system, and another wallpaper");
    menu_offers("Harbor", &versions);
    choose("Terminal", "03-the-first");
    assert_eq!(running(), one);
    before_the_sign_in(true);
    sign_in();
    has(true, LAKE, false);
    assert_eq!(visiting().as_deref(), Some("Terminal"));
    menu_offers("Terminal", &versions);

    subtest("A start without a choice leads to where the computer was left");
    start_without_a_choice();
    assert_eq!(running(), one);
    sign_in();
    has(true, LAKE, false);
    assert_eq!(visiting().as_deref(), Some("Terminal"));

    subtest("Return, and everything is as it was before the first choice");
    open_app("history");
    click("history", id("history.return"));
    shows(
        "history",
        id("history.visiting").is("gone", true).patience(BUILD),
    );
    has(true, HARBOR, true);
    close("history", id("history.version.0"));
    assert_eq!(running(), two);
    comes_back_to(&two);
    assert_eq!(amber("cat .config/doma/doma.toml"), profile);
    menu_offers("Remote sign-in", &versions);

    subtest("The one before all of them, without the app, and the third one from there");
    choose("Start", "04-before-all-of-them");
    assert_eq!(running(), one);
    before_the_sign_in(false);
    sign_in();
    has(false, LAKE, false);
    assert_eq!(visiting().as_deref(), Some("Start"));
    comes_back_to(&one);
    menu_offers("Start", &versions);
    choose("Remote sign-in", "05-the-third");
    assert_eq!(running(), two);
    before_the_sign_in(true);
    sign_in();
    has(true, HARBOR, true);
    assert_eq!(pending(), [""; 0]);
    assert_eq!(amber("cat .config/doma/doma.toml"), profile);
    comes_back_to(&two);

    subtest("What isn't committed is a line of its own, and a choice leads back to it");
    open_app("software");
    click("software", id("software.app.foot"));
    click("software", id("software.remove"));
    click("software", id("alert.remove"));
    has_program("foot", false, APP);
    close("software", id("software.search"));
    let with_changes = [&[NOT_COMMITTED], &versions[..]].concat();
    menu_offers(NOT_COMMITTED, &with_changes);
    let changed = amber("cat .config/doma/doma.toml");
    choose("Terminal", "06-not-committed-yet");
    before_the_sign_in(true);
    sign_in();
    has(true, LAKE, false);
    comes_back_to(&one);
    menu_offers("Terminal", &with_changes);
    choose(NOT_COMMITTED, "07-back-to-the-changes");
    assert_eq!(running(), two);
    before_the_sign_in(false);
    sign_in();
    has(false, HARBOR, true);
    assert_eq!(visiting(), None);
    assert_eq!(amber("cat .config/doma/doma.toml"), changed);
    comes_back_to(&two);

    subtest(
        "An update that doesn't start gives way by itself, and the profile stays the newer one",
    );
    open_page("Services");
    click("settings", id("settings.service.bluetooth"));
    shows(
        "settings",
        id("settings.service.bluetooth").is("checked", true),
    );
    close_page();
    activate();
    commit("Bluetooth");
    let bad = running();
    assert_ne!(bad, two);
    let all = [&["Bluetooth"], &versions[..]].concat();
    menu_offers("Bluetooth", &all);
    let newer = amber("cat .config/doma/doma.toml");
    machine().succeed("sync");
    restart_and_connect();
    for number in 1..=3 {
        assert_eq!(running(), bad, "start {number}");
        machine().wait_for_console_text("The greeter didn't start with this version", PATIENCE);
        machine().reconnect();
    }
    started_after(3);
    assert_eq!(running(), two);
    before_the_sign_in(false);
    sign_in();
    photo("08-after-the-bad-one");
    assert_eq!(visiting(), None);
    assert_eq!(amber("cat .config/doma/doma.toml"), newer);
    has(false, HARBOR, true);
    let keys: Vec<Value> = list(&status()["pending"])
        .iter()
        .map(|entry| entry["difference"]["key"].clone())
        .collect();
    assert_eq!(keys, ["services.bluetooth"]);
    // The next start would try nothing else. The menu knows that this system has no tries left.
    menu_offers("Bluetooth", &all);
}
