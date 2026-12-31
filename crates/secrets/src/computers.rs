//! Which computers can read the secrets: letting one in, removing one, and the recovery key.

use crate::cipher::{self, Closed};
use crate::content::{Copy, copy};
use crate::disk::{Found, Over};
use crate::key::{Own, Public, Role};
use crate::keys::{Entry, Keys, check_computer};
use crate::pair::MOST_QUESTIONS;
use crate::place::Place;
use crate::trust::{self, Belief, Doubt, Memory};
use crate::{Error, Reason, RecoveryKey, Result, Secrets};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufReader, Seek};
use std::os::unix::fs::MetadataExt;
use std::sync::OnceLock;

/// Whether this computer can read the secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum Access {
    /// This profile has no recovery key yet, and therefore no secrets. See [`Secrets::set_up`].
    NotSetUp,
    /// It can.
    Allowed {
        /// The name it has on the list.
        computer: String,
    },
    /// It has asked. Another computer has to allow it, and shows the same code.
    Asking { computer: String, code: String },
    /// It hasn't asked yet.
    NotAsked,
    /// It could once, and has to be let in again: because it was removed, or because the file is gone in which it
    /// remembers whom to trust. It can ask again, and gets a new key for that.
    Removed,
}

/// A computer that asks to read the secrets, or one on the list that this computer doesn't trust.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Asking {
    pub computer: String,
    /// The same on both screens, such as `4821 0937 5512`. Derived from the public keys, so a swapped key shows another
    /// code.
    pub code: String,
    /// The age key.
    pub public_key: String,
    /// The key that checks its signatures. Covered by the code as well.
    pub signer: String,
    pub reason: Reason,
}

/// What encrypting again has done. The paths are relative to the root of the repository, and
/// [`describe`](crate::describe) turns them into words.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Renewed {
    /// Encrypted again, for exactly the computers that should have them now.
    pub renewed: Vec<String>,
    /// Should be encrypted again, but this computer can't open them. The computer they are for can do it, or the
    /// recovery key.
    pub locked: Vec<String>,
    /// Can't be opened by anybody.
    pub damaged: Vec<String>,
    /// What a computer could read that was removed just now, whether this computer can read it or not. If it was lost
    /// or stolen, these passwords have to be changed.
    #[serde(default)]
    pub could_read: Vec<String>,
}

/// The list as it is now, and what this computer believes of it.
pub(crate) struct Book {
    pub keys: Keys,
    pub belief: Belief,
}

/// How a secret compares with the list.
enum State {
    /// Encrypted for the right computers, or none of Doma's business.
    Fine,
    Damaged,
    Outdated {
        file: File,
        /// Who can read it now, by fingerprint. Empty if the file doesn't say.
        readers: BTreeSet<String>,
        wanted: Vec<Public>,
    },
}

impl Secrets {
    /// Reads the list again. Nothing is remembered between two calls, because the file can change at any time.
    pub(crate) fn book(&self) -> Result<Book> {
        let keys = Keys::load(&self.root)?;
        let me = &self.me.public;
        let belief = match self.private.memory()? {
            None if keys.computers.values().any(|entry| entry.is(me)) => trust::forgotten(&keys),
            memory => {
                let memory = memory.unwrap_or_default();
                match self.is_pair() && !memory.knows_somebody() {
                    true => Belief::nobody(&keys, &memory),
                    false => trust::judge(&keys, &memory, me),
                }
            }
        };
        // For a computer that isn't one of the readers, the list says nothing about whom to trust.
        if belief.allowed {
            // With a full disk, everything still opens. Whoever changes the list has to write this down first ([`Secrets::save`]), and the next
            // look at it finds the same.
            let _ = self.remember(belief.memory());
        }
        Ok(Book { keys, belief })
    }

    /// Why nothing works without a list. There may be secrets that it was for.
    fn no_list(&self) -> Result<Error> {
        Ok(if self.paths()?.is_empty() {
            Error::NotSetUp
        } else {
            Error::Other(
                "secrets/keys.toml is missing, although there are secrets. Bring back an earlier version of it."
                    .into(),
            )
        })
    }

    /// The keys that were removed, as far as this computer remembers.
    fn removed(&self) -> Result<BTreeSet<String>> {
        let memory = self.private.memory()?;
        Ok(memory.unwrap_or_default().removed)
    }

    fn remember(&self, mut memory: Memory) -> Result<()> {
        // Whether this computer itself is on the list is for the list to say. Otherwise a line that somebody added by
        // mistake would lock it out for good, even after the line is gone again.
        memory.removed.remove(&self.me.public.fingerprint());
        self.private.keep_memory(&memory)
    }

    /// The same, but only if this computer can read the secrets. `what` is what the owner wants to open.
    pub(crate) fn allowed(&self, what: &str) -> Result<Book> {
        let book = self.book()?;
        if book.belief.allowed {
            Ok(book)
        } else if book.keys.is_empty() {
            Err(self.no_list()?)
        } else {
            Err(Error::NotAllowed(what.to_owned()))
        }
    }

    fn save(&self, keys: &Keys, belief: &Belief) -> Result<()> {
        // What this computer believes goes first. If the power fails in between, the list in the repository is the old
        // one, and an entry that is missing there is simply not used.
        self.remember(belief.memory())?;
        keys.save(&self.root)
    }

    /// Whether this computer can read the secrets, and what to show if it can't.
    pub fn access(&self) -> Result<Access> {
        let book = self.book()?;
        let me = &self.me.public;
        if let Some(name) = self.name(&book.belief) {
            return Ok(Access::Allowed { computer: name });
        }
        if book.keys.is_empty() {
            return Ok(Access::NotSetUp);
        }
        if book.belief.is_removed(me) || book.belief.forgotten {
            return Ok(Access::Removed);
        }
        Ok(match book.keys.asking.iter().find(|(_, e)| e.is(me)) {
            Some((name, _)) => Access::Asking {
                computer: name.clone(),
                code: self.code_of(&book.keys, name, me),
            },
            None => Access::NotAsked,
        })
    }

    /// The name of this computer on the list.
    pub(crate) fn name(&self, belief: &Belief) -> Option<String> {
        belief
            .computers
            .iter()
            .find(|(_, public)| **public == self.me.public)
            .map(|(name, _)| name.clone())
    }

    /// The names of the computers that can read the secrets, as far as this one can tell.
    pub fn computers(&self) -> Result<Vec<String>> {
        Ok(self.book()?.belief.computers.into_keys().collect())
    }

    /// Things about the secrets that the owner should know, in full sentences.
    pub fn notices(&self) -> Result<Vec<String>> {
        self.notices_and_recovery_id().map(|(notices, _)| notices)
    }

    /// The same reading of the list gives both the warnings and the public key we trust.
    /// A short fingerprint is for recognizing a key on screen, never for granting access.
    pub fn notices_and_recovery_id(&self) -> Result<(Vec<String>, Option<String>)> {
        let Book { keys, belief } = self.book()?;
        let mut notices = Vec::new();
        if keys.is_empty()
            && let error @ Error::Other(_) = self.no_list()?
        {
            notices.push(error.to_string());
        } else if belief.recovery_replaced {
            notices.push(
                "secrets/keys.toml doesn't name your recovery key any more. Somebody else may have changed the file. \
                 Doma goes on using the right key."
                    .into(),
            );
        }
        if belief.forgotten {
            notices.push(format!(
                "{} is missing. It says which computers this one trusts, so Doma opens no secrets before you type in \
                 your recovery key.",
                self.private.memory_name()
            ));
        }
        let locked = self.locked_here(&belief)?;
        if let Some((first, others)) = locked.split_first() {
            let more = match others.len() {
                0 => String::new(),
                n => format!(" and {n} more"),
            };
            notices.push(format!(
                "This computer can't open {}{more} yet. Your recovery key opens everything.",
                crate::describe(first)
            ));
        }
        if belief.allowed && belief.doubts.len() > MOST_QUESTIONS {
            notices.push(format!(
                "secrets/keys.toml has questions from {} computers. Somebody else may have written them. If yours isn't \
                 among those that you see, bring back an earlier version of the file, and ask again there.",
                belief.doubts.len()
            ));
        }
        if let Some((first, others)) = belief.unreadable.split_first() {
            let first: String = first.escape_debug().take(63).collect();
            notices.push(match others.len() {
                0 => format!(
                    "secrets/keys.toml has an entry that can't be read: {first}. Doma ignores it."
                ),
                n => format!(
                    "secrets/keys.toml has entries that can't be read: {first} and {n} more. Doma ignores them."
                ),
            });
        }
        let id = belief
            .recovery
            .map(|key| key.fingerprint()[..12].to_ascii_uppercase());
        Ok((notices, id))
    }

    /// Starts to use secrets in this profile. `recovery` opens all of them, and Doma forgets it afterwards.
    ///
    /// Do this once per profile, after the owner has written the key down and typed it back.
    pub fn set_up(&self, computer: &str, recovery: &RecoveryKey) -> Result<Renewed> {
        check_computer(computer)?;
        let mut keys = Keys::load(&self.root)?;
        if !keys.is_empty() {
            return Err(Error::AlreadySetUp);
        }
        let mut entry = Entry::new(&recovery.0.public);
        entry
            .proofs
            .insert(recovery.0.vouch(Role::Recovery, "", &recovery.0.public));
        keys.recovery = Some(entry);
        self.let_in(&mut keys, computer, &self.me.public, &recovery.0);
        keys.asking.retain(|_, entry| !entry.is(&self.me.public));
        // Whoever was trusted in another repository doesn't matter in this one. But what this computer has signed there
        // still counts, so whoever was removed has to stay out, for the computers to come as well.
        keys.removed.extend(self.removed()?);
        keys.removed.remove(&self.me.public.fingerprint());
        check_new(recovery, &keys.removed)?;
        let memory = Memory {
            removed: keys.removed.clone(),
            ..Memory::default()
        };
        let belief = trust::judge(&keys, &memory, &self.me.public);
        self.change(keys, belief, &[&self.me])
    }

    /// Asks to be let in. The result has the code for this screen. Commit and push `secrets/keys.toml` afterwards, so
    /// that the other computers see it.
    ///
    /// A computer that was removed gets a new key first. Somebody may have copied the old one.
    pub fn ask(&mut self, computer: &str) -> Result<Asking> {
        check_computer(computer)?;
        let Book { mut keys, belief } = self.book()?;
        if keys.is_empty() {
            return Err(self.no_list()?);
        }
        if belief.allowed {
            return Err(Error::Other(
                "This computer can already read your secrets.".into(),
            ));
        }
        // The others know the old key, and wouldn't ask about it.
        if belief.is_removed(&self.me.public) || belief.forgotten {
            self.renew_key()?;
        }
        // It will trust whoever lets it in, and only remembers whom not to trust.
        self.remember(Memory {
            removed: self.removed()?,
            ..Memory::default()
        })?;
        let me = &self.me.public;
        keys.asking.retain(|_, entry| !entry.is(me));
        keys.asking.insert(computer.to_owned(), Entry::new(me));
        keys.save(&self.root)?;
        Ok(Asking {
            computer: computer.to_owned(),
            code: self.code_of(&keys, computer, me),
            public_key: me.key.clone(),
            signer: me.signer.clone(),
            reason: Reason::New,
        })
    }

    fn renew_key(&mut self) -> Result<()> {
        let new = Own::generate();
        self.private.keep_key(&new)?;
        self.me = new;
        self.my_code = OnceLock::new();
        Ok(())
    }

    /// The code of this computer, which stays the same for as long as its key does. Takes a noticeable moment the first
    /// time.
    ///
    /// Show it while this computer asks, and also once it is let in: another computer that has lost track of this one,
    /// or sees another key under its name, asks the owner to compare the code again.
    pub fn code(&self) -> &str {
        self.my_code.get_or_init(|| self.me.public.code())
    }

    /// The computers that wait for an answer, with their codes. Empty while this computer can't read the secrets itself.
    ///
    /// Each code takes a noticeable moment, on purpose. Don't call this while something waits for it.
    pub fn asking(&self) -> Result<Vec<Asking>> {
        self.asking_since(|_| 0)
    }

    /// The same for whoever knows when each question came, by its number in [`Secrets::who_asks`]. A few of the newest come first, because the owner
    /// sits at a computer that has just asked.
    pub fn asking_since(&self, came: impl Fn(&str) -> u64) -> Result<Vec<Asking>> {
        let book = self.book()?;
        if !book.belief.allowed {
            return Ok(Vec::new());
        }
        let first = self.in_order(&book.belief.doubts, came);
        Ok(self.questions(&book.keys, first.into_iter().take(MOST_QUESTIONS)))
    }

    /// A number for each question that there is, also for those that nobody gets to see.
    pub fn who_asks(&self) -> Result<BTreeSet<String>> {
        let belief = self.book()?.belief;
        let doubts = belief.doubts.iter().filter(|_| belief.allowed);
        Ok(doubts.map(number_of).collect())
    }

    /// The questions about this name, with their codes. There are two at most, so however many others are on the list, none of them is left out.
    pub fn asking_as(&self, computer: &str) -> Result<Vec<Asking>> {
        let Book { keys, mut belief } = self.book()?;
        belief
            .doubts
            .retain(|doubt| belief.allowed && doubt.computer == computer);
        Ok(self.questions(&keys, belief.doubts.iter()))
    }

    fn questions<'a>(&self, keys: &Keys, doubts: impl Iterator<Item = &'a Doubt>) -> Vec<Asking> {
        let ask = |doubt: &Doubt| Asking {
            computer: doubt.computer.clone(),
            code: self.code_of(keys, &doubt.computer, &doubt.public),
            public_key: doubt.public.key.clone(),
            signer: doubt.public.signer.clone(),
            reason: doubt.reason,
        };
        doubts.map(ask).collect()
    }

    /// Whoever can write to the repository can ask as often as they like, and nothing on the list says which question is a real one. So those about a
    /// computer that this one knows come first, and what was turned away before comes last. In between are a few of the newest, so those that were
    /// there before hide nothing. After them, only this computer can say who is next. Otherwise a few well-chosen names or keys, or a few new ones
    /// each time, would always hide the real one.
    fn in_order<'a>(&self, doubts: &'a [Doubt], came: impl Fn(&str) -> u64) -> Vec<&'a Doubt> {
        let own = self
            .me
            .sign_bytes(b"os.doma secrets, order of the questions, 1");
        let secret = |doubt: &Doubt| {
            let about = format!("{own}\n{}\n{}", doubt.computer, doubt.public.fingerprint());
            <[u8; 32]>::from(Sha256::digest(about))
        };
        let is_new = |doubt: &&Doubt| matches!(doubt.reason, Reason::New | Reason::NobodyVouches);
        let mut newest: Vec<&Doubt> = doubts.iter().filter(is_new).collect();
        newest.sort_by_cached_key(|doubt| (Reverse(came(&number_of(doubt))), secret(doubt)));
        newest.truncate(MOST_QUESTIONS / 2);
        let mut order: Vec<&Doubt> = doubts.iter().collect();
        order.sort_by_cached_key(|doubt| {
            let rank = match doubt.reason {
                Reason::SameName | Reason::KeyChanged => 0,
                Reason::New | Reason::NobodyVouches => 1,
                Reason::RemovedBefore => 2,
            };
            let place = newest.iter().position(|new| new == doubt);
            (rank, place.unwrap_or(newest.len()), secret(doubt))
        });
        order
    }

    /// The request the owner has looked at, if it is still the same.
    fn find<'a>(&self, keys: &Keys, belief: &'a Belief, asking: &Asking) -> Result<&'a Doubt> {
        belief
            .doubts
            .iter()
            .find(|doubt| {
                doubt.computer == asking.computer
                    && doubt.public.key == asking.public_key
                    && doubt.public.signer == asking.signer
                    && self.code_of(keys, &doubt.computer, &doubt.public) == asking.code
            })
            .ok_or_else(|| {
                if belief.doubts.iter().any(|d| d.computer == asking.computer) {
                    Error::KeyChanged(asking.computer.clone())
                } else {
                    Error::Other(format!(
                        "{} doesn't ask to read your secrets any more.",
                        asking.computer
                    ))
                }
            })
    }

    /// Lets a computer in, after the owner has compared the code on both screens. Encrypts everything it should have
    /// again, for this computer too.
    ///
    /// Takes the request that was on the screen. If its key has changed since, nothing happens.
    pub fn allow(&self, asking: &Asking) -> Result<Renewed> {
        let Book {
            mut keys,
            mut belief,
        } = self.allowed("your secrets")?;
        let public = self.find(&keys, &belief, asking)?.public.clone();
        let name = asking.computer.as_str();
        if self.name(&belief).as_deref() == Some(name) {
            return Err(Error::Other(format!(
                "This computer is called {name} too. Give one of them another name first."
            )));
        }
        for old in [
            belief.computers.get(name).cloned(),
            keys.computers.get(name).and_then(Entry::public),
        ]
        .into_iter()
        .flatten()
        .filter(|old| *old != public)
        {
            keys.removed.insert(old.fingerprint());
            belief.turn_out(&old);
        }
        // The owner has the last word, also about a computer that was removed once.
        keys.removed.remove(&public.fingerprint());
        belief.removed.remove(&public.fingerprint());

        self.let_in(&mut keys, name, &public, &self.me);
        keys.asking
            .retain(|other, entry| other != name && !entry.is(&public));
        // One key, one name.
        belief.computers.retain(|_, known| *known != public);
        belief.computers.insert(name.to_owned(), public);
        self.change(keys, belief, &[&self.me])
    }

    /// Turns a computer away. The key is never asked about again.
    pub fn decline(&self, asking: &Asking) -> Result<Renewed> {
        let Book {
            mut keys,
            mut belief,
        } = self.allowed("your secrets")?;
        let doubt = self.find(&keys, &belief, asking)?.clone();
        keys.asking.retain(|_, entry| !entry.is(&doubt.public));
        keys.computers.retain(|_, entry| !entry.is(&doubt.public));
        // Somebody may have put this entry in the place of a good one. Put that back.
        for (name, right) in &belief.computers {
            if !keys.computers.contains_key(name) {
                self.let_in(&mut keys, name, right, &self.me);
            }
        }
        // The good one can have the same key, if only its name was changed.
        if !belief
            .computers
            .values()
            .any(|known| *known == doubt.public)
        {
            keys.removed.insert(doubt.public.fingerprint());
            belief.turn_out(&doubt.public);
        }
        self.change(keys, belief, &[&self.me])
    }

    /// Takes a computer off the list and encrypts everything again without it. A computer that isn't on the list is fine
    /// too.
    ///
    /// Tell the owner what it could read, which is in `could_read`. If the computer was lost or stolen, those passwords
    /// have to be changed. If another one asks under the same name, such as its replacement, it goes on asking.
    pub fn remove_computer(&self, computer: &str) -> Result<Renewed> {
        let Book {
            mut keys,
            mut belief,
        } = self.allowed("your secrets")?;
        let listed = keys.computers.remove(computer);
        let known = belief.computers.remove(computer);
        let mut gone: Vec<Public> = listed
            .and_then(|entry| entry.public())
            .into_iter()
            .chain(known)
            .collect();
        // Unless the same key is there under another name as well.
        gone.retain(|public| !belief.computers.values().any(|other| other == public));
        gone.iter().for_each(|public| belief.turn_out(public));
        let gone: BTreeSet<String> = gone.iter().map(Public::fingerprint).collect();
        // Before anything is encrypted again.
        let could_read = self.read_by(&gone, computer)?;
        keys.removed.extend(gone);
        belief.doubts.retain(|doubt| doubt.computer != computer);
        belief.allowed = self.name(&belief).is_some();
        Ok(Renewed {
            could_read,
            ..self.change(keys, belief, &[&self.me])?
        })
    }

    /// The secrets that somebody with one of these keys can read. If a file doesn't say who can, its place does.
    fn read_by(&self, fingerprints: &BTreeSet<String>, computer: &str) -> Result<Vec<String>> {
        let mut found = Vec::new();
        if fingerprints.is_empty() {
            return Ok(found);
        }
        for path in self.paths()? {
            let (Some(place), Found::File(file)) = (Place::parse(&path), self.root.look(&path)?)
            else {
                continue;
            };
            let Ok(readers) = cipher::readers(BufReader::new(file)) else {
                continue;
            };
            if if readers.is_empty() {
                place.computer.is_none_or(|name| name == computer)
            } else {
                !readers.is_disjoint(fingerprints)
            } {
                found.push(path);
            }
        }
        Ok(found)
    }

    /// Gives a computer another name. Its folder under `hosts/` is renamed by whoever edits the profile.
    pub fn rename_computer(&self, from: &str, to: &str) -> Result<()> {
        if let Some(keys) = self.renamed(from, to)? {
            keys.save(&self.root)?;
        }
        Ok(())
    }

    /// Prepares the registry for the same journaled change as a setup folder
    /// rename. As with save(), local trust is recorded before the public list.
    pub fn prepare_rename(&self, from: &str, to: &str) -> Result<String> {
        self.renamed(from, to)?
            .ok_or_else(|| Error::Other(format!("There is no key for {from} in this setup.")))?
            .text()
    }

    fn renamed(&self, from: &str, to: &str) -> Result<Option<Keys>> {
        check_computer(to)?;
        let Book {
            mut keys,
            mut belief,
        } = self.allowed("your secrets")?;
        if from == to {
            return Ok(None);
        }
        if belief.computers.contains_key(to) || keys.computers.contains_key(to) {
            return Err(Error::Other(format!(
                "There is a computer called {to} already."
            )));
        }
        let Some(public) = belief.computers.remove(from) else {
            // It has no key, so there is nothing to rename here.
            return Ok(None);
        };
        let old = keys.computers.remove(from).filter(|old| old.is(&public));
        self.let_in(&mut keys, to, &public, &self.me);
        // Who has let it in stays known. The recovery key may have signed nothing but the old name.
        if let (Some(old), Some(new)) = (old, keys.computers.get_mut(to)) {
            new.proofs.extend(old.proofs);
            new.formerly.extend(old.formerly);
            new.formerly.insert(from.to_owned());
            new.formerly.remove(to);
        }
        belief.computers.insert(to.to_owned(), public);
        trust::vouch_for_all(&mut keys, &belief, &self.me);
        self.remember(belief.memory())?;
        Ok(Some(keys))
    }

    /// Lets this computer in with the recovery key, without any other computer. Also opens what
    /// [`refresh`](Secrets::refresh) calls locked. If there is a computer with this name already, this one takes its
    /// place, as after a new installation.
    ///
    /// Trusts the computers that were let in by the recovery key, or by one that was, even if this computer takes the
    /// place of that one. If a computer was stolen, look at [`computers`](Secrets::computers) afterwards: it could have
    /// let in another one.
    ///
    /// The computers that the recovery key can't vouch for show up in [`asking`](Secrets::asking) afterwards. They
    /// keep what they can read already, and get nothing new before the owner allows them.
    ///
    /// The list comes last here. If the power fails before that, this computer hasn't been let in, and the owner types
    /// the key once more. Nothing else could open the rest.
    pub fn recover(&mut self, computer: &str, recovery: &RecoveryKey) -> Result<Renewed> {
        check_computer(computer)?;
        let Book { mut keys, belief } = self.book()?;
        let Some(listed) = &keys.recovery else {
            return Err(self.no_list()?);
        };
        let recovery = &recovery.0;
        if !listed.is(&recovery.public) {
            return Err(if self.opens_something(recovery)? {
                Error::Other(
                    "This key opens your secrets, but secrets/keys.toml names another one. Somebody may have changed \
                     that file. Bring back an earlier version of it."
                        .into(),
                )
            } else {
                Error::WrongRecoveryKey
            });
        }
        if belief.is_removed(&self.me.public) {
            self.renew_key()?;
        }
        // The right words are proof enough that this is the owner's recovery key. Everything else follows from it.
        let mut removed = belief.removed.clone();
        removed.remove(&recovery.public.fingerprint());
        keys.removed.remove(&recovery.public.fingerprint());
        // Before the computer goes whose place this one takes. It may be the one that has let in the others.
        let mut others = trust::follow(&keys, &recovery.public, &removed);
        if belief.allowed {
            others.extend(belief.computers.clone());
        }

        let mut memory = belief.memory();
        memory.removed.remove(&recovery.public.fingerprint());

        let me = self.me.public.clone();
        let already = self.name(&belief);
        let name = already.as_deref().unwrap_or(computer);
        if let Some(old) = keys.computers.get(name).and_then(Entry::public)
            && old != me
        {
            keys.removed.insert(old.fingerprint());
            memory.removed.insert(old.fingerprint());
        }
        // One key, one name.
        keys.computers
            .retain(|other, entry| other == name || !entry.is(&me));
        self.let_in(&mut keys, name, &me, recovery);
        keys.asking.retain(|_, entry| !entry.is(&me));
        trust::vouch_for(&mut keys, &others, recovery);

        if !belief.allowed {
            memory.computers = BTreeMap::new();
        }
        memory.recovery = Some(Entry::new(&recovery.public));
        let belief = trust::judge(&keys, &memory, &me);
        trust::vouch_for_all(&mut keys, &belief, &self.me);
        let done = self.renew(&belief, &[&self.me, recovery])?;
        self.save(&keys, &belief)?;
        Ok(done)
    }

    /// Whether a key opens any secret there is.
    fn opens_something(&self, key: &Own) -> Result<bool> {
        for path in self.paths()? {
            if let Found::File(file) = self.root.look(&path)?
                && cipher::open(&[key], BufReader::new(file)).is_ok()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Replaces the recovery key, because the old one was lost or seen by somebody. The old one opens nothing any more,
    /// apart from what is in older commits.
    pub fn change_recovery_key(&self, recovery: &RecoveryKey) -> Result<Renewed> {
        let Book {
            mut keys,
            mut belief,
        } = self.allowed("your secrets")?;
        check_new(recovery, &belief.removed)?;
        let new = &recovery.0.public;
        for old in [
            belief.recovery.clone(),
            keys.recovery.as_ref().and_then(Entry::public),
        ]
        .into_iter()
        .flatten()
        .filter(|old| old != new)
        {
            keys.removed.insert(old.fingerprint());
            belief.turn_out(&old);
        }
        belief.recovery = Some(new.clone());
        belief.recovery_replaced = true;
        // Otherwise a computer that comes in with the new key would trust nobody but this one.
        trust::vouch_for(&mut keys, &belief.computers, &recovery.0);
        self.change(keys, belief, &[&self.me])
    }

    /// Encrypts again whatever isn't encrypted for exactly the computers that should have it.
    ///
    /// Call it at every start and after **Get changes**. It finishes what a power cut has interrupted, and takes care of
    /// secrets that another computer has encrypted before it knew about a new one. It changes nothing if there is
    /// nothing to do. Before this computer was let in, it fails with [`Error::NotAllowed`], and in a profile without
    /// secrets with [`Error::NotSetUp`].
    pub fn refresh(&self) -> Result<Renewed> {
        let Book { keys, belief } = self.allowed("your secrets")?;
        self.finish(keys, belief, &[&self.me])
    }

    /// The secrets that this computer should be able to open and can't, because the one that has encrypted them didn't
    /// know or trust it. Another computer has to encrypt them again, or [`recover`](Secrets::recover) does it. Empty
    /// while this computer isn't let in at all.
    pub fn locked(&self) -> Result<Vec<String>> {
        self.locked_here(&self.book()?.belief)
    }

    fn locked_here(&self, belief: &Belief) -> Result<Vec<String>> {
        let Some(me) = self.name(belief) else {
            return Ok(Vec::new());
        };
        let mut locked = Vec::new();
        for path in self.paths()? {
            if Place::parse(&path)
                .is_some_and(|place| place.computer.is_none_or(|computer| computer == me))
                && let Found::File(file) = self.root.look(&path)?
                && let Err(Closed::ForOthers) = cipher::open(&[&self.me], BufReader::new(file))
            {
                locked.push(path);
            }
        }
        Ok(locked)
    }

    /// The secrets that [`refresh`](Secrets::refresh) would encrypt again. Commit only when this is empty: otherwise a
    /// computer that should be able to read them can't, or one that shouldn't still can. For what this computer can't
    /// open itself, see [`locked`](Secrets::locked).
    pub fn unfinished(&self) -> Result<Vec<String>> {
        let book = self.allowed("your secrets")?;
        let mine = self.me.public.fingerprint();
        let mut unfinished = Vec::new();
        for path in self.paths()? {
            if let State::Outdated { file, readers, .. } = self.state(&path, &book.belief)?
                && (readers.contains(&mine)
                    || cipher::open(&[&self.me], BufReader::new(file)).is_ok())
            {
                unfinished.push(path);
            }
        }
        Ok(unfinished)
    }

    fn let_in(&self, keys: &mut Keys, name: &str, public: &Public, by: &Own) {
        let mut entry = match keys.computers.remove(name) {
            Some(old) if old.is(public) => old,
            _ => Entry::new(public),
        };
        entry.proofs.insert(by.vouch(Role::Computer, name, public));
        keys.computers.insert(name.to_owned(), entry);
    }

    /// What another list adds to the one here, see [`add_keys`](crate::add_keys). If it has another key for a name, that one counts only if
    /// somebody vouches for it whom this computer trusts: the computer was installed again, or another one has taken its place. Nobody
    /// takes the place of this computer.
    ///
    /// Nothing gets in that nobody has signed, and a question that isn't there any more is over.
    pub fn with_added(&self, theirs: &str) -> Result<String> {
        let Book { keys: ours, belief } = self.book()?;
        let there = Keys::parse_from_others(theirs)?;
        let mut both = Keys::parse(&crate::add_keys(&ours.text()?, theirs)?)?;
        let memory = belief.memory();
        both.asking
            .retain(|name, _| there.asking.contains_key(name));
        for (name, entry) in there.computers {
            let (Some(old), Some(new)) = (
                both.computers.get(&name).and_then(Entry::public),
                entry.public(),
            ) else {
                continue;
            };
            if old == new || old == self.me.public || belief.is_removed(&new) {
                continue;
            }
            let mut tried = both.clone();
            tried.removed.insert(old.fingerprint());
            tried.computers.insert(name.clone(), entry);
            let believed = trust::judge(&tried, &memory, &self.me.public);
            if believed.computers.get(&name) == Some(&new) {
                both = tried;
            }
        }
        let belief = trust::judge(&both, &memory, &self.me.public);
        trust::only_signed(&mut both, &ours, &belief);
        both.text()
    }

    /// Only the question of this computer, out of a list with it.
    pub fn own_question(&self, list: &str) -> Result<String> {
        let mut asking = Keys::parse(list)?.asking;
        asking.retain(|_, entry| entry.is(&self.me.public));
        let keys = Keys {
            asking,
            ..Keys::default()
        };
        keys.text()
    }

    /// Finishes a change to the list. Signs whatever a computer that trusts only this one couldn't check otherwise.
    fn change(&self, mut keys: Keys, belief: Belief, with: &[&Own]) -> Result<Renewed> {
        if belief.allowed {
            trust::vouch_for_all(&mut keys, &belief, &self.me);
        }
        self.finish(keys, belief, with)
    }

    /// Writes the list and then brings every secret in line with it. In this order, because what is left over after a
    /// power cut can be told from the list.
    fn finish(&self, mut keys: Keys, belief: Belief, with: &[&Own]) -> Result<Renewed> {
        if belief.recovery_replaced
            && let Some(right) = &belief.recovery
        {
            let mut entry = Entry::new(right);
            entry
                .proofs
                .insert(self.me.vouch(Role::Recovery, "", right));
            keys.recovery = Some(entry);
            keys.removed.remove(&right.fingerprint());
        }
        self.save(&keys, &belief)?;
        self.renew(&belief, with)
    }

    /// Encrypts everything again that isn't for exactly the right computers.
    fn renew(&self, belief: &Belief, with: &[&Own]) -> Result<Renewed> {
        let mut done = Renewed::default();
        self.sweep()?;
        for path in self.paths()? {
            let (file, wanted) = match self.state(&path, belief)? {
                State::Fine => continue,
                State::Damaged => {
                    done.damaged.push(path);
                    continue;
                }
                State::Outdated { file, wanted, .. } => (file, wanted),
            };
            match self.encrypt_again(&path, file, &wanted, with)? {
                Ok(()) => done.renewed.push(path),
                Err(Closed::ForOthers) => done.locked.push(path),
                Err(Closed::Damaged) => done.damaged.push(path),
            }
        }
        Ok(done)
    }

    fn state(&self, path: &str, belief: &Belief) -> Result<State> {
        let Some(place) = Place::parse(path) else {
            return Ok(State::Fine);
        };
        let Found::File(mut file) = self.root.look(path)? else {
            return Ok(State::Fine);
        };
        let Ok(readers) = cipher::readers(BufReader::new(&file)) else {
            return Ok(State::Damaged);
        };
        let Some(mut wanted) = belief.readers(place.computer.as_deref()) else {
            // For a computer that isn't on the list, or not any more. Encrypting it for the recovery key alone would
            // take it away from its only reader.
            return Ok(State::Fine);
        };
        // Whoever can read this very content already may go on doing so while the owner thinks about it. Otherwise using
        // the recovery key once would lock out the other computers. And if a removal was taken back on one computer, the
        // others would take the secrets away again each time they get the changes.
        for doubt in &belief.doubts {
            let here = place.computer.as_ref().is_none_or(|c| *c == doubt.computer);
            if here
                && !doubt.asks
                && readers.contains(&doubt.public.fingerprint())
                && !wanted.contains(&doubt.public)
            {
                wanted.push(doubt.public.clone());
            }
        }
        if readers == cipher::fingerprints(&wanted.iter().collect::<Vec<_>>()) {
            return Ok(State::Fine);
        }
        file.rewind()
            .map_err(|e| Error::io(&self.root.path_of(path), e))?;
        Ok(State::Outdated {
            file,
            readers,
            wanted,
        })
    }

    /// The new file takes the place of the old one in one step, and only once the old one was read to its end.
    fn encrypt_again(
        &self,
        path: &str,
        file: File,
        readers: &[Public],
        with: &[&Own],
    ) -> Result<Result<(), Closed>> {
        let failed = |e| Error::io(&self.root.path_of(path), e);
        let mode = file.metadata().map_err(failed)?.mode();
        let mut content = match cipher::open(with, BufReader::new(file)) {
            Ok(content) => content,
            Err(closed) => return Ok(Err(closed)),
        };
        let draft = self.root.draft(path, 0o644 | (mode & 0o111), 0o755)?;
        let mut output =
            cipher::encrypt(&readers.iter().collect::<Vec<_>>(), draft).map_err(failed)?;
        match copy(&mut content, &mut output) {
            Ok(_) => {}
            Err(Copy::Reading(_)) => return Ok(Err(Closed::Damaged)),
            Err(Copy::Writing(e)) => return Err(failed(e)),
        }
        output.finish().map_err(failed)?.place(Over::Anything)?;
        Ok(Ok(()))
    }

    /// Removes files that a crash left behind in the folders for secrets.
    fn sweep(&self) -> Result<()> {
        for folder in self.secret_folders()? {
            for path in self.root.files(&folder)? {
                let name = path.rsplit('/').next().unwrap_or_default();
                if crate::is_leftover(name) {
                    self.root.remove(&path, &folder)?;
                }
            }
        }
        Ok(())
    }

    /// `secrets`, and the same folder of each computer.
    pub(crate) fn secret_folders(&self) -> Result<Vec<String>> {
        let mut folders = vec!["secrets".to_owned()];
        for computer in self.root.folders("hosts")? {
            if check_computer(&computer).is_ok() {
                folders.push(format!("hosts/{computer}/secrets"));
            }
        }
        Ok(folders)
    }

    /// Every secret in the repository.
    pub(crate) fn paths(&self) -> Result<Vec<String>> {
        let mut paths = Vec::new();
        for folder in self.secret_folders()? {
            paths.extend(
                self.root
                    .files(&folder)?
                    .into_iter()
                    .filter(|path| Place::parse(path).is_some()),
            );
        }
        Ok(paths)
    }
}

/// The other computers never trust a key again that was replaced, whoever signs it.
fn check_new(recovery: &RecoveryKey, removed: &BTreeSet<String>) -> Result<()> {
    if removed.contains(&recovery.0.public.fingerprint()) {
        return Err(Error::Other(
            "You have replaced this recovery key before, so nothing accepts it any more. Make a new one."
                .into(),
        ));
    }
    Ok(())
}

impl Belief {
    /// Who should be able to read a secret for this computer, or for all of them. `None` if the computer has no key.
    pub fn readers(&self, computer: Option<&str>) -> Option<Vec<Public>> {
        let mut readers: Vec<Public> = match computer {
            Some(name) => vec![self.computers.get(name)?.clone()],
            None => self.computers.values().cloned().collect(),
        };
        readers.push(self.recovery.clone()?);
        Some(readers)
    }
}

/// The same computer with another key is another question.
fn number_of(doubt: &Doubt) -> String {
    let about = format!("{}\n{}", doubt.computer, doubt.public.fingerprint());
    hex::encode(&Sha256::digest(about)[..8])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InMemory;
    use std::sync::Arc;

    fn doubt(computer: String, reason: Reason) -> Doubt {
        let public = Own::generate().public;
        Doubt {
            computer,
            public,
            reason,
            asks: true,
        }
    }

    /// Eight false questions were enough to hide each real one, on every computer, by names that come first.
    #[test]
    fn nobody_else_can_say_which_questions_come_first() {
        let mut doubts: Vec<Doubt> = (0..8)
            .map(|at| doubt(format!("a{at}"), Reason::New))
            .collect();
        doubts.push(doubt("new-laptop".into(), Reason::New));
        let mut shown = 0;
        for _ in 0..64 {
            let root = tempfile::tempdir().unwrap();
            let one = Secrets::open_with(root.path(), Arc::new(InMemory::default())).unwrap();
            let order = one.in_order(&doubts, |_| 0);
            assert_eq!(order, one.in_order(&doubts, |_| 0), "the same each time");
            let first = &order[..MOST_QUESTIONS];
            shown += usize::from(first.iter().any(|doubt| doubt.computer == "new-laptop"));
        }
        // Eight of nine on average.
        assert!(shown > 32, "{shown} of 64");

        doubts.push(doubt("b".into(), Reason::RemovedBefore));
        doubts.push(doubt("z".into(), Reason::SameName));
        let root = tempfile::tempdir().unwrap();
        let one = Secrets::open_with(root.path(), Arc::new(InMemory::default())).unwrap();
        let order = one.in_order(&doubts, |_| 0);
        assert_eq!((&*order[0].computer, &*order[10].computer), ("z", "b"));
        // Neither of these ranks changes with the time, and the newest one of the others is the next.
        let last = number_of(&doubts[3]);
        let order = one.in_order(&doubts, |number| u64::from(number == last));
        let names = [0, 1, 10].map(|at| &*order[at].computer);
        assert_eq!(names, ["z", "a3", "b"]);
    }
}
