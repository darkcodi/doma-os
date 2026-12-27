//! The power button of the computer, from the kernel to the question: at the sign-in, in a session and behind the lock screen
//! it asks, and wherever nobody can ask, it turns the computer off in an orderly way.

use doma_machines::*;
use std::thread::sleep;

const LOGIND: &str = "systemd-logind.service";

fn press_the_button() {
    let answer = machine().qemu("system_powerdown", json!({}));
    answer.expect("QEMU has a power button");
}

/// logind sees it as well. It writes that down before it finds out that it is held back.
fn heard(times: usize) {
    wait_until(SOON, "logind didn't hear the button", || {
        journal(LOGIND).matches("Power key pressed").count() >= times
    });
}

fn goes_off() {
    let begin = Instant::now();
    while machine().is_on() {
        assert!(begin.elapsed() < PATIENCE, "it stays on");
        sleep(Duration::from_millis(200));
    }
}

pub fn test() {
    machine().start();
    started();

    subtest("At the sign-in, the button asks, and the password goes on after Cancel");
    greeter();
    machine().send_chars("am");
    press_the_button();
    shows("greeter", id("greeter.leave.shut-down").user("greeter"));
    machine().screenshot("01-greeter");
    // The same press twice, as some laptops send it, is no answer.
    press_the_button();
    heard(2);
    machine().send_key("esc");
    shows(
        "greeter",
        id("greeter.password").is("focused", true).user("greeter"),
    );
    machine().send_chars("ber\n");
    desktop_is_up("amber");
    wait_for_window("taskbar");

    subtest("In a session, too, and the computer goes on running");
    machine().succeed("grep 'Power Button' /proc/bus/input/devices");
    machine().fail("lsmod | grep tiny_power_button");
    machine().wait_until_succeeds_within(
        "systemd-inhibit --list --no-legend | grep -E 'Doma .*handle-power-key .*block'",
        SOON,
    );
    press_the_button();
    shows("taskbar", id("alert.how").is("value", "Shut down"));
    machine().screenshot("02-session");
    press_the_button();
    heard(4);
    machine().send_key("esc");
    wait_until(SOON, "the question is still there", || {
        windows().iter().all(|found| found["title"] != "Shut down")
    });

    subtest("Behind the lock screen, the button asks and says nothing private");
    press("meta_l-l");
    shows("lock", id("lock.password").is("focused", true));
    press_the_button();
    shows("lock", id("lock.leave.cancel").is("focused", true));
    machine().screenshot("03-lock");
    machine().send_key("esc");
    shows("lock", id("lock.password").is("focused", true));

    subtest("The answer counts there");
    press_the_button();
    shows("lock", id("lock.leave.cancel").is("focused", true));
    click("lock", id("lock.leave.shut-down"));
    goes_off();

    subtest("On a text console, nobody can ask, and the computer turns off");
    machine().start();
    started();
    sign_in();
    machine().succeed("chvt 6");
    machine().wait_until_succeeds_within("fgconsole | grep -x 6", SOON);
    press_the_button();
    goes_off();
}
