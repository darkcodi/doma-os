//! The power button, the battery and the lid of a whole computer: the kernel, logind and UPower have to say what happens, and
//! leave it to the session. The battery is one of the kernel's own for tests, and the lid is a made-up device.
//!
//! What each of them leads to is in `services/session-manager/tests`, with made-up services: sleep, the time when nobody is there,
//! an empty battery and the power modes. **This machine can't sleep:** its store is on virtiofs, and that driver refuses. One that
//! really slept is in `compositor/tests/drm.rs`.

use doma_machines::*;

/// Without a profile, as during Welcome, Doma does nothing about the battery or the lid by itself.
const PROFILE: &str = r#"schema = 1
name = "Doma"
build = "0.2.1"

[account]
name = "amber"

[power]
lid = "lock"
"#;

const LOGIND: &str = "systemd-logind.service";

fn press_the_button() {
    let answer = machine().qemu("system_powerdown", json!({}));
    answer.expect("QEMU has a power button");
}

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

/// Waits until the session manager warns of this level, or of nothing.
fn warns_of(level: &str) {
    let call =
        "busctl --user --json=short call os.doma.Session /os/doma/Session os.doma.Session1 Power";
    let begin = Instant::now();
    loop {
        let answer = json(&in_session(call));
        let power = json(text(&answer["data"][0]));
        if power["warning"]["level"].as_str().unwrap_or_default() == level {
            return;
        }
        if begin.elapsed() > SOON {
            log(&machine().execute("upower --dump 2>&1").1);
            panic!("Doma doesn't say \"{level}\" but {power}");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn lid(closed: bool) {
    let device = "$(grep -l 'Made-up lid' /sys/class/input/event*/device/name | cut -d/ -f5)";
    let value = u8::from(closed);
    machine().succeed(format!(
        "evemu-event /dev/input/{device} --type EV_SW --code SW_LID --value {value} --sync"
    ));
    let words = if closed { "Lid closed." } else { "Lid opened." };
    wait_for_line(LOGIND, words);
}

/// The computer's only display is plugged in or pulled out, as far as the kernel is concerned.
fn display(plugged_in: bool) {
    let state = if plugged_in { "detect" } else { "off" };
    machine().succeed(format!(
        "echo {state} > /sys/class/drm/card0-Virtual-1/status && udevadm trigger --action=change /sys/class/drm/card0"
    ));
}

/// The session holds logind back from doing this itself.
fn holds(what: &str) {
    let held = format!("systemd-inhibit --list --no-legend | grep -E 'Doma .*{what}.*block'");
    machine().wait_until_succeeds_within(held, SOON);
}

fn is_locked() -> bool {
    let hints = "loginctl list-sessions --no-legend | awk '$3 == \"amber\" { print $1 }' \
                 | xargs -r -n1 loginctl show-session -P LockedHint | grep -cx yes || true";
    machine().succeed(hints).trim() != "0"
}

pub fn test() {
    machine().start();
    folders_shown();
    battery("battery_capacity", "50");
    plug(true);
    machine().write_file("/run/profile.toml", PROFILE.as_bytes());
    amber("mkdir -p .config/doma && cat /run/profile.toml > .config/doma/doma.toml");
    sign_in();

    subtest("In a session, the power button asks, and the computer goes on running");
    holds("handle-power-key");
    press_the_button();
    shows("taskbar", id("alert.how").is("value", "Shut down"));
    machine().screenshot("01-question");
    // logind writes that down before it finds out that it is held back.
    wait_for_line(LOGIND, "Power key pressed");
    machine().send_key("esc");
    wait_until(SOON, "the question is still there", || {
        windows().iter().all(|found| found["title"] != "Shut down")
    });

    subtest("At 10% it warns, and stops when it is plugged in");
    battery("battery_capacity", "10");
    plug(false);
    warns_of("low");
    plug(true);
    warns_of("");

    subtest("A closed lid locks the session once no other display is there");
    holds("handle-lid-switch");
    lid(true);
    assert!(!is_locked(), "another display is there");
    display(false);
    wait_until(SOON, "the lid does nothing without a display", is_locked);
    display(true);
    lid(false);
    assert!(is_locked(), "opening the lid is no password");

    subtest("On a text console, nobody can ask, and the button turns the computer off");
    machine().succeed("timeout 20 chvt 6");
    machine().wait_until_succeeds_within("fgconsole | grep -x 6", SOON);
    press_the_button();
    machine().wait_for_shutdown(PATIENCE);
}
