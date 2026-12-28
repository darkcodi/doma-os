//! Nobody touches a whole computer for some minutes: the picture comes, the session locks, the displays lose their signal, and
//! logind puts it to sleep, unless something is in the way. The times are as short as a profile can have them.
//!
//! **This machine can't sleep.** Its store is on virtiofs, and that driver refuses: "suspend/resume not yet supported". So it
//! shows what a laptop does whose sleep fails. A machine that really slept is in `compositor/tests/drm.rs`.

use doma_machines::*;

const PROFILE: &str = r#"schema = 1
name = "Doma"
build = "0.2.1"

[account]
name = "amber"

[away]
picture = 1
password = 2
displays-off = 3
sleep = 4
"#;

/// Two minutes more than anything here takes.
const MINUTES: Duration = Duration::from_secs(6 * 60);

/// How many displays get a signal. `grep` ends with 1 if it counts none, which is no mistake here.
fn lit() -> usize {
    let command = "cat /sys/class/drm/card*-*/enabled | grep -cx enabled || true";
    machine().succeed(command).trim().parse().unwrap()
}

/// Counted to the end: a `grep -q` that has seen enough ends the command before it, and then the whole line counts as failed.
fn is_locked() -> bool {
    let hints = "loginctl list-sessions --no-legend | awk '$3 == \"amber\" { print $1 }' \
                 | xargs -r -n1 loginctl show-session -P LockedHint | grep -cx yes || true";
    machine().succeed(hints).trim() != "0"
}

/// How often the kernel has written this.
fn said(words: &str) -> usize {
    let command = format!("dmesg | grep -cF '{words}' || true");
    machine().succeed(command).trim().parse().unwrap()
}

/// logind has told everybody that the attempt is over.
fn is_over() -> bool {
    let manager = "org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager";
    let going = machine().succeed(format!("busctl get-property {manager} PreparingForSleep"));
    going.trim() == "b false"
}

pub fn test() {
    machine().start();
    started();
    machine().write_file("/run/profile.toml", PROFILE.as_bytes());
    amber("mkdir -p .config/doma && cat /run/profile.toml > .config/doma/doma.toml");
    sign_in();

    subtest("After a minute the picture comes, and a key takes it away without a password");
    shows("lock", id("lock.picture").patience(MINUTES));
    machine().screenshot("01-picture");
    assert!(!is_locked(), "a picture isn't a lock");
    machine().send_key("x");
    wait_until(SOON, "the picture is still there", || {
        windows().iter().all(|found| found["app"] != "lock")
    });

    subtest("After two minutes it is locked, and after three no display has a signal");
    // A service doesn't find `sleep` by its name.
    machine().succeed(
        "systemd-run --unit=backup systemd-inhibit --what=sleep --mode=block --who=Backup --why='It is not done' \
         $(command -v sleep) 100000",
    );
    wait_until(SOON, "the backup holds nothing up", || {
        let list = machine().succeed("systemd-inhibit --list --no-legend");
        list.contains("Backup")
    });
    wait_until(MINUTES, "it isn't locked", is_locked);
    assert!(lit() > 0);
    wait_until(MINUTES, "the displays are still on", || lit() == 0);

    subtest("A backup keeps it from sleeping, and when that has ended the kernel tries");
    std::thread::sleep(Duration::from_secs(90));
    assert_eq!(said("PM: suspend entry"), 0);
    machine().succeed("systemctl stop backup");
    wait_until(MINUTES, "nobody has asked it to sleep", || {
        said("PM: suspend entry") > 0
    });

    subtest("That fails. It stays locked and dark, and doesn't try again at once");
    // Whatever is asked while the kernel puts the devices of the machine to sleep never gets an answer, and the test would wait for
    // it forever. Both tries together take two or three seconds.
    std::thread::sleep(Duration::from_secs(15));
    wait_until(SOON, "it still tries", is_over);
    let tries = said("PM: suspend entry");
    std::thread::sleep(Duration::from_secs(90));
    assert_eq!(said("PM: suspend entry"), tries);
    assert_eq!(lit(), 0, "nobody is there to look at it");
    assert!(is_locked());

    subtest("A key brings the dialog for the password");
    // While the displays are off, the first one only switches them on.
    machine().send_key("x");
    wait_until(SOON, "the displays stay off", || lit() > 0);
    assert!(is_locked());
    shows("lock", id("lock.password").is("focused", true));
    machine().screenshot("02-awake");
    machine().send_chars("amber\n");
    wait_until(SOON, "it is still locked", || !is_locked());
}
