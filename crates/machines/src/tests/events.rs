//! The real journal in Event Viewer: an administrator sees what the system has written, somebody else only their own lines, and
//! Doma's own programs say how bad each of theirs is.

use doma_machines::*;

/// Opens Event Viewer, and waits for its first page.
fn open_events() {
    open_app("events");
    shows("events", id("events.line.0"));
}

/// How many lines the journal gives to amber for this question. Without the right, `journalctl` says why, and ends with 1.
fn lines(question: &str) -> usize {
    let command =
        format!("journalctl --quiet --no-pager --output=cat {question} 2>/dev/null | wc -l");
    amber(command).trim().parse().expect("a number")
}

pub fn test() {
    machine().start();
    started();

    subtest("The journal and what is left of crashes have a limit");
    machine().succeed("journalctl -b -o cat -u systemd-journald | grep -F 'System Journal (/var/log/journal/' | grep -F 'max 1G'");
    machine().succeed("grep -x MaxRetentionSec=3month /etc/systemd/journald.conf");
    machine().succeed("grep -x MaxUse=1G /etc/systemd/coredump.conf");

    subtest("An administrator sees what the system has written, such as a wrong password");
    greeter();
    machine().send_chars("ember\n");
    shows(
        "greeter",
        id("greeter.message").is("value", "wrong").user("greeter"),
    );
    sign_in();
    assert!(lines("--system -n 50") == 50);
    open_events();
    machine().screenshot("01-system");
    click("events", id("events.log.security"));
    let failed = "authentication failure";
    machine().succeed(format!(
        "journalctl -b -o cat SYSLOG_FACILITY=10 | grep -F '{failed}'"
    ));
    shows("events", id("events.line.0"));
    machine().screenshot("02-security");
    let gone = id("events.only-own").is("gone", true);
    shows("events", gone);

    subtest("Doma's programs say how bad a line is");
    // It can't open its window, because there is no desktop where it looks.
    machine().execute("runuser -u amber -- env -i HOME=/home/amber PATH=/run/current-system/sw/bin systemd-cat -t doma-probe doma-about");
    machine().succeed("journalctl --sync; journalctl -b -t doma-probe -p err -o cat | grep .");
    machine().fail("journalctl -b -t doma-probe -o cat | grep '^<'");
    // The folder helper runs as a service, and has said something at the start.
    machine().succeed("journalctl -b -u doma-folders-boot -p info -o cat | grep .");
    machine().fail("journalctl -b -o cat -u 'doma-*' | grep -E '^<[0-7]>'");

    subtest("Somebody who is no administrator sees their own lines, and is told so");
    machine().succeed("loginctl terminate-user amber");
    machine().succeed("gpasswd -d amber wheel");
    sign_in();
    assert_eq!(lines("--system -n 50"), 0);
    assert!(lines("-n 1") == 1);
    open_app("events");
    shows("events", id("events.only-own"));
    click("events", id("events.log.apps"));
    machine().screenshot("03-only-own");
    click("events", id("events.log.this-computer"));
    shows("events", id("events.line.0"));
}
