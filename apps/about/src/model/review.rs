//! How somebody else's desktop differs from this one, line by line. Sensitive settings come first (docs/SECURITY.md,
//! "Sensitive settings").

use doma_bus::types::Opened;
use doma_profile::{Difference, acts_by_itself};
use doma_share::words::{place, plain, size};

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
    /// A file that comes along.
    File {
        name: String,
        detail: String,
        /// It does something without anybody opening it, such as `.bashrc`.
        acts: bool,
    },
    /// What the setup needs and can't bring.
    Missing(String),
    /// An entry of the owner whose file is gone.
    Gone(String),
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

/// What for the lines are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    /// Before a try: also says what a preview can read by mistake.
    Try,
    /// Before **Use on This Machine**.
    Use,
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

pub fn lines(opened: &Opened, purpose: For) -> Vec<Line> {
    let mut lines = Vec::new();
    // Before a try, a file that isn't what its entry says is the owner's first concern.
    if purpose == For::Try && !opened.gone.is_empty() {
        lines.push(Line::Heading("Entries of yours whose file is gone"));
        lines.extend(
            opened
                .gone
                .iter()
                .map(|path| Line::Gone(plain(place(path)))),
        );
    }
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
        lines.push(Line::Heading("How it differs from yours"));
        lines.extend(others.into_iter().map(|d| Line::Difference {
            text: plain(&d.text),
            icon: icon(&d.key),
        }));
    }
    if !opened.files.is_empty() {
        lines.push(Line::Heading(match purpose {
            For::Try => "Files that come along",
            For::Use => "Files for your home folder. None replaces one of yours",
        }));
        // An entry can be a whole folder. This says which of its files matter.
        let (acting, quiet): (Vec<_>, Vec<_>) = opened
            .files
            .iter()
            .map(|file| (file, acts_by_itself(&file.path)))
            .partition(|(_, acts)| acts.is_some());
        lines.extend(acting.into_iter().chain(quiet).map(|(file, acts)| {
            let size = size(file.size);
            Line::File {
                name: plain(place(&file.path)),
                detail: match acts {
                    Some(acts) => format!("{}, {size}", acts.in_words()),
                    None => size,
                },
                acts: acts.is_some(),
            }
        }));
    }
    if !opened.missing.is_empty() {
        lines.push(Line::Heading("What it needs and can’t bring"));
        lines.extend(opened.missing.iter().map(|m| Line::Missing(plain(m))));
    }
    if opened.differences.is_empty() && opened.files.is_empty() {
        lines.push(Line::Same);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_share::fake::{difference, mira};

    /// Acceptance test 19: a package cache, remote sign-in and a shell command come first.
    #[test]
    fn whatever_could_do_harm_comes_first() {
        let mut opened = mira();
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
        for purpose in [For::Try, For::Use] {
            let lines = lines(&opened, purpose);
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
            assert_eq!(lines[4], Line::Heading("How it differs from yours"));
        }
    }

    #[test]
    fn files_that_do_something_by_themselves_stand_out() {
        let mut opened = mira();
        opened.files.push(doma_share::fake::file("~/.bashrc", 300));
        let lines = lines(&opened, For::Try);
        let first = lines.iter().position(|l| matches!(l, Line::File { .. }));
        let bashrc = Line::File {
            name: ".bashrc".into(),
            detail: format!("can run commands, {}", size(300)),
            acts: true,
        };
        assert_eq!(lines[first.unwrap()], bashrc);
    }

    #[test]
    fn a_profile_like_yours_says_so() {
        let mut opened = mira();
        opened.differences.clear();
        opened.files.clear();
        assert_eq!(lines(&opened, For::Try), [Line::Same]);
    }

    #[test]
    fn entries_of_yours_whose_file_is_gone_are_named_before_a_try() {
        let mut opened = mira();
        opened.gone = vec!["~/diary.txt".into()];
        assert_eq!(lines(&opened, For::Try)[1], Line::Gone("diary.txt".into()));
        assert!(!lines(&opened, For::Use).contains(&Line::Gone("diary.txt".into())));
    }
}
