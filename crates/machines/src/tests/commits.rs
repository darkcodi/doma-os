//! Acceptance tests 22 and 32 in docs/TESTING.md, "There and back" and "Each commit starts": each commit is a line of the menu
//! before the start, and whoever chooses one there has all of that version after signing in: its system, its apps and its
//! settings. Return brings everything back at once, also what wasn't committed.
//!
//! Where every other start leads to is tested in `services/profile-service/tests/arrive.rs`, and what the menu offers in
//! `notes.rs` beside it.

use doma_machines::menu::*;
use doma_machines::updates::{PROFILE, all_marked_good, install};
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

/// Waits until the menu has exactly these lines, and would start with the first one.
fn menu_offers(names: &[&str]) {
    let begin = Instant::now();
    loop {
        let (number, lines) = offered();
        let found: Vec<&str> = lines.iter().map(|line| &*line.name).collect();
        if found == names && lines.first().is_some_and(|line| line.number == number) {
            return;
        }
        assert!(
            begin.elapsed() < APP,
            "the menu starts with {number} of {lines:?}, and has to be {names:?}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Restarts, opens the menu, goes from its first line to a commit, and starts it. Waits until somebody can sign in.
fn choose(name: &str) {
    let (_, lines) = offered();
    let down = lines.iter().position(|line| line.name == name);
    let down = down.unwrap_or_else(|| panic!("{name} isn't one of {lines:?}"));
    restart_into_the_firmware();
    wait_for(Shows::Houses(100));
    press("spc");
    wait_for(Shows::Menu(100));
    for _ in 0..down {
        press("down");
    }
    settled("01-the-menu");
    press("ret");
    machine().reconnect();
    started();
    assert_eq!(chosen_commit(), Some(lines[down].number.to_string()));
}

/// What is true of the computer once somebody has signed in, and not only of its profile.
fn has(app: bool, wallpaper: &str, service: bool) {
    has_program("foot", app, PATIENCE);
    shows("desktop", id("desktop.wallpaper").is("value", wallpaper));
    let state = if service { "active" } else { "inactive" };
    machine().wait_until_succeeds_within(
        format!("systemctl show -P ActiveState tailscaled.service | grep -x {state}"),
        PATIENCE,
    );
}

fn profile() -> String {
    amber(format!("cat {}/doma.toml", profile_folder()))
}

fn this_start() -> String {
    machine().succeed("cat /proc/sys/kernel/random/boot_id")
}

pub fn test() {
    let (first, second) = (fact("first"), fact("second"));
    machine().start_and_let_it_restart();
    started_after(1);
    all_marked_good();
    // As the installer does it. A disk that was made without a firmware has only what every firmware starts.
    machine()
        .succeed("NIXOS_INSTALL_BOOTLOADER=1 /run/current-system/bin/switch-to-configuration boot");
    start_fresh();
    wait_until(APP, "the menu doesn't have the first version", || {
        offered().1.iter().any(|line| line.name == "Start")
    });

    subtest("A second version, with a service, an app and a wallpaper");
    greeter_is_over();
    is_online();
    install(&second, "now");
    assert_eq!(running(), second);
    in_session("doma profile set services.tailscale true");
    in_session(format!(
        "doma profile set appearance.wallpaper '{{ file = \"{HARBOR}\" }}'"
    ));
    write_apps(&["foot", "hello"]);
    has_apps(&["foot", "hello"], APP);
    has(true, HARBOR, true);
    in_session("doma profile commit --message Second");
    menu_offers(&["Second", "Start"]);
    let generations: Vec<u32> = offered().1.iter().map(|line| line.generation).collect();
    assert_eq!(generations, [2, 1]);
    // And something that nobody commits. It is a line of its own.
    in_session("doma profile set night-light.on true");
    menu_offers(&[NOT_COMMITTED, "Second", "Start"]);
    let before = profile();

    subtest(
        "The first one starts from the menu, with its apps, its wallpaper and without the service",
    );
    choose("Start");
    assert_eq!(running(), first);
    greeter();
    machine().succeed(format!("! test -x {APPS}/bin/foot"));
    sign_in();
    has(false, LAKE, false);
    let status = status();
    assert_eq!(status["visiting"]["message"], "Start");
    // The next start without a choice leads here, too.
    machine().wait_until_succeeds_within(
        format!("[ \"$(readlink -f {PROFILE})\" = {first} ]"),
        PATIENCE,
    );
    photo("02-on-the-first");

    subtest("Return, and everything is as it was, without a restart");
    let start = this_start();
    greeter_is_over();
    is_online();
    open_app("history");
    click("history", id("history.return"));
    shows(
        "history",
        id("history.visiting").is("gone", true).patience(PATIENCE),
    );
    has(true, HARBOR, true);
    assert_eq!((running(), this_start()), (second, start));
    assert_eq!(profile(), before);
    let uncommitted = list(&doma_machines::status()["uncommitted"]);
    let keys: Vec<&str> = uncommitted
        .iter()
        .map(|change| text(&change["difference"]["key"]))
        .collect();
    assert_eq!(keys, ["night-light.on"]);
}
