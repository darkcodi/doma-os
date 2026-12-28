//! The battery and the lid of a whole computer: UPower with a battery that the kernel makes up, and logind with a lid that is a
//! made-up device. How it looks isn't tried here.
//!
//! **This machine can't sleep,** see `nobody_there.rs`. What counts is that the kernel is asked to, or isn't. And its display is no
//! laptop's own one for Doma, so a closed lid is like one in a dock until that display is unplugged.

use doma_machines::*;

/// Without a profile, as during Welcome, Doma does nothing about the battery or the lid by itself. What is missing here is as in a
/// new profile.
const PROFILE: &str = r#"schema = 1
name = "Doma"
build = "0.2.1"

[account]
name = "amber"
"#;

/// What logind waits after a start and after each sleep before it looks at the lid, and some more.
const HOLDOFF: Duration = Duration::from_secs(45);

/// The kernel's own switches for its made-up battery. Each change is news for UPower.
fn battery(what: &str, value: &str) {
    machine().succeed(format!(
        "echo {value} > /sys/module/test_power/parameters/{what}"
    ));
}

fn plug(plugged_in: bool) {
    let (status, online) = match plugged_in {
        true => ("charging", "on"),
        false => ("discharging", "off"),
    };
    battery("battery_status", status);
    battery("usb_online", "off");
    battery("ac_online", online);
}

/// What the session manager says about power.
fn power() -> Value {
    let call =
        "busctl --user --json=short call os.doma.Session /os/doma/Session os.doma.Session1 Power";
    let answer = json(&in_session(call));
    json(text(&answer["data"][0]))
}

/// The level that Doma warns of, or nothing.
fn warns_of(level: &str) {
    let begin = Instant::now();
    while power()["warning"]["level"].as_str().unwrap_or_default() != level {
        if begin.elapsed() > SOON {
            say_what_is_known();
            panic!(
                "Doma doesn't say \"{level}\", for {} seconds",
                SOON.as_secs()
            );
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// What the kernel, UPower and the session manager say about the battery, for whoever reads why this test has failed.
fn say_what_is_known() {
    let (_, kernel) = machine().execute(
        "grep -H . /sys/class/power_supply/*/{type,status,online,capacity,scope} 2>/dev/null",
    );
    let (_, upower) = machine().execute(
        "upower --dump 2>&1; for of in '' /devices/DisplayDevice; do \
         busctl introspect org.freedesktop.UPower /org/freedesktop/UPower$of 2>&1 | grep property; done",
    );
    log(&format!(
        "the kernel says:\n{kernel}\nUPower says:\n{upower}"
    ));
    log(&format!("the session manager says: {}", power()));
    log(&format!(
        "the profile says: {}",
        profile_service("Setup")["power"]
    ));
}

fn lid(closed: bool) {
    let device = "$(grep -l 'Made-up lid' /sys/class/input/event*/device/name | cut -d/ -f5)";
    let value = u8::from(closed);
    let words = if closed { "Lid closed." } else { "Lid opened." };
    let before = journal(LOGIND).matches(words).count();
    machine().succeed(format!(
        "evemu-event /dev/input/{device} --type EV_SW --code SW_LID --value {value} --sync"
    ));
    wait_until(SOON, "logind doesn't see the lid", || {
        journal(LOGIND).matches(words).count() > before
    });
}

const LOGIND: &str = "systemd-logind.service";

fn sleeps() -> usize {
    let command = "dmesg | grep -cF 'PM: suspend entry' || true";
    machine().succeed(command).trim().parse().unwrap()
}

fn holds(what: &str) -> bool {
    let list = machine().succeed("systemd-inhibit --list --no-legend");
    list.lines().any(|line| line.contains(what))
}

fn choose(key: &str, value: &str) {
    in_session(format!("doma profile set --here {key} {value}"));
}

fn is_locked() -> bool {
    let hints = "loginctl list-sessions --no-legend | awk '$3 == \"amber\" { print $1 }' \
                 | xargs -r -n1 loginctl show-session -P LockedHint | grep -cx yes || true";
    machine().succeed(hints).trim() != "0"
}

/// How often this service has been awake.
fn wakes(unit: &str) -> u64 {
    let command = format!(
        "awk '/^voluntary_ctxt_switches/ {{ print $2 }}' /proc/$(systemctl show -P MainPID {unit})/status"
    );
    machine().succeed(command).trim().parse().unwrap()
}

pub fn test() {
    machine().start();
    started();
    battery("battery_capacity", "50");
    plug(true);
    machine().write_file("/run/profile.toml", PROFILE.as_bytes());
    amber("mkdir -p .config/doma && cat /run/profile.toml > .config/doma/doma.toml");
    sign_in();

    subtest("Doma sees a battery, and what UPower remembers survives a restart");
    wait_until(SOON, "UPower doesn't see the battery", || {
        machine()
            .succeed("upower --dump")
            .contains("percentage:          50%")
    });
    machine().succeed("findmnt /var/lib/upower");
    assert!(power()["warning"].is_null());

    subtest(
        "What sets the power mode is there, has nothing to do in this machine, and only wakes up when UPower says something",
    );
    machine().wait_for_unit("power-profiles-daemon.service");
    assert_eq!(
        power()["modes"],
        json!([]),
        "a virtual processor has only one"
    );
    // UPower reads a battery every 30 seconds and tells everybody who listens, which is two or three times in a minute.
    // Beyond that, nothing wakes it.
    let before = wakes("power-profiles-daemon.service");
    std::thread::sleep(Duration::from_secs(60));
    let woken = wakes("power-profiles-daemon.service") - before;
    assert!(woken <= 4, "it woke up {woken} times in a minute");

    subtest("At 10% and at 5% it warns, and stops when it is plugged in");
    plug(false);
    battery("battery_capacity", "10");
    warns_of("low");
    machine().screenshot("01-low");
    // It doesn't sleep before this is over.
    plug(true);
    warns_of("");
    battery("battery_capacity", "5");
    plug(false);
    warns_of("nearly-empty");
    plug(true);
    warns_of("");
    std::thread::sleep(Duration::from_secs(25));
    assert_eq!(sleeps(), 0);

    subtest("Without an answer, the kernel is asked to sleep");
    plug(false);
    warns_of("nearly-empty");
    machine().screenshot("02-nearly-empty");
    wait_until(PATIENCE, "it doesn't sleep", || sleeps() > 0);
    plug(true);
    battery("battery_capacity", "80");
    std::thread::sleep(HOLDOFF);

    subtest("At first the lid belongs to logind");
    assert!(!holds("handle-lid-switch"));
    let before = sleeps();
    lid(true);
    wait_until(PATIENCE, "a closed lid does nothing", || sleeps() > before);
    lid(false);
    std::thread::sleep(HOLDOFF);

    subtest("Whoever wants something else gets that, without a build");
    choose("power.lid", "lock");
    choose("power.moon-key", "nothing");
    wait_until(SOON, "logind still has the lid and the key", || {
        holds("handle-lid-switch") && holds("handle-suspend-key")
    });
    let before = sleeps();
    // It has locked before it tried to sleep. Every key counts for the password, also while the picture is in front of it.
    if is_locked() {
        shows("lock", id("lock.password").is("focused", true));
        machine().send_chars("amber\n");
        wait_until(SOON, "it is still locked", || !is_locked());
    }
    lid(true);
    std::thread::sleep(HOLDOFF);
    assert!(!is_locked(), "another display is there");
    assert_eq!(sleeps(), before);
    // That one is unplugged while the lid is closed.
    machine().succeed("echo off > /sys/class/drm/card0-Virtual-1/status");
    machine().succeed("udevadm trigger --action=change /sys/class/drm/card0");
    wait_until(SOON, "the lid does nothing without a display", is_locked);
    assert_eq!(sleeps(), before);

    subtest("If the session goes, logind has the lid again");
    machine().succeed("loginctl terminate-user amber");
    wait_until(PATIENCE, "a closed lid does nothing at the sign-in", || {
        !holds("handle-lid-switch") && sleeps() > before
    });
}
