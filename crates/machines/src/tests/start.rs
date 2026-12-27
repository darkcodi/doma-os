//! From the light going on to the light going out, on a computer as the installer leaves it, with an encrypted disk and the
//! display of a laptop. What the display shows is a film, and QEMU writes down each time it goes dark.

use doma_machines::film::Film;
use doma_machines::*;

/// The dialog is this much larger than in the design, because the profile says so. The display alone would make it 1.25.
const SCALE: f64 = 1.5;
const DESK: [u8; 3] = [0x3a, 0x6e, 0xa5];
const FACE: [u8; 3] = [0xd4, 0xd0, 0xc8];

/// A point of the dialog that is `high` pixels high in the design, which is in the middle of the display.
fn inside(picture: &Picture, x: f64, y: f64, high: f64) -> [u8; 3] {
    let left = picture.width as f64 / 2.0 - 404.0 * SCALE / 2.0;
    let top = picture.height as f64 / 2.0 - high * SCALE / 2.0;
    picture.at((left + x * SCALE) as usize, (top + y * SCALE) as usize)
}

fn is_large(picture: &Picture) -> bool {
    (picture.width, picture.height) == (1920, 1080)
}

/// Each time that the display was turned off or set up again after it had shown the first picture of Doma, for all starts. A
/// picture from outside doesn't catch that, because in a machine it takes no time. On a laptop, it is black for up to a second.
/// QEMU writes a line whenever the display shows another part of the memory: `res 0x0` is none.
fn dark_moments() -> Vec<String> {
    let console = console_of(&machine());
    let shows = Regex::new(r"set_scanout id 0, res 0x([0-9a-f]+), w (\d+)").unwrap();
    let mut is_ours = false;
    let mut dark = Vec::new();
    for line in &console {
        // The firmware begins a new start.
        is_ours &= !line.contains("BdsDxe: ");
        let Some(found) = shows.captures(line) else {
            continue;
        };
        match (&found[1], &found[2]) {
            ("0", _) if is_ours => dark.push(line.clone()),
            ("0", _) => {}
            // The firmware shows something smaller, before and after.
            (_, width) => is_ours = width == "1920",
        }
    }
    assert!(
        !console.is_empty() && is_ours,
        "QEMU says nothing about the display"
    );
    dark
}

fn is_blue(small: &Picture) -> bool {
    small.at(small.width - 5, small.height - 5) == DESK
}

/// Night above an empty field.
fn asks_for_passphrase(picture: &Picture) -> bool {
    let bright = |color: [u8; 3]| color.iter().map(|part| u32::from(*part)).sum::<u32>();
    is_large(picture)
        && picture.at(100, 100) == DESK
        && bright(inside(picture, 260.0, 60.0, 279.0)) < 250
        && inside(picture, 250.0, 174.0, 279.0) == [255; 3]
}

/// Day above an empty field.
fn asks_for_password(picture: &Picture) -> bool {
    is_large(picture)
        && picture.at(100, 100) == DESK
        && inside(picture, 260.0, 60.0, 279.0) == [255; 3]
        && inside(picture, 250.0, 174.0, 279.0) == [255; 3]
}

/// These two also know the smaller pictures of a film.
fn has_taskbar(picture: &Picture) -> bool {
    picture.at(picture.width / 2, picture.height * 107 / 108) == FACE
}

fn has_wallpaper(picture: &Picture) -> bool {
    let there = picture.at(picture.width * 15 / 16, picture.height * 5 / 27);
    ![DESK, [0; 3]].contains(&there)
}

/// What the system says about its own start, for people.
fn report() {
    for (name, command) in [
        ("analyze.txt", "systemd-analyze"),
        ("blame.txt", "systemd-analyze blame --no-pager"),
        (
            "chain.txt",
            "systemd-analyze critical-chain --no-pager greetd.service graphical.target",
        ),
        ("plot.svg", "systemd-analyze plot"),
        (
            "journal.txt",
            "journalctl --boot --no-pager -o short-monotonic",
        ),
        (
            "vts.txt",
            "cat /sys/class/tty/tty0/active; cat /sys/class/vtconsole/*/{name,bind}; cat /proc/cmdline; loginctl",
        ),
    ] {
        machine().succeed(format!("{command} > /tmp/report 2>&1 || true"));
        machine().copy_from("/tmp/report", name);
    }
}

pub fn test() {
    let soon = Duration::from_secs(40);
    let quiet = Duration::from_millis(2500);
    // See `dark_moments`.
    qemu_options(Some("-trace enable=virtio_gpu_cmd_set_scanout"));
    let mut film = Film::begin();
    machine().start_and_let_it_restart();

    subtest("The passphrase is asked for");
    film.until(PATIENCE, "there is no first picture", |picture| {
        is_large(picture) && picture.at(100, 100) == DESK
    });
    machine().save(film.shows(), "0-first");
    // The menu with the versions says the same at the same place, so nothing may be missing for a moment.
    let line = film.shows().part(687, 558, 120, 20);
    assert!(line.colors().len() > 4, "it doesn't say Starting Doma");
    film.until(
        PATIENCE,
        "nobody asks for the passphrase",
        asks_for_passphrase,
    );
    let asked = film.now();
    // From the first picture on, there is one dialog, and it is in the middle.
    let ours = film.frames.iter().filter(|frame| is_blue(&frame.small));
    let corner = |small: &Picture| small.part(0, 0, 150, 80).colors().len();
    let stray: Vec<f64> = ours
        .filter(|frame| corner(&frame.small) > 1)
        .map(|frame| frame.at)
        .collect();
    assert!(stray.is_empty(), "something is in the corner: {stray:?}");
    film.until_quiet(Duration::from_secs(1), Duration::from_secs(3));
    machine().screenshot("1-passphrase");
    machine().send_chars(format!("{}\n", fact("passphrase")));
    let typed = film.now();

    subtest("The greeter comes");
    film.until(PATIENCE, "there is no greeter", asks_for_password);
    let greeter_at = film.now();
    log(&format!(
        "asked at {asked:.2}, typed at {typed:.2}, greeter at {greeter_at:.2}"
    ));
    greeter();
    film.until_quiet(quiet, soon);
    machine().screenshot("3-greeter");

    subtest("The desktop comes");
    machine().send_chars("amber\n");
    let signed = film.now();
    film.until(soon, "there is no taskbar", |picture| {
        has_taskbar(picture) && has_wallpaper(picture)
    });
    let desktop_at = film.now();
    log(&format!(
        "signed in at {signed:.2}, desktop at {desktop_at:.2}"
    ));
    film.until_quiet(quiet, soon);
    machine().screenshot("4-desktop");
    desktop_is_up("amber");
    report();
    machine().succeed("touch /persistent/slow");

    subtest("The first console has a sign-in in text, and the desktop is still there");
    let text_from = film.now();
    machine().send_key("ctrl-alt-f1");
    machine().wait_until_tty_matches(1, "login: ");
    film.until(soon, "the text doesn't show", |picture| {
        !has_taskbar(picture)
    });
    machine().screenshot("5-text");
    machine().send_key("ctrl-alt-f7");
    film.until(soon, "the desktop isn't back", has_taskbar);
    let text_until = film.now();
    film.until_quiet(quiet, soon);

    subtest("Signing out leads to the greeter");
    machine().succeed(
        "systemd-run --quiet --collect --machine=amber@ --user busctl --user call os.doma.Session /os/doma/Session \
         os.doma.Session1 Leave s sign-out-anyway",
    );
    let left = film.now();
    film.until(soon, "there is no greeter", asks_for_password);
    log(&format!(
        "signed out at {left:.2}, greeter at {:.2}",
        film.now()
    ));
    film.until_quiet(quiet, soon);
    greeter();
    machine().send_chars("amber\n");
    film.until(soon, "there is no taskbar", |picture| {
        has_taskbar(picture) && has_wallpaper(picture)
    });
    film.until_quiet(quiet, soon);

    subtest("Restarting");
    let left = film.now();
    leave("restart-anyway");
    film.until(PATIENCE, "it doesn't go down", |picture| !is_large(picture));
    log(&format!(
        "restarts at {left:.2}, is off at {:.2}",
        film.now()
    ));
    film.save("film");
    let restart = film.now();

    subtest("What takes long is said, with the seconds");
    let mut second = Film::begin();
    second.until(
        PATIENCE,
        "nobody asks for the passphrase",
        asks_for_passphrase,
    );
    let asked_again = second.now();
    second.until_quiet(Duration::from_secs(1), Duration::from_secs(3));
    machine().send_chars(format!("{}\n", fact("passphrase")));
    second.until(PATIENCE, "there is no greeter", asks_for_password);
    // The line below "Starting Doma" in the smaller pictures: a few steps, then what it waits for, and then the seconds.
    let since = second.frames.iter().filter(|frame| frame.at > asked_again);
    let said: BTreeSet<_> = since
        .filter(|frame| (frame.small.width, frame.small.height) == (480, 270))
        .map(|frame| frame.small.part(171, 147, 90, 5).bytes)
        .collect();
    log(&format!("it said {} things", said.len()));
    assert!(said.len() > 6, "it doesn't say what it waits for");
    // This is another start, so it has another shell.
    machine().reconnect();
    greeter();

    subtest("Shutting down from the greeter");
    let left = second.now();
    machine().send_command("systemctl poweroff");
    second.until_off(PATIENCE);
    log(&format!(
        "shut down at {left:.2}, off at {:.2}",
        second.now()
    ));
    second.save("second");

    subtest("No display was dark in between");
    let dark = dark_moments();
    assert!(dark.is_empty(), "{dark:#?}");
    // A console is black, too. The very last moment belongs to the kernel and the firmware.
    let first = &film;
    for (film, from, until) in [
        (first, asked, restart),
        (&second, asked_again, second.now()),
    ] {
        let mut dark = film.dark(from);
        // A console has no color until somebody writes on it, and that takes a moment on a busy computer. This one was asked for.
        if std::ptr::eq(film, first) {
            dark.retain(|(since, _)| !(text_from..text_until).contains(since));
        }
        assert!(
            dark.iter().all(|(since, _)| until - since < 2.0),
            "it was black: {dark:.2?}"
        );
    }
}

fn leave(how: &str) {
    machine().send_command(&format!(
        "systemd-run --quiet --collect --machine=amber@ --user busctl --user call os.doma.Session /os/doma/Session \
         os.doma.Session1 Leave s {how}"
    ));
}
