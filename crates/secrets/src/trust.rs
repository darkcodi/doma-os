//! What to believe of `secrets/keys.toml`.
//!
//! Anybody who can write to the repository can write to that list. Each computer therefore remembers, outside the
//! repository, which keys it believes in. Another entry only counts if one of those keys has signed it. Whatever is
//! left is a doubt, which the owner gets to see and nothing is encrypted for.

use crate::disk::{Folder, Found, Over};
use crate::key::{Public, Role};
use crate::keys::{Entry, Keys, check_computer};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};

/// What this computer remembers. Kept next to its private key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct Memory {
    /// Fingerprints of keys that were removed. Never forgotten, so that a list from before can't bring them back.
    #[serde(default)]
    pub removed: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<Entry>,
    #[serde(default)]
    pub computers: BTreeMap<String, Entry>,
}

impl Memory {
    pub fn load(folder: &Folder, name: &str) -> Result<Memory> {
        let file = match folder.look(name)? {
            Found::Nothing => return Ok(Memory::default()),
            Found::File(file) => file,
            _ => {
                return Err(Error::Other(format!(
                    "{} has to be an ordinary file.",
                    folder.path_of(name).display()
                )));
            }
        };
        let mut text = String::new();
        file.take(1 << 20)
            .read_to_string(&mut text)
            .map_err(|e| Error::io(&folder.path_of(name), e))?;
        // Not repaired in silence: without it, this computer would believe the next list it sees.
        toml::from_str(&text).map_err(|_| {
            Error::Other(format!(
                "{} is damaged. It says which computers this one trusts. Move it away, and Doma asks you again.",
                folder.path_of(name).display()
            ))
        })
    }

    pub fn save(&self, folder: &Folder, name: &str) -> Result<()> {
        if Memory::load(folder, name).is_ok_and(|old| old == *self) {
            return Ok(());
        }
        let text = toml::to_string(self)
            .map_err(|e| Error::Other(format!("{name} can't be written: {e}.")))?;
        let mut draft = folder.draft(name, 0o600, 0o700)?;
        draft
            .write_all(
                format!("# The computers that this one trusts with your secrets. Doma writes this file.\n{text}")
                    .as_bytes(),
            )
            .map_err(|e| Error::io(&folder.path_of(name), e))?;
        draft.place(Over::Anything)?;
        Ok(())
    }

    /// Whether this computer was ever let in. Until then there is nothing to go by.
    pub fn knows_somebody(&self) -> bool {
        self.recovery.is_some() || !self.computers.is_empty()
    }
}

/// Why the owner is asked about a computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    /// A computer asks to be let in.
    New,
    /// A computer asks, and there is one with this name already. Fine if it was installed again or replaced.
    SameName,
    /// The key of a computer you know isn't the one it had, and no computer of yours vouches for the new one.
    KeyChanged,
    /// This key was removed or declined before.
    RemovedBefore,
    /// It is on the list, but no computer that this one trusts has let it in.
    NobodyVouches,
}

impl Reason {
    /// The same in a full sentence, for the question on the screen.
    pub fn explain(self, computer: &str) -> String {
        match self {
            Reason::New => format!("{computer} asks to read your secrets."),
            Reason::SameName => format!(
                "{computer} asks to read your secrets. You have a computer with this name already. Allow it only if \
                 you have installed that one again, or if this one takes its place."
            ),
            Reason::KeyChanged => format!(
                "The key of {computer} was exchanged, and none of your computers has agreed to it. Somebody else may \
                 have changed your repository."
            ),
            Reason::RemovedBefore => {
                format!("{computer} was removed or turned away before, and is back on the list.")
            }
            Reason::NobodyVouches => format!(
                "{computer} is on the list, but no computer that this one trusts has let it in. Allow it only if it \
                 is yours."
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Doubt {
    pub computer: String,
    pub public: Public,
    pub reason: Reason,
    /// It only asks, and isn't on the list of readers.
    pub asks: bool,
}

/// What this computer believes.
#[derive(Debug, Clone, Default)]
pub(crate) struct Belief {
    /// Whether this computer is one of the readers.
    pub allowed: bool,
    pub recovery: Option<Public>,
    pub computers: BTreeMap<String, Public>,
    pub doubts: Vec<Doubt>,
    /// The list names another recovery key than the right one.
    pub recovery_replaced: bool,
    /// Entries that can't be read at all.
    pub unreadable: Vec<String>,
    pub removed: BTreeSet<String>,
}

impl Belief {
    pub fn is_removed(&self, public: &Public) -> bool {
        self.removed.contains(&public.fingerprint())
    }

    pub fn memory(&self) -> Memory {
        Memory {
            removed: self.removed.clone(),
            recovery: self.recovery.as_ref().map(Entry::new),
            computers: self
                .computers
                .iter()
                .map(|(name, public)| (name.clone(), Entry::new(public)))
                .collect(),
        }
    }
}

struct Candidate<'a> {
    role: Role,
    name: &'a str,
    entry: &'a Entry,
    public: Public,
}

impl Candidate<'_> {
    fn vouched_by(&self, signer: &Public) -> bool {
        self.entry
            .proofs
            .iter()
            .any(|proof| signer.vouched(self.role, self.name, &self.public, proof))
    }
}

/// Everything on the list that is well-formed. Names of the rest go to `unreadable`.
fn candidates<'a>(keys: &'a Keys, unreadable: &mut Vec<String>) -> Vec<Candidate<'a>> {
    let recovery = keys.recovery.iter().map(|e| (Role::Recovery, "", e));
    let computers = keys
        .computers
        .iter()
        .map(|(name, e)| (Role::Computer, name.as_str(), e));
    recovery
        .chain(computers)
        .filter_map(|(role, name, entry)| {
            let named = role == Role::Recovery || check_computer(name).is_ok();
            match entry.public().filter(|_| named) {
                Some(public) => Some(Candidate {
                    role,
                    name,
                    entry,
                    public,
                }),
                None => {
                    unreadable.push(if role == Role::Recovery {
                        "recovery".into()
                    } else {
                        name.to_owned()
                    });
                    None
                }
            }
        })
        .collect()
}

/// Which candidates follow from these signers, directly or through one another. `known` are believed without a proof.
fn reach(
    candidates: &[Candidate],
    mut signers: Vec<Public>,
    known: impl Fn(&Candidate) -> bool,
    removed: &BTreeSet<String>,
) -> Vec<bool> {
    signers.retain(|signer| !removed.contains(&signer.fingerprint()));
    let mut believed = vec![false; candidates.len()];
    loop {
        let mut grew = false;
        for (i, candidate) in candidates.iter().enumerate() {
            if believed[i] || removed.contains(&candidate.public.fingerprint()) {
                continue;
            }
            if known(candidate) || signers.iter().any(|s| candidate.vouched_by(s)) {
                believed[i] = true;
                signers.push(candidate.public.clone());
                grew = true;
            }
        }
        if !grew {
            return believed;
        }
    }
}

/// Compares the list with what this computer remembers.
pub(crate) fn judge(keys: &Keys, memory: &Memory, me: &Public) -> Belief {
    let mut unreadable = Vec::new();
    let candidates = candidates(keys, &mut unreadable);
    let removed: BTreeSet<String> = keys.removed.union(&memory.removed).cloned().collect();
    let remembered = |c: &Candidate| match c.role {
        Role::Recovery => memory.recovery.as_ref().is_some_and(|e| e.is(&c.public)),
        Role::Computer => memory
            .computers
            .get(c.name)
            .is_some_and(|e| e.is(&c.public)),
    };

    let signers: Vec<Public> = if memory.knows_somebody() {
        memory
            .recovery
            .iter()
            .chain(memory.computers.values())
            .filter_map(Entry::public)
            .collect()
    } else {
        // Just let in. The one that did it is the first to be trusted, and only what follows from it.
        let mine = candidates
            .iter()
            .find(|c| c.role == Role::Computer && c.public == *me);
        mine.and_then(|mine| candidates.iter().find(|c| mine.vouched_by(&c.public)))
            .map(|voucher| voucher.public.clone())
            .into_iter()
            .collect()
    };
    let believed = reach(&candidates, signers, remembered, &removed);

    let mut belief = Belief {
        unreadable,
        removed,
        ..Belief::default()
    };
    for (candidate, believed) in candidates.iter().zip(believed) {
        if !believed {
            continue;
        }
        let public = candidate.public.clone();
        match candidate.role {
            Role::Recovery => belief.recovery = Some(public),
            Role::Computer => {
                belief.allowed |= public == *me;
                belief.computers.insert(candidate.name.to_owned(), public);
            }
        }
    }

    // A key that somebody exchanged on the list is still the right one for this computer.
    // That goes for the recovery key even if the list calls it removed, because whoever really replaces it puts a signed
    // one in its place.
    if belief.recovery.is_none()
        && let Some(right) = memory.recovery.as_ref().and_then(Entry::public)
        && !memory.removed.contains(&right.fingerprint())
    {
        belief.removed.remove(&right.fingerprint());
        belief.recovery = Some(right);
        belief.recovery_replaced = true;
    }
    for (name, entry) in &memory.computers {
        let Some(right) = entry.public() else {
            continue;
        };
        let elsewhere = belief.computers.values().any(|public| *public == right);
        let listed = keys.computers.contains_key(name)
            || keys.computers.values().any(|entry| entry.is(&right));
        if listed
            && !elsewhere
            && !belief.computers.contains_key(name)
            && !belief.is_removed(&right)
        {
            belief.allowed |= right == *me;
            belief.computers.insert(name.clone(), right);
        }
    }

    for candidate in &candidates {
        let (name, public) = (candidate.name, &candidate.public);
        if candidate.role == Role::Recovery || belief.computers.get(name) == Some(public) {
            continue;
        }
        let reason = if belief.is_removed(public) {
            Reason::RemovedBefore
        } else if belief.computers.contains_key(name) {
            Reason::KeyChanged
        } else {
            Reason::NobodyVouches
        };
        belief.doubts.push(Doubt {
            computer: name.to_owned(),
            public: public.clone(),
            reason,
            asks: false,
        });
    }
    for (name, entry) in &keys.asking {
        let Some(public) = entry.public().filter(|_| check_computer(name).is_ok()) else {
            belief.unreadable.push(name.clone());
            continue;
        };
        if belief.computers.values().any(|known| *known == public) {
            continue;
        }
        let reason = if belief.is_removed(&public) {
            Reason::RemovedBefore
        } else if belief.computers.contains_key(name) {
            Reason::SameName
        } else {
            Reason::New
        };
        belief.doubts.push(Doubt {
            computer: name.clone(),
            public,
            reason,
            asks: true,
        });
    }
    belief
}

/// Signs what a computer needs to know that only trusts `me`, such as the one that `me` is about to let in.
///
/// Without this, removing the computer that once let in all others would leave entries that nobody new can check.
pub(crate) fn vouch_for_all(keys: &mut Keys, belief: &Belief, me: &crate::key::Own) {
    let missing: Vec<(Role, String, Public)> = {
        let candidates = candidates(keys, &mut Vec::new());
        let believed = reach(
            &candidates,
            vec![me.public.clone()],
            |_| false,
            &belief.removed,
        );
        candidates
            .into_iter()
            .zip(believed)
            .filter(|(c, reached)| {
                !reached
                    && match c.role {
                        Role::Recovery => belief.recovery.as_ref() == Some(&c.public),
                        Role::Computer => belief.computers.get(c.name) == Some(&c.public),
                    }
            })
            .map(|(c, _)| (c.role, c.name.to_owned(), c.public))
            .collect()
    };
    for (role, name, public) in missing {
        let proof = me.vouch(role, &name, &public);
        let entry = match role {
            Role::Recovery => keys.recovery.as_mut(),
            Role::Computer => keys.computers.get_mut(&name),
        };
        if let Some(entry) = entry {
            entry.proofs.insert(proof);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::Own;

    /// A recovery key, the computers a and b that it follows to, and a's list.
    struct World {
        recovery: Own,
        a: Own,
        b: Own,
        keys: Keys,
    }

    fn entry(public: &Public, role: Role, name: &str, by: &[&Own]) -> Entry {
        Entry {
            proofs: by.iter().map(|o| o.vouch(role, name, public)).collect(),
            ..Entry::new(public)
        }
    }

    fn world() -> World {
        let (recovery, a, b) = (Own::generate(), Own::generate(), Own::generate());
        let mut keys = Keys {
            recovery: Some(entry(&recovery.public, Role::Recovery, "", &[&recovery])),
            ..Keys::default()
        };
        let computer = |own: &Own, name, by| entry(&own.public, Role::Computer, name, &[by]);
        keys.computers
            .insert("a".into(), computer(&a, "a", &recovery));
        keys.computers.insert("b".into(), computer(&b, "b", &a));
        // As a does when it lets b in.
        let belief = judge(&keys, &Memory::default(), &a.public);
        vouch_for_all(&mut keys, &belief, &a);
        World {
            recovery,
            a,
            b,
            keys,
        }
    }

    fn names(belief: &Belief) -> Vec<&str> {
        belief.computers.keys().map(String::as_str).collect()
    }

    #[test]
    fn a_chain_of_signatures_is_believed() {
        let w = world();
        for me in [&w.a, &w.b] {
            let belief = judge(&w.keys, &Memory::default(), &me.public);
            assert!(belief.allowed);
            assert_eq!(belief.recovery, Some(w.recovery.public.clone()));
            assert!(belief.computers.contains_key("b"));
            assert!(!belief.recovery_replaced);
        }
    }

    #[test]
    fn a_new_computer_can_check_everything_its_sponsor_believes() {
        let mut w = world();
        // b trusts all of this, but a new computer that only trusts b can't know that yet.
        let belief = judge(
            &w.keys,
            &judge(&w.keys, &Memory::default(), &w.a.public).memory(),
            &w.b.public,
        );
        assert_eq!(names(&belief), ["a", "b"]);
        let c = Own::generate();
        w.keys
            .computers
            .insert("c".into(), entry(&c.public, Role::Computer, "c", &[&w.b]));
        vouch_for_all(&mut w.keys, &belief, &w.b);
        let seen = judge(&w.keys, &Memory::default(), &c.public);
        assert_eq!(names(&seen), ["a", "b", "c"]);
        assert_eq!(seen.recovery, Some(w.recovery.public.clone()));
        assert!(seen.doubts.is_empty() && !seen.recovery_replaced);
    }

    #[test]
    fn a_swapped_key_is_a_doubt_and_the_right_one_stays() {
        let mut w = world();
        let memory = judge(&w.keys, &Memory::default(), &w.a.public).memory();
        let evil = Own::generate();
        // With the old signature, without one, and with one of its own.
        for by in [None, Some(&evil)] {
            let old = w.keys.computers["b"].proofs.clone();
            let mut swapped = Entry::new(&evil.public);
            swapped.proofs = old;
            if let Some(by) = by {
                swapped.proofs = [by.vouch(Role::Computer, "b", &evil.public)].into();
            }
            w.keys.computers.insert("b".into(), swapped);
            let belief = judge(&w.keys, &memory, &w.a.public);
            assert_eq!(belief.computers["b"], w.b.public);
            assert_eq!(belief.doubts.len(), 1);
            assert_eq!(belief.doubts[0].public, evil.public);
            assert_eq!(belief.doubts[0].reason, Reason::KeyChanged);
        }
    }

    #[test]
    fn half_a_swapped_key_is_no_better() {
        // The age key of an attacker with the signer of a computer, and the other way round.
        let mut w = world();
        let memory = judge(&w.keys, &Memory::default(), &w.a.public).memory();
        let evil = Own::generate();
        for (key, signer) in [
            (&evil.public.key, &w.b.public.signer),
            (&w.b.public.key, &evil.public.signer),
        ] {
            let entry = w.keys.computers.get_mut("b").unwrap();
            entry.key = key.clone();
            entry.signer = signer.clone();
            let belief = judge(&w.keys, &memory, &w.a.public);
            assert_eq!(belief.computers["b"], w.b.public);
            assert_eq!(belief.doubts[0].reason, Reason::KeyChanged);
        }
    }

    #[test]
    fn a_swapped_recovery_key_is_noticed() {
        let mut w = world();
        let memory = judge(&w.keys, &Memory::default(), &w.a.public).memory();
        let evil = Own::generate();
        w.keys.recovery = Some(entry(&evil.public, Role::Recovery, "", &[&evil]));
        let belief = judge(&w.keys, &memory, &w.a.public);
        assert_eq!(belief.recovery, Some(w.recovery.public.clone()));
        assert!(belief.recovery_replaced);
        w.keys.recovery = None;
        assert!(judge(&w.keys, &memory, &w.a.public).recovery_replaced);
        // Calling the right one removed doesn't help either.
        w.keys.removed.insert(w.recovery.public.fingerprint());
        let belief = judge(&w.keys, &memory, &w.a.public);
        assert_eq!(belief.recovery, Some(w.recovery.public.clone()));
        assert!(belief.memory().removed.is_empty());
    }

    #[test]
    fn a_recovery_key_that_one_of_us_replaced_is_believed() {
        let mut w = world();
        let memory = judge(&w.keys, &Memory::default(), &w.a.public).memory();
        let new = Own::generate();
        w.keys.recovery = Some(entry(&new.public, Role::Recovery, "", &[&w.b]));
        let belief = judge(&w.keys, &memory, &w.a.public);
        assert_eq!(belief.recovery, Some(new.public));
        assert!(!belief.recovery_replaced);
    }

    #[test]
    fn a_computer_that_somebody_wrote_into_the_list_is_a_doubt() {
        let mut w = world();
        let memory = judge(&w.keys, &Memory::default(), &w.a.public).memory();
        let evil = Own::generate();
        w.keys.computers.insert(
            "nas".into(),
            entry(&evil.public, Role::Computer, "nas", &[&evil]),
        );
        for memory in [memory, Memory::default()] {
            let belief = judge(&w.keys, &memory, &w.a.public);
            assert!(!belief.computers.contains_key("nas"));
            assert_eq!(belief.doubts[0].reason, Reason::NobodyVouches);
        }
    }

    #[test]
    fn a_removed_computer_stays_out_even_with_the_old_list() {
        let w = world();
        let memory = judge(&w.keys, &Memory::default(), &w.a.public).memory();
        let mut after = w.keys.clone();
        after.computers.remove("b");
        after.removed.insert(w.b.public.fingerprint());
        let belief = judge(&after, &memory, &w.a.public);
        assert_eq!(names(&belief), ["a"]);
        // Somebody puts the whole list from before back, with every signature in order.
        let belief = judge(&w.keys, &belief.memory(), &w.a.public);
        assert_eq!(names(&belief), ["a"]);
        assert_eq!(belief.doubts[0].reason, Reason::RemovedBefore);
        // And what the removed one signs doesn't count any more.
        let friend = Own::generate();
        after.computers.insert(
            "friend".into(),
            entry(&friend.public, Role::Computer, "friend", &[&w.b]),
        );
        let belief = judge(&after, &belief.memory(), &w.a.public);
        assert_eq!(names(&belief), ["a"]);
        assert_eq!(belief.doubts[0].reason, Reason::NobodyVouches);
    }

    #[test]
    fn a_name_can_change_only_with_a_signature() {
        let mut w = world();
        let memory = judge(&w.keys, &Memory::default(), &w.a.public).memory();
        let b = w.keys.computers.remove("b").unwrap();
        w.keys.computers.insert("desktop".into(), b);
        let belief = judge(&w.keys, &memory, &w.a.public);
        assert_eq!(names(&belief), ["a", "b"], "the name it had still counts");
        assert_eq!(belief.doubts[0].computer, "desktop");

        w.keys.computers.insert(
            "desktop".into(),
            entry(&w.b.public, Role::Computer, "desktop", &[&w.b]),
        );
        let belief = judge(&w.keys, &memory, &w.a.public);
        assert_eq!(names(&belief), ["a", "desktop"]);
        assert!(belief.doubts.is_empty());
    }

    #[test]
    fn entries_that_make_no_sense_dont_get_in_the_way() {
        let mut w = world();
        let junk = Entry {
            key: "age1pq1nonsense".into(),
            signer: "x".into(),
            proofs: ["y".into()].into(),
        };
        let real = w.keys.computers["b"].clone();
        w.keys.computers.insert("junk".into(), junk.clone());
        w.keys.computers.insert("../../etc".into(), real);
        w.keys.asking.insert("ask".into(), junk);
        let belief = judge(&w.keys, &Memory::default(), &w.a.public);
        assert!(belief.allowed);
        assert_eq!(names(&belief), ["a", "b"]);
        assert_eq!(belief.unreadable, ["../../etc", "junk", "ask"]);
    }

    #[test]
    fn nobody_is_believed_before_this_computer_is_let_in() {
        let w = world();
        let me = Own::generate();
        let belief = judge(&w.keys, &Memory::default(), &me.public);
        assert!(!belief.allowed);
        assert!(belief.computers.is_empty() && belief.recovery.is_none());
        // An entry for me that nobody signed changes nothing.
        let mut keys = w.keys.clone();
        keys.computers.insert("me".into(), Entry::new(&me.public));
        assert!(!judge(&keys, &Memory::default(), &me.public).allowed);
    }
}
