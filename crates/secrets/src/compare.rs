//! Comparing versions of secrets, for the diff and for **Get changes**.

use crate::cipher;
use crate::keys::{Entry, FILE, Keys};
use crate::place::Place;
use crate::{Result, Secrets, is_secret};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// One line about secrets for the diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Changed {
    /// Relative to the root of the repository.
    pub path: String,
    pub what: What,
    /// `~/.aws/credentials has other content`
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum What {
    Added,
    Removed,
    /// The content is another one.
    Content,
    /// The same content, encrypted again because the computers that can read it have changed.
    Readers,
    /// The file is another one, and this computer can't tell whether its content is.
    Unknown,
    /// Something in `secrets/keys.toml`: who can read, who asks, or the recovery key.
    Keys,
}

/// How two versions of a secret go together. See [`Secrets::merge`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Merged {
    Ours,
    Theirs,
    /// Both sides have changed the content. Ask the owner which one to keep.
    Ask,
}

/// The files of one version in the folders for secrets: the path in the repository, and the bytes.
///
/// [`is_secret`] says which paths belong here. Files that are the same in both versions can be left out.
pub type Version = BTreeMap<String, Vec<u8>>;

impl Secrets {
    /// Every secret that differs between two versions, and every change to who can read them.
    ///
    /// An encrypted file isn't signed, so somebody who can write to the repository can replace one without knowing what
    /// was in it. This list is how the owner finds out. It never leaves a file out: if this computer can't look
    /// into it, the list says so.
    pub fn changed(&self, before: &Version, after: &Version) -> Vec<Changed> {
        let paths: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        let mut list = Vec::new();
        for path in paths {
            let (old, new) = (before.get(path), after.get(path));
            if old == new || !is_secret(path) {
                continue;
            }
            if path == FILE {
                changed_keys(old, new, &mut list);
                continue;
            }
            // A file that isn't a secret of Doma's is still named, with its path.
            let name = crate::describe(path);
            let (what, text) = match (old, new) {
                (None, Some(_)) => (What::Added, format!("{name} is new")),
                (Some(_), None) => (What::Removed, format!("{name} was removed")),
                (Some(old), Some(new)) => {
                    match (self.look_into(path, old), self.look_into(path, new)) {
                        (Some(old), Some(new)) if old == new => (
                            What::Readers,
                            format!("{name} was encrypted again, with the same content"),
                        ),
                        (Some(_), Some(_)) => (What::Content, format!("{name} has other content")),
                        _ => (
                            What::Unknown,
                            format!(
                                "{name} was replaced, and this computer can't see what is in it"
                            ),
                        ),
                    }
                }
                (None, None) => continue,
            };
            list.push(Changed {
                path: path.clone(),
                what,
                text,
            });
        }
        list
    }

    fn look_into(&self, path: &str, bytes: &[u8]) -> Option<zeroize::Zeroizing<Vec<u8>>> {
        Place::parse(path)?;
        cipher::open_all(&[&self.me], bytes).ok()
    }

    /// Decides which side of a secret to take in **Get changes**, by content. `None` means that the file isn't there.
    ///
    /// Two computers that let in a third one both encrypt every file again. Compared by their bytes, all of these would
    /// be conflicts. Call [`refresh`](Secrets::refresh) once everything is merged.
    pub fn merge(&self, base: Option<&[u8]>, ours: Option<&[u8]>, theirs: Option<&[u8]>) -> Merged {
        if ours == theirs || theirs == base {
            return Merged::Ours;
        }
        if ours == base {
            return Merged::Theirs;
        }
        // The outer `None` is a file that this computer can't open. It is never the same as anything.
        let open = |side: Option<&[u8]>| match side {
            None => Some(None),
            Some(bytes) => cipher::open_all(&[&self.me], bytes).ok().map(Some),
        };
        let (base, ours, theirs) = (open(base), open(ours), open(theirs));
        let same = |a: &Option<_>, b: &Option<_>| a.is_some() && a == b;
        if same(&ours, &theirs) || same(&theirs, &base) {
            Merged::Ours
        } else if same(&ours, &base) {
            Merged::Theirs
        } else {
            Merged::Ask
        }
    }
}

fn changed_keys(old: Option<&Vec<u8>>, new: Option<&Vec<u8>>, list: &mut Vec<Changed>) {
    let mut say = |text: String| {
        list.push(Changed {
            path: FILE.into(),
            what: What::Keys,
            text,
        });
    };
    let parse = |bytes: Option<&Vec<u8>>| -> Result<Keys> {
        match bytes {
            Some(bytes) => Keys::parse(&String::from_utf8_lossy(bytes)),
            None => Ok(Keys::default()),
        }
    };
    let (Ok(old), Ok(new)) = (parse(old), parse(new)) else {
        say(
            "The list of computers that can read your secrets was changed, and can't be read"
                .into(),
        );
        return;
    };
    let before = list_length(&old);
    let same = |a: &Entry, b: &Entry| a.key == b.key && a.signer == b.signer;
    let find = |keys: &Keys, entry: &Entry| {
        keys.computers
            .iter()
            .find(|(_, other)| same(entry, other))
            .map(|(name, _)| name.clone())
    };
    let shown = |name: &str| name.escape_debug().to_string();
    let mut said = false;
    for (name, entry) in &new.computers {
        let text = match old.computers.get(name) {
            Some(was) if same(was, entry) => continue,
            Some(_) => format!("{} has another key now", shown(name)),
            None => match find(&old, entry).filter(|was| !new.computers.contains_key(was)) {
                Some(was) => format!("{} is called {} now", shown(&was), shown(name)),
                None => format!("{} can read your secrets now", shown(name)),
            },
        };
        said = true;
        say(text);
    }
    for (name, entry) in &old.computers {
        if !new.computers.contains_key(name) && find(&new, entry).is_none() {
            said = true;
            say(format!("{} can't read your secrets any more", shown(name)));
        }
    }
    for (name, entry) in &new.asking {
        if !old.asking.get(name).is_some_and(|was| same(was, entry)) {
            said = true;
            say(format!("{} asks to read your secrets", shown(name)));
        }
    }
    let recovery = match (&old.recovery, &new.recovery) {
        (None, Some(_)) => Some("Your secrets have a recovery key now"),
        (Some(_), None) => Some("The recovery key was taken off the list"),
        (Some(was), Some(now)) if !same(was, now) => Some("The recovery key is another one now"),
        _ => None,
    };
    if let Some(text) = recovery {
        said = true;
        say(text.into());
    }
    if !said && (before != list_length(&new) || old != new) {
        say("The list of computers that can read your secrets has other details".into());
    }
}

fn list_length(keys: &Keys) -> usize {
    keys.computers.len() + keys.asking.len() + keys.removed.len()
}
