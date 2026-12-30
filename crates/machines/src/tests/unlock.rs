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

fn expected(name: &str) -> Picture {
    let path = format!("{}/{name}.ppm", fact("expected"));
    let file = fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    Picture::from_ppm(&file).unwrap_or_else(|| panic!("{path} is no picture"))
}

/// Whether this picture is in the dialog, pixel by pixel.
fn is_there(name: &str, x: usize, y: usize) -> bool {
    let wanted = expected(name);
    part(x, y, wanted.width, wanted.height) == wanted
}

/// How often each line about the start showed, and when for the first and the last time. In the order in which they came.
fn lines(seen: &[(f64, Option<usize>)]) -> Vec<(usize, f64, f64)> {
    let mut lines: Vec<(usize, f64, f64)> = Vec::new();
    for (at, line) in seen {
        let Some(line) = line else { continue };
        match lines.last_mut() {
            Some((last, _, until)) if last == line => *until = *at,
            _ => lines.push((*line, *at, *at)),
        }
    }
    lines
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
    let mut said = Vec::new();
    // `start-1` and so on, in the order of nix/splash/steps.toml.
    let words: Vec<Picture> = (1..=5)
        .map(|step| expected(&format!("start-{step}")))
        .collect();
    let begin = Instant::now();
    wait_until(PATIENCE, "the greeter doesn't appear", || {
        let at = begin.elapsed().as_secs_f64();
        let bright = light().round();
        seen.push(((at * 10.0).round() / 10.0, bright));
        let line = part(20, 170, 364, 14);
        let is_it = |step: &Picture| line.part(0, 0, step.width, step.height) == *step;
        // One may be the beginning of another one.
        let longest = words.iter().enumerate().filter(|(_, step)| is_it(step));
        let longest = longest.max_by_key(|(_, step)| step.width);
        said.push((at, longest.map(|(number, _)| number + 1)));
        if seen.len() % 6 == 0 {
            machine().screenshot(&format!("04-{:03}", seen.len()));
        }
        // Even on a slow start, watch until it is day and the white password field replaces the line (see start.rs).
        bright > 250.0 && line.at(230, 4) == [255; 3]
    });
    machine().log(&format!("how bright it was: {seen:?}"));
    greeter();
    let lines = lines(&said);
    machine().log(&format!("what it said, from when to when: {lines:.1?}"));
    assert!(lines.len() > 1, "nothing is said about the start");
    assert!(lines.is_sorted_by(|one, next| one.0 < next.0));
    // The last one is true until the greeter comes. Only for that one can the line before it be gone sooner than somebody can
    // read it, as far as pictures in between can tell.
    let (last, before) = lines.split_last().unwrap();
    assert_eq!(last.0, words.len(), "the last line isn't about the sign-in");
    let mut read = before.iter().rev().skip(1);
    assert!(read.all(|(_, from, until)| until - from > 0.4));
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
