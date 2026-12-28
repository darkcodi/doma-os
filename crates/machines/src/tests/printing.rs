//! A printer without a driver is found, added and used in Printers, with the real CUPS. What waits is there after a restart,
//! CUPS ends by itself when nothing prints, and when printing is turned off, nothing is left of it on screen.

use doma_machines::*;

const PRINTER: &str = "Harbor_Printer";
/// Every document that the printer has got, one in each line.
const PAGES: &str = "find /var/lib/pages -type f -size +0 ! -path '*/ssl/*'";

/// How many documents the printer has got.
fn printed() -> usize {
    machine().succeed(PAGES).lines().count()
}

fn is_running(unit: &str) -> bool {
    machine().execute(&format!("systemctl is-active {unit}")).0 == 0
}

fn nothing_looks_for_printers() {
    for unit in ["cups-browsed.service", "colord.service", "ipp-usb.service"] {
        assert!(!is_running(unit), "{unit} runs");
    }
}

/// Prints a short text as amber. Returns the row that it has in the window with what waits.
fn print(title: &str) -> Target {
    let said = amber(format!(
        "echo {0} > /tmp/page.txt && lp -d {PRINTER} -t {0} /tmp/page.txt",
        quote(title)
    ));
    // `request id is Harbor_Printer-2 (1 file(s))`
    let number = said
        .split_whitespace()
        .find_map(|word| word.strip_prefix(PRINTER)?.strip_prefix('-'));
    let number = number.unwrap_or_else(|| panic!("no number: {said}"));
    id(format!("queue.document.{number}")).name(title)
}

/// When CUPS has ended last, in seconds since the start of the computer. 0 if it runs.
fn ended() -> u64 {
    let ask = "systemctl show -P InactiveEnterTimestampMonotonic cups.service";
    match is_running("cups.service") {
        true => 0,
        false => machine().succeed(ask).trim().parse::<u64>().unwrap() / 1_000_000,
    }
}

pub fn test() {
    machine().start();
    started();
    start_fresh();
    machine().wait_for_unit("harbor-printer.service");

    subtest("Nothing looks for printers all the time");
    nothing_looks_for_printers();

    subtest("A printer that is switched on is found, asked and added");
    open_app("printers");
    let printer = || id(format!("printers.printer.{PRINTER}"));
    shows("printers", id("printers.printer.add"));
    click("printers", id("printers.menu.file"));
    click("printers", id("printers.add"));
    shows("printers", id("add.found.0").name("Harbor Printer"));
    click("printers", id("add.next"));
    shows("printers", id("add.name"));
    photo("ready-to-print");
    let before = printed();
    click("printers", id("add.next"));

    subtest("The test page arrives, and the printer is in the folder");
    machine().wait_until_succeeds_within(format!("[ $({PAGES} | wc -l) -gt {before} ]"), SOON);
    shows("printers", printer());
    let known = machine().succeed("lpstat -v");
    assert!(known.contains(PRINTER), "{known}");
    photo("printers");

    subtest("The owner may pause it without a password, and nobody else may");
    click("printers", printer());
    click("printers", id("printers.link.pause"));
    shows("printers", id("printers.does").name("Paused"));
    machine().fail(format!(
        "runuser -u nobody -- cupsenable {PRINTER} < /dev/null"
    ));

    subtest("What waits has a sign in the tray, and is there after a restart");
    let ferry = print("Ferry times");
    shows("taskbar", id("tray.printer"));
    // CUPS writes it down after half a minute, or when it ends.
    machine().succeed("systemctl stop cups.service");
    restart();
    sign_in();
    shows("taskbar", id("tray.printer"));
    open_app("printers");
    click("printers", printer());
    // CUPS remembers a printer by its name, and not by where it was yesterday.
    shows("printers", named("On USB"));
    press("ret");
    shows("printers", ferry);
    photo("queue");
    let before = printed();
    click("printers", id("queue.menu.printer"));
    click("printers", id("queue.printer.go-on"));
    shows("printers", id("queue.count").name("Nothing waits"));
    shows("taskbar", id("tray.printer").is("gone", true));
    assert!(printed() > before);

    subtest("At rest, CUPS isn't there, although the folder is open, and nobody starts it again");
    machine().wait_until_fails_within("systemctl is-active cups.service", 4 * SOON);
    let end = ended();
    let later = format!("[ $(cut -d. -f1 /proc/uptime) -gt {} ]", end + 40);
    machine().wait_until_succeeds_within(later, SOON);
    assert_eq!(ended(), end, "CUPS was started again");
    nothing_looks_for_printers();

    subtest("When printing is turned off, its socket goes, and with it the sign in the tray");
    machine().succeed(format!("cupsdisable {PRINTER}"));
    print("Tide table");
    shows("taskbar", id("tray.printer"));
    in_session("doma profile set services.printing false");
    // What an activation does with units that the new version doesn't have.
    machine().succeed("systemctl stop cups.service cups.socket");
    machine().fail("test -e /run/cups/cups.sock");
    // The taskbar looks after an activation, and when the Start menu opens. The folder looks when the profile service speaks
    // up, which it does after both, an activation and a change of the profile.
    click("taskbar", id("taskbar.start"));
    shows("taskbar", id("tray.printer").is("gone", true));
    press("esc");
    in_session("doma profile set night-light.on false");
    shows("printers", id("printers.off").name("Printing is off"));
}
