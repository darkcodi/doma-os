//! `services.toml`: what the services of a Doma computer are called, and which of them the system needs.

use serde::Deserialize;
use std::sync::LazyLock;

/// A service in plain words.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Known {
    /// systemd's name, without `.service`.
    pub unit: String,
    pub name: String,
    pub about: String,
    pub icon: Option<String>,
    #[serde(default)]
    pub needs: Needs,
    /// What happens without it, after "Without NetworkManager, ".
    pub without: Option<String>,
    /// The session ends with it.
    #[serde(default)]
    pub ends: bool,
    /// The switch of the profile that brings it.
    pub switch: Option<String>,
    #[serde(default)]
    pub starts: Usually,
    /// It belongs to whoever is signed in.
    #[serde(default)]
    pub session: bool,
    /// Not of systemd: a part of Doma's session.
    #[serde(default)]
    pub made_by_session: bool,
}

/// Who needs a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Needs {
    /// Somebody may want it or not.
    #[default]
    Nobody,
    System,
    /// Without it, the computer can't start or be repaired.
    Base,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Usually {
    #[default]
    ByItself,
    WhenNeeded,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    service: Vec<Known>,
    rest: Rest,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rest {
    base: Vec<String>,
    system: Vec<String>,
}

static FILE: LazyLock<File> = LazyLock::new(|| {
    toml::from_str(include_str!("../services.toml")).expect("a test reads services.toml")
});

/// All that have a name in plain words.
pub fn all() -> &'static [Known] {
    &FILE.service
}

/// One by its name in systemd, without `.service`. `getty@tty1` is made from `getty@`, and counts as that.
pub fn find(unit: &str, session: bool) -> Option<&'static Known> {
    let named = |session: bool| {
        all()
            .iter()
            .find(move |known| known.unit == unit && known.session == session)
    };
    // What the session has as well, such as its own message bus, is called the same.
    named(session).or_else(|| session.then(|| named(false)).flatten())
}

/// Who needs a service, also if it has no name in plain words. `None` if it came neither with NixOS nor with Doma, so the owner has
/// added it.
pub fn needs(unit: &str, session: bool) -> Option<Needs> {
    let is_one = |names: &[String]| names.iter().any(|name| fits(unit, name));
    if let Some(known) = find(unit, session) {
        return Some(known.needs);
    }
    if is_one(&FILE.rest.base) {
        return Some(Needs::Base);
    }
    is_one(&FILE.rest.system).then_some(Needs::System)
}

fn fits(unit: &str, name: &str) -> bool {
    match name.strip_suffix('*') {
        Some(begin) => unit.starts_with(begin),
        None => unit == name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn everybody_has_a_name_and_a_sentence() {
        let mut seen = BTreeSet::new();
        for known in all() {
            assert!(crate::is_name(&known.unit), "{known:?}");
            assert!(
                seen.insert((&known.unit, known.session)),
                "{} is there twice",
                known.unit
            );
            assert!(
                !known.about.ends_with('.') && known.about.len() < 60,
                "{known:?}"
            );
            assert!(!known.name.is_empty() && known.name.len() < 28, "{known:?}");
            assert!(
                known
                    .without
                    .as_ref()
                    .is_none_or(|without| !without.ends_with('.')),
                "{known:?}"
            );
            // Only what somebody may want or not has a picture of its own. The others have the lock.
            assert!(
                known.needs == Needs::Nobody || known.icon.is_none(),
                "{known:?}"
            );
        }
        assert!(all().len() >= 60, "{}", all().len());
    }

    #[test]
    fn what_nobody_knows_is_the_owners() {
        assert_eq!(needs("docker", false), Some(Needs::Nobody));
        assert_eq!(needs("greetd", false), Some(Needs::Base));
        assert_eq!(needs("NetworkManager", false), Some(Needs::System));
        assert_eq!(needs("systemd-fsck@dev-sda1", false), Some(Needs::Base));
        assert_eq!(needs("getty@tty1", false), Some(Needs::Base));
        assert_eq!(needs("doma-something-new", false), Some(Needs::Base));
        assert_eq!(needs("logrotate-checkconf", false), Some(Needs::System));
        assert_eq!(needs("paperless-web", false), None);
        // The message bus of the session is another one than that of the system.
        assert_eq!(needs("dbus-broker", true), Some(Needs::Base));
        assert_eq!(needs("pipewire", true), Some(Needs::System));
    }
}
