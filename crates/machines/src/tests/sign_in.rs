//! From switching the computer on to a folder that is still there tomorrow, as its owner does it: signing in on Doma's own
//! greeter, starting a first profile, and choosing Keep after restart in Explorer. Every click comes from the mouse of the
//! machine, every letter from its keyboard, and the pictures are those of its display.

use doma_machines::*;
use std::thread::sleep;

/// What shows until the wallpaper is there: `desk` in look.toml.
const DESK: [u8; 3] = [0x3a, 0x6e, 0xa5];

/// Waits until all of them are. The profile says so first, and then the folders move.
fn are_kept(folders: &[&str]) {
    // They move one after the other, and each waits for the disk about twenty times. When this computer has a lot to do, all of
    // them together take longer than a minute, but none of them does.
    let mut begin = Instant::now();
    let mut before = Vec::new();
    loop {
        let kept = kept();
        if folders
            .iter()
            .all(|folder| kept.iter().any(|one| one == folder))
        {
            return;
        }
        if kept != before {
            begin = Instant::now();
            before.clone_from(&kept);
        }
        assert!(
            begin.elapsed() < SOON,
            "kept: {kept:?}\n{}",
            journal(HELPER)
        );
        sleep(Duration::from_millis(500));
    }
}

/// Doma's programs that wake up more often in 20 seconds than they may, and how often. The minute may change in that time,
/// and the compositor also answers this question.
fn restless() -> Vec<(String, u64)> {
    let answer = screen(json!({"do": "stats", "for-ms": 20_000}));
    let programs = list(&answer["stats"]["programs"]);
    let mut woke: Vec<(String, u64)> = programs
        .iter()
        .map(|one| (text(&one["name"]).into(), one["wakeups"].as_u64().unwrap()))
        .collect();
    machine().log(&format!("woke up: {woke:?}"));
    assert!(woke.iter().any(|(name, _)| name == "search"), "{woke:?}");
    woke.retain(|(name, wakeups)| match name.as_str() {
        "taskbar" | "compositor" => *wakeups > 10,
        _ => *wakeups > 0,
    });
    woke
}

pub fn test() {
    machine().start();
    started();

    subtest("The greeter knows whose computer this is, and asks for the password");
    greeter();
    shows(
        "greeter",
        id("greeter.who").is("value", "Amber").user("greeter"),
    );
    photo("01-greeter");

    subtest("A wrong password is said, and opens nothing");
    machine().send_chars("ember\n");
    shows(
        "greeter",
        id("greeter.message").is("value", "wrong").user("greeter"),
    );
    photo("02-wrong-password");
    machine().fail("loginctl list-sessions --no-legend | grep amber");

    subtest(
        "The right one opens the session. Until the desktop is there, the display is blue and never black",
    );
    machine().send_chars("amber\n");
    let (mut seen, mut cursors) = (Vec::new(), Vec::new());
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_secs(15) {
        let (at, picture) = (begin.elapsed().as_secs_f32(), machine().pixels());
        // The upper right corner, where neither the dialog nor an icon is.
        seen.push((at, picture.at(1200, 0)));
        // The upper left one, where a console has its cursor. Once the wallpaper is there, it has a pattern of its own.
        let corner = picture.part(0, 0, 8, 16);
        let before_the_desktop = [[0, 0, 0], DESK].contains(&picture.at(1200, 0));
        if before_the_desktop
            && corner
                .bytes
                .chunks(8 * 3)
                .any(|row| row != &corner.bytes[..8 * 3])
        {
            machine().save(&picture, &format!("02-console-{:03}", seen.len()));
            cursors.push(at);
        }
        if seen.len() % 10 == 0 {
            machine().screenshot(&format!("02-between-{:03}", seen.len()));
        }
        sleep(Duration::from_millis(50));
    }
    let changes = seen
        .chunk_by(|one, next| one.1 == next.1)
        .map(|same| same[0]);
    machine().log(&format!("what showed: {:.1?}", changes.collect::<Vec<_>>()));
    // The display itself may need a moment when somebody else takes it over.
    let mut black_since = None;
    for (at, color) in &seen {
        black_since = (*color == [0, 0, 0]).then(|| black_since.unwrap_or(*at));
        assert!(
            black_since.is_none_or(|since| at - since < 0.5),
            "it was black: {seen:.1?}"
        );
    }
    assert!(
        cursors.is_empty(),
        "something of the console showed in the corner: {cursors:.1?}"
    );

    subtest("There is the taskbar and, without a profile, the first question");
    desktop_is_up("amber");
    wait_for_window("taskbar");
    wait_for_window("desktop");
    shows("welcome", id("welcome.start-fresh"));
    photo("03-welcome");
    // Older apps get an X server when they ask for one. Nothing in an ordinary session does.
    machine().fail("pgrep -x Xwayland");

    subtest("Start fresh makes a profile, and Explorer opens");
    click("welcome", id("welcome.start-fresh"));
    shows("explorer", id("explorer.list"));
    // Every new profile starts with these (docs/PROFILES.md), and one of them holds the profile itself.
    are_kept(&["~/Documents", "~/.config", "~/.local/state"]);
    amber("test -s .config/doma/hosts/vm/doma.toml");
    assert_eq!(amber("git -C .config/doma status --porcelain"), "");

    subtest("Two new folders are temporary");
    fill("/home/amber/Sample", "Sample");
    fill("/home/amber/Scratch", "Scratch");
    let (sample, scratch) = (
        look_at("/home/amber/Sample"),
        look_at("/home/amber/Scratch"),
    );
    assert!(!sample.is_empty() && !scratch.is_empty());
    click("explorer", role("folder").name("Sample"));
    shows(
        "explorer",
        id("explorer.persistence").is("value", "temporary"),
    );
    photo("04-files");

    subtest("Keep after restart in the menu keeps one of them");
    right_click("explorer", role("folder").name("Sample"));
    shows("explorer", id("explorer.keep-after-restart"));
    photo("05-keep-after-restart");
    click("explorer", id("explorer.keep-after-restart"));
    shows(
        "explorer",
        id("explorer.persistence").is("value", "persistent"),
    );
    photo("06-kept");
    are_kept(&["~/Sample"]);
    let kept = kept();
    assert!(!kept.contains(&"~/Scratch".into()), "{kept:?}");
    assert!(amber("cat .config/doma/hosts/vm/*.toml").contains("~/Sample"));
    same(
        &sample,
        look("/home/amber/Sample").as_ref(),
        "right after the click",
    );

    subtest("Lock covers everything, and only the password opens it");
    click("taskbar", id("taskbar.start"));
    click("taskbar", id("menu.lock"));
    shows("lock", id("lock.password").is("focused", true));
    photo("07-locked");
    machine().send_chars("ember\n");
    shows("lock", id("lock.message").is("value", "wrong"));
    machine().send_chars("amber\n");
    shows("lock", id("lock.password").is("gone", true));
    shows("explorer", id("explorer.list"));

    subtest("After a restart, amber signs in and finds it, and the other one is gone");
    let first = restart();
    // As Plymouth has left it once: the first console is in front, and nobody lets go of it.
    greeter();
    machine().succeed("systemctl stop greetd && rm --force /run/doma-greeter/ready");
    machine().succeed("timeout 10 chvt 1 && hold-console /dev/tty1");
    // It waits for the one that holds the console.
    machine().succeed("timeout 2 chvt 7 || test $? = 124");
    machine().succeed("systemctl start greetd");
    machine().succeed("grep --line-regexp tty7 /sys/class/tty/tty0/active");
    sign_in();
    same(
        &sample,
        look("/home/amber/Sample").as_ref(),
        "after a restart",
    );
    assert_eq!(look("/home/amber/Scratch"), None);
    let cleared = look(&format!("{OLD_ROOTS}/{first}/home/amber/Scratch"));
    same(&scratch, cleared.as_ref(), "in the previous root");
    // Nothing opens by itself after the first time (docs/DESIGN.md).
    in_session(
        "busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass explorer 1 /home/amber ''",
    );
    shows("explorer", id("explorer.list"));
    click("explorer", role("folder").name("Sample"));
    shows(
        "explorer",
        id("explorer.persistence").is("value", "persistent"),
    );
    assert!(!apps(&windows()).contains(&"welcome".into()));
    photo("08-after-the-restart");

    subtest("Nobody touches anything, and nothing of Doma wakes up but the clock");
    // The rest of the system goes on, and what it writes into its own folder is no news for the desktop.
    let others = "while sleep 3; do echo > /run/others; done";
    machine().succeed(format!(
        "systemd-run --unit=others --setenv=PATH bash -c {}",
        quote(others)
    ));
    machine().wait_for_file("/run/others", SOON);
    // What has just started may still have something to do.
    wait_until(4 * SOON, "something of Doma never rests", || {
        restless().is_empty()
    });
}
