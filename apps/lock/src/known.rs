//! What Doma keeps in `/persistent/doma/greeter` for the time before anybody has signed in.
//!
//! The profile service writes it whenever something in there changes: `greeter.json`, and a copy of the wallpaper that it has
//! decoded and scaled itself. The lock screen uses the same copy, so it looks the same and needs nobody to answer first.
//!
//! The folder belongs to the owner and the greeter runs as another user. So everything in it is checked again here, and
//! nothing in it can stop the greeter: it then shows less.

use crate::person::{Account, Person, System};
use crate::wallpaper::Wallpaper;
use doma_profile::Fit;
use rustix::fs::{FileType, Mode, OFlags};
use serde::Deserialize;
use std::io::Read;
use std::path::{Path, PathBuf};

const LARGEST: u64 = 1024 * 1024;

/// `greeter.json`
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Known {
    pub users: Vec<User>,
    /// The name of a file in the same folder.
    pub wallpaper: Option<String>,
    pub fit: Fit,
    /// As the setting `system.keyboard`, such as `us,de`.
    pub keyboard: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct User {
    pub name: String,
    #[serde(default)]
    pub full_name: Option<String>,
}

/// Where it is. On a virtual screen, `DOMA_PERSISTENT` names another place than `/persistent`.
pub fn folder() -> PathBuf {
    let elsewhere = std::env::var_os("DOMA_SCREEN").and(std::env::var_os("DOMA_PERSISTENT"));
    elsewhere
        .map_or_else(|| "/persistent".into(), PathBuf::from)
        .join("doma/greeter")
}

impl Known {
    pub fn read(folder: &Path) -> Known {
        read_file(&folder.join("greeter.json"))
            .and_then(|text| {
                serde_json::from_slice(&text)
                    .inspect_err(|e| tracing::warn!("greeter.json isn't what Doma wrote: {e}"))
                    .ok()
            })
            .unwrap_or_default()
    }

    /// What to draw behind everything.
    pub fn picture(&self, folder: &Path) -> Wallpaper {
        Wallpaper {
            file: self.wallpaper(folder),
            fit: self.fit,
        }
    }

    /// The full name that Doma has for an account.
    pub fn name_of(&self, account: &str) -> Option<&str> {
        let user = self.users.iter().find(|user| user.name == account)?;
        user.full_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }

    /// The picture, if the name stays in the folder and is that of a file.
    fn wallpaper(&self, folder: &Path) -> Option<PathBuf> {
        let name = self.wallpaper.as_deref()?;
        if name.is_empty() || name.contains('/') || name == ".." {
            return None;
        }
        let path = folder.join(name);
        let is_file = std::fs::symlink_metadata(&path).is_ok_and(|about| about.is_file());
        is_file.then_some(path)
    }

    /// Everyone in the file, whether they have an account or not.
    pub fn everybody(&self) -> Vec<Person> {
        let people = self.users.iter();
        people
            .map(|user| Person::new(&user.name, user.full_name.as_deref()))
            .collect()
    }

    /// Everyone who can sign in here, the ones Doma knows about first. `accounts` is the text of `/etc/passwd`.
    ///
    /// Names that no longer have an account are left out. Otherwise a file from before a change could keep everybody out.
    pub fn people(&self, system: &System, accounts: &str) -> Vec<Person> {
        let mut accounts: Vec<Account> = accounts
            .lines()
            .filter_map(Account::read)
            .filter(Account::is_for_people)
            .collect();
        let known = self.users.iter().map(|user| user.name.as_str());
        let order: Vec<&str> = known.chain(system.owner.as_deref()).collect();
        // A stable sort, so that all others stay in the order of the file.
        accounts.sort_by_key(|account| {
            order
                .iter()
                .position(|name| *name == account.account)
                .unwrap_or(usize::MAX)
        });
        accounts
            .iter()
            .map(|account| match self.name_of(&account.account) {
                Some(name) => Person::new(&account.account, Some(name)),
                None => account.person(),
            })
            .collect()
    }
}

/// A whole file, unless it is something else that would never end, such as a pipe.
fn read_file(path: &Path) -> Option<Vec<u8>> {
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let file = rustix::fs::open(path, flags, Mode::empty()).ok()?;
    let about = rustix::fs::fstat(&file).ok()?;
    if FileType::from_raw_mode(about.st_mode) != FileType::RegularFile {
        return None;
    }
    let mut text = Vec::new();
    std::fs::File::from(file)
        .take(LARGEST)
        .read_to_end(&mut text)
        .ok()?;
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCOUNTS: &str = "\
root:x:0:0:System administrator:/root:/bin/sh
greeter:x:995:992::/var/empty:/bin/sh
zoe:x:1002:100::/home/zoe:/bin/sh
ana:x:1000:100:Ana Lindqvist:/home/ana:/bin/sh
";

    fn names(people: &[Person]) -> Vec<&str> {
        people.iter().map(|person| person.name.as_str()).collect()
    }

    #[test]
    fn the_page_is_read_as_the_profile_service_writes_it() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(
            folder.path().join("greeter.json"),
            r#"{"version":1,"users":[{"name":"ana","full-name":"Ana"}],"wallpaper":"wallpaper.png",
                "fit":"fill","keyboard":"us,de","language":"en_US.UTF-8"}"#,
        )
        .unwrap();
        std::fs::write(folder.path().join("wallpaper.png"), "").unwrap();
        let known = Known::read(folder.path());
        assert_eq!(known.keyboard.as_deref(), Some("us,de"));
        assert_eq!(
            known.wallpaper(folder.path()),
            Some(folder.path().join("wallpaper.png"))
        );
        let people = known.people(&System::default(), ACCOUNTS);
        assert_eq!(names(&people), ["Ana", "zoe"]);
        assert_eq!(people[0].account, "ana");
    }

    #[test]
    fn a_missing_or_broken_file_keeps_nobody_out() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("greeter.json");
        assert_eq!(Known::read(folder.path()), Known::default());
        for broken in ["", "{", r#"{"users":"ana"}"#, "[]"] {
            std::fs::write(&path, broken).unwrap();
            assert_eq!(Known::read(folder.path()), Known::default(), "{broken}");
        }
        let system = System {
            owner: Some("ana".into()),
            ..System::default()
        };
        let people = Known::default().people(&system, ACCOUNTS);
        assert_eq!(names(&people), ["Ana Lindqvist", "zoe"]);
    }

    #[test]
    fn a_name_without_an_account_isnt_offered() {
        let known = Known {
            users: vec![User {
                name: "somebody-else".into(),
                full_name: Some("Somebody Else".into()),
            }],
            ..Known::default()
        };
        let people = known.people(&System::default(), ACCOUNTS);
        assert_eq!(names(&people), ["zoe", "Ana Lindqvist"]);
        assert!(known.people(&System::default(), "").is_empty());
    }

    #[test]
    fn a_wallpaper_stays_in_its_folder() {
        let folder = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/etc/passwd", folder.path().join("link.png")).unwrap();
        for name in ["../x.png", "/etc/passwd", "..", "", "gone.png", "link.png"] {
            let known = Known {
                wallpaper: Some(name.into()),
                ..Known::default()
            };
            assert_eq!(known.wallpaper(folder.path()), None, "{name}");
        }
    }

    #[test]
    fn a_pipe_in_place_of_the_file_holds_up_nobody() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("greeter.json");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &path,
            FileType::Fifo,
            Mode::RUSR | Mode::WUSR,
            0,
        )
        .unwrap();
        assert_eq!(Known::read(folder.path()), Known::default());
    }
}
