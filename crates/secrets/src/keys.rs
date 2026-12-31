//! `secrets/keys.toml`: which computers can read the secrets. Public, and only as trustworthy as the repository it is in.
//! [`trust`](crate::trust) decides what to believe.

use crate::disk::{Folder, Found, Over};
use crate::key::Public;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};

pub(crate) const FILE: &str = "secrets/keys.toml";
const SCHEMA: u32 = 1;
/// Hundreds of computers fit. Anything larger isn't a list that Doma wrote, and would only take long to check.
const LONGEST: usize = 1 << 20;
/// Each signature gets compared with each name that a computer had, and with each key that this one trusts.
const MOST_SIGNATURES: usize = 5_000;
/// More than a computer remembers, because a list for a new repository begins with all of those.
const MOST_REMOVED: usize = 5_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct Keys {
    pub schema: u32,
    /// Fingerprints of keys that may never read again.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub removed: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<Entry>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub computers: BTreeMap<String, Entry>,
    /// Computers that ask to be let in.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub asking: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct Entry {
    /// The age key that secrets are encrypted for.
    pub key: String,
    /// The key that checks what this computer vouches for.
    pub signer: String,
    /// Signatures of those who let it in, over its name and both keys.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub proofs: BTreeSet<String>,
    /// Names it had before. A signature is over a name, and the recovery key isn't there to sign the new one.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub formerly: BTreeSet<String>,
}

impl Default for Keys {
    fn default() -> Self {
        Keys {
            schema: SCHEMA,
            removed: BTreeSet::new(),
            recovery: None,
            computers: BTreeMap::new(),
            asking: BTreeMap::new(),
        }
    }
}

impl Entry {
    pub fn new(public: &Public) -> Entry {
        Entry {
            key: public.key.clone(),
            signer: public.signer.clone(),
            proofs: BTreeSet::new(),
            formerly: BTreeSet::new(),
        }
    }

    pub fn public(&self) -> Option<Public> {
        Public::parse(&self.key, &self.signer)
    }

    pub fn is(&self, public: &Public) -> bool {
        self.key == public.key && self.signer == public.signer
    }

    pub fn same_key(&self, other: &Entry) -> bool {
        self.key == other.key && self.signer == other.signer
    }
}

impl Keys {
    /// Whether nobody has set up secrets here.
    pub fn is_empty(&self) -> bool {
        self.recovery.is_none() && self.computers.is_empty()
    }

    /// An empty list if there is no file yet.
    pub fn load(root: &Folder) -> Result<Keys> {
        let file = match root.look(FILE)? {
            Found::Nothing => return Ok(Keys::default()),
            Found::File(file) => file,
            _ => {
                return Err(Error::Other(format!("{FILE} has to be an ordinary file.")));
            }
        };
        let mut text = String::new();
        file.take(LONGEST as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|e| Error::io(&root.path_of(FILE), e))?;
        Keys::parse_within(&text, LONGEST, MOST_SIGNATURES)
    }

    fn parse_within(text: &str, longest: usize, signatures: usize) -> Result<Keys> {
        if text.len() > longest {
            return Err(too_much());
        }
        let keys = Keys::parse(text)?;
        keys.check(signatures)?;
        Ok(keys)
    }

    fn check(&self, most: usize) -> Result<()> {
        let entries = self.recovery.iter().chain(self.computers.values());
        let signatures = entries.map(|entry| entry.proofs.len() * (1 + entry.formerly.len()));
        match signatures.sum::<usize>() > most || self.removed.len() > MOST_REMOVED {
            true => Err(too_much()),
            false => Ok(()),
        }
    }

    pub fn parse(text: &str) -> Result<Keys> {
        #[derive(Deserialize)]
        struct Version {
            schema: Option<u32>,
        }
        let wrong = |error: toml::de::Error| {
            let line = error
                .span()
                .map(|span| text[..span.start.min(text.len())].matches('\n').count() + 1);
            let place = line.map_or(FILE.to_owned(), |line| format!("{FILE}:{line}"));
            Error::Other(format!(
                "{place}: {}. Doma writes this file. Bring back an earlier version of it.",
                error.message().trim_end_matches('.')
            ))
        };
        // Looked at on its own first, because a newer format may contain anything.
        let version: Version = toml::from_str(text).map_err(wrong)?;
        if version.schema.is_some_and(|schema| schema > SCHEMA) {
            return Err(Error::Newer);
        }
        toml::from_str(text).map_err(wrong)
    }

    /// The same for a list that somebody else may have written, which everybody with the repository can. One for hundreds of computers would only keep
    /// this one busy: each signature gets compared with each name and each key.
    pub fn parse_from_others(text: &str) -> Result<Keys> {
        Keys::parse_within(text, 256 << 10, 2_000)
    }

    pub fn text(&self) -> Result<String> {
        let list = toml::to_string(self)
            .map_err(|e| Error::Other(format!("{FILE} can't be written: {e}.")))?;
        Ok(format!(
            "# Which computers can read the secrets in this repository. Doma writes this file.\n{list}"
        ))
    }

    /// Replaces the file in one step, if it says something else.
    pub fn save(&self, root: &Folder) -> Result<()> {
        if let Ok(old) = Keys::load(root)
            && old == *self
        {
            return Ok(());
        }
        // One that nobody could read afterwards would lock everybody out. What is there now stays.
        let text = self.text()?;
        Keys::parse_within(&text, LONGEST, MOST_SIGNATURES)?;
        let mut draft = root.draft(FILE, 0o644, 0o755)?;
        draft
            .write_all(text.as_bytes())
            .map_err(|e| Error::io(&root.path_of(FILE), e))?;
        draft.place(Over::Anything)?;
        Ok(())
    }
}

fn too_much() -> Error {
    Error::Other(format!(
        "{FILE} can't be yours. It has far too much in it. Bring back an earlier version of it."
    ))
}

/// A computer's name becomes its host name and the name of a folder. The rule is the one of NixOS.
pub(crate) fn check_computer(name: &str) -> Result<()> {
    let inside = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let ends = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    if name.len() <= 63
        && name.chars().all(inside)
        && ends(name.chars().next())
        && ends(name.chars().next_back())
    {
        return Ok(());
    }
    Err(Error::Other(format!(
        "\"{}\" can't be the name of a computer. Use letters, digits and hyphens, 63 at most.",
        name.escape_debug()
    )))
}

/// What another list adds to this one, without what it takes away. For a list that nobody has vouched for as a whole.
///
/// Each entry on the result still has to be signed before anybody believes it. A computer that is missing in the other
/// list, or removed in it, stays.
pub fn add_keys(ours: &str, theirs: &str) -> Result<String> {
    let (mut ours, theirs) = (Keys::parse(ours)?, Keys::parse(theirs)?);
    let new = |entry: &Entry, removed: &BTreeSet<String>| {
        let public = entry.public();
        public.is_some_and(|public| !removed.contains(&public.fingerprint()))
    };
    for (name, entry) in theirs.computers {
        if new(&entry, &ours.removed) {
            match ours.computers.get_mut(&name) {
                Some(mine) if mine.same_key(&entry) => mine.proofs.extend(entry.proofs),
                Some(_) => {}
                None => {
                    ours.computers.insert(name, entry);
                }
            }
        }
    }
    let known: Vec<Entry> = ours.computers.values().cloned().collect();
    for (name, entry) in theirs.asking {
        if new(&entry, &ours.removed) && !known.iter().any(|known| known.same_key(&entry)) {
            ours.asking.entry(name).or_insert(entry);
        }
    }
    ours.text()
}

/// Puts together what two computers did to `secrets/keys.toml`. For **Get changes**. An empty text means that the file
/// isn't there.
///
/// There is nothing to ask the owner. Computers that were let in on either side stay, computers that were removed on
/// either side go, and removing wins. The result isn't trusted more than any other content of the repository: the next
/// use checks every entry. Call [`refresh`](crate::Secrets::refresh) afterwards, because each side has encrypted its
/// files for the computers it knew about.
///
/// It is an error if either side, or what comes out, is a list that nobody could [use](is_usable). An earlier one that was damaged says nothing, and
/// then whatever is on either side stays.
pub fn merge_keys(base: &str, ours: &str, theirs: &str) -> Result<String> {
    let parse = |text: &str| {
        if text.trim().is_empty() {
            Ok(Keys::default())
        } else {
            Keys::parse_within(text, LONGEST, MOST_SIGNATURES)
        }
    };
    let base = match parse(base) {
        Err(Error::Newer) => return Err(Error::Newer),
        base => base.unwrap_or_default(),
    };
    let (ours, theirs) = (parse(ours)?, parse(theirs)?);
    // Kept if both have it, or if one side added it. An entry that one side took off the list was let in again there.
    let removed: BTreeSet<String> = ours
        .removed
        .union(&theirs.removed)
        .filter(|key| {
            ours.removed.contains(*key) && theirs.removed.contains(*key)
                || !base.removed.contains(*key)
        })
        .cloned()
        .collect();
    let gone = |entry: &Entry| {
        entry
            .public()
            .is_some_and(|public| removed.contains(&public.fingerprint()))
    };

    let mut computers = merge_entries(&base.computers, &ours.computers, &theirs.computers);
    computers.retain(|_, entry| !gone(entry));
    let mut asking = merge_entries(&base.asking, &ours.asking, &theirs.asking);
    asking.retain(|_, entry| !gone(entry) && !computers.values().any(|c| c.same_key(entry)));
    let recovery = merge_entry(
        base.recovery.as_ref(),
        ours.recovery.as_ref(),
        theirs.recovery.as_ref(),
    );
    let both = Keys {
        schema: SCHEMA,
        removed,
        recovery,
        computers,
        asking,
    };
    let text = both.text()?;
    Keys::parse_within(&text, LONGEST, MOST_SIGNATURES)?;
    Ok(text)
}

/// Whether a computer could go on with this list. Everybody with the repository can damage it, or write far too much into it, and then it would open
/// nothing. One of a newer Doma is fine: that Doma can read it.
pub fn is_usable(list: &str) -> bool {
    let list = Keys::parse_within(list, LONGEST, MOST_SIGNATURES);
    matches!(list, Ok(_) | Err(Error::Newer))
}

fn merge_entries(
    base: &BTreeMap<String, Entry>,
    ours: &BTreeMap<String, Entry>,
    theirs: &BTreeMap<String, Entry>,
) -> BTreeMap<String, Entry> {
    let names: BTreeSet<&String> = ours.keys().chain(theirs.keys()).collect();
    names
        .into_iter()
        .filter_map(|name| {
            merge_entry(base.get(name), ours.get(name), theirs.get(name))
                .map(|entry| (name.clone(), entry))
        })
        .collect()
}

fn merge_entry(
    base: Option<&Entry>,
    ours: Option<&Entry>,
    theirs: Option<&Entry>,
) -> Option<Entry> {
    match (ours, theirs) {
        (Some(ours), Some(theirs)) if ours.same_key(theirs) => Some(Entry {
            proofs: ours.proofs.union(&theirs.proofs).cloned().collect(),
            formerly: ours.formerly.union(&theirs.formerly).cloned().collect(),
            ..ours.clone()
        }),
        // Two keys for one name. The side that changed it wins, and ours if both did.
        (Some(ours), Some(theirs)) => {
            let only_theirs_changed = base.is_some_and(|base| base.same_key(ours));
            Some(if only_theirs_changed { theirs } else { ours }.clone())
        }
        // Here on one side only: added there, or removed on the other.
        (Some(one), None) | (None, Some(one)) => {
            let removed = base.is_some_and(|base| base.same_key(one));
            (!removed).then(|| one.clone())
        }
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::Own;

    fn list(computers: &[(&str, &Own)], removed: &[&Own]) -> Keys {
        Keys {
            removed: removed.iter().map(|o| o.public.fingerprint()).collect(),
            computers: computers
                .iter()
                .map(|(name, own)| (name.to_string(), Entry::new(&own.public)))
                .collect(),
            ..Keys::default()
        }
    }

    fn merged(base: &Keys, ours: &Keys, theirs: &Keys) -> Keys {
        let text = |keys: &Keys| keys.text().unwrap();
        let one = merge_keys(&text(base), &text(ours), &text(theirs)).unwrap();
        Keys::parse(&one).unwrap()
    }

    #[test]
    fn it_reads_what_it_writes() {
        let (a, b) = (Own::generate(), Own::generate());
        let mut keys = list(&[("desktop", &a)], &[&b]);
        keys.recovery = Some(Entry::new(&b.public));
        keys.asking.insert("nas".into(), Entry::new(&b.public));
        let text = keys.text().unwrap();
        assert!(text.starts_with("# Which computers can read"));
        assert!(text.contains("[computers.desktop]"));
        assert_eq!(Keys::parse(&text).unwrap(), keys);
    }

    #[test]
    fn mistakes_name_the_line() {
        let text = "schema = 1\n\n[computers.nas]\nkey = \"x\"\nsinger = \"y\"\n";
        let message = Keys::parse(text).unwrap_err().to_string();
        assert!(
            message.starts_with("secrets/keys.toml:5: ") && message.contains("singer"),
            "{message}"
        );
        assert!(matches!(
            Keys::parse("schema = 2\n[new]\nthing = 1\n"),
            Err(Error::Newer)
        ));
        assert!(Keys::parse("removed = []").is_err(), "schema is required");
    }

    #[test]
    fn names_of_computers() {
        for good in ["desktop", "nas-2", "a", "Living_Room", &"x".repeat(63)] {
            assert!(check_computer(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "..",
            "a/b",
            "-a",
            "a-",
            "a b",
            "a\nb",
            "küche",
            &"x".repeat(64),
        ] {
            assert!(check_computer(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn computers_from_both_sides_stay() {
        let (a, b, c) = (Own::generate(), Own::generate(), Own::generate());
        let base = list(&[("a", &a)], &[]);
        let ours = list(&[("a", &a), ("b", &b)], &[]);
        let theirs = list(&[("a", &a), ("c", &c)], &[]);
        assert_eq!(
            merged(&base, &ours, &theirs),
            list(&[("a", &a), ("b", &b), ("c", &c)], &[])
        );
    }

    #[test]
    fn removing_wins() {
        let (a, b, new) = (Own::generate(), Own::generate(), Own::generate());
        let base = list(&[("a", &a), ("b", &b)], &[]);
        let gone = list(&[("a", &a)], &[&b]);
        // The other side renamed it in the meantime.
        let mut renamed = list(&[("a", &a), ("old", &b)], &[]);
        assert_eq!(merged(&base, &gone, &renamed), gone);
        assert_eq!(merged(&base, &renamed, &gone), gone);
        // The other side only added a signature.
        renamed = base.clone();
        let entry = renamed.computers.get_mut("b").unwrap();
        entry.proofs.insert("x".into());
        assert_eq!(merged(&base, &gone, &renamed), gone);
        // Installed again on the other side: another key, which nobody removed.
        let again = list(&[("a", &a), ("b", &new)], &[&b]);
        assert_eq!(merged(&base, &gone, &again), again);
        assert_eq!(merged(&base, &again, &gone), again);
    }

    #[test]
    fn a_request_goes_once_it_is_answered() {
        let (a, b) = (Own::generate(), Own::generate());
        let mut base = list(&[("a", &a)], &[]);
        base.asking.insert("b".into(), Entry::new(&b.public));
        let allowed = list(&[("a", &a), ("b", &b)], &[]);
        let declined = list(&[("a", &a)], &[&b]);
        assert_eq!(merged(&base, &base, &allowed), allowed);
        assert_eq!(merged(&base, &declined, &base), declined);
        assert_eq!(merged(&base, &declined, &allowed), declined);
    }

    #[test]
    fn a_file_that_is_missing_on_one_side() {
        let a = Own::generate();
        let ours = list(&[("a", &a)], &[]);
        let text = ours.text().unwrap();
        for (o, t) in [(text.as_str(), ""), ("", text.as_str())] {
            assert_eq!(Keys::parse(&merge_keys("", o, t).unwrap()).unwrap(), ours);
        }
    }
}
