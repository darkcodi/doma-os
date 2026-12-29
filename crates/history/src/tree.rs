//! What a version holds: names, kinds and contents, as lists in memory.

use crate::error::{Error, Result};
use crate::git::Git;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// A name in the repository, relative to its root. Linux allows any bytes in a name, so this isn't text.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Name(Vec<u8>);

impl Name {
    /// `None` for a name that can't be in the profile folder, or that would lead out of it.
    pub(crate) fn new(bytes: impl Into<Vec<u8>>) -> Option<Name> {
        let bytes = bytes.into();
        let fine = |part: &[u8]| {
            !part.is_empty()
                && part != b"."
                && part != b".."
                // Git's own folder. Git refuses it in any spelling.
                && !part.eq_ignore_ascii_case(b".git")
                && !part.contains(&0)
        };
        bytes.split(|&b| b == b'/').all(fine).then_some(Name(bytes))
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub(crate) fn path(&self) -> &Path {
        Path::new(OsStr::from_bytes(&self.0))
    }

    /// The name as text, if it is any.
    pub(crate) fn as_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.0).ok()
    }

    pub(crate) fn is_or_is_in(&self, folder: &str) -> bool {
        self.0
            .strip_prefix(folder.as_bytes())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
    }

    pub(crate) fn is_in(&self, folder: &str) -> bool {
        self.0.len() > folder.len() && self.is_or_is_in(folder)
    }

    /// The folders above, the closest first.
    pub(crate) fn above(&self) -> impl Iterator<Item = Name> + '_ {
        let slashes = self.0.iter().enumerate().rev();
        slashes
            .filter(|(_, b)| **b == b'/')
            .map(|(at, _)| Name(self.0[..at].to_vec()))
    }

    /// Text from which [`Name::parse`] makes the same name again. For IDs and notes on the disk.
    pub(crate) fn escaped(&self) -> String {
        let mut text = String::with_capacity(self.0.len());
        for chunk in self.0.utf8_chunks() {
            for c in chunk.valid().chars() {
                match c {
                    '%' => text.push_str("%25"),
                    '#' => text.push_str("%23"),
                    c if c.is_control() => {
                        for byte in c.encode_utf8(&mut [0; 4]).bytes() {
                            text.push_str(&format!("%{byte:02X}"));
                        }
                    }
                    c => text.push(c),
                }
            }
            for byte in chunk.invalid() {
                text.push_str(&format!("%{byte:02X}"));
            }
        }
        text
    }

    pub(crate) fn parse(text: &str) -> Option<Name> {
        let mut bytes = Vec::with_capacity(text.len());
        let mut rest = text.as_bytes();
        while let [first, more @ ..] = rest {
            rest = more;
            if *first == b'%' {
                let digits = std::str::from_utf8(rest.get(..2)?).ok()?;
                bytes.push(u8::from_str_radix(digits, 16).ok()?);
                rest = &rest[2..];
            } else {
                bytes.push(*first);
            }
        }
        Name::new(bytes)
    }
}

impl From<&str> for Name {
    /// For names in Doma's own code.
    fn from(name: &str) -> Name {
        Name(name.into())
    }
}

/// For people. Characters that can't be shown are replaced.
impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for c in String::from_utf8_lossy(&self.0).chars() {
            write!(f, "{}", if c.is_control() { '\u{fffd}' } else { c })?;
        }
        Ok(())
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.escaped())
    }
}

impl Serialize for Name {
    fn serialize<S: Serializer>(&self, to: S) -> std::result::Result<S::Ok, S::Error> {
        to.serialize_str(&self.escaped())
    }
}

impl<'de> Deserialize<'de> for Name {
    fn deserialize<D: Deserializer<'de>>(from: D) -> std::result::Result<Name, D::Error> {
        let text = String::deserialize(from)?;
        Name::parse(&text).ok_or_else(|| serde::de::Error::custom("not a name in a profile"))
    }
}

/// The ID of a content or a commit, as Git writes it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) struct Id(String);

impl Id {
    pub(crate) fn new(text: &str) -> Option<Id> {
        let hex = |c: u8| c.is_ascii_digit() || (b'a'..=b'f').contains(&c);
        (matches!(text.len(), 40 | 64) && text.bytes().all(hex)).then(|| Id(text.into()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// As many zeros. Stands for "nothing" where Git expects an ID.
    pub(crate) fn nothing(&self) -> String {
        "0".repeat(self.0.len())
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Kind {
    File,
    Program,
    /// A symbolic link. The content is where it leads.
    Link,
}

impl Kind {
    fn mode(self) -> &'static str {
        match self {
            Kind::File => "100644",
            Kind::Program => "100755",
            Kind::Link => "120000",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub kind: Kind,
    pub id: Id,
}

/// Every file of a version. No name is also the folder of another one.
pub(crate) type Tree = BTreeMap<Name, Entry>;

/// Files that differ between two trees, with both sides.
pub(crate) fn differing<'a>(
    old: &'a Tree,
    new: &'a Tree,
) -> impl Iterator<Item = (&'a Name, Option<&'a Entry>, Option<&'a Entry>)> {
    let gone = old
        .iter()
        .filter(|(name, _)| !new.contains_key(*name))
        .map(|(name, entry)| (name, Some(entry), None));
    let here = new.iter().filter_map(|(name, entry)| {
        let before = old.get(name);
        (before != Some(entry)).then_some((name, before, Some(entry)))
    });
    gone.chain(here)
}

/// Where contents are read and written: the repository, or a place that is thrown away afterwards.
pub(crate) struct Store<'a> {
    pub(crate) git: &'a Git,
    pub(crate) lineage: std::cell::OnceCell<Vec<crate::hosts::Period>>,
    /// Holds an index of its own, and the new objects unless they are meant to stay.
    folder: tempfile::TempDir,
    stays: bool,
}

impl<'a> Store<'a> {
    /// New contents go into the repository and stay.
    pub(crate) fn lasting(git: &'a Git, temporary: &Path) -> Result<Store<'a>> {
        Store::open(git, temporary, true)
    }

    /// New contents vanish with the store. For everything that only looks.
    pub(crate) fn passing(git: &'a Git, temporary: &Path) -> Result<Store<'a>> {
        Store::open(git, temporary, false)
    }

    fn open(git: &'a Git, temporary: &Path, stays: bool) -> Result<Store<'a>> {
        let folder = tempfile::Builder::new()
            .prefix("store-")
            .tempdir_in(temporary)
            .map_err(crate::error::at(temporary))?;
        let objects = folder.path().join("objects");
        std::fs::create_dir(&objects).map_err(crate::error::at(&objects))?;
        Ok(Store {
            git,
            folder,
            stays,
            lineage: Default::default(),
        })
    }

    /// A path in the store for whatever else has to be written. Gone when the store is.
    pub(crate) fn temporary(&self, name: &str) -> std::path::PathBuf {
        self.folder.path().join(name)
    }

    pub(crate) fn call(&self, doing: &'a str) -> crate::git::Call<'a> {
        let call = self.git.call(doing);
        if self.stays {
            // Its index is a draft that nobody reads after a power cut.
            call.setting("core.fsync=all,-index")
        } else {
            call.objects(&self.folder.path().join("objects"))
        }
    }

    /// The files of a commit or tree.
    pub(crate) fn tree(&self, of: &Id) -> Result<Tree> {
        Ok(self.git.selected(self.full_tree(of)?))
    }

    pub(crate) fn full_tree(&self, of: &Id) -> Result<Tree> {
        const DOING: &str = "read a version";
        let listed = self
            .call(DOING)
            .args(["ls-tree", "-r", "-z", "--full-tree", of.as_str()])
            .run()?;
        let mut tree = Tree::new();
        for line in listed.stdout.split(|&b| b == 0).filter(|l| !l.is_empty()) {
            let broken = || Error::Git {
                doing: DOING.into(),
                said: format!(
                    "{of} contains a file that can't be on this computer: {}",
                    String::from_utf8_lossy(line)
                ),
            };
            let tab = line.iter().position(|&b| b == b'\t').ok_or_else(broken)?;
            let (about, name) = (&line[..tab], &line[tab + 1..]);
            let about = std::str::from_utf8(about).map_err(|_| broken())?;
            let mut about = about.split(' ');
            let (mode, id) = (about.next(), about.nth(1).and_then(Id::new));
            let kind = match mode {
                Some("120000") => Kind::Link,
                // A reference to another repository, made with Git by hand. There is no file behind it.
                Some("160000") if self.git.prefix.is_some() => return Err(broken()),
                Some("160000") => continue,
                Some(mode) if u32::from_str_radix(mode, 8).is_ok_and(|m| m & 0o111 != 0) => {
                    Kind::Program
                }
                _ => Kind::File,
            };
            let name = Name::new(name).ok_or_else(broken)?;
            let entry = Entry {
                kind,
                id: id.ok_or_else(broken)?,
            };
            // Only somebody who wants to do harm makes a tree with two files of the same name.
            if tree.insert(name, entry).is_some() {
                return Err(broken());
            }
        }
        if let Some(name) = file_and_folder(&tree) {
            return Err(Error::Git {
                doing: DOING.into(),
                said: format!("{of} contains {name} as a file and as a folder."),
            });
        }
        Ok(tree)
    }

    pub(crate) fn write_tree(&self, tree: &Tree) -> Result<Id> {
        if self.git.prefix.is_none() {
            return self.write_full(tree);
        }
        let head = self
            .call("find this setup")
            .args(["rev-parse", "--quiet", "--verify", "HEAD"])
            .output()?;
        self.write_in(tree, Id::new(&head.text()).as_ref())
    }

    pub(crate) fn write_in(&self, tree: &Tree, base: Option<&Id>) -> Result<Id> {
        let Some(prefix) = &self.git.prefix else {
            return self.write_full(tree);
        };
        let mut full = base
            .map(|id| self.full_tree(id))
            .transpose()?
            .unwrap_or_default();
        full.retain(|name, _| !name.bytes().starts_with(prefix.as_bytes()));
        full.extend(
            tree.iter()
                .map(|(name, entry)| (self.git.physical(name), entry.clone())),
        );
        self.write_full(&full)
    }

    pub(crate) fn write_full(&self, tree: &Tree) -> Result<Id> {
        const DOING: &str = "save a version";
        let index = self.temporary("tree-index");
        // Starting over: what an earlier tree left behind doesn't belong into this one.
        match std::fs::remove_file(&index) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(crate::error::at(&index)(e));
            }
            _ => {}
        }
        self.call(DOING)
            .index(&index)
            .args(["update-index", "--add", "-z", "--index-info"])
            .input(index_info(tree.iter().map(|(name, e)| (name, Some(e))), ""))
            .run()?;
        let id = self.call(DOING).index(&index).arg("write-tree").text()?;
        self.id(DOING, &id)
    }

    pub(crate) fn id(&self, doing: &str, text: &str) -> Result<Id> {
        Id::new(text).ok_or_else(|| Error::Git {
            doing: doing.into(),
            said: format!("\"{text}\", which isn't an ID."),
        })
    }

    pub(crate) fn write(&self, content: &[u8]) -> Result<Id> {
        const DOING: &str = "save a file";
        let id = self
            .call(DOING)
            .args(["hash-object", "-w", "--no-filters", "--stdin"])
            .input(content)
            .text()?;
        self.id(DOING, &id)
    }

    /// Calls `with` for every ID, in order, with the size and a reader for the content.
    pub(crate) fn each(
        &self,
        ids: &[&Id],
        mut with: impl FnMut(usize, u64, &mut dyn Read) -> Result<()>,
    ) -> Result<()> {
        const DOING: &str = "read a file";
        if ids.is_empty() {
            return Ok(());
        }
        let broken = |said: String| Error::Git {
            doing: DOING.into(),
            said,
        };
        let mut talk = self.call(DOING).args(["cat-file", "--batch"]).talk()?;
        let (stdin, stdout) = (talk.stdin.take(), talk.stdout.take());
        let (Some(mut stdin), Some(stdout)) = (stdin, stdout) else {
            return Err(broken("nothing.".into()));
        };
        let asked: String = ids.iter().map(|id| format!("{id}\n")).collect();
        std::thread::scope(|scope| {
            // Git answers while it is still being asked.
            scope.spawn(move || {
                let _ = stdin.write_all(asked.as_bytes());
            });
            let mut from = BufReader::new(stdout);
            for (at, id) in ids.iter().enumerate() {
                let mut line = String::new();
                let cut_off = |e: std::io::Error| broken(e.to_string());
                from.read_line(&mut line).map_err(cut_off)?;
                let mut words = line.trim_end().split(' ');
                let size = match (words.next(), words.next(), words.next()) {
                    (Some(_), Some("blob"), Some(size)) => size.parse::<u64>().ok(),
                    _ => None,
                };
                let size = size.ok_or_else(|| {
                    broken(format!(
                        "{} for {id}. The repository is damaged.",
                        line.trim_end()
                    ))
                })?;
                let mut content = (&mut from).take(size);
                with(at, size, &mut content)?;
                // Whatever wasn't read, and the line end that Git adds.
                std::io::copy(&mut content, &mut std::io::sink()).map_err(cut_off)?;
                if content.limit() > 0 {
                    return Err(broken(format!("only a part of {id}.")));
                }
                from.read_exact(&mut [0]).map_err(cut_off)?;
            }
            Ok(())
        })?;
        talk.end()
    }

    pub(crate) fn read(&self, ids: &[&Id]) -> Result<Vec<Vec<u8>>> {
        let mut all = Vec::with_capacity(ids.len());
        self.each(ids, |_, _, content| {
            let mut bytes = Vec::new();
            content.read_to_end(&mut bytes).map_err(|e| Error::Git {
                doing: "read a file".into(),
                said: e.to_string(),
            })?;
            all.push(bytes);
            Ok(())
        })?;
        Ok(all)
    }

    /// The content of a settings file, which has to be text.
    pub(crate) fn text(&self, name: &Name, entry: &Entry) -> Result<String> {
        let bytes = self.read(&[&entry.id])?.pop().unwrap_or_default();
        String::from_utf8(bytes).map_err(|_| Error::Broken(not_text(name).into()))
    }
}

pub(crate) fn not_text(name: &Name) -> doma_profile::Problem {
    doma_profile::Problem {
        code: "not-text".into(),
        file: Some(name.to_string()),
        line: None,
        message: "this file isn't text. Settings are written in TOML, in UTF-8.".into(),
    }
}

/// Lines for `git update-index -z --index-info`. `None` takes a file out, and needs [`Id::nothing`].
pub(crate) fn index_info<'a>(
    entries: impl Iterator<Item = (&'a Name, Option<&'a Entry>)>,
    nothing: &str,
) -> Vec<u8> {
    let mut lines = Vec::new();
    for (name, entry) in entries {
        match entry {
            Some(e) => lines.extend(format!("{} {}\t", e.kind.mode(), e.id).bytes()),
            None => lines.extend(format!("0 {nothing}\t").bytes()),
        }
        lines.extend(name.bytes());
        lines.push(0);
    }
    lines
}

/// The first name that is a file and also the folder of another file.
pub(crate) fn file_and_folder(tree: &Tree) -> Option<Name> {
    tree.keys()
        .flat_map(Name::above)
        .find(|folder| tree.contains_key(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_lead_out_are_no_names() {
        for bad in [
            "",
            "/",
            "/etc/passwd",
            "a//b",
            "a/",
            ".",
            "a/./b",
            "..",
            "a/../b",
            ".git",
            "a/.git/config",
            "home/.GIT",
            "a\0b",
        ] {
            assert!(Name::new(bad).is_none(), "{bad:?}");
        }
        for good in [
            "doma.toml",
            "home/.gitignore",
            "home/a b",
            "a/...",
            "home/git",
            "-n",
        ] {
            assert!(Name::new(good).is_some(), "{good:?}");
        }
    }

    #[test]
    fn every_name_survives_as_text() {
        let names: &[&[u8]] = &[
            b"home/100%.txt",
            b"home/a\nb\tc",
            b"home/\xff\xfe\x80",
            "home/Grüße 🎄".as_bytes(),
            b"home/a#b%41",
            b"home/\x7f\xc2\x85",
        ];
        for &bytes in names {
            let name = Name::new(bytes).unwrap();
            let text = name.escaped();
            assert!(!text.chars().any(char::is_control), "{text:?}");
            assert_eq!(Name::parse(&text), Some(name.clone()), "{text}");
            let json = serde_json::to_string(&name).unwrap();
            assert_eq!(serde_json::from_str::<Name>(&json).unwrap(), name);
        }
        for bad in ["a%", "a%4", "a%zz", "a%2F..%2F..", "%00"] {
            assert_eq!(Name::parse(bad), None, "{bad}");
        }
        assert!(
            !Name::new(b"a\x1b[2Jb".to_vec())
                .unwrap()
                .to_string()
                .contains('\x1b')
        );
    }

    #[test]
    fn whole_names_match() {
        let name = Name::from("hosts/thinkpad/doma.toml");
        assert!(name.is_in("hosts/thinkpad"));
        assert!(!name.is_in("hosts/think"));
        assert!(!name.is_in("hosts/thinkpad/doma.toml"));
        assert!(name.is_or_is_in("hosts/thinkpad/doma.toml"));
        let above: Vec<Name> = name.above().collect();
        assert_eq!(above, [Name::from("hosts/thinkpad"), Name::from("hosts")]);
    }

    #[test]
    fn a_file_is_never_a_folder_too() {
        let entry = Entry {
            kind: Kind::File,
            id: Id::new(&"a".repeat(40)).unwrap(),
        };
        let tree = |names: &[&str]| -> Tree {
            let names = names.iter().map(|&n| (Name::from(n), entry.clone()));
            names.collect()
        };
        assert_eq!(file_and_folder(&tree(&["a", "a.b", "a-b/c", "b/a"])), None);
        // Other names can stand between the two in the list.
        assert_eq!(
            file_and_folder(&tree(&["a", "a-b", "a.b", "a/b/c"])),
            Some(Name::from("a"))
        );
    }
}
