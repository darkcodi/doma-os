//! Two printers with the real CUPS. One that needs no driver is found, added in Printers and prints. The other one gets a page
//! through its driver. What happens in the windows, and what goes wrong, is in the tests of `apps/printers` and `crates/printing`.

use doma_machines::*;

const FOUND: &str = "Harbor_Printer";
/// Every document that it has got, one in each line.
const PAGES: &str = "find /var/lib/pages -type f -size +0 ! -path '*/ssl/*'";

pub fn test() {
    machine().start();
    start_fresh();
    machine().wait_for_unit("harbor-printer.service");

    subtest("A printer that is switched on is found, asked and added, and the test page arrives");
    open_app("printers");
    shows("printers", id("printers.printer.add"));
    click("printers", id("printers.menu.file"));
    click("printers", id("printers.add"));
    shows("printers", id("add.found.0").name("Harbor Printer"));
    click("printers", id("add.next"));
    shows("printers", id("add.name"));
    let before = machine().succeed(PAGES).lines().count();
    click("printers", id("add.next"));
    machine().wait_until_succeeds_within(format!("[ $({PAGES} | wc -l) -gt {before} ]"), SOON);
    shows("printers", id(format!("printers.printer.{FOUND}")));
    photo("01-added");

    subtest("Nobody but the owner may change it");
    machine().fail(format!(
        "runuser -u nobody -- cupsdisable {FOUND} < /dev/null"
    ));

    subtest("A printer with a driver gets a page in its own language");
    machine().succeed(
        "lpadmin -p Brother -E -v socket://127.0.0.1:9100 -m drv:///brlaser.drv/br2030.ppd 2>&1",
    );
    amber("echo Ferry times > /tmp/page.txt && lp -d Brother /tmp/page.txt");
    let page = "/var/lib/brother/page";
    machine().wait_until_succeeds_within(format!("grep -aq '@PJL ENTER LANGUAGE' {page}"), SOON);
}
