//! Where Doma itself comes from: what the setting `build` of a profile stands for.
//!
//! | `build` | What it is | What Updates offers |
//! | --- | --- | --- |
//! | `1.0` | An official release | The next official release |
//! | `https://github.com/darkcodi/doma-os#main` | A branch of the official repository | What was added to the branch |
//! | `https://github.com/mira/doma#1.0` | A release of a fork | The next release of the fork |
//! | `https://github.com/mira/doma#next` | A branch of a fork | What was added to the branch |
//! | `https://github.com/mira/doma#` and a commit | Exactly this commit | Nothing |

use crate::is_official_build;

/// Doma's own repository.
pub const OFFICIAL_REPOSITORY: &str = "https://github.com/darkcodi/doma-os";

const GITHUB: &str = "https://github.com/";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// An official release, without a `v` in front of it.
    Release(String),
    /// Something else at an address: in the official repository, or in a fork.
    Repository { address: String, at: At },
    /// A folder with source. The profile service has words of its own for it, which aren't an address.
    Folder(String),
}

/// Which code of a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum At {
    /// The branch that counts if nobody names one, usually `main`.
    Default,
    Branch(String),
    /// A tag that names a version, as it is written there: `1.0` or `v1.0`.
    Release(String),
    Commit(String),
}

impl Origin {
    /// Reads the setting `build`.
    pub fn of(build: &str) -> Origin {
        if is_official_build(build) {
            return Origin::Release(build.into());
        }
        if !build.contains("://") {
            return Origin::Folder(build.into());
        }
        let (address, name) = match build.split_once('#') {
            Some((address, name)) => (address, name),
            None => (build, ""),
        };
        let at = if name.is_empty() {
            At::Default
        } else if name.len() == 40 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            At::Commit(name.into())
        } else if is_official_build(name.strip_prefix('v').unwrap_or(name)) {
            At::Release(name.into())
        } else {
            At::Branch(name.into())
        };
        Origin::Repository {
            address: tidy(address),
            at,
        }
    }

    /// What goes into the profile for it.
    pub fn build(&self) -> String {
        match self {
            Origin::Release(build) | Origin::Folder(build) => build.clone(),
            Origin::Repository { address, at } => match at {
                At::Default => address.clone(),
                At::Branch(name) | At::Release(name) | At::Commit(name) => {
                    format!("{address}#{name}")
                }
            },
        }
    }

    /// Whether Doma's own repository is where it comes from.
    pub fn is_official(&self) -> bool {
        match self {
            Origin::Release(_) => true,
            Origin::Repository { address, .. } => address.eq_ignore_ascii_case(OFFICIAL_REPOSITORY),
            Origin::Folder(_) => false,
        }
    }

    /// Whether this is an official release from before 0.3.0. Nobody has their finished programs any more
    /// (docs/ARCHITECTURE.md, "Finished programs").
    pub fn has_lost_its_programs(&self) -> bool {
        let Origin::Release(version) = self else {
            return false;
        };
        let number = |part: &str| part.parse::<u32>().unwrap_or(0);
        let mut parts = version.split(['.', '-']).map(number);
        (parts.next(), parts.next()) < (Some(0), Some(3))
    }

    /// The owner and the name of the repository, if it is on GitHub.
    pub fn on_github(&self) -> Option<(&str, &str)> {
        match self {
            Origin::Release(_) => on_github(OFFICIAL_REPOSITORY),
            Origin::Repository { address, .. } => on_github(address),
            Origin::Folder(_) => None,
        }
    }
}

/// `mira/doma` for a repository on GitHub, and the address for any other.
pub fn repository_name(address: &str) -> &str {
    match on_github(address) {
        Some(_) => &address[GITHUB.len()..],
        None => address,
    }
}

/// The address of what somebody typed: `mira/doma`, `github.com/mira/doma` or a whole address. `None` if it is none of
/// them. The part behind `#` isn't part of a repository, so it is left out.
pub fn repository_address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let typed = typed.split_once('#').map_or(typed, |(address, _)| address);
    if typed.is_empty() || typed.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return None;
    }
    if typed.starts_with("https://") || typed.starts_with("ssh://") {
        return Some(tidy(typed));
    }
    if typed.contains(':') {
        // The way Git hosts write it: git@example.org:mira/doma.git
        let (who, path) = typed.split_once(':')?;
        let (_, host) = who.split_once('@')?;
        return (host.contains('.') && !path.is_empty()).then(|| format!("ssh://{who}/{path}"));
    }
    let parts: Vec<&str> = typed.trim_end_matches('/').split('/').collect();
    if parts
        .iter()
        .any(|part| part.is_empty() || part.starts_with('.'))
    {
        return None;
    }
    match parts[..] {
        [owner, name] if !owner.contains('.') => Some(tidy(&format!("{GITHUB}{owner}/{name}"))),
        [host, _, ..] if host.contains('.') => Some(tidy(&format!("https://{typed}"))),
        _ => None,
    }
}

fn on_github(address: &str) -> Option<(&str, &str)> {
    let (owner, name) = address.strip_prefix(GITHUB)?.split_once('/')?;
    let fine = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    (fine(owner) && fine(name)).then_some((owner, name))
}

/// One form for one place.
fn tidy(address: &str) -> String {
    let address = address.trim_end_matches('/');
    match address.starts_with(GITHUB) {
        true => address.strip_suffix(".git").unwrap_or(address).into(),
        false => address.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_says_where_it_comes_from_and_back() {
        let commit = "4f1c9e24f1c9e24f1c9e24f1c9e24f1c9e24f1c9";
        let at = |address: &str, at| Origin::Repository {
            address: address.into(),
            at,
        };
        let fork = "https://github.com/mira/doma";
        for (build, origin, official) in [
            ("1.0", Origin::Release("1.0".into()), true),
            (
                &format!("{OFFICIAL_REPOSITORY}#main"),
                at(OFFICIAL_REPOSITORY, At::Branch("main".into())),
                true,
            ),
            (fork, at(fork, At::Default), false),
            (
                &format!("{fork}#next"),
                at(fork, At::Branch("next".into())),
                false,
            ),
            (
                &format!("{fork}#v1.2"),
                at(fork, At::Release("v1.2".into())),
                false,
            ),
            (
                &format!("{fork}#{commit}"),
                at(fork, At::Commit(commit.into())),
                false,
            ),
            (
                "Folder ~/src/doma",
                Origin::Folder("Folder ~/src/doma".into()),
                false,
            ),
        ] {
            assert_eq!(Origin::of(build), origin, "{build}");
            assert_eq!(origin.build(), build);
            assert_eq!(origin.is_official(), official, "{build}");
        }
        // Somebody else's repository doesn't get official by its name.
        for build in [
            "https://github.com/darkcodi/doma-os.evil.example#main",
            "https://github.com.evil.example/darkcodi/doma-os",
            "https://evil.example/https://github.com/darkcodi/doma-os",
        ] {
            assert!(!Origin::of(build).is_official(), "{build}");
        }
    }

    #[test]
    fn only_official_releases_before_0_3_0_have_lost_their_programs() {
        for (build, lost) in [
            ("0.1.0", true),
            ("0.2.6", true),
            ("0.3.0-rc1", false),
            ("0.3.0", false),
            ("0.10.0", false),
            ("1.0", false),
            ("https://github.com/mira/doma#v0.2.6", false),
        ] {
            assert_eq!(Origin::of(build).has_lost_its_programs(), lost, "{build}");
        }
    }

    #[test]
    fn people_write_a_repository_in_many_ways() {
        let github = Some("https://github.com/mira/doma".to_owned());
        for typed in [
            "mira/doma",
            " mira/doma/ ",
            "github.com/mira/doma",
            "https://github.com/mira/doma.git",
            "https://github.com/mira/doma#next",
        ] {
            assert_eq!(repository_address(typed), github, "{typed}");
        }
        assert_eq!(
            repository_address("codeberg.org/mira/doma").as_deref(),
            Some("https://codeberg.org/mira/doma")
        );
        assert_eq!(
            repository_address("git@example.org:mira/doma.git").as_deref(),
            Some("ssh://git@example.org/mira/doma.git")
        );
        for typed in [
            "",
            "doma",
            "mira/",
            "../doma",
            "mira/do ma",
            "a/b/c",
            "file:///etc",
            "x:y",
        ] {
            assert_eq!(repository_address(typed), None, "{typed}");
        }
        assert_eq!(repository_name("https://github.com/mira/doma"), "mira/doma");
        assert_eq!(
            repository_name("https://codeberg.org/a/b"),
            "https://codeberg.org/a/b"
        );
        assert_eq!(Origin::of("1.0").on_github(), Some(("darkcodi", "doma-os")));
        assert_eq!(
            Origin::of("https://github.com/a/b/c#main").on_github(),
            None
        );
        assert_eq!(Origin::of("https://github.com/a/b?x=y").on_github(), None);
    }
}
