//! The dialog that asks for the passphrase of the disk (nix/splash), on a computer with a German keyboard: a wrong one, the
//! right one, and then how bright its banner is until the greeter is there. No console may show in between. The power button
//! works there as well.

use doma_machines::*;
use std::fs;
use std::thread::sleep;

/// The yellow of a balloon.
const BALLOON: [u8; 3] = [0xff, 0xff, 0xe1];
/// The dialog for going down is smaller.
const GOING_DOWN: usize = 175;

/// Whether this picture is in the dialog, pixel by pixel.
fn is_there(name: &str, x: usize, y: usize) -> bool {
    let path = format!("{}/{name}.ppm", fact("expected"));
    let file = fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let wanted = Picture::from_ppm(&file).unwrap_or_else(|| panic!("{path} is no picture"));
    part(x, y, wanted.width, wanted.height) == wanted
}

/// Whether there is a balloon under the field.
fn note() -> bool {
    let below = part(100, 200, 280, 30);
    below.pixels().filter(|pixel| *pixel == BALLOON).count() > 1000
}

fn houses() -> Picture {
    part(20, 40, 60, 60)
}

/// The inside of the field, with a dot for each letter.
fn field() -> Picture {
    part(101, 168, 270, 13)
}

pub fn test() {
    let patience = Duration::from_secs(20);
    machine().start();

    subtest("The power button turns the computer off while the passphrase is asked for");
    wait_until(PATIENCE, "nobody asks for the passphrase", || {
        is_there("ask", 20, 138)
    });
    machine()
        .qemu("system_powerdown", json!({}))
        .expect("QEMU has a power button");
    machine().wait_for_shutdown(PATIENCE);
    machine().start();

    subtest("It is night, and the disk is asked for in the words of the owner's keyboard");
    wait_until(PATIENCE, "nobody asks for the passphrase", || {
        is_there("ask", 20, 138)
    });
    machine().screenshot("01-ask");
    assert!(
        is_there("computer", 96, 196),
        "the name of the computer is missing"
    );
    assert!(is_there("keyboard", 20, 243), "the keyboard is missing");
    let night = light();
    assert!(night < 60.0, "{night}");

    subtest("A light goes on with each letter, and a wrong passphrase is said");
    let dark = houses();
    // On a busy computer, a letter typed in the first moment of the dialog can get lost. The next ones may not.
    let begin = Instant::now();
    wait_until(Duration::from_secs(5), "no light went on", || {
        machine().send_chars("w");
        sleep(Duration::from_millis(200));
        houses() != dark
    });
    machine().log(&format!(
        "the keyboard was heard after {:.1} s",
        begin.elapsed().as_secs_f32()
    ));
    for letter in ["r", "o", "n", "g"] {
        let before = field();
        machine().send_chars(letter);
        wait_until(patience, &format!("the {letter} got lost"), || {
            field() != before
        });
    }
    machine().screenshot("02-typed");
    assert!(!note(), "it was wrong before it was tried");
    machine().send_chars("\n");
    wait_until(patience, "nobody says that it was wrong", note);
    machine().screenshot("03-wrong");
    assert!(houses() == dark, "a light is still on");
    machine().send_chars("x");
    wait_until(patience, "the balloon is still there", || !note());
    machine().send_key("backspace");

    subtest("The right one opens the disk. It gets day, and stays so until the greeter is there");
    machine().send_chars(format!("{}\n", fact("typed")));
    // When, and how bright it was.
    let mut seen = Vec::new();
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_secs(15) {
        let at = begin.elapsed().as_secs_f64();
        seen.push(((at * 10.0).round() / 10.0, light().round()));
        if seen.len() % 6 == 0 {
            machine().screenshot(&format!("04-{:03}", seen.len()));
        }
        sleep(Duration::from_millis(100));
    }
    machine().log(&format!("how bright it was: {seen:?}"));
    greeter();
    machine().screenshot("05-greeter");
    let day = light();
    machine().log(&format!("night {night:.0}, greeter {day:.0}"));
    assert!(
        day > 250.0,
        "the banner of the greeter isn't where that of the splash was"
    );
    // The display itself may need a moment when the greeter takes it over. A console in between takes far longer.
    let (mut brightest, mut dark_since) = (0.0_f64, None);
    for (at, bright) in &seen {
        if *bright > brightest - 25.0 {
            (brightest, dark_since) = (brightest.max(*bright), None);
            continue;
        }
        let since = *dark_since.get_or_insert(*at);
        assert!(at - since < 0.5, "it got dark again: {seen:?}");
    }

    subtest("Nothing went wrong");
    let failed = machine().succeed("systemctl list-units --failed --no-legend --plain");
    assert_eq!(failed.trim(), "");
    machine().succeed("test -e /dev/mapper/doma");
    let sizes = machine().succeed("ls /run/doma-splash");
    assert_eq!(sizes.trim(), "100.png", "the size is a guess");
    machine().fail("journalctl --boot | grep -E 'plymouthd.*(segfault|dumped core)'");

    subtest("It is night again when the computer goes down");
    machine().succeed("systemctl --no-block poweroff");
    // It is off a few seconds later, so nothing that takes long can look at it.
    let mut seen = Vec::new();
    while seen.len() < 300
        && let Some(bright) = try_light(GOING_DOWN)
    {
        seen.push(bright.round());
        sleep(Duration::from_millis(50));
    }
    assert!(
        seen.iter().any(|bright| 0.0 < *bright && *bright < 60.0),
        "it never got night: {seen:?}"
    );
    machine().wait_for_shutdown(PATIENCE);
}
