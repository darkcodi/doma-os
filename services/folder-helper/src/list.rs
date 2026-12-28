//! The helper's own copy of the folders to keep.
//!
//! The profile has the same list. This copy is what counts at boot: nobody has signed in by then, and after going back
//! to an older Doma, a newer profile may be unreadable.

use crate::disk;
use crate::error::{Result, Say};
use crate::job::Steps;
use crate::path::HomePath;
use rustix::fd::{AsFd, OwnedFd};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Doma's own profile. It is always kept, without a rule.
pub const PROFILE: &str = "~/.config/doma";

/// What Doma remembers about this computer. It is always kept too, because the key is in it that opens the owner's
/// passwords and encrypted files.
pub const STATE: &str = "~/.local/state/doma";

/// Days that cleared files stay, unless the owner says otherwise.
pub const CLEARED_DAYS: u32 = 7;

const MAX_LIST_BYTES: u64 = 16 << 20;

/// `/persistent/doma/folders/<user>.json`.
///
/// ```json
/// {"version":1,"user":"amber","uid":1000,"folders":["~/Documents"],"stopped":[],"carried":["~/test.txt"],"cleared-days":7}
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct List {
    pub version: u32,
    pub user: String,
    /// A user of the same name but with another number is somebody else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<u32>,
    /// The folders to keep, in the order of the profile.
    #[serde(default, with = "paths")]
    pub folders: Vec<HomePath>,
    /// Folders without a rule since the last boot. They are still mounted, and the next boot clears them away.
    #[serde(default, with = "paths")]
    pub stopped: Vec<HomePath>,
    /// Files in the owner's repository that are in no kept folder. Every boot brings them over from the previous root.
    #[serde(default, with = "paths")]
    pub carried: Vec<HomePath>,
    /// The subset of carried paths that must still be regular files at boot.
    #[serde(default, with = "paths", skip_serializing_if = "Vec::is_empty")]
    pub regular: Vec<HomePath>,
    #[serde(default = "week")]
    pub cleared_days: u32,
    /// What a newer helper has written. An older one hands it on.
    #[serde(flatten)]
    pub more: serde_json::Map<String, serde_json::Value>,
}

fn week() -> u32 {
    CLEARED_DAYS
}

/// One bad entry must not hide the others, so it is only left out.
mod paths {
    use super::*;

    pub fn serialize<S: Serializer>(paths: &[HomePath], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(paths.iter().map(ToString::to_string))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<HomePath>, D::Error> {
        let texts = Vec::<String>::deserialize(d)?;
        let paths = texts.iter().filter_map(|text| match HomePath::parse(text) {
            Ok(path) => Some(path),
            Err(e) => {
                tracing::warn!("Left out an entry of the list: {e}");
                None
            }
        });
        Ok(paths.collect())
    }

    type Result<T, E> = std::result::Result<T, E>;
}

impl List {
    pub fn new(user: &str, uid: u32) -> Self {
        List {
            version: 1,
            user: user.to_string(),
            uid: Some(uid),
            folders: Vec::new(),
            stopped: Vec::new(),
            carried: Vec::new(),
            regular: Vec::new(),
            cleared_days: CLEARED_DAYS,
            more: Default::default(),
        }
    }

    /// Reads the list of a user. If the file is damaged, the one before it counts: a folder too many is better than
    /// one that looks empty.
    pub fn read(folders: &OwnedFd, user: &str) -> Result<Option<List>> {
        for name in [format!("{user}.json"), format!("{user}.json.before")] {
            let text = disk::read_whole(folders, &name, MAX_LIST_BYTES)
                .or_say(|| format!("The list of folders for {user} can't be read"))?;
            let Some(text) = text else {
                continue;
            };
            match serde_json::from_slice::<List>(&text) {
                Ok(list) => return Ok(Some(list)),
                Err(e) => tracing::error!("{name} is damaged: {e}"),
            }
        }
        Ok(None)
    }

    /// Writes the list in one step, and leaves the one before it next to it.
    pub fn write(&self, folders: &OwnedFd, steps: &dyn Steps) -> Result<()> {
        let name = format!("{}.json", self.user);
        let say = || format!("The list of folders for {} can't be saved", self.user);
        let mut text = serde_json::to_vec(self)
            .map_err(|e| crate::error::Error::failed(format!("{}: {e}.", say())))?;
        text.push(b'\n');
        if text.len() as u64 > MAX_LIST_BYTES {
            return Err(crate::error::Error::refused(
                "The list of files and folders is too large.",
            ));
        }
        let present = disk::read_whole(folders, &name, MAX_LIST_BYTES).or_say(say)?;
        if present.as_ref() == Some(&text) {
            return Ok(());
        }
        if let Some(present) = present
            && serde_json::from_slice::<List>(&present).is_ok()
        {
            let before = format!("{name}.before");
            disk::write_whole(folders, &before, &present, &crate::job::NoSteps).or_say(say)?;
        }
        disk::write_whole(folders, &name, &text, steps).or_say(say)
    }

    /// Everybody who has a list.
    pub fn users(folders: impl AsFd) -> Result<Vec<String>> {
        let names = disk::names(folders).or_say(|| "The lists of folders can't be read".into())?;
        Ok(names
            .iter()
            .filter_map(|n| Some(n.to_str().ok()?.strip_suffix(".json")?.to_string()))
            .filter(|n| !n.starts_with('.'))
            .collect())
    }

    /// Everything that is kept: the folders in the list and Doma's own ones.
    pub fn rules(&self) -> Vec<HomePath> {
        let mut rules = self.folders.clone();
        rules.extend(always());
        rules
    }

    /// The rules that no other rule covers. Only these are mounted, because the others are inside them.
    pub fn top_rules(&self) -> Vec<HomePath> {
        topmost(&self.rules())
    }

    /// Whether a rule covers this path.
    pub fn keeps(&self, path: &HomePath) -> bool {
        self.rules().iter().any(|r| r.covers(path))
    }

    /// The highest folder at or above this path that is in persistent storage, with a rule or since a rule went away.
    pub fn cover(&self, path: &HomePath) -> Option<HomePath> {
        topmost(&self.stored())
            .into_iter()
            .find(|top| top.covers(path))
    }

    /// Everything that was mounted in this boot, unless something went wrong: rules, and folders that lost theirs.
    pub fn stored(&self) -> Vec<HomePath> {
        let mut stored = self.rules();
        stored.extend(self.stopped.iter().cloned());
        stored
    }

    /// Adds a rule. What was about to be cleared inside it stays now.
    pub fn keep(&mut self, path: &HomePath) {
        if !self.folders.contains(path) {
            self.folders.push(path.clone());
        }
        self.stopped.retain(|s| !path.covers(s));
    }

    /// Takes a rule away. The files stay until the next boot, unless another rule covers them.
    pub fn stop(&mut self, path: &HomePath) {
        self.folders.retain(|f| f != path);
        if !self.keeps(path) && !self.stopped.contains(path) {
            self.stopped.push(path.clone());
        }
    }
}

/// Doma's own folders.
pub fn always() -> Vec<HomePath> {
    let own = [PROFILE, STATE].into_iter();
    own.filter_map(|p| HomePath::parse(p).ok()).collect()
}

/// Leaves out every path that another one covers, and repetitions. Parents come first.
pub fn topmost(paths: &[HomePath]) -> Vec<HomePath> {
    let mut sorted: Vec<&HomePath> = paths.iter().collect();
    sorted.sort_by_key(|p| {
        (
            p.relative().matches('/').count(),
            !p.is_home(),
            p.relative(),
        )
    });
    let mut top: Vec<HomePath> = Vec::new();
    for path in sorted {
        if !top.iter().any(|t| t.covers(path)) {
            top.push(path.clone());
        }
    }
    top
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::NoSteps;
    use std::fs;

    fn path(text: &str) -> HomePath {
        HomePath::parse(text).unwrap()
    }

    fn folder() -> (tempfile::TempDir, OwnedFd) {
        let dir = tempfile::tempdir().unwrap();
        let fd = disk::open_own(dir.path()).unwrap();
        (dir, fd)
    }

    #[test]
    fn an_oversized_list_does_not_replace_the_readable_one() {
        let (_dir, fd) = folder();
        let mut list = List::new("amber", 1000);
        list.keep(&path("~/Documents"));
        list.write(&fd, &NoSteps).unwrap();
        let mut large = list.clone();
        large.more.insert(
            "more".into(),
            serde_json::Value::String("x".repeat(MAX_LIST_BYTES as usize)),
        );
        assert!(large.write(&fd, &NoSteps).is_err());
        assert_eq!(List::read(&fd, "amber").unwrap().unwrap(), list);
    }

    #[test]
    fn is_the_file_the_docs_describe() {
        let (dir, fd) = folder();
        let mut list = List::new("amber", 1000);
        list.keep(&path("~/Documents"));
        list.write(&fd, &NoSteps).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("amber.json")).unwrap(),
            "{\"version\":1,\"user\":\"amber\",\"uid\":1000,\"folders\":[\"~/Documents\"],\"stopped\":[],\"carried\":[],\"cleared-days\":7}\n"
        );
        assert_eq!(List::read(&fd, "amber").unwrap().unwrap(), list);
        assert!(List::read(&fd, "noor").unwrap().is_none());
        assert_eq!(List::users(&fd).unwrap(), ["amber"]);
    }

    #[test]
    fn reads_a_short_one_and_hands_on_what_it_doesnt_know() {
        let (dir, fd) = folder();
        fs::write(
            dir.path().join("amber.json"),
            r#"{"version":2,"user":"amber","folders":["~/Documents","/etc","~/../x"],"news":{"a":1}}"#,
        )
        .unwrap();
        let list = List::read(&fd, "amber").unwrap().unwrap();
        assert_eq!(list.folders, [path("~/Documents")]);
        assert_eq!(list.cleared_days, 7);
        list.write(&fd, &NoSteps).unwrap();
        let text = fs::read_to_string(dir.path().join("amber.json")).unwrap();
        assert!(text.contains(r#""news":{"a":1}"#) && text.contains(r#""version":2"#));
    }

    #[test]
    fn a_damaged_list_falls_back_to_the_one_before() {
        let (dir, fd) = folder();
        let mut list = List::new("amber", 1000);
        list.keep(&path("~/Documents"));
        list.write(&fd, &NoSteps).unwrap();
        list.keep(&path("~/Music"));
        list.write(&fd, &NoSteps).unwrap();
        fs::write(dir.path().join("amber.json"), "{\"version\":1,").unwrap();
        let read = List::read(&fd, "amber").unwrap().unwrap();
        assert_eq!(read.folders, [path("~/Documents")]);
    }

    #[test]
    fn mounts_parents_only() {
        let mut list = List::new("amber", 1000);
        for folder in ["~/Sample/Projects", "~/.config", "~/Sample", "~/Sam"] {
            list.keep(&path(folder));
        }
        let top: Vec<_> = list.top_rules().iter().map(ToString::to_string).collect();
        assert_eq!(
            top,
            ["~/.config", "~/Sam", "~/Sample", "~/.local/state/doma"]
        );
        list.keep(&path("~/"));
        assert_eq!(list.top_rules(), [path("~/")]);
    }

    #[test]
    fn domas_own_folders_are_always_kept() {
        let list = List::new("amber", 1000);
        let own = [path("~/.config/doma"), path("~/.local/state/doma")];
        assert_eq!(list.top_rules(), own);
        assert!(list.keeps(&path("~/.config/doma/assets")));
        assert!(!list.keeps(&path("~/.config")));
    }

    #[test]
    fn stopping_and_keeping_again() {
        let mut list = List::new("amber", 1000);
        list.keep(&path("~/Sample"));
        list.keep(&path("~/Sample/Projects"));
        // Still kept with its parent, so nothing will be cleared.
        list.stop(&path("~/Sample/Projects"));
        assert!(list.stopped.is_empty());
        list.stop(&path("~/Sample"));
        assert_eq!(list.stopped, [path("~/Sample")]);
        assert_eq!(list.cover(&path("~/Sample/a")), Some(path("~/Sample")));
        list.keep(&path("~/Sample"));
        assert!(list.stopped.is_empty());
    }
}
