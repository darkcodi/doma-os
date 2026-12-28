//! What would change on this computer, line by line. Sensitive settings come first (docs/SECURITY.md,
//! "Sensitive settings").

use crate::words::plain;
use doma_bus::types::Opened;
use doma_profile::Difference;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Heading(&'static str),
    /// Something that could do harm, with what it means.
    Sensitive {
        text: String,
        meaning: &'static str,
    },
    Difference {
        text: String,
        icon: Icon,
    },
    /// Nothing differs.
    Same,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Icon {
    /// By its name in nixpkgs.
    App(String),
    Shortcut,
    Service,
    Picture,
    Folder,
    File,
    Doma,
    Other,
}

fn meaning(difference: &Difference, unchecked: bool) -> &'static str {
    let key = difference.key.as_str();
    let is = |start: &str| key == start || key.starts_with(&format!("{start}."));
    if is("files") {
        "It does something by itself, without you opening it."
    } else if is("build") && unchecked {
        "If it isn’t one, its code still runs with full rights."
    } else if is("build") {
        "Not an official release. Its code runs with full rights."
    } else if is("nix.caches") {
        "Programs from there run on this computer without another check."
    } else if is("services") || is("network.open-ports") {
        "Other computers can reach this one over the network."
    } else if is("shortcut") || is("startup") {
        "A command that runs as you."
    } else if is("network.certificates") {
        "Whoever owns it can pretend to be any website."
    } else if is("network") {
        "Whoever runs it can see where you go, or lead you elsewhere."
    } else if is("account") {
        "Changes who can use this computer."
    } else {
        "Look at this one before you go on."
    }
}

fn icon(key: &str) -> Icon {
    if let Some(app) = key.strip_prefix("software.apps.") {
        return Icon::App(app.into());
    }
    match key.split('.').next().unwrap_or_default() {
        "shortcut" => Icon::Shortcut,
        "services" => Icon::Service,
        "appearance" => Icon::Picture,
        "keep" => Icon::Folder,
        "files" => Icon::File,
        "build" | "lock" => Icon::Doma,
        _ => Icon::Other,
    }
}

pub fn lines(opened: &Opened, restores: bool) -> Vec<Line> {
    let mut lines = Vec::new();
    // The service lists them first. Nothing depends on that.
    let (sensitive, others): (Vec<_>, Vec<_>) =
        opened.differences.iter().partition(|d| d.sensitive);
    if !sensitive.is_empty() {
        lines.push(Line::Heading("Look at these first"));
        lines.extend(sensitive.into_iter().map(|d| Line::Sensitive {
            text: plain(&d.text),
            meaning: meaning(d, opened.unchecked.is_some()),
        }));
    }
    if !others.is_empty() {
        lines.push(Line::Heading(match restores {
            true => "What comes back",
            false => "What changes",
        }));
        lines.extend(others.into_iter().map(|d| Line::Difference {
            text: plain(&d.text),
            icon: icon(&d.key),
        }));
    }
    if opened.differences.is_empty() {
        lines.push(Line::Same);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{difference, studio};

    /// Acceptance test 19: a package cache, remote sign-in and a shell command come first.
    #[test]
    fn whatever_could_do_harm_comes_first() {
        let mut opened = studio();
        opened.differences.push(difference(
            "nix.caches.https://cache.example.org",
            "Trusts the package cache: https://cache.example.org, signed by example",
            true,
        ));
        opened.differences.push(difference(
            "services.remote-sign-in",
            "Remote sign-in on",
            true,
        ));
        let lines = lines(&opened, true);
        assert_eq!(lines[0], Line::Heading("Look at these first"));
        let first: Vec<&str> = lines[1..4]
            .iter()
            .map(|line| match line {
                Line::Sensitive { text, .. } => text.as_str(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(first[0], "Super + R runs ~/bin/record --start");
        assert!(first[1].starts_with("Trusts the package cache"));
        assert_eq!(first[2], "Remote sign-in on");
        assert_eq!(lines[4], Line::Heading("What comes back"));
    }

    #[test]
    fn a_profile_like_yours_says_so() {
        let mut opened = studio();
        opened.differences.clear();
        assert_eq!(lines(&opened, false), [Line::Same]);
    }
}
