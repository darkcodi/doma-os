//! From the greeter to the desktop, behind the lock screen and out again, on a whole system: with greetd, PAM, logind and the
//! consoles of the kernel. Only the owner's password opens the session, and nothing of a console shows on the way. Every letter comes from the
//! keyboard of the machine.

use doma_machines::*;

/// What shows until the wallpaper is there: `desk` in look.toml.
const DESK: [u8; 3] = [0x3a, 0x6e, 0xa5];
/// The taskbar: `face` in there.
const FACE: [u8; 3] = [0xd4, 0xd0, 0xc8];
const BLACK: [u8; 3] = [0; 3];

/// Watches the display until the desktop is there. Until then it is blue, and neither black nor a console.
fn stays_blue_until_the_desktop() {
    let (mut seen, mut cursors) = (Vec::new(), Vec::new());
    let begin = Instant::now();
    wait_until(PATIENCE, "there is no desktop", || {
        let (at, picture) = (begin.elapsed().as_secs_f32(), machine().pixels());
        // The upper right corner, where neither the dialog nor an icon is.
        let color = picture.at(1200, 0);
        seen.push((at, color));
        let taskbar = picture.at(picture.width / 2, picture.height - 8) == FACE;
        if taskbar || ![BLACK, DESK].contains(&color) {
            return true;
        }
        // The upper left one, where a console has its cursor.
        let corner = picture.part(0, 0, 8, 16);
        let first_row = &corner.bytes[..8 * 3];
        if corner.bytes.chunks(8 * 3).any(|row| row != first_row) {
            machine().save(&picture, &format!("02-console-{:03}", seen.len()));
            cursors.push(at);
        }
        false
    });
    let changes = seen.chunk_by(|one, next| one.1 == next.1);
    let changes: Vec<_> = changes.map(|same| same[0]).collect();
    machine().log(&format!("what showed: {changes:.1?}"));
    // The display itself may need a moment when somebody else takes it over.
    let mut black_since = None;
    for (at, color) in &seen {
        black_since = (*color == BLACK).then(|| black_since.unwrap_or(*at));
        assert!(
            black_since.is_none_or(|since| at - since < 0.5),
            "it was black: {changes:.1?}"
        );
    }
    assert!(
        cursors.is_empty(),
        "something of the console showed in the corner: {cursors:.1?}"
    );
}

pub fn test() {
    machine().start();

    subtest("The greeter comes, whatever Plymouth has left of the first console");
    greeter();
    // It has been like this once: that console is in front, and nobody lets go of it.
    machine().succeed("systemctl stop greetd && rm --force /run/doma-greeter/ready");
    machine().succeed("timeout 10 chvt 1 && hold-console /dev/tty1");
    // It waits for the one that holds the console.
    machine().succeed("timeout 1 chvt 7 || test $? = 124");
    machine().succeed("systemctl start greetd");
    greeter();
    machine().succeed("grep --line-regexp tty7 /sys/class/tty/tty0/active");
    machine().screenshot("01-greeter");

    subtest("A wrong password is said, and opens nothing");
    machine().send_chars("ember\n");
    let message = || id("greeter.message").user("greeter");
    shows("greeter", message().is("value", "wrong"));
    machine().fail("loginctl list-sessions --no-legend | grep amber");

    subtest("The right one opens the session, and the display is never black on the way");
    machine().send_chars("amber\n");
    stays_blue_until_the_desktop();
    desktop_is_up("amber");
    wait_for_window("taskbar");

    subtest("Start fresh makes a profile, and Explorer opens");
    click("welcome", id("welcome.start-fresh"));
    shows("explorer", id("explorer.list"));
    amber(format!("test -s {}/doma.toml", profile_folder()));
    photo("03-desktop");

    subtest("The desktop gets the processor before everything else");
    let compositor = machine().succeed("pgrep -u amber -x doma-compositor");
    let compositor = compositor.trim();
    // Its real-time priority and the kind of its turns, SCHED_RR.
    let turns = format!("[ \"$(cut -d ' ' -f 40,41 /proc/{compositor}/stat)\" = '1 2' ]");
    machine().wait_until_succeeds_within(turns, SOON);
    let weight =
        format!("grep -x 1000 /sys/fs/cgroup$(cut -d : -f 3 /proc/{compositor}/cgroup)/cpu.weight");
    machine().wait_until_succeeds_within(weight, SOON);

    subtest("Lock covers everything, and only the password opens it");
    click("taskbar", id("taskbar.start"));
    click("taskbar", id("menu.lock"));
    shows("lock", id("lock.password").is("focused", true));
    let mut seen = windows();
    seen.retain(|window| window["visible"] == true && window["app"] != "lock");
    assert!(seen.is_empty(), "behind the lock screen: {:?}", apps(&seen));
    machine().send_chars("ember\n");
    shows("lock", id("lock.message").is("value", "wrong"));
    machine().screenshot("04-locked");
    machine().send_chars("amber\n");
    shows("lock", id("lock.password").is("gone", true));
    shows("explorer", id("explorer.list"));

    subtest("Signing out leads to the greeter, and nobody is left in there");
    machine().succeed("rm /run/doma-greeter/ready");
    machine().succeed(
        "systemd-run --quiet --collect --machine=amber@ --user busctl --user call os.doma.Session /os/doma/Session \
         os.doma.Session1 Leave s sign-out-anyway",
    );
    greeter();
    machine().wait_until_fails_within("pgrep -u amber -x doma-compositor", SOON);
}
