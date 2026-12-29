//! What a file is, and which app opens it.

use doma_bus::handler;
use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const FOLDER: &str = "inode/directory";
const TEXT: &str = "text/plain";
const UNKNOWN: &str = "application/octet-stream";

/// An app, as its desktop file describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct About {
    pub name: String,
    /// It runs in a terminal, or is one: a file or address that it opens could be a command.
    pub is_terminal: bool,
}

/// The apps of the owner. Tests have some of their own.
pub trait Apps: Send + Sync + 'static {
    /// The ID of the app for a kind, such as `x-scheme-handler/https`.
    fn find(&self, kind: &str) -> Option<String>;
    fn about(&self, id: &str) -> Option<About>;
    /// The kind of a file, by its name.
    fn kind(&self, name: &str) -> Option<String>;
}

/// Those that are installed.
#[derive(Debug, Clone, Default)]
pub struct Installed;

/// Where apps and lists of kinds are, the most important first.
pub fn data() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let own = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let own = own.or_else(|| home.map(|home| home.join(".local/share")));
    let shared = std::env::var_os("XDG_DATA_DIRS").filter(|list| !list.is_empty());
    let shared = shared.unwrap_or_else(|| "/run/current-system/sw/share".into());
    own.into_iter()
        .chain(std::env::split_paths(&shared))
        .collect()
}

impl Apps for Installed {
    fn find(&self, kind: &str) -> Option<String> {
        let found = handler::find(kind);
        // Doma's own for texts and pictures, unless somebody has chosen another one. `find` can't say whether anybody has.
        let usual = handler::usual(kind).filter(|usual| self.about(usual).is_some());
        found.or_else(|| usual.map(str::to_owned))
    }

    fn about(&self, id: &str) -> Option<About> {
        let file = data().into_iter().find_map(|folder| {
            fs::read_to_string(folder.join(format!("applications/{id}.desktop"))).ok()
        })?;
        let mut about = about(&file)?;
        about.is_terminal |= id == handler::terminal();
        Some(about)
    }

    fn kind(&self, name: &str) -> Option<String> {
        let lists = data().into_iter();
        let mut lists = lists.filter_map(|data| fs::read_to_string(data.join("mime/globs2")).ok());
        lists.find_map(|list| by_name(&list, name))
    }
}

fn about(file: &str) -> Option<About> {
    let mut lines = file
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Desktop Entry]");
    lines.next()?;
    let mut about = About::default();
    for line in lines.take_while(|line| !line.starts_with('[')) {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match (key.trim(), value.trim()) {
            ("Name", name) => about.name = name.into(),
            ("Terminal", "true") => about.is_terminal = true,
            ("Categories", all) => {
                about.is_terminal |= all.split(';').any(|one| one == "TerminalEmulator");
            }
            _ => {}
        }
    }
    (!about.name.is_empty()).then_some(about)
}

/// The list has lines such as `50:image/png:*.png`. The heaviest one counts, and then the longest.
fn by_name(list: &str, name: &str) -> Option<String> {
    let name = name.to_lowercase();
    let fits = list.lines().filter_map(|line| {
        let mut parts = line.split(':');
        let (weight, kind, glob) = (parts.next()?, parts.next()?, parts.next()?);
        let glob = glob.to_lowercase();
        let fits = match glob.strip_prefix('*') {
            Some(end) if !end.contains(['*', '?', '[']) => name.ends_with(end),
            _ => glob == name,
        };
        fits.then(|| (weight.parse::<u32>().unwrap_or(0), glob.len(), kind))
    });
    fits.max_by_key(|(weight, length, _)| (*weight, *length))
        .map(|(_, _, kind)| kind.to_owned())
}

/// The kinds to try for a file that is open for reading, the best one first.
pub fn of(apps: &dyn Apps, path: &Path, file: &mut fs::File) -> Vec<String> {
    if file.metadata().is_ok_and(|about| about.is_dir()) {
        return vec![FOLDER.into()];
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut kinds: Vec<String> = apps.kind(&name).into_iter().collect();
    let mut head = Vec::new();
    let is_text = file.take(4096).read_to_end(&mut head).is_ok() && is_text(&head);
    // Many texts have a kind of their own, such as a script or a settings file.
    if is_text {
        kinds.push(TEXT.into());
    }
    if kinds.is_empty() {
        kinds.push(UNKNOWN.into());
    }
    kinds
}

fn is_text(head: &[u8]) -> bool {
    let valid = match std::str::from_utf8(head) {
        Ok(_) => true,
        // The last letter can be cut off.
        Err(e) => e.error_len().is_none() && e.valid_up_to() > 0,
    };
    valid && !head.contains(&0)
}

/// Files that are programs, or name one. Whoever opens them may start it.
pub fn is_program(kinds: &[String], path: &Path) -> bool {
    const PROGRAMS: [&str; 12] = [
        "application/x-desktop",
        "application/x-shellscript",
        "application/x-executable",
        "application/x-pie-executable",
        "application/x-sharedlib",
        "application/x-ms-dos-executable",
        "application/vnd.microsoft.portable-executable",
        "application/x-msi",
        "application/x-ms-shortcut",
        "application/vnd.appimage",
        "application/x-java-archive",
        "application/vnd.flatpak.ref",
    ];
    const ENDINGS: [&str; 14] = [
        "desktop", "sh", "bash", "zsh", "fish", "py", "pl", "rb", "exe", "msi", "lnk", "appimage",
        "jar", "run",
    ];
    let known: BTreeSet<&str> = PROGRAMS.into();
    let ending = path
        .extension()
        .map(|end| end.to_string_lossy().to_lowercase());
    let runs = path.metadata().is_ok_and(|about| {
        about.is_file()
            && std::os::unix::fs::PermissionsExt::mode(&about.permissions()) & 0o111 != 0
    });
    kinds.iter().any(|kind| known.contains(kind.as_str()))
        || ending.is_some_and(|ending| ENDINGS.contains(&ending.as_str()))
        || runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_says_what_a_file_is() {
        let list = "# comment\n50:image/png:*.png\n50:application/gzip:*.gz\n50:application/x-compressed-tar:*.tar.gz\n60:text/x-make:Makefile\n";
        let kind = |name: &str| by_name(list, name);
        assert_eq!(kind("Sea.PNG").as_deref(), Some("image/png"));
        assert_eq!(
            kind("a.tar.gz").as_deref(),
            Some("application/x-compressed-tar")
        );
        assert_eq!(kind("makefile").as_deref(), Some("text/x-make"));
        assert_eq!(kind("png"), None);
    }

    #[test]
    fn a_desktop_file_says_whether_it_is_for_a_terminal() {
        let read = |more: &str| {
            about(&format!(
                "[Desktop Entry]\nName=Vim\n{more}\n[Desktop Action x]\nName=No\n"
            ))
        };
        assert_eq!(
            read("").unwrap(),
            About {
                name: "Vim".into(),
                is_terminal: false
            }
        );
        assert!(read("Terminal=true").unwrap().is_terminal);
        assert!(
            read("Categories=System;TerminalEmulator;")
                .unwrap()
                .is_terminal
        );
        assert_eq!(about("nothing"), None);
    }

    #[test]
    fn text_is_known_by_what_is_in_it() {
        assert!(is_text("Grüße".as_bytes()) && is_text(&"Grüße".as_bytes()[..3]));
        assert!(!is_text(b"\x7fELF\0") && !is_text(&[0xff, 0xfe]));
    }
}
