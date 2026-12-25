//! What this computer is called.
//!
//! The installer asks for the name, so nearly always there is one. An image that somebody started without installing it has
//! only the name that every image has.

use doma_lock::person::{self, System};
use std::path::Path;

/// Names that systems have before anybody chose one.
const NOBODY_CHOSE: &[&str] = &["nixos", "doma", "localhost", "linux"];

/// The name that somebody chose for this computer, if there is one that a profile can use.
pub fn chosen(state: Option<&Path>, system: &System) -> Option<String> {
    person::computer(state, system).and_then(usable)
}

fn usable(name: String) -> Option<String> {
    let name = name.to_lowercase();
    let good = doma_profile::check_computer_name(&name).is_ok();
    (good && !NOBODY_CHOSE.contains(&name.as_str())).then_some(name)
}

/// A name to begin with: `laptop` or `desktop`, by the kind of case that the maker noted.
pub fn suggestion() -> String {
    let kind = std::fs::read_to_string("/sys/class/dmi/id/chassis_type").unwrap_or_default();
    by_case(kind.trim()).to_owned()
}

/// The numbers are those of the SMBIOS specification.
fn by_case(kind: &str) -> &'static str {
    match kind {
        "8" | "9" | "10" | "14" | "31" | "32" => "laptop",
        "11" | "30" => "tablet",
        _ => "desktop",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_nobody_chose_isnt_one() {
        for name in ["nixos", "localhost", "my computer", "", "Büro"] {
            assert_eq!(usable(name.into()), None, "{name}");
        }
        assert_eq!(usable("desktop".into()).as_deref(), Some("desktop"));
        assert_eq!(usable("ThinkPad".into()).as_deref(), Some("thinkpad"));
    }

    #[test]
    fn every_suggestion_can_be_used() {
        for kind in ["3", "9", "10", "30", "", "x"] {
            assert!(doma_profile::check_computer_name(by_case(kind)).is_ok());
        }
        assert_eq!(by_case("10"), "laptop");
        assert_eq!(by_case("3"), "desktop");
    }
}
