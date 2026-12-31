//! The live desktop and the installer on it.

use crate::hands::{click, id, screen_settles, shows};
use crate::run::machine;
use serde_json::Value;
use std::time::Duration;

/// Whoever uses the live desktop. A shared setup doesn't say whose it is.
pub const VISITOR: &str = "visitor";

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

/// Clicks on it once it can be used.
pub fn choose(name: &str) {
    click("installer", id(format!("installer.{name}")).user(VISITOR));
}

pub fn write(name: &str, text: &str) {
    choose(name);
    machine().send_chars(text);
    // Until the last letter is there. Most of these fields don't say what is in them.
    screen_settles();
}
