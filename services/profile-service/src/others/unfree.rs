//! What on an image is unfree software (docs/INSTALLER.md, "Making an image"). Whoever passes the image on redistributes
//! it, so the review names it. Nothing is built for that: the app catalog knows the licenses.

use super::updates::folders;
use crate::places::Places;
use doma_bus::types::Warning;
use doma_profile::Setup;
use doma_updates::Catalog;

/// Warnings that are only about size and about what stays behind. Everything that says something about the owner comes
/// before the licenses, and these come after.
const LESS: [&str; 5] = ["history", "too-much", "large", "lock", "stays-behind"];

/// Every image has it, whichever computer it is for, because nobody knows yet what it will meet (nix/iso): all of
/// linux-firmware, or a part of it, and the microcode for processors. nixpkgs has them under the license "unfree
/// redistributable firmware". The catalog can't tell, because nixpkgs doesn't count that one among the unfree ones.
const FIRMWARE: &str = "firmware that many computers need";

/// Adds the warning. `toml` is the setup that goes along.
pub fn warn(places: &Places, toml: &str, lightweight: bool, warnings: &mut Vec<Warning>) {
    let folders = folders(places);
    let catalog = Catalog::newest(&folders.shipped, &folders.cache)
        .inspect_err(|error| tracing::warn!("There is no app catalog: {error}"))
        .ok();
    // A review has checked it already.
    let apps = toml::from_str::<Setup>(toml).map_or_else(|_| Vec::new(), |s| s.software.apps);
    let at = warnings
        .iter()
        .position(|warning| LESS.contains(&&*warning.kind))
        .unwrap_or(warnings.len());
    warnings.insert(
        at,
        Warning {
            kind: "unfree".into(),
            path: None,
            text: text(catalog.as_ref(), &apps, lightweight),
        },
    );
}

fn text(catalog: Option<&Catalog>, apps: &[String], lightweight: bool) -> String {
    // The apps of a lightweight image come from the network later, and each computer gets them for itself.
    let apps = if lightweight { &[] } else { apps };
    let unfree = |name: &String| catalog?.find(name).filter(|app| app.unfree);
    let mut names: Vec<String> = apps
        .iter()
        .filter_map(unfree)
        .map(|app| app.title)
        .collect();
    names.sort();
    names.dedup();
    let list = match names.is_empty() {
        true => FIRMWARE.to_owned(),
        false => format!("{} and {FIRMWARE}", names.join(", ")),
    };
    let more = match (names.is_empty(), catalog) {
        (false, _) => " The licenses of the apps can forbid it.",
        (true, None) if !apps.is_empty() => {
            " Doma couldn't check the licenses of your apps, because there is no app catalog."
        }
        (true, _) => "",
    };
    format!(
        "The image contains unfree software: {list}. Whoever passes the image on redistributes it. The firmware may be \
         passed on as it is.{more}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_updates::catalog::make::{Listings, Maker, Package};

    fn catalog(packages: &[(&str, bool)]) -> Catalog {
        let mut maker = Maker::new(Listings::new()).unwrap();
        for (name, unfree) in packages {
            maker.add(Package {
                name: (*name).into(),
                unfree: *unfree,
                ..Package::default()
            });
        }
        Catalog::from_bytes(maker.finish(&"a".repeat(40), 1).unwrap().file).unwrap()
    }

    fn said(apps: &[&str], lightweight: bool) -> String {
        let catalog = catalog(&[("blender", false), ("discord", true), ("steam", true)]);
        let apps: Vec<String> = apps.iter().map(|app| (*app).into()).collect();
        text(Some(&catalog), &apps, lightweight)
    }

    #[test]
    fn unfree_apps_and_firmware_are_named() {
        assert_eq!(
            said(&["steam", "blender", "discord"], false),
            "The image contains unfree software: Discord, Steam and firmware that many computers need. Whoever passes \
             the image on redistributes it. The firmware may be passed on as it is. The licenses of the apps can \
             forbid it."
        );
    }

    #[test]
    fn only_what_is_on_the_image_counts() {
        let firmware = "The image contains unfree software: firmware that many computers need. Whoever passes the \
                        image on redistributes it. The firmware may be passed on as it is.";
        assert_eq!(said(&["blender", "unknown"], false), firmware);
        assert_eq!(said(&["steam"], true), firmware);
    }

    #[test]
    fn a_missing_catalog_is_no_all_clear() {
        let apps = ["steam".to_owned()];
        assert!(text(None, &apps, false).contains("couldn't check"));
        assert!(!text(None, &apps, true).contains("couldn't check"));
    }
}
