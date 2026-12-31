//! What a restart does to the home folder: what stays, what comes back by itself, and what somebody would miss.
//!
//! The question before a restart, Control Panel, Explorer and the folder helper's list all get their answer here, so they
//! can't disagree (docs/PROFILES.md, "What is kept without an entry").

use crate::folders::{ALWAYS, is_in, names};
use crate::{FileRule, FolderState, Keep, Setup, file_rule, folder_state};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

const PERSONAL: [&str; 7] = [
    "~/Desktop",
    "~/Documents",
    "~/Downloads",
    "~/Music",
    "~/Pictures",
    "~/Projects",
    "~/Videos",
];

/// Where apps have their settings, data and sign-ins. They are kept without an entry, because the image of 0.1.0 made
/// profiles that don't have one, and nobody would guess that they need it.
pub const APP_DATA: [&str; 5] = [
    "~/.config",
    "~/.local/share",
    "~/.local/state",
    "~/.ssh",
    "~/.gnupg",
];

pub(crate) fn defaults() -> impl Iterator<Item = &'static str> {
    PERSONAL.into_iter().chain(APP_DATA)
}

/// What shells and other programs put right into the home folder, where no folder could keep it. The folder helper brings
/// it over at every start.
const COMES_ALONG: &[&str] = &[
    // What somebody typed.
    "~/.bash_history",
    "~/.zsh_history",
    "~/.python_history",
    "~/.node_repl_history",
    "~/.sqlite_history",
    "~/.psql_history",
    "~/.lesshst",
    "~/.viminfo",
    // Settings that people write by hand, and sign-ins.
    "~/.bashrc",
    "~/.bash_profile",
    "~/.bash_login",
    "~/.bash_logout",
    "~/.bash_aliases",
    "~/.profile",
    "~/.zshrc",
    "~/.zshenv",
    "~/.zprofile",
    "~/.inputrc",
    "~/.gitconfig",
    "~/.git-credentials",
    "~/.netrc",
    "~/.npmrc",
    "~/.curlrc",
    "~/.wgetrc",
    "~/.vimrc",
    "~/.nanorc",
    "~/.tmux.conf",
    "~/.screenrc",
    // Profiles of older versions of Firefox, and the certificates of other browsers.
    "~/.mozilla",
    "~/.pki",
];

const TRASH: &str = "~/.local/share/Trash";

/// What programs make again when it isn't there.
const MADE_AGAIN: &[&str] = &[
    "~/.cache",
    TRASH,
    "~/.npm",
    "~/.nv",
    "~/.Xauthority",
    "~/.ICEauthority",
    "~/.xsession-errors",
    "~/.xsession-errors.old",
    "~/.wget-hsts",
    "~/.esd_auth",
    "~/.pulse-cookie",
];

impl Keep {
    /// Everything that is kept: the entries, and the usual folders without one. Only `temporary` can say that such a
    /// folder may go, and an entry counts before that.
    pub fn all(&self) -> Vec<String> {
        let mut all = self.folders.clone();
        for folder in defaults() {
            if folder_state(&all, folder) == FolderState::Temporary && !self.may_go(folder) {
                all.push(folder.into());
            }
        }
        all
    }

    /// What the folder helper brings over to the next start, although no folder that is kept has it.
    pub fn comes_along(&self) -> Vec<String> {
        let all = self.all();
        let is_loose =
            |path: &&&str| folder_state(&all, path) == FolderState::Temporary && !self.may_go(path);
        let paths = COMES_ALONG.iter().filter(is_loose);
        paths.map(|path| (*path).into()).collect()
    }

    /// What programs make again, and what is only kept because the whole home folder is. It isn't worth taking to another
    /// computer. Nobody makes the files in the trash again.
    pub fn made_again(&self) -> Vec<String> {
        let all = self.all();
        let with_home = |path: &&&str| matches!(folder_state(&all, path), FolderState::Inherited { from } if from == "~/");
        let paths = MADE_AGAIN.iter().filter(|path| **path != TRASH);
        paths.filter(with_home).map(|path| (*path).into()).collect()
    }

    /// Whether the owner said that this may go without a question.
    pub fn may_go(&self, path: &str) -> bool {
        is_at_or_in(path, self.temporary.iter().map(String::as_str))
    }
}

fn is_at_or_in<'a>(path: &str, mut places: impl Iterator<Item = &'a str>) -> bool {
    names(path).is_some_and(|path| places.any(|place| is_in(&path, place)))
}

/// Something that is gone after the next restart, and that somebody may miss.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct AtRisk {
    /// Starts with `~/`.
    pub path: String,
    pub is_folder: bool,
}

/// What a profile says about a restart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Restart {
    /// Folders to keep, also those without an entry.
    folders: Vec<String>,
    files: BTreeMap<String, FileRule>,
    comes_along: Vec<String>,
    keep: Keep,
}

impl Restart {
    pub fn of(setup: &Setup) -> Restart {
        Restart {
            folders: setup.keep.all(),
            files: setup.files.clone(),
            comes_along: setup.keep.comes_along(),
            keep: setup.keep.clone(),
        }
    }

    /// Whether this path is there after a restart. It is in a kept folder or in the repository, or it comes along.
    pub fn survives(&self, path: &str) -> bool {
        self.survives_as(path, true)
    }

    pub fn survives_as(&self, path: &str, regular: bool) -> bool {
        (regular && self.keep.files.iter().any(|file| file == path)) || self.survives_tree(path)
    }

    fn survives_tree(&self, path: &str) -> bool {
        folder_state(&self.folders, path) != FolderState::Temporary
            || file_rule(&self.files, path).is_some_and(|(_, rule)| rule.include)
            || is_at_or_in(path, self.comes_along.iter().map(String::as_str))
    }

    /// Whether anything below a folder survives that doesn't survive itself.
    pub fn survives_below(&self, folder: &str) -> bool {
        let start = format!("{}/", folder.trim_end_matches('/'));
        let included = self.files.iter().filter(|(_, rule)| rule.include);
        ALWAYS
            .into_iter()
            .chain(
                self.folders
                    .iter()
                    .chain(&self.keep.files)
                    .map(String::as_str),
            )
            .chain(included.map(|(path, _)| path.as_str()))
            .any(|path| path.starts_with(&start))
    }

    /// Whether it is nothing to warn about: it survives, programs make it again, or the owner said that it may go.
    fn is_fine(&self, path: &str, regular: bool) -> bool {
        self.survives_as(path, regular)
            || is_at_or_in(path, MADE_AGAIN.iter().copied())
            || self.keep.may_go(path)
    }

    /// What is gone after the next restart, and that somebody may miss: folders with a file in them, and files that lie
    /// beside kept ones. Every start begins with an empty home folder, so all of it is new.
    pub fn at_risk(&self, home: &Path) -> Vec<AtRisk> {
        let mut found = Vec::new();
        if let Ok(about) = fs::metadata(home) {
            self.look(home, "~", about.dev(), &mut found);
        }
        found
    }

    fn look(&self, folder: &Path, name: &str, device: u64, found: &mut Vec<AtRisk>) {
        let mut entries: Vec<_> = fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            // Doesn't follow a link. What it leads to is somewhere else.
            let Ok(about) = entry.metadata() else {
                continue;
            };
            let path = format!("{name}/{}", entry.file_name().to_string_lossy());
            // A restart doesn't touch another disk that is mounted in here.
            if about.dev() != device || self.is_fine(&path, about.is_file()) {
                continue;
            }
            if about.is_file() {
                found.push(AtRisk {
                    path,
                    is_folder: false,
                });
            } else if about.is_dir() && self.survives_below(&path) {
                self.look(&entry.path(), &path, device, found);
            } else if about.is_dir() && self.has_file(&entry.path(), &path, device) {
                found.push(AtRisk {
                    path,
                    is_folder: true,
                });
            }
        }
    }

    /// Whether there is any file in a folder that somebody may miss.
    fn has_file(&self, folder: &Path, name: &str, device: u64) -> bool {
        let mut folders = vec![(folder.to_owned(), name.to_owned())];
        while let Some((folder, name)) = folders.pop() {
            for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let Ok(about) = entry.metadata() else {
                    continue;
                };
                let path = format!("{name}/{}", entry.file_name().to_string_lossy());
                if about.dev() != device || self.is_fine(&path, about.is_file()) {
                    continue;
                }
                if about.is_file() {
                    return true;
                }
                if about.is_dir() {
                    folders.push((entry.path(), path));
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The profile that the image of 0.1.0 brought along.
    fn of_the_first_image() -> Keep {
        let folders = [
            "~/Desktop",
            "~/Documents",
            "~/Downloads",
            "~/Music",
            "~/Pictures",
            "~/Videos",
        ];
        Keep {
            folders: folders.map(String::from).to_vec(),
            files: Vec::new(),
            temporary: Vec::new(),
        }
    }

    fn setup(keep: Keep, included: &[&str]) -> Setup {
        let rule = FileRule {
            include: true,
            encrypted: false,
        };
        let plain = serde_json::json!({"schema": 1, "name": "Test", "build": "1.0"});
        Setup {
            keep,
            files: included.iter().map(|path| ((*path).into(), rule)).collect(),
            ..serde_json::from_value(plain).unwrap()
        }
    }

    fn at_risk(keep: Keep, included: &[&str], files: &[&str]) -> Vec<String> {
        let home = tempfile::tempdir().unwrap();
        for file in files {
            let path = home.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        let found = Restart::of(&setup(keep, included)).at_risk(home.path());
        found.into_iter().map(|one| one.path).collect()
    }

    /// What Firefox, the terminal and Control Panel had left in the home folder of a stock Doma, on a whole computer in December 2026.
    const STOCK: &[&str] = &[
        ".bash_history",
        ".cache/mozilla/firefox/x.default/startupCache/a",
        ".cache/mesa_shader_cache/index",
        ".cache/fontconfig/a",
        ".config/doma/doma.toml",
        ".config/mozilla/firefox/profiles.ini",
        ".local/state/doma/folders.json",
        ".local/state/lesshst",
        ".local/state/wireplumber/stream-properties",
        "Documents/letter.txt",
    ];

    #[test]
    fn an_old_profile_keeps_personal_folders_without_an_entry() {
        let keep = of_the_first_image();
        assert!(!keep.folders.iter().any(|path| path == "~/Projects"));
        assert!(at_risk(keep, &[], &["Projects/film/script"]).is_empty());
        let empty = Keep::default();
        assert_eq!(empty.all(), crate::default_folders());
        assert!(empty.folders.is_empty());
    }

    #[test]
    fn a_stock_doma_has_nothing_to_lose() {
        let new = Keep {
            folders: crate::default_folders(),
            files: Vec::new(),
            temporary: Vec::new(),
        };
        for keep in [of_the_first_image(), new] {
            assert!(at_risk(keep, &[], STOCK).is_empty());
        }
    }

    #[test]
    fn domas_own_folders_are_no_reason_to_warn() {
        let keep = Keep {
            folders: Vec::new(),
            files: Vec::new(),
            temporary: vec!["~/.config".into(), "~/.local".into()],
        };
        assert_eq!(
            keep.all(),
            [PERSONAL.as_slice(), &["~/.ssh", "~/.gnupg"]].concat()
        );
        let rules = Restart::of(&setup(keep, &[]));
        assert!(rules.survives("~/.config/doma/doma.toml"));
        assert!(rules.survives("~/.local/state/doma/folders.json"));
        assert!(!rules.survives("~/.config/mozilla") && rules.survives_below("~/.config"));
    }

    #[test]
    fn what_nobody_knows_is_named() {
        let files = [
            ".thunderbird/x/mail",
            ".strange",
            ".local/bin/tool",
            "Mixed/kept/a",
            "Mixed/loose/deep/b",
            "Mixed/c.txt",
            "Included/a.txt",
            "Scratch/a",
            "notes.txt",
            "Fine/a",
            "fine.txt",
        ];
        let mut keep = of_the_first_image();
        keep.folders.push("~/Mixed/kept".into());
        keep.temporary = vec!["~/Fine".into(), "~/fine.txt".into()];
        assert_eq!(
            at_risk(keep, &["~/Included/a.txt"], &files),
            [
                "~/.local/bin",
                "~/.strange",
                "~/.thunderbird",
                "~/Mixed/c.txt",
                "~/Mixed/loose",
                "~/Scratch",
                "~/notes.txt",
            ]
        );
    }

    #[test]
    fn an_entry_counts_before_what_may_go() {
        let keep = Keep {
            folders: vec!["~/.config".into()],
            files: Vec::new(),
            temporary: vec!["~/.config".into(), "~/.bash_history".into()],
        };
        assert!(keep.all().contains(&"~/.config".into()));
        assert!(!keep.comes_along().contains(&"~/.bash_history".into()));
        assert!(keep.comes_along().contains(&"~/.gitconfig".into()));
        // With the whole home folder, nothing is left to bring along.
        let all = Keep {
            folders: vec!["~/".into()],
            files: Vec::new(),
            temporary: Vec::new(),
        };
        assert_eq!(all.all(), ["~/"]);
        assert!(all.comes_along().is_empty());
        // The cache is only in there by the way, unless somebody named it.
        assert!(all.made_again().contains(&"~/.cache".into()));
        assert!(!all.made_again().contains(&TRASH.into()));
        assert!(keep.made_again().is_empty());
        let named = Keep {
            folders: vec!["~/".into(), "~/.cache".into()],
            files: Vec::new(),
            temporary: Vec::new(),
        };
        assert!(!named.made_again().contains(&"~/.cache".into()));
    }
}
