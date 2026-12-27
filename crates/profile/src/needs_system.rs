//! Which apps are a part of the system, and what follows from that (docs/ARCHITECTURE.md).
//!
//! An app is only a link in the set of apps, and there as soon as the set is. Some apps bring files that count nowhere but in the
//! system's own folder, such as rules for polkit. They go into the system, and wait for a build.

use crate::{Activation, Setup, setting_for};
use std::collections::BTreeSet;
use std::sync::LazyLock;

/// The apps that need a part of the system, by their names in nixpkgs.
///
/// Every system has the list that it was made with, in `doma/needs-system.txt`, and the lists of two Doma builds can differ. So
/// whoever asks about a system that isn't of this build reads that one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NeedsSystem(BTreeSet<String>);

impl NeedsSystem {
    /// The list of this build. Nix reads the same file.
    pub fn own() -> &'static NeedsSystem {
        static OWN: LazyLock<NeedsSystem> =
            LazyLock::new(|| NeedsSystem::parse(include_str!("needs-system.txt")));
        &OWN
    }

    /// Reads a list as Nix does: one name on each line, and `#` begins a line that is for people.
    pub fn parse(text: &str) -> NeedsSystem {
        let names = text
            .split('\n')
            .filter(|line| !line.is_empty() && !line.starts_with('#'));
        NeedsSystem(names.map(str::to_owned).collect())
    }

    pub fn has(&self, app: &str) -> bool {
        self.0.contains(app)
    }
}

/// Whether this build puts an app into the system. All others go into the set of apps.
pub fn needs_system(app: &str) -> bool {
    NeedsSystem::own().has(app)
}

/// When a setting takes effect, by its dotted key with the item where there is one. `None` if there is no such setting.
///
/// The schema has one answer for each setting. But `software.apps.steam` needs a build, and `software.apps.blender` doesn't.
pub fn activation_of(key: &str) -> Option<Activation> {
    match key.strip_prefix("software.apps.") {
        Some(app) if needs_system(app) => Some(Activation::Rebuild),
        _ => setting_for(key).map(|setting| setting.activation),
    }
}

impl Setup {
    /// The apps that are links in the set of apps, sorted and each of them once.
    pub fn layer_apps(&self, needs: &NeedsSystem) -> Vec<String> {
        self.apps_that(|app| !needs.has(app))
    }

    /// The apps that are a part of the system, sorted and each of them once.
    pub fn system_apps(&self, needs: &NeedsSystem) -> Vec<String> {
        self.apps_that(|app| needs.has(app))
    }

    fn apps_that(&self, fits: impl Fn(&str) -> bool) -> Vec<String> {
        let apps = self.software.apps.iter().filter(|app| fits(app));
        let apps: BTreeSet<&String> = apps.collect();
        apps.into_iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(apps: &[&str]) -> Setup {
        let json = serde_json::json!({
            "schema": 1, "name": "Amber", "build": "1.0", "software": { "apps": apps },
        });
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_list_is_read_as_nix_reads_it() {
        let list = NeedsSystem::parse("# For people.\n#\n\nkdePackages.k3b\nsteam\n");
        assert!(list.has("steam") && list.has("kdePackages.k3b"));
        for other in ["", "#", "# For people.", "k3b", "Steam", "steam-run"] {
            assert!(!list.has(other), "{other:?}");
        }
        assert_eq!(NeedsSystem::parse(""), NeedsSystem::default());
    }

    /// What isn't a name would be one for Rust or for Nix, but not for both.
    #[test]
    fn the_list_of_this_build_has_only_names_in_order() {
        let text = include_str!("needs-system.txt");
        let names = text.lines().filter(|line| !line.starts_with('#'));
        let names: Vec<&str> = names.collect();
        assert!(names.is_sorted_by(|a, b| a < b), "sorted, and each once");
        for name in &names {
            let fine = |c: char| c.is_ascii_alphanumeric() || "._+-".contains(c);
            assert!(!name.is_empty() && name.chars().all(fine), "{name:?}");
            assert!(needs_system(name), "{name}");
        }
        assert_eq!(NeedsSystem::own().0.len(), names.len());
        assert!(needs_system("steam"));
        for app in ["blender", "firefox", "kdePackages.kate", "explorer"] {
            assert!(!needs_system(app), "{app}");
        }
    }

    #[test]
    fn an_app_takes_effect_as_it_needs() {
        for (key, activation) in [
            ("software.apps", Some(Activation::Live)),
            ("software.apps.blender", Some(Activation::Live)),
            ("software.apps.kdePackages.kate", Some(Activation::Live)),
            ("software.apps.steam", Some(Activation::Rebuild)),
            ("software.apps.kdePackages.k3b", Some(Activation::Rebuild)),
            ("services.printing", Some(Activation::Rebuild)),
            ("system.kernel", Some(Activation::Reboot)),
            // Another setting that has the name of such an app in it.
            ("start-menu.steam", Some(Activation::Live)),
            ("software.appsteam", None),
            ("computers.desktop", None),
        ] {
            assert_eq!(activation_of(key), activation, "{key}");
        }
    }

    #[test]
    fn a_setup_falls_into_two_lists() {
        let setup = setup(&["steam", "krita", "blender", "krita", "bleachbit", "steam"]);
        let own = NeedsSystem::own();
        assert_eq!(setup.layer_apps(own), ["blender", "krita"]);
        assert_eq!(setup.system_apps(own), ["bleachbit", "steam"]);
        // The list of another system counts for that system.
        let other = NeedsSystem::parse("krita\n");
        assert_eq!(setup.layer_apps(&other), ["bleachbit", "blender", "steam"]);
        assert_eq!(setup.system_apps(&other), ["krita"]);
    }
}
