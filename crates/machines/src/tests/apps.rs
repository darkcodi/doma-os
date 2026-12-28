//! The set of apps when something goes wrong: the power fails right after an app was installed and while one is on its way, and
//! an app is removed without a network after Nix has cleared away everything that nobody needs. Whatever happens, the link
//! leads to one whole set, and the computer has the apps of the profile soon after its owner has signed in.

use doma_machines::*;
use std::thread::sleep;

const NIX: &str = "nix --extra-experimental-features nix-command";
/// Where the profile service has the link and what keeps the sets.
const SETS: &str = "/nix/var/nix/profiles/per-user/amber";
/// Programs whose files are on the disk already, because every system has them. A set with one of them is still to be made.
const PROGRAMS: [(&str, &str); 6] = [
    ("which", "which"),
    ("time", "time"),
    ("cpio", "cpio"),
    ("less", "less"),
    ("zstd", "zstd"),
    ("diffutils", "diff"),
];

/// Everything that this set leads to is on the disk, letter by letter as Nix knows it.
fn is_whole(set: &str) {
    machine().succeed_within(
        format!("{NIX} store verify --no-trust --recursive {set}"),
        PATIENCE,
    );
}

/// Whatever the system hadn't written to the disk by now is lost. It can restart afterwards.
fn power_fails() {
    machine().crash();
    machine().start_and_let_it_restart();
    started();
}

/// The sets that Nix keeps for the profile service.
fn kept_sets() -> BTreeSet<String> {
    let sets = machine().succeed(format!("readlink -f {SETS}/doma/*"));
    sets.lines().map(String::from).collect()
}

/// Afterwards, the disk has only what something leads to.
fn collect_garbage() {
    let said = machine().succeed_within(format!("{NIX} store gc 2>&1 | tail -n 1"), BUILD);
    machine().log(said.trim());
}

pub fn test() {
    machine().start_and_let_it_restart();
    started_after(1);
    let first = fact("first");
    start_fresh();

    subtest("The power fails right after an app was installed");
    install_app("foot");
    app_is_installed("foot", APP);
    power_fails();
    // Software had said so.
    assert_eq!(apps_there(), ["foot"]);
    is_whole(&app_set());
    sign_in();
    assert_eq!(pending(), [""; 0]);
    open_app("foot");
    wait_for_window("foot");
    photo("01-after-a-power-cut");
    press("meta_l-q");

    subtest("The power fails while an app is on its way, a bit later each time");
    let mut wanted = vec!["foot"];
    let mut early = 0;
    for ((app, program), wait) in PROGRAMS.into_iter().zip([100, 600, 1200, 1800, 2500, 3500]) {
        let (before, set) = (apps_there(), app_set());
        wanted.push(app);
        write_apps(&wanted);
        sleep(Duration::from_millis(wait));
        power_fails();
        let there = apps_there();
        machine().log(&format!("{app}, after {wait} ms: {there:?}"));
        if app_set() == set {
            assert_eq!(there, before);
            early += 1;
        } else {
            assert_eq!(there.len(), wanted.len(), "{there:?}");
        }
        is_whole(&app_set());
        sign_in();
        has_apps(&wanted, APP);
        has_program(program, true, PATIENCE);
    }
    assert!(early > 0, "the power never failed before the app was there");
    assert_eq!(running(), first);

    subtest("Nix knows of a file that the power cut has taken, and the app comes all the same");
    // The plan for a set with one more app. Nix writes it into its database at once, and the file a moment later.
    wanted.push("gawk");
    let plan = amber(format!(
        "{NIX} eval --raw --file /run/current-system/doma/make-apps.nix --argstr apps {} drvPath",
        quote(&json!(wanted).to_string())
    ));
    machine().succeed(format!(
        "sync && unshare --mount sh -c 'mount -o remount,rw,bind /nix/store && rm {plan}' && sync"
    ));
    power_fails();
    machine().wait_for_unit("doma-whole-store.service");
    machine().log(&journal("doma-whole-store.service"));
    machine().fail(format!("nix-store --check-validity {plan}"));
    sign_in();
    write_apps(&wanted);
    has_apps(&wanted, APP);
    has_program("gawk", true, PATIENCE);

    subtest("Nothing but the set keeps the files of its apps");
    open_page("Services");
    click("settings", id("settings.service.ssh"));
    shows("settings", id("settings.service.ssh").is("checked", true));
    close_page();
    activate();
    commit("With everything");
    machine().succeed("sync");
    restart_and_connect();
    started();
    sign_in();
    marked_good(2);
    // The first version has the files of the app, and what puts whole systems together.
    machine().succeed("nix-env -p /nix/var/nix/profiles/system --delete-generations 1");
    collect_garbage();
    machine().fail(format!("test -e {first}"));
    let everything = app_set();
    is_whole(&everything);
    machine().succeed(format!("ls $(cat {everything}/doma/parts)"));

    subtest("Remove takes an app out without a network, and the others are as they were");
    open_app("software");
    click("software", id("software.app.foot"));
    click("software", id("software.remove"));
    click("software", id("alert.remove"));
    has_program("foot", false, APP);
    wanted.remove(0);
    has_apps(&wanted, APP);
    is_whole(&app_set());
    photo("02-removed");
    close("software", id("software.search"));
    menu_has("foot", false, PATIENCE);
    commit("Without the terminal");

    subtest(
        "What an earlier version needs stays when Nix clears away, and going there takes no network",
    );
    collect_garbage();
    is_whole(&everything);
    open_app("history");
    shows(
        "history",
        id("history.version.1").is("name", "With everything"),
    );
    click("history", id("history.version.1"));
    click("history", id("history.go"));
    shows(
        "history",
        id("history.visiting")
            .is("value", "With everything")
            .patience(BUILD),
    );
    // The window hears of the visit when the profile is there. The apps come right after it.
    has_program("foot", true, SOON);
    assert_eq!(app_set(), everything);
    open_app("foot");
    wait_for_window("foot");
    photo("03-on-a-visit");
    press("meta_l-q");
    click("history", id("history.return"));
    shows(
        "history",
        id("history.visiting").is("gone", true).patience(BUILD),
    );
    has_program("foot", false, PATIENCE);
    close("history", id("history.version.0"));

    subtest("Sets that are older than Control Panel says go, but never this one or the one before");
    let now = app_set();
    let before = kept_sets();
    assert!(before.len() >= 4, "{before:?}");
    machine().succeed("systemctl stop systemd-timesyncd.service; date --set '+3 days'");
    open_page("Storage");
    click("settings", id("settings.sheet.1"));
    click("settings", id("settings.storage.versions"));
    click("settings", id("settings.storage.versions.1"));
    let expected = BTreeSet::from([now.clone(), everything.clone()]);
    wait_until(PATIENCE, "the old sets stay", || kept_sets() == expected);
    let gone: Vec<&String> = before.difference(&expected).collect();
    for set in &gone {
        machine().wait_until_succeeds_within(format!("! test -e {set}"), PATIENCE);
    }
    is_whole(&now);
    is_whole(&everything);
}
