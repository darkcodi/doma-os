//! Who sits here, and at which computer.

use doma_profile::Portrait;
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// An account, as people know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    /// The name of the account, `ana`.
    pub account: String,
    /// `Ana`, or the name of the account if there is no other.
    pub name: String,
    /// What stands beside the name. `None` if they have chosen nothing, or one that this Doma doesn't know.
    pub picture: Option<Portrait>,
}

impl Person {
    pub fn new(account: &str, name: Option<&str>) -> Person {
        let name = name.map(str::trim).filter(|name| !name.is_empty());
        Person {
            account: account.to_owned(),
            name: name.unwrap_or(account).to_owned(),
            picture: None,
        }
    }

    pub fn with_picture(self, picture: Option<Portrait>) -> Person {
        Person { picture, ..self }
    }

    /// Whoever runs this program.
    pub fn me() -> Person {
        let id = rustix::process::getuid().as_raw();
        let accounts = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        let found = accounts
            .lines()
            .filter_map(Account::read)
            .find(|account| account.id == id);
        match found {
            Some(account) => account.person(),
            // An account from somewhere else, such as a directory in a company network.
            None => Person::new(
                &std::env::var("USER").unwrap_or_else(|_| "you".into()),
                None,
            ),
        }
    }
}

/// A line of `/etc/passwd`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub account: String,
    pub id: u32,
    /// The first part of the free text, which holds the full name.
    pub name: String,
    pub shell: String,
}

impl Account {
    pub fn read(line: &str) -> Option<Account> {
        let fields: Vec<&str> = line.split(':').collect();
        let [account, _, id, _, about, _, shell] = fields[..] else {
            return None;
        };
        Some(Account {
            account: account.to_owned(),
            id: id.parse().ok()?,
            name: about.split(',').next().unwrap_or_default().to_owned(),
            shell: shell.to_owned(),
        })
    }

    /// Whether a person signs in with it, and not a service.
    pub fn is_for_people(&self) -> bool {
        (1000..60_000).contains(&self.id)
            && !self.shell.ends_with("/nologin")
            && !self.shell.ends_with("/false")
    }

    pub fn person(&self) -> Person {
        Person::new(&self.account, Some(&self.name))
    }
}

/// `/etc/doma/system.json`, which the system's own build writes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct System {
    pub owner: Option<String>,
    pub computer: Option<String>,
    /// Which Doma this is, as in the profile: `1.0`, or the address or folder of another one.
    pub build: Option<String>,
}

impl System {
    /// What can't be read counts as not said: none of it is worth keeping somebody out.
    pub fn read(path: &Path) -> System {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn here() -> System {
        System::read(Path::new("/etc/doma/system.json"))
    }

    /// The number of the release, such as `1.0`. A build of somebody else has none, and where it comes from is nothing for a
    /// screen that everybody can read. **System Properties** has it.
    pub fn release(&self) -> Option<&str> {
        let build = self.build.as_deref()?;
        doma_profile::is_official_build(build).then_some(build)
    }
}

/// Where Doma keeps its own state for this user.
pub fn state_folder() -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    set("DOMA_STATE")
        .map(PathBuf::from)
        .or_else(|| set("HOME").map(|home| Path::new(&home).join(".local/state/doma")))
}

/// The name of this computer: what the owner chose, or else what the system calls itself.
pub fn computer(state: Option<&Path>, system: &System) -> Option<String> {
    #[derive(Deserialize)]
    struct Local {
        computer: Option<String>,
    }
    let local = state
        .and_then(|folder| std::fs::read_to_string(folder.join("local.toml")).ok())
        .and_then(|text| toml::from_str::<Local>(&text).ok())
        .and_then(|local| local.computer);
    local
        .or_else(|| system.computer.clone())
        .or_else(|| {
            let names = rustix::system::uname();
            names.nodename().to_str().ok().map(str::to_owned)
        })
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty() && name != "localhost" && name != "(none)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_name_wins_over_the_account() {
        let line =
            "ana:x:1000:100:Ana Lindqvist,Room 4,,:/home/ana:/run/current-system/sw/bin/bash";
        let account = Account::read(line).unwrap();
        assert!(account.is_for_people());
        assert_eq!(account.person().name, "Ana Lindqvist");
        assert_eq!(account.person().account, "ana");
    }

    #[test]
    fn without_a_full_name_the_account_has_to_do() {
        for line in [
            "ana:x:1000:100::/home/ana:/bin/sh",
            "ana:x:1000:100: ,:/home/ana:/bin/sh",
        ] {
            assert_eq!(Account::read(line).unwrap().person().name, "ana");
        }
    }

    #[test]
    fn services_arent_people() {
        let line = "greeter:x:995:992::/var/empty:/run/current-system/sw/bin/bash";
        assert!(!Account::read(line).unwrap().is_for_people());
        let line = "nobody:x:65534:65534:Nobody:/:/run/current-system/sw/bin/nologin";
        assert!(!Account::read(line).unwrap().is_for_people());
        assert_eq!(Account::read("half a line"), None);
        assert_eq!(Account::read("ana:x:many:100::/home/ana:/bin/sh"), None);
    }

    #[test]
    fn the_computers_name_comes_from_the_owner_first() {
        let folder = tempfile::tempdir().unwrap();
        let system = System {
            computer: Some("nixos".into()),
            ..System::default()
        };
        let name = || computer(Some(folder.path()), &system);
        assert_eq!(name().as_deref(), Some("nixos"));
        std::fs::write(folder.path().join("local.toml"), "computer = \"desktop\"\n").unwrap();
        assert_eq!(name().as_deref(), Some("desktop"));
        std::fs::write(folder.path().join("local.toml"), "computer = ").unwrap();
        assert_eq!(name().as_deref(), Some("nixos"));
    }

    #[test]
    fn only_a_release_has_a_number_to_show() {
        let release = |build: &str| {
            let build = Some(build.to_owned());
            let system = System {
                build,
                ..System::default()
            };
            system.release().map(str::to_owned)
        };
        assert_eq!(release("1.0").as_deref(), Some("1.0"));
        for other in [
            "https://codeberg.org/mira/doma#branch",
            "git@codeberg.org:mira/doma.git",
            "/home/ana/src/doma",
            "~/src/doma",
            "a folder on this computer",
            "",
        ] {
            assert_eq!(release(other), None, "{other}");
        }
        assert_eq!(System::default().release(), None);
    }

    #[test]
    fn a_broken_file_about_the_system_says_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("system.json");
        assert_eq!(System::read(&path), System::default());
        std::fs::write(&path, "{").unwrap();
        assert_eq!(System::read(&path), System::default());
        std::fs::write(
            &path,
            r#"{"version":1,"owner":"ana","uid":1000,"computer":"desktop","build":"1.0"}"#,
        )
        .unwrap();
        assert_eq!(System::read(&path).build.as_deref(), Some("1.0"));
    }
}
