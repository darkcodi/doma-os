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

/// Opens the window with a new line for this file, which **OK** puts on the list: `doma:settings/protected-files/new/curl,git/~/.netrc`. The
/// programs are those that need it, by their names. Every program can open an address, so this proposes and does nothing.
pub fn address_of_new(file: &str, programs: &[&str]) -> String {
    address(&format!("{NEW}{}/{file}", programs.join(",")))
}

const NEW: &str = "new/";
/// So many programs of an address are looked for.
const MOST: usize = 8;

/// The file and the programs that such an address is about. `None` for one that leads to a line of the list.
pub fn new_in(place: &str) -> Option<(String, Vec<String>)> {
    let place = thing_in(place.strip_prefix(NEW)?);
    let (programs, file) = place.split_once('/')?;
    let is_name = |name: &&str| {
        let plain = |c: char| c.is_ascii_alphanumeric() || "-_+.".contains(c);
        !name.is_empty() && !name.starts_with('.') && name.len() <= 60 && name.chars().all(plain)
    };
    let programs = programs.split(',').filter(is_name).take(MOST);
    Some((file.to_owned(), programs.map(str::to_owned).collect()))
}

/// The thing that the last part of such an address names.
pub fn thing_in(place: &str) -> String {
    let mut thing = place.to_owned();
    for (code, c) in [("%3f", "?"), ("%23", "#"), ("%25", "%")] {
        thing = thing.replace(code, c);
    }
    thing
}

/// Before the name of a file: `your SSH keys`, or `what is in ~/Documents`. A single file is only itself.
pub fn what(words: &str, is_file: bool) -> String {
    match is_folder(words) && !is_file {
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
        assert_eq!(what("your SSH keys", false), "your SSH keys");
        assert_eq!(what("~/Documents", false), "what is in ~/Documents");
        assert_eq!(what("~/.netrc", true), "~/.netrc");
    }

    #[test]
    fn an_address_proposes_a_file_and_its_programs() {
        let place = |address: &str| {
            let rest = address.strip_prefix("doma:settings/protected-files/");
            new_in(rest.unwrap())
        };
        let found = place(&address_of_new("~/a#b/.netrc", &["curl", "git"])).unwrap();
        assert_eq!(
            found,
            ("~/a#b/.netrc".into(), vec!["curl".into(), "git".into()])
        );
        assert_eq!(
            place(&address_of_new("~/notes", &[])).unwrap(),
            ("~/notes".into(), Vec::new())
        );
        // Anybody can write an address.
        let odd = "new/../../x,a b,\u{202e}evil,,.hidden,g++/~/x";
        assert_eq!(new_in(odd).unwrap().1, [String::new(); 0]);
        assert_eq!(new_in("new/a b,g++,\u{202e}x/~/x").unwrap().1, ["g++"]);
        assert_eq!(
            new_in(&format!("new/{}/~/x", "a,".repeat(99)))
                .unwrap()
                .1
                .len(),
            8
        );
        assert!(new_in("ssh-keys").is_none() && new_in("~/new/x").is_none());
        assert!(place(&address("~/Documents")).is_none());
    }
}
