//! A printer without a driver is found, added and used in Printers, with the real CUPS. What waits is there after a restart, and
//! CUPS ends by itself when nothing prints.

use doma_machines::*;

const PRINTER: &str = "Harbor_Printer";
const QUEUE: &str = "queue:Harbor_Printer";

/// How many documents the printer has got.
fn printed() -> usize {
    let list = machine().succeed("find /var/lib/pages -type f -size +0 ! -path '*/ssl/*' | wc -l");
    list.trim().parse().unwrap()
}

fn is_running(unit: &str) -> bool {
    machine().execute(&format!("systemctl is-active {unit}")).0 == 0
}

pub fn test() {
    machine().start();
    started();
    machine().wait_for_unit("harbor-printer.service");

    subtest("Nothing looks for printers all the time");
    for unit in ["cups-browsed.service", "colord.service", "ipp-usb.service"] {
        assert!(!is_running(unit), "{unit} runs");
    }

    subtest("A printer that is switched on is found, asked and added");
    open_app("printers");
    shows("printers", id("printers.printer.add"));
    click("printers", id("printers.menu.file"));
    click("printers", id("printers.add"));
    let found = id("add.found.0").patience(SOON);
    shows("printers.add", found.name("Harbor Printer"));
    click("printers.add", id("add.next"));
    shows("printers.add", id("add.name").patience(SOON));
    photo("ready-to-print");
    let before = printed();
    click("printers.add", id("add.next"));

    subtest("The test page arrives, and the printer is in the folder");
    let list = "find /var/lib/pages -type f -size +0 ! -path '*/ssl/*' | wc -l";
    machine().wait_until_succeeds_within(format!("[ $({list}) -gt {before} ]"), SOON);
    shows("printers", id(format!("printers.printer.{PRINTER}")));
    let known = machine().succeed("lpstat -v");
    assert!(known.contains(PRINTER), "{known}");
    photo("printers");

    subtest("The owner may pause it without a password, and nobody else may");
    click("printers", id(format!("printers.printer.{PRINTER}")));
    click("printers", id("printers.link.pause"));
    shows("printers", id("printers.does").name("Paused"));
    machine().fail("runuser -u nobody -- cupsenable Harbor_Printer < /dev/null");

    subtest("What waits has a sign in the tray, and is there after a restart");
    amber(
        "echo Ferry times > /tmp/ferry.txt && lp -d Harbor_Printer -t 'Ferry times' /tmp/ferry.txt",
    );
    shows("taskbar", id("tray.printer").patience(SOON));
    // CUPS writes it down after half a minute, or when it ends.
    machine().succeed("systemctl stop cups.service");
    restart();
    shows("taskbar", id("tray.printer").patience(SOON));
    open_app("printers");
    click("printers", id(format!("printers.printer.{PRINTER}")));
    press("ret");
    shows(QUEUE, named("Ferry times"));
    photo("queue");
    let before = printed();
    click(QUEUE, id("queue.menu.printer"));
    click(QUEUE, id("queue.printer.go-on"));
    shows(
        QUEUE,
        id("queue.count").name("Nothing waits").patience(SOON),
    );
    assert!(printed() > before);

    subtest("At rest, CUPS isn't there, although the folder is open");
    machine().wait_until_fails_within("systemctl is-active cups.service", 4 * SOON);
}
