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

/// So many removed keys get remembered that this computer never knew. Hundreds of computers have fewer. Without an end, everybody with the
/// repository could make that file longer with each new list, until nobody can read it any more, and then an earlier list is no help.
const MOST_REMOVED: usize = 4_000;

/// What this computer remembers. Kept next to its private key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct Memory {
    /// Fingerprints of keys that were removed. Never forgotten, so that a list from before can't bring them back.
    /// Always in the file. One that is empty was damaged, and doesn't mean that this computer knows nobody.
    pub removed: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<Entry>,
    #[serde(default)]
    pub computers: BTreeMap<String, Entry>,
}

impl Memory {
    /// Makes the file for a new key. From then on it is always there. If it is missing later, this computer has
    /// forgotten something, which is not the same as never having known anybody.
    pub fn begin(folder: &Folder, name: &str) -> Result<()> {
        if matches!(folder.look(name)?, Found::Nothing) {
            Memory::default().write(folder, name, Over::Never)?;
        }
        Ok(())
    }

    /// `None` if there is no such file.
    pub fn load(folder: &Folder, name: &str) -> Result<Option<Memory>> {
        let file = match folder.look(name)? {
            Found::Nothing => return Ok(None),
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
        Memory::parse(&text, &folder.path_of(name).display().to_string()).map(Some)
    }

    /// `name`: what a sentence calls it.
    pub fn parse(text: &str, name: &str) -> Result<Memory> {
        // Not repaired in silence: without it, this computer doesn't know whom to believe.
        toml::from_str(text).map_err(|_| {
            Error::Other(format!(
                "{name} is damaged. It says which computers this one trusts. Move it away, and then type in your \
                 recovery key."
            ))
        })
    }

    pub fn text(&self) -> Result<String> {
        let text = toml::to_string(self).map_err(|e| {
            Error::Other(format!(
                "The list of trusted computers can't be written: {e}."
            ))
        })?;
        Ok(format!(
            "# The computers that this one trusts with your secrets. Doma writes this file.\n{text}"
        ))
    }

    pub fn save(&self, folder: &Folder, name: &str) -> Result<()> {
        if Memory::load(folder, name).is_ok_and(|old| old.as_ref() == Some(self)) {
            return Ok(());
        }
        self.write(folder, name, Over::Anything)
    }

    fn write(&self, folder: &Folder, name: &str, over: Over) -> Result<()> {
        let mut draft = folder.draft(name, 0o600, 0o700)?;
        draft
            .write_all(self.text()?.as_bytes())
            .map_err(|e| Error::io(&folder.path_of(name), e))?;
        draft.place(over)?;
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
                "The key of {computer} was exchanged, and nobody has agreed to it. Somebody else may \
                 have changed your repository. Allow it only if {computer} shows this code."
            ),
            Reason::RemovedBefore => format!(
                "{computer} was removed or turned away before, and is back on the list. Allow it only if that was a \
                 mistake."
            ),
            Reason::NobodyVouches => format!(
                "{computer} is on the list, but no computer that this one trusts has let it in. Allow it only if it \
                 is yours and shows this code."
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
    /// Those among them that count only for as long as the list has them.
    pub fleeting: BTreeSet<String>,
    /// This computer is on the list, but no longer knows whom it trusts. Then it believes nobody.
    pub forgotten: bool,
}

impl Belief {
    pub fn is_removed(&self, public: &Public) -> bool {
        self.removed.contains(&public.fingerprint())
    }

    /// The owner takes this key away, so it is always remembered.
    pub fn turn_out(&mut self, public: &Public) {
        let fingerprint = public.fingerprint();
        self.fleeting.remove(&fingerprint);
        self.removed.insert(fingerprint);
    }

    /// Nobody is believed. What was removed stays removed.
    pub fn nobody(keys: &Keys, memory: &Memory) -> Belief {
        let known = memory.recovery.iter().chain(memory.computers.values());
        let known: BTreeSet<String> = known
            .filter_map(Entry::public)
            .map(|public| public.fingerprint())
            .collect();
        let mut room = MOST_REMOVED.saturating_sub(memory.removed.len());
        let is_fingerprint = |text: &str| {
            text.len() == 32
                && text
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        };
        let new = keys.removed.difference(&memory.removed);
        let fleeting = new.filter(|one| {
            let has_room = is_fingerprint(one) && room > 0;
            room -= usize::from(has_room);
            !has_room && !known.contains(*one)
        });
        Belief {
            fleeting: fleeting.cloned().collect(),
            removed: keys.removed.union(&memory.removed).cloned().collect(),
            ..Belief::default()
        }
    }

    pub fn memory(&self) -> Memory {
        Memory {
            removed: self.removed.difference(&self.fleeting).cloned().collect(),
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

    /// The key is a good one, but nothing is said about the name it has now.
    fn vouched_before(&self, signer: &Public) -> bool {
        let names = self.entry.formerly.iter();
        self.role == Role::Computer
            && names
                .filter(|name| check_computer(name).is_ok())
                .any(|name| {
                    let mut proofs = self.entry.proofs.iter();
                    proofs.any(|proof| signer.vouched(self.role, name, &self.public, proof))
                })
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
///
/// A key that was let in under an earlier name may sign, too. That is how it vouches for its own new name.
fn reach(
    candidates: &[Candidate],
    mut signers: Vec<Public>,
    known: impl Fn(&Candidate) -> bool,
    removed: &BTreeSet<String>,
) -> Vec<bool> {
    signers.retain(|signer| !removed.contains(&signer.fingerprint()));
    let mut believed = vec![false; candidates.len()];
    let mut signs = vec![false; candidates.len()];
    loop {
        let mut grew = false;
        for (i, candidate) in candidates.iter().enumerate() {
            if believed[i] || removed.contains(&candidate.public.fingerprint()) {
                continue;
            }
            let signed = signs[i];
            believed[i] = known(candidate) || signers.iter().any(|s| candidate.vouched_by(s));
            let good = believed[i] || signers.iter().any(|s| candidate.vouched_before(s));
            if good && !signs[i] {
                signs[i] = true;
                signers.push(candidate.public.clone());
            }
            grew |= believed[i] || signs[i] != signed;
        }
        if !grew {
            return believed;
        }
    }
}

/// Takes away what `others` have brought and nobody has signed whom this computer trusts. Otherwise everybody with the repository could fill the list
/// of this computer until nobody can read it any more. What was on `ours` stays.
pub(crate) fn only_signed(both: &mut Keys, ours: &Keys, belief: &Belief) {
    let signers = belief.recovery.iter().chain(belief.computers.values());
    let signers: Vec<&Public> = signers.collect();
    both.computers.retain(|name, entry| {
        let own = ours.computers.get(name);
        let own = own.filter(|own| own.same_key(entry));
        let Some(public) = entry.public() else {
            return own.is_some();
        };
        if own.is_none() && belief.computers.get(name) != Some(&public) {
            return false;
        }
        let has_signed = |name: &str, proof: &str| {
            // In capital letters, the same signature would be another one each time.
            !proof.bytes().any(|letter| letter.is_ascii_uppercase())
                && signers
                    .iter()
                    .any(|signer| signer.vouched(Role::Computer, name, &public, proof))
        };
        let mut names = std::mem::take(&mut entry.formerly);
        names.retain(|name| {
            let is_signed = || entry.proofs.iter().any(|proof| has_signed(name, proof));
            own.is_some_and(|own| own.formerly.contains(name))
                || check_computer(name).is_ok() && is_signed()
        });
        entry.proofs.retain(|proof| {
            own.is_some_and(|own| own.proofs.contains(proof))
                || has_signed(name, proof)
                || names.iter().any(|name| has_signed(name, proof))
        });
        entry.formerly = names;
        true
    });
}

/// The computers on the list that follow from the recovery key alone.
pub(crate) fn follow(
    keys: &Keys,
    recovery: &Public,
    removed: &BTreeSet<String>,
) -> BTreeMap<String, Public> {
    let candidates = candidates(keys, &mut Vec::new());
    let believed = reach(&candidates, vec![recovery.clone()], |_| false, removed);
    candidates
        .into_iter()
        .zip(believed)
        .filter(|(c, believed)| *believed && c.role == Role::Computer)
        .map(|(c, _)| (c.name.to_owned(), c.public))
        .collect()
}

/// Signs these computers where they are on the list with this very key.
///
/// The recovery key does this whenever it is there. Otherwise the chain from it to the others would hang on the one
/// computer that it once let in, and end when that one is removed.
pub(crate) fn vouch_for(
    keys: &mut Keys,
    computers: &BTreeMap<String, Public>,
    by: &crate::key::Own,
) {
    for (name, public) in computers {
        if let Some(entry) = keys.computers.get_mut(name).filter(|e| e.is(public)) {
            entry.proofs.insert(by.vouch(Role::Computer, name, public));
        }
    }
}

/// What a computer believes that is on the list and has forgotten whom it trusts. Whoever has changed the list in the
/// meantime could have signed its entry too, so nothing on it says whom to begin with.
pub(crate) fn forgotten(keys: &Keys) -> Belief {
    let mut unreadable = Vec::new();
    candidates(keys, &mut unreadable);
    Belief {
        unreadable,
        forgotten: true,
        ..Belief::nobody(keys, &Memory::default())
    }
}

/// Compares the list with what this computer remembers.
pub(crate) fn judge(keys: &Keys, memory: &Memory, me: &Public) -> Belief {
    let mut unreadable = Vec::new();
    let candidates = candidates(keys, &mut unreadable);
    let mut belief = Belief::nobody(keys, memory);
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
    let believed = reach(&candidates, signers, remembered, &belief.removed);
    belief.unreadable = unreadable;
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
    fn an_earlier_name_makes_no_new_one() {
        let mut w = world();
        // The recovery key has only signed "a". The entry says so, and nobody has signed the new name.
        let mut a = w.keys.computers.remove("a").unwrap();
        a.formerly.insert("a".into());
        w.keys.computers.insert("studio".into(), a);
        let from = &w.recovery.public;
        let follow = |keys: &Keys, removed: &BTreeSet<String>| -> Vec<String> {
            follow(keys, from, removed).into_keys().collect()
        };
        let nobody = BTreeSet::new();
        assert_eq!(follow(&w.keys, &nobody), ["b"], "its signatures count");
        let proof = w.a.vouch(Role::Computer, "studio", &w.a.public);
        let entry = w.keys.computers.get_mut("studio").unwrap();
        entry.proofs.insert(proof);
        assert_eq!(follow(&w.keys, &nobody), ["b", "studio"]);
        assert!(follow(&w.keys, &[w.a.public.fingerprint()].into()).is_empty());
        // Another key can't use the name for itself.
        let evil = Own::generate();
        let entry = w.keys.computers.get_mut("studio").unwrap();
        entry.key = evil.public.key.clone();
        entry.signer = evil.public.signer.clone();
        entry
            .proofs
            .insert(evil.vouch(Role::Computer, "studio", &evil.public));
        assert!(follow(&w.keys, &nobody).is_empty());
    }

    #[test]
    fn entries_that_make_no_sense_dont_get_in_the_way() {
        let mut w = world();
        let junk = Entry {
            key: "age1pq1nonsense".into(),
            signer: "x".into(),
            proofs: ["y".into()].into(),
            formerly: ["z\n".into()].into(),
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
