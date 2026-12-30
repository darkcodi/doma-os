//! What the windows about [protected files](../../../docs/PROTECTED_FILES.md) share: **Protected files** in Control Panel, and the tab
//! **Protected** in the properties of a folder in Explorer.
//!
//! | Module | What it has |
//! | --- | --- |
//! | [`service`] | The way to the guard, which keeps the list |
//! | [`who`] | The programs that may open something, with a box for each, and what a click in there changes |
//! | [`picker`] | The window **Allow a program**: a list of the installed apps, and a field for any other |
//! | [`fake`] | A list that exists only in memory |

#[cfg(feature = "fake")]
pub mod fake;
pub mod picker;
pub mod service;
pub mod who;

pub use picker::{Apps, Picker};
pub use service::{Answer, Guard, Protection, Tell};
pub use who::Who;

use doma_guard::files::is_folder;

/// Opens the window in Control Panel at one line: `doma:settings/protected-files/ssh-keys`.
pub fn address(thing: &str) -> String {
    let mut address = String::from("doma:settings/protected-files/");
    for c in thing.chars() {
        match c {
            // What is behind these belongs to something else in an address.
            '%' | '?' | '#' => address += &format!("%{:02x}", c as u32),
            c => address.push(c),
        }
    }
    address
}

/// The thing that the last part of such an address names.
pub fn thing_in(place: &str) -> String {
    let mut thing = place.to_owned();
    for (code, c) in [("%3f", "?"), ("%23", "#"), ("%25", "%")] {
        thing = thing.replace(code, c);
    }
    thing
}

/// Before the name of a file: `your SSH keys`, or `what is in ~/Documents`.
pub fn what(words: &str) -> String {
    match is_folder(words) {
        true => format!("what is in {words}"),
        false => words.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_leads_back() {
        for thing in ["ssh-keys", "~/Documents", "~/a#b?c%3f/ä"] {
            let address = address(thing);
            let place = address
                .strip_prefix("doma:settings/protected-files/")
                .unwrap();
            assert!(!place.contains(['?', '#']));
            assert_eq!(thing_in(place), thing);
        }
        assert_eq!(what("your SSH keys"), "your SSH keys");
        assert_eq!(what("~/Documents"), "what is in ~/Documents");
    }
}
