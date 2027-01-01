//! Protected files that are in the owner's repository, too. The profile service copies files there and back, and it may open everything that is
//! protected. What it does that for is written in the profile, which every program can edit. So the guard remembers what the owner has said, and
//! the profile service goes by that.
//!
//! It is in a file of its own beside the list, because an older guard would write the list without it.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// More would be a mistake.
pub const MOST_CLICKED: usize = 1000;
pub const MOST_EXPECTED: usize = 5000;

/// All paths begin with `~/`, as in the profile.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Included {
    /// The profile service has looked once at what the repository has for protected places. That was right after the installation or the update that
    /// brought this. Whatever gets into the repository later needs the owner.
    pub has_begun: bool,
    /// Files and folders that the owner has included with a click in a window of Doma. **Only an encrypted copy of them may be made.**
    pub clicked: BTreeSet<String>,
    /// What may still be written from the repository into a protected place: the SHA-256 of the file as it lies in the repository, by where it goes.
    pub expected: BTreeMap<String, String>,
}

/// One change of [`Included`]. **Only the profile service may make one,** and it makes [`Include::Click`] only for a click in a window of Doma.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "include")]
pub enum Include {
    /// The first look, with what the repository has. **It counts once:** whoever says it again has missed something.
    Begin { expected: BTreeMap<String, String> },
    /// The owner has included this file, or everything in this folder.
    Click { path: String },
    /// This click counts no more. What is in the folder can have one of its own.
    TakeBack { path: String },
    /// It has another name now, and with it everything in it.
    Moved { from: String, to: String },
    /// The owner has agreed to this file from the repository.
    Expect { path: String, hash: String },
    /// It is there, and nothing is expected any more.
    Arrived { path: String },
    /// From a newer program. It does nothing.
    #[serde(other)]
    Other,
}

fn is_in(path: &str, folder: &str) -> bool {
    let rest = path.strip_prefix(folder.trim_end_matches('/'));
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl Included {
    /// Whether the owner has included this file, or a folder that it is in.
    pub fn has(&self, path: &str) -> bool {
        self.around(path).next().is_some()
    }

    /// The clicks on this file and on the folders that it is in. One on `~/.config` says nothing about a protected folder in there.
    pub fn around(&self, path: &str) -> impl Iterator<Item = &str> {
        let all = self.clicked.iter().map(String::as_str);
        all.filter(move |clicked| is_in(path, clicked))
    }

    /// Those on this file and on what is in this folder.
    pub fn inside(&self, path: &str) -> impl Iterator<Item = &str> {
        let all = self.clicked.iter().map(String::as_str);
        all.filter(move |clicked| is_in(clicked, path))
    }

    /// Whether a file with this hash may be written there.
    pub fn expects(&self, path: &str, hash: &str) -> bool {
        self.expected.get(path).is_some_and(|known| known == hash)
    }

    /// `false` if it changes nothing, because it is so already or there is no room.
    pub fn apply(&mut self, include: &Include) -> bool {
        let before = self.clone();
        match include {
            Include::Begin { expected } if !self.has_begun => {
                self.has_begun = true;
                let some = expected.iter().take(MOST_EXPECTED);
                self.expected = some
                    .map(|(path, hash)| (path.clone(), hash.clone()))
                    .collect();
            }
            Include::Click { path } if self.clicked.len() < MOST_CLICKED => {
                self.clicked.insert(path.clone());
            }
            Include::TakeBack { path } => _ = self.clicked.remove(path),
            Include::Moved { from, to } => {
                let moved = |clicked: &String| match clicked.strip_prefix(from.as_str()) {
                    Some(rest) if is_in(clicked, from) => format!("{to}{rest}"),
                    _ => clicked.clone(),
                };
                self.clicked = self.clicked.iter().map(moved).collect();
            }
            Include::Expect { path, hash }
                if self.expected.len() < MOST_EXPECTED || self.expected.contains_key(path) =>
            {
                self.expected.insert(path.clone(), hash.clone());
            }
            Include::Arrived { path } => _ = self.expected.remove(path),
            _ => {}
        }
        *self != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(path: &str) -> Include {
        Include::Click { path: path.into() }
    }

    #[test]
    fn a_click_counts_for_what_is_in_a_folder_and_for_nothing_beside_it() {
        let mut all = Included::default();
        assert!(all.apply(&click("~/.ssh/work")) && !all.apply(&click("~/.ssh/work")));
        for (path, has) in [
            ("~/.ssh/work", true),
            ("~/.ssh/work/id", true),
            ("~/.ssh", false),
            ("~/.ssh/work2", false),
            ("~/.ssh/id", false),
        ] {
            assert_eq!(all.has(path), has, "{path}");
        }
        let moved = Include::Moved {
            from: "~/.ssh".into(),
            to: "~/Keys".into(),
        };
        assert!(all.apply(&moved) && all.has("~/Keys/work/id") && !all.has("~/.ssh/work"));
        let back = Include::TakeBack {
            path: "~/Keys/work".into(),
        };
        assert!(all.apply(&back) && all.clicked.is_empty());
        assert!(!all.apply(&Include::Other) && !all.has_begun);
    }

    #[test]
    fn only_this_very_file_is_expected() {
        let mut all = Included::default();
        let expected = BTreeMap::from([("~/.ssh/id".into(), "one".into())]);
        assert!(all.apply(&Include::Begin { expected }) && all.has_begun);
        assert!(all.expects("~/.ssh/id", "one"));
        assert!(!all.expects("~/.ssh/id", "two") && !all.expects("~/.ssh/other", "one"));
        // There is one first look, whoever asks for another one.
        let expected = BTreeMap::from([("~/.ssh/other".into(), "one".into())]);
        assert!(!all.apply(&Include::Begin { expected }));
        assert!(!all.expects("~/.ssh/other", "one") && all.expects("~/.ssh/id", "one"));
        let hash = "two".into();
        let path: String = "~/.ssh/id".into();
        assert!(all.apply(&Include::Expect {
            path: path.clone(),
            hash
        }));
        assert!(!all.expects(&path, "one") && all.expects(&path, "two"));
        assert!(all.apply(&Include::Arrived { path: path.clone() }));
        assert!(!all.expects(&path, "two"));
    }

    #[test]
    fn it_reads_what_a_newer_one_writes() {
        let newer = r#"[{"include":"sing"},{"include":"click","path":"~/x","new":1}]"#;
        let read: Vec<Include> = serde_json::from_str(newer).unwrap();
        assert_eq!(read, [Include::Other, click("~/x")]);
        let all: Included = serde_json::from_str(r#"{"clicked":["~/x"],"new":1}"#).unwrap();
        assert!(all.has("~/x/a") && !all.has_begun);
    }
}
