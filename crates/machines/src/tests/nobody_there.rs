//! Nobody touches a whole computer for some minutes: the picture comes, the session locks, the displays lose their signal, and
//! logind puts it to sleep, unless something is in the way. The times are as short as a profile can have them.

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

fn is_asleep() -> bool {
    let status = machine().qemu("query-status", json!({}));
    status.is_ok_and(|status| status["status"] == "suspended")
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
    machine().succeed(
        "systemd-run --unit=backup systemd-inhibit --what=sleep --mode=block --who=Backup --why='It is not done' sleep 100000",
    );
    wait_until(MINUTES, "it isn't locked", is_locked);
    assert!(lit() > 0);
    wait_until(MINUTES, "the displays are still on", || lit() == 0);

    subtest("A backup keeps it from sleeping, and when that has ended it sleeps");
    std::thread::sleep(Duration::from_secs(90));
    assert!(!is_asleep());
    machine().succeed("systemctl stop backup");
    wait_until(MINUTES, "it doesn't sleep", is_asleep);

    subtest("Awake again, it shows the dialog for the password");
    machine()
        .qemu("system_wakeup", json!({}))
        .expect("the machine can wake up");
    shows("lock", id("lock.password").is("focused", true));
    // While they are off, the first letter would only switch them on.
    wait_until(SOON, "the displays stay off", || lit() > 0);
    machine().screenshot("02-awake");
    machine().send_chars("amber\n");
    wait_until(SOON, "it is still locked", || !is_locked());
}
