//! Whose desktop it is, and what it would change, in a sentence.

use doma_bus::types::Opened;
use doma_profile::Difference;
use doma_share::words::{and, last, plain};

/// How to call somebody else's desktop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Whose {
    /// The person or group in the address of a repository: `Mira`.
    Person(String),
    /// The name of the profile, if nobody can be named.
    Profile(String),
    /// It says nothing about itself.
    Nobody,
}

/// Names of others are cut, or they could push everything else out of a sentence.
const LONGEST: usize = 40;

pub(super) fn short(name: &str) -> String {
    let name = plain(name.trim());
    if name.chars().count() <= LONGEST {
        return name;
    }
    let start: String = name.chars().take(LONGEST - 1).collect();
    format!("{}…", start.trim_end())
}

/// The owner in `https://codeberg.org/mira/desktop` or `git@codeberg.org:mira/desktop.git`.
fn owner(source: &str) -> Option<&str> {
    let rest = match source.split_once("://") {
        Some(("https" | "ssh", rest)) => rest,
        Some(_) => return None,
        // `git@host:owner/repository`
        None => {
            let (user, rest) = source.split_once('@')?;
            if user.contains('/') || !rest.contains(':') {
                return None;
            }
            rest
        }
    };
    let rest = rest.split(['?', '#']).next()?.trim_end_matches('/');
    // A file on some server says nothing about a person.
    if rest.ends_with(".toml") || rest.ends_with(".doma") {
        return None;
    }
    let mut parts = rest.split(['/', ':']).filter(|part| !part.is_empty());
    let _host = parts.next()?;
    let mut owner = parts.next()?;
    // `ssh://git@example.org:2222/mira/desktop`
    if owner.bytes().all(|b| b.is_ascii_digit()) {
        owner = parts.next()?;
    }
    parts.next()?;
    let owner = owner.trim_start_matches('~');
    (!owner.is_empty()).then_some(owner)
}

/// What is behind the last slash: `desktop`.
fn repository(source: &str) -> Option<&str> {
    let source = source.split(['?', '#']).next()?;
    let name = last(source);
    let name = [".git", ".toml", ".doma"]
        .iter()
        .find_map(|end| name.strip_suffix(end))
        .unwrap_or(name);
    (!name.is_empty() && name != "~").then_some(name)
}

impl Whose {
    pub fn of(opened: &Opened) -> Whose {
        match owner(&opened.source) {
            Some(owner) => {
                let mut letters = owner.chars();
                let first = letters.next().into_iter().flat_map(char::to_uppercase);
                Whose::Person(short(&first.chain(letters).collect::<String>()))
            }
            None if opened.name.trim().is_empty() => Whose::Nobody,
            None => Whose::Profile(short(&opened.name)),
        }
    }

    /// `Mira’s desktop`, or the name of the profile.
    pub fn desktop(&self) -> String {
        match self {
            Whose::Person(name) => format!("{name}’s desktop"),
            Whose::Profile(name) => name.clone(),
            Whose::Nobody => "Someone’s desktop".into(),
        }
    }
    /// `Mira’s profile`
    pub fn profile(&self) -> String {
        match self {
            Whose::Person(name) => format!("{name}’s profile"),
            Whose::Profile(name) => format!("“{name}”"),
            Whose::Nobody => "this profile".into(),
        }
    }
    /// `Mira’s setup`
    pub fn setup(&self) -> String {
        match self {
            Whose::Person(name) => format!("{name}’s setup"),
            Whose::Profile(name) => format!("“{name}”"),
            Whose::Nobody => "this setup".into(),
        }
    }
    /// `Mira`, or `its author`
    pub fn author(&self) -> String {
        match self {
            Whose::Person(name) => name.clone(),
            Whose::Profile(_) | Whose::Nobody => "its author".into(),
        }
    }
}

/// A folder for a copy: `mira-desktop`.
pub fn folder_name(opened: &Opened) -> String {
    let words = match (owner(&opened.source), repository(&opened.source)) {
        (Some(owner), Some(repository)) => format!("{owner} {repository}"),
        _ if !opened.name.trim().is_empty() => opened.name.clone(),
        (_, Some(name)) => name.into(),
        _ => "desktop".into(),
    };
    doma_share::words::file_name(&words)
}

/// "Adds 6 apps and 4 shortcuts, removes Firefox, changes the wallpaper."
pub fn summary(differences: &[Difference]) -> String {
    /// Up to two by name, more as a number.
    fn some(names: &[String], one: &str, many: &str) -> Option<String> {
        match names.len() {
            0 => None,
            1 | 2 => Some(and(names)),
            n => Some(format!("{n} {}", if n == 1 { one } else { many })),
        }
    }
    let mut apps = (Vec::new(), Vec::new());
    let mut shortcuts = (0, 0);
    let mut services = (Vec::new(), Vec::new());
    let (mut wallpaper, mut build, mut others) = (false, false, 0);
    for difference in differences {
        let (key, text) = (difference.key.as_str(), plain(&difference.text));
        if key.starts_with("software.apps.") {
            match text.strip_suffix(" removed") {
                Some(name) => apps.1.push(name.to_string()),
                None => apps.0.push(text.trim_end_matches(" installed").to_string()),
            }
        } else if key.starts_with("shortcut.") {
            if text.ends_with(" removed") {
                shortcuts.1 += 1;
            } else {
                shortcuts.0 += 1;
            }
        } else if key.starts_with("services.") {
            if let Some(name) = text.strip_suffix(" on") {
                services.0.push(name.to_string());
            } else if let Some(name) = text.strip_suffix(" off") {
                services.1.push(name.to_string());
            } else {
                others += 1;
            }
        } else if key == "appearance.wallpaper" {
            wallpaper = true;
        } else if key == "build" {
            build = true;
        } else {
            others += 1;
        }
    }
    let counted = |n: usize| match n {
        0 => None,
        1 => Some("a shortcut".to_string()),
        n => Some(format!("{n} shortcuts")),
    };
    let both = |a: Option<String>, b: Option<String>| {
        let list: Vec<String> = a.into_iter().chain(b).collect();
        (!list.is_empty()).then(|| and(&list))
    };
    let mut parts = Vec::new();
    if let Some(added) = both(some(&apps.0, "app", "apps"), counted(shortcuts.0)) {
        parts.push(format!("adds {added}"));
    }
    if let Some(removed) = both(some(&apps.1, "app", "apps"), counted(shortcuts.1)) {
        parts.push(format!("removes {removed}"));
    }
    if let Some(on) = some(&services.0, "service", "services") {
        parts.push(format!("turns on {on}"));
    }
    if let Some(off) = some(&services.1, "service", "services") {
        parts.push(format!("turns off {off}"));
    }
    if wallpaper {
        parts.push("changes the wallpaper".into());
    }
    if build {
        parts.push("runs another Doma build".into());
    }
    match others {
        0 => {}
        1 => parts.push("changes one more setting".into()),
        n => parts.push(format!("changes {n} more settings")),
    }
    if parts.is_empty() {
        return "It changes nothing on this computer.".into();
    }
    let text = parts.join(", ");
    let mut letters = text.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    format!("{}.", first.chain(letters).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_share::fake::{difference, mira};

    fn from(source: &str) -> Opened {
        Opened {
            source: source.into(),
            ..mira()
        }
    }

    #[test]
    fn a_repository_names_its_owner() {
        for source in [
            "https://codeberg.org/mira/desktop",
            "https://codeberg.org/mira/desktop/src/commit/7be41c",
            "https://codeberg.org/mira/desktop.git#main",
            "git@codeberg.org:mira/desktop.git",
            "ssh://git@example.org:2222/mira/desktop",
        ] {
            assert_eq!(
                Whose::of(&from(source)).desktop(),
                "Mira’s desktop",
                "{source}"
            );
        }
        assert_eq!(
            folder_name(&from("https://codeberg.org/mira/desktop")),
            "mira-desktop"
        );
    }

    #[test]
    fn everything_else_goes_by_the_name_of_the_profile() {
        for source in [
            "/home/ana/Downloads/music.doma",
            "https://example.org/amber/doma.toml",
            "https://example.org/music",
            "~/friend@home",
            "",
        ] {
            assert_eq!(Whose::of(&from(source)).setup(), "“Music room”", "{source}");
            assert_eq!(folder_name(&from(source)), "music-room");
        }
    }

    #[test]
    fn a_name_cant_be_long_or_hide_something() {
        let mut opened = from("");
        opened.name = format!("Mine\u{202e}\n{}", "x".repeat(200));
        let name = Whose::of(&opened).desktop();
        assert!(name.chars().count() <= LONGEST);
        assert!(!name.contains(['\n', '\u{202e}']));
        opened.name = "  ".into();
        assert_eq!(Whose::of(&opened).setup(), "this setup");
    }

    #[test]
    fn a_summary_reads_as_in_the_mock() {
        let mira = mira();
        assert_eq!(
            summary(&mira.differences),
            "Adds 6 apps and 4 shortcuts, removes Firefox, changes the wallpaper."
        );
        assert_eq!(summary(&[]), "It changes nothing on this computer.");
        let few = [
            difference("software.apps.vlc", "VLC installed", false),
            difference("services.printing", "Printing off", false),
            difference("build", "Doma from codeberg.org/x/doma", true),
            difference("network.dns", "DNS servers: 9.9.9.9", true),
        ];
        assert_eq!(
            summary(&few),
            "Adds VLC, turns off Printing, runs another Doma build, changes one more setting."
        );
    }
}
