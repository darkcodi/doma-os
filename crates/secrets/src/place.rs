//! Where secrets are in the repository, and how they are called on screen.
//!
//! ```text
//! secrets/keys.toml                      who can read the secrets
//! secrets/wifi-home.age                  a password
//! secrets/home/.aws/credentials.age      the file ~/.aws/credentials
//! secrets/links/.config/work.age         where the symbolic link ~/.config/work points
//! hosts/thinkpad/secrets/…               the same, for one computer only
//! ```

use crate::keys::check_computer;
use crate::{Error, Result};

const SUFFIX: &str = ".age";

/// The computers that get a secret.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum For {
    All,
    /// Only the one with this name. For several of them, encrypt the secret once for each.
    Computer(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    /// By its name, such as `wifi-home`.
    Password(String),
    /// By its path below the home folder, without `~/`.
    File(String),
    /// A symbolic link, likewise.
    Link(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Place {
    pub computer: Option<String>,
    pub kind: Kind,
}

impl Place {
    pub fn new(to: &For, kind: Kind) -> Result<Place> {
        let computer = match to {
            For::All => None,
            For::Computer(name) => {
                check_computer(name)?;
                Some(name.clone())
            }
        };
        Ok(Place { computer, kind })
    }

    /// The folder that stays when its last secret is removed.
    pub fn folder(&self) -> String {
        match &self.computer {
            Some(computer) => format!("hosts/{computer}/secrets"),
            None => "secrets".into(),
        }
    }

    /// Relative to the root of the repository.
    pub fn path(&self) -> String {
        let folder = self.folder();
        match &self.kind {
            Kind::Password(name) => format!("{folder}/{name}{SUFFIX}"),
            Kind::File(path) => format!("{folder}/home/{path}{SUFFIX}"),
            Kind::Link(path) => format!("{folder}/links/{path}{SUFFIX}"),
        }
    }

    /// What is at a path of the repository. `None` if it isn't a secret that Doma could have written there.
    pub fn parse(path: &str) -> Option<Place> {
        let (computer, rest) = split(path)?;
        let name = rest.strip_suffix(SUFFIX)?;
        let kind = if let Some(path) = name.strip_prefix("home/") {
            check_below_home(path).ok()?;
            Kind::File(path.to_owned())
        } else if let Some(path) = name.strip_prefix("links/") {
            check_below_home(path).ok()?;
            Kind::Link(path.to_owned())
        } else {
            check_name(name).ok()?;
            Kind::Password(name.to_owned())
        };
        Some(Place { computer, kind })
    }

    /// `~/.aws/credentials`, or `wifi-home`.
    pub fn name(&self) -> String {
        match &self.kind {
            Kind::Password(name) => name.clone(),
            Kind::File(path) | Kind::Link(path) => format!("~/{path}"),
        }
    }

    /// The same for the screen, and which computer it is for if there is only one.
    pub fn title(&self) -> String {
        let name = printable(&self.name());
        match &self.computer {
            Some(computer) => format!("{name} on {computer}"),
            None => name,
        }
    }
}

/// A file name can contain what moves the cursor of a terminal or turns the direction of the text around. In a list of
/// changes that somebody relies on, it could then look like another file.
pub(crate) fn printable(text: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    text.chars().fold(String::new(), |mut out, c| {
        if hidden(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
        out
    })
}

/// The computer a path in a secrets folder belongs to, and the rest of the path.
fn split(path: &str) -> Option<(Option<String>, &str)> {
    if let Some(rest) = path.strip_prefix("secrets/") {
        return Some((None, rest));
    }
    let (computer, rest) = path.strip_prefix("hosts/")?.split_once('/')?;
    let rest = rest.strip_prefix("secrets/")?;
    check_computer(computer).ok()?;
    Some((Some(computer.to_owned()), rest))
}

/// Whether a path of the repository is in a folder for secrets. Nothing in there is ever shared, not even by name.
pub fn is_secret(path: &str) -> bool {
    let mut parts = path
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".");
    match parts.next() {
        Some("secrets") => true,
        Some("hosts") => parts.nth(1) == Some("secrets"),
        _ => false,
    }
}

/// How a secret is called on screen: `~/.aws/credentials`, `wifi-home` or `wifi-home on thinkpad`. Any other path stays
/// as it is. Invisible characters are spelled out.
pub fn describe(path: &str) -> String {
    Place::parse(path).map_or_else(|| printable(path), |place| place.title())
}

/// Takes `~/.aws/credentials` and gives `.aws/credentials`.
pub(crate) fn below_home(path: &str) -> Result<&str> {
    let below = path.strip_prefix("~/").ok_or_else(|| {
        Error::Other(format!(
            "{} isn't in your home folder. Its path has to start with ~/.",
            path.escape_debug()
        ))
    })?;
    check_below_home(below)?;
    Ok(below)
}

fn check_below_home(path: &str) -> Result<()> {
    let fine = |part: &str| {
        !part.is_empty() && part != "." && part != ".." && !part.contains(['\0', '\n'])
    };
    if path.split('/').all(fine) {
        return Ok(());
    }
    Err(Error::Other(format!(
        "~/{} isn't the path of a file. It can't have empty parts, \".\" or \"..\".",
        path.escape_debug()
    )))
}

/// The name of a password ends up in a shell script that agenix writes and in the name of a file in the Nix store, so it
/// is limited to what is harmless in both.
pub(crate) fn check_name(name: &str) -> Result<()> {
    let fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    if name.len() <= 100
        && name.chars().all(fine)
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
    {
        return Ok(());
    }
    Err(Error::Other(format!(
        "\"{}\" can't be the name of a password. Use letters, digits and hyphens, 100 at most.",
        name.escape_debug()
    )))
}

/// Makes a name out of anything, such as the name of a Wi-Fi network. Numbers it if `taken` knows it already.
pub(crate) fn name_from(text: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut name = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            name.push(c.to_ascii_lowercase());
        } else if !name.is_empty() && !name.ends_with('-') {
            name.push('-');
        }
        if name.len() >= 60 {
            break;
        }
    }
    let name = match name.trim_end_matches('-') {
        "" => "password",
        name => name,
    };
    if !taken(name) {
        return name.to_owned();
    }
    (2u64..)
        .map(|n| format!("{name}-{n}"))
        .find(|name| !taken(name))
        .unwrap_or_else(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_and_its_path() {
        let thinkpad = For::Computer("thinkpad".into());
        for (to, kind, path, title) in [
            (
                &For::All,
                Kind::Password("wifi-home".into()),
                "secrets/wifi-home.age",
                "wifi-home",
            ),
            (
                &thinkpad,
                Kind::Password("wifi-home".into()),
                "hosts/thinkpad/secrets/wifi-home.age",
                "wifi-home on thinkpad",
            ),
            (
                &For::All,
                Kind::File(".aws/credentials".into()),
                "secrets/home/.aws/credentials.age",
                "~/.aws/credentials",
            ),
            (
                &thinkpad,
                Kind::Link("a b/c.age".into()),
                "hosts/thinkpad/secrets/links/a b/c.age.age",
                "~/a b/c.age on thinkpad",
            ),
            (
                &For::All,
                Kind::Password("home".into()),
                "secrets/home.age",
                "home",
            ),
        ] {
            let place = Place::new(to, kind).unwrap();
            assert_eq!(place.path(), path);
            assert_eq!(place.title(), title);
            assert_eq!(describe(path), title);
            assert_eq!(Place::parse(path), Some(place));
        }
    }

    #[test]
    fn names_cant_hide_what_they_are() {
        assert_eq!(
            describe("secrets/home/a\u{1b}[2K\u{202e}b.age"),
            "~/a\\u{1b}[2K\\u{202e}b"
        );
        assert_eq!(describe("secrets/x\ny"), "secrets/x\\u{a}y");
        assert_eq!(describe("secrets/home/Käthe 📷.age"), "~/Käthe 📷");
    }

    #[test]
    fn paths_that_arent_secrets() {
        for path in [
            "doma.toml",
            "secrets/keys.toml",
            "secrets/home/../../x.age",
            "secrets/home/.age.",
            "secrets/$(reboot).age",
            "secrets/.age",
            "secrets/a/b.age",
            "hosts/../secrets/a.age",
            "hosts/a b/secrets/a.age",
            "home/secrets/a.age",
        ] {
            assert_eq!(Place::parse(path), None, "{path}");
        }
    }

    #[test]
    fn everything_in_a_secrets_folder_stays_behind() {
        for path in [
            "secrets",
            "secrets/keys.toml",
            "secrets/anything",
            "./secrets/a",
            "secrets//a",
            "hosts/nas/secrets/a.age",
            "hosts/not a name/secrets/x",
        ] {
            assert!(is_secret(path), "{path}");
        }
        for path in [
            "doma.toml",
            "home/secrets/a",
            "hosts/secrets/doma.toml",
            "secretsx",
        ] {
            assert!(!is_secret(path), "{path}");
        }
    }

    #[test]
    fn paths_in_the_home_folder() {
        assert_eq!(below_home("~/a/b").unwrap(), "a/b");
        for bad in [
            "/etc/passwd",
            "a",
            "~",
            "~/",
            "~/..",
            "~/a/../b",
            "~//a",
            "~/a/",
            "~/a\nb",
        ] {
            assert!(below_home(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn names_for_passwords() {
        let none = |_: &str| false;
        assert_eq!(name_from("Café Net (5 GHz)", none), "caf-net-5-ghz");
        assert_eq!(name_from("家", none), "password");
        assert_eq!(name_from("../../x", none), "x");
        let taken = |name: &str| name == "home" || name == "home-2";
        assert_eq!(name_from("Home", taken), "home-3");
        assert!(check_name(&name_from(&"long ".repeat(100), none)).is_ok());
        for bad in ["", "a/b", "$(x)", "a b", ".a", "-a", "a\"b", "a\n"] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }
}
