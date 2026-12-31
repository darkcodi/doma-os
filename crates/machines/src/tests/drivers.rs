//! A printer that needs a driver, with one click on **Install**: the driver gets into the profile, the next version is built
//! without a network and activated, and the real CUPS prints a page with it. The printer is a port that writes down what it gets.

use doma_machines::*;

const PAGE: &str = "/var/lib/page.prn";
const PRINTER: &str = "printers.printer.Brother_HL-2030_series";

pub fn test() {
    machine().start_and_let_it_restart();
    started_after(1);
    start_fresh();
    let first = running();
    assert_eq!(first, fact("first"));
    machine().succeed(format!(
        "systemd-run --unit=harbor-printer {} -u TCP-LISTEN:9100,fork,reuseaddr OPEN:{PAGE},creat,append",
        fact("listener")
    ));

    subtest("A printer that only has an address is chosen by maker and model");
    open_app("printers");
    shows("printers", id("printers.printer.add"));
    click("printers", id("printers.menu.file"));
    click("printers", id("printers.add"));
    click("printers", id("add.by-address"));
    shows("printers", id("add.address").is("focused", true));
    machine().send_chars("socket://127.0.0.1:9100\n");
    shows("printers", id("add.makers").is("focused", true));
    // The heads of the columns come in between.
    machine().send_chars("bro\t\t");
    shows("printers", id("add.models").is("focused", true));
    machine().send_chars("hl-2030");
    shows("printers", id("add.picked").patience(SOON));
    photo("which-model");

    subtest("Install brings the driver, and the printer is ready");
    click("printers", id("add.next"));
    shows("printers", id("add.going"));
    photo("goes-on");
    shows("printers", id("add.name").patience(2 * BUILD));
    assert_ne!(running(), first);
    let setup = json(&machine().succeed("cat /run/current-system/doma/setup.json"));
    assert_eq!(setup["printing"]["drivers"], json!(["brlaser"]));
    assert_eq!(pending(), [""; 0]);
    photo("ready");

    subtest("The test page arrives in the language of the printer");
    click("printers", id("add.next"));
    machine().wait_until_succeeds_within(
        format!("grep -aq '@PJL ENTER LANGUAGE' {PAGE} && [ $(stat -c %s {PAGE}) -gt 1000 ]"),
        2 * SOON,
    );
    let known = machine().succeed("lpstat -v");
    assert!(known.contains("Brother_HL-2030_series"), "{known}");
    shows("printers", id(PRINTER).patience(SOON));
    photo("folder");

    subtest("With its last printer, the driver can go, too");
    let profile = profile_file();
    machine().succeed(format!("grep -F brlaser {profile}"));
    click("printers", id(PRINTER));
    press("delete");
    click("printers", id("ask.driver"));
    click("printers", id("ask.remove"));
    machine().wait_until_fails_within(format!("grep -F brlaser {profile}"), SOON);
    assert_eq!(pending(), ["Printer driver brlaser removed"]);
}
