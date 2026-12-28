//! Clicks through the installer on the live desktop.

use crate::boots::{PATIENCE, check_password};
use crate::hands::{SOON, click, id, photo, screen_settles, shows, sign_in_with};
use crate::run::{machine, subtest};
use serde_json::Value;
use std::time::Duration;

/// Whoever uses the live desktop. A shared setup doesn't say whose it is.
pub const VISITOR: &str = "visitor";

/// The keys of the password for the account, as an American keyboard has them. The last one is another letter on the keyboard that
/// [`install_doma`] chooses, so the password is [`WRITTEN`].
pub const TYPED: &str = "amber\"";
pub const WRITTEN: &str = "amber@";

pub fn disk_is_untouched() {
    let counted = machine().succeed("cat /sys/block/vda/stat");
    let written = counted.split_whitespace().nth(6);
    assert_eq!(written, Some("0"), "sectors of the disk were written");
}

/// Waits until this control of the installer is there.
pub fn see(name: &str) -> Value {
    shows("installer", id(format!("installer.{name}")).user(VISITOR))
}

/// The same until it has this value.
pub fn see_value(name: &str, value: &str, patience: Duration) -> Value {
    let control = id(format!("installer.{name}")).user(VISITOR);
    shows("installer", control.is("value", value).patience(patience))
}

pub fn choose(name: &str) {
    click("installer", id(format!("installer.{name}")).user(VISITOR));
}

pub fn write(name: &str, text: &str) {
    choose(name);
    machine().send_chars(text);
    // Until the last letter is there. Most of these fields don't say what is in them.
    screen_settles();
}

/// From the open installer until the computer goes off to restart. The passphrases open the file that came along, and the
/// disk later on.
pub fn install_doma(of_the_files: &str, of_the_disk: &str) {
    subtest("Install Doma opens the installer, and the passphrase the file that came along");
    see("status");
    write("files.passphrase", &format!("{of_the_files}\n"));
    see_value("files.state", "ready", SOON);
    photo("02-files");
    choose("next");

    subtest(
        "Another keyboard than the drive has, with the same letters. The system for it is made without a network",
    );
    see("keyboard.list");
    write("keyboard.words", "england");
    see("keyboard.list.gb");
    photo("02-keyboard");
    choose("next");

    subtest("Computer, account, hardware, and the drive is checked");
    see("computer.name");
    choose("next");
    write("account.full-name", "Amber Vale");
    choose("account.login");
    machine().send_key("ctrl-a");
    machine().send_chars("amber");
    see_value("account.login", "amber", SOON);
    write("account.password", TYPED);
    write("account.repeat", TYPED);
    photo("03-account");
    choose("next");
    see("hardware.list");
    choose("next");
    see_value("drive.state", "ready", Duration::from_secs(600));
    choose("next");

    subtest("Nothing is written to the disk before the last question is answered");
    choose("disk.1");
    photo("04-disk");
    choose("next");
    write("confirm.passphrase", of_the_disk);
    write("confirm.repeat", of_the_disk);
    photo("05-confirm");
    disk_is_untouched();
    choose("confirm.install");
    see("question.yes");
    photo("06-question");
    disk_is_untouched();
    choose("question.yes");

    subtest("It installs without a network");
    see_value("done", "done", Duration::from_secs(1500));
    photo("07-done");
    choose("restart");
    machine().wait_for_shutdown(PATIENCE);
}

/// The first sign-in on the new system. It has to have the keyboard of the installer, or the same keys write another password.
pub fn first_sign_in() {
    sign_in_with(TYPED);
    // Not because both of them had the American one.
    assert_eq!(check_password(WRITTEN), (0, "granted".into()));
    let (status, said) = check_password(TYPED);
    assert!(status != 0 && said == "denied", "{status}: {said}");
}
