//! Acceptance test 8 in docs/TESTING.md, "Install offline": from an image on a USB drive to a computer with its own Doma. The
//! computer has an empty disk, no network adapter and nothing of this computer's Nix store. Its owner clicks through the
//! installer, restarts without the drive, opens the encrypted disk and signs in.
//!
//! This is the one test in which Nix works out a system inside of the machine and copies it, because that is what an installer
//! does. So it takes longer than all others.

use doma_machines::installer::*;
use doma_machines::*;

const OF_THE_DISK: &str = "open sesame";
/// The marked line of the boot menu. Nothing else there has this blue.
const MARK: [u8; 3] = [0x0a, 0x24, 0x6a];

/// How far down the marked line of the boot menu is.
fn marked() -> Option<usize> {
    let picture = machine().pixels();
    (0..picture.height).find(|row| picture.at(picture.width / 2, *row) == MARK)
}

/// Waits until a line below this one is marked. The menu goes on by itself after ten seconds, and reading text from a picture
/// takes longer than that.
fn wait_for_mark(below: Option<usize>) -> Option<usize> {
    let mut row = None;
    let problem = format!("no boot menu, or its mark stays at {below:?}");
    wait_until(SOON, &problem, || {
        row = marked();
        row > below
    });
    row
}

pub fn test() {
    let image = fact("image");
    qemu_options(Some(&format!(
        "-device qemu-xhci,id=ports -drive if=none,id=stick,format=raw,readonly=on,file={image}/doma.iso \
         -device usb-storage,bus=ports.0,drive=stick,removable=on,bootindex=1"
    )));

    subtest("Install Doma, the second line in the menu of the drive, opens the installer");
    machine().start();
    let first = wait_for_mark(None);
    machine().send_key("down");
    wait_for_mark(first);
    machine().send_key("ret");
    desktop_is_up(VISITOR);
    see("status");
    assert_eq!(machine().succeed("ls /sys/class/net").trim(), "lo");

    subtest("The computer, its owner, and a trial of the whole system while the disk is untouched");
    choose("next");
    see("keyboard.list");
    choose("next");
    see("computer.name");
    choose("next");
    write("zone.find", "Berlin");
    choose("zone.list.Europe/Berlin");
    choose("next");
    write("account.full-name", "Amber Vale");
    choose("account.login");
    machine().send_key("ctrl-a");
    machine().send_chars("amber");
    see_value("account.login", "amber", SOON);
    write("account.password", "amber");
    write("account.repeat", "amber");
    choose("next");
    see("hardware.list");
    choose("next");
    see_value("drive.state", "ready", Duration::from_secs(600));
    choose("next");
    choose("disk.1");
    choose("next");
    write("confirm.passphrase", OF_THE_DISK);
    write("confirm.repeat", OF_THE_DISK);
    choose("confirm.install");
    see("question.yes");
    photo("01-question");
    disk_is_untouched();

    subtest("It installs without a network");
    choose("question.yes");
    see_value("done", "done", Duration::from_secs(900));
    choose("restart");
    machine().wait_for_shutdown(PATIENCE);

    subtest("Without the drive, the computer asks for the passphrase and starts from its disk");
    qemu_options(None);
    machine().start();
    asked_for_passphrase();
    open_the_disk(OF_THE_DISK);
    sign_in();
    photo("02-signed-in");
    machine().succeed("test ! -e /iso");
    let kinds = machine().succeed("lsblk --noheadings --output FSTYPE /dev/vda");
    assert!(kinds.contains("crypto_LUKS"), "{kinds}");
    assert_eq!(began_with(), "Doma");

    subtest("The apps, the files and the time zone are there");
    let said = amber(format!("{APPS}/bin/hello"));
    assert!(said.contains("Hello, world!"), "{said}");
    assert_eq!(amber("cat Documents/tips.txt"), "save often\n");
    let zone = machine().succeed("readlink /etc/localtime");
    assert!(zone.trim().ends_with("/Europe/Berlin"), "{zone}");
    let failed = machine().succeed("systemctl list-units --failed --no-legend --plain");
    assert_eq!(failed.trim(), "");
}
