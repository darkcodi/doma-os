//! Letting a computer in, when it has to know as well who lets it in. For Doma Keys.
//!
//! [`Public::code`](crate::key::Public::code) says which computer asks. For the profile that is enough, because a computer that comes in there
//! only reads. In Doma Keys it also seals everything that it has for whoever has let it in. Somebody with the repository could answer its
//! question before the owner does, with a list, a recovery key and a computer of their own.
//!
//! So this code covers both sides: the computer that asks, and the recovery key and the computers that it asks. The owner says on **both**
//! screens that the digits are the same. A new computer believes nobody before that, and afterwards only what follows from that recovery key.

use crate::drawer::Private;
use crate::key::{Public, slow_digits};
use crate::keys::{Entry, Keys};
use crate::trust::{self, Belief, Memory};
use crate::{Error, Result, Secrets};
use sha2::{Digest, Sha256};
use std::sync::{Mutex, PoisonError};

/// So many questions are shown at once. Somebody with the repository could write hundreds, and each code takes a moment.
pub(crate) const MOST_QUESTIONS: usize = 8;

/// The last codes that were worked out. A window asks for them again each time that something happens.
#[derive(Default)]
pub(crate) struct Codes(Mutex<Vec<([u8; 32], String)>>);

impl Codes {
    fn of(&self, about: &str) -> String {
        let input: [u8; 32] = Sha256::digest(about).into();
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, code)) = known.iter().find(|(known, _)| *known == input) {
            return code.clone();
        }
        let code = slow_digits(about, b"os.doma secrets, code for both, 1");
        known.truncate(MOST_QUESTIONS - 1);
        known.insert(0, (input, code.clone()));
        code
    }
}

/// The recovery key on a list, and the computers that follow from it.
fn circle(keys: &Keys) -> Option<(Public, Vec<(String, Public)>)> {
    let recovery = keys.recovery.as_ref().and_then(Entry::public)?;
    let computers = trust::follow(keys, &recovery, &keys.removed);
    Some((recovery, computers.into_iter().collect()))
}

impl Secrets {
    /// Whether both sides have to say yes here.
    pub(crate) fn is_pair(&self) -> bool {
        matches!(self.private, Private::Drawer(_))
    }

    /// What a computer believes that nobody has let in yet: nothing.
    pub(crate) fn nobody(keys: &Keys, memory: &Memory) -> Belief {
        Belief {
            removed: keys.removed.union(&memory.removed).cloned().collect(),
            ..Belief::default()
        }
    }

    /// The code for both screens while `public` asks under this name.
    pub(crate) fn code_of(&self, keys: &Keys, name: &str, public: &Public) -> String {
        match circle(keys).filter(|_| self.is_pair()) {
            Some((recovery, computers)) => {
                let mut about = format!("{name}\n{}\n{}\n", public.key, public.signer);
                about += &format!("{}\n{}\n", recovery.key, recovery.signer);
                // It takes the place of one with the same name, which is gone from the list afterwards.
                for (other, one) in computers {
                    if other != name && one != *public {
                        about += &format!("{other}\n{}\n{}\n", one.key, one.signer);
                    }
                }
                self.codes.of(&about)
            }
            None if *public == self.me.public => self.code().to_owned(),
            None => public.code(),
        }
    }

    /// Whether a computer that knows nothing but the recovery key believes this one, also after `gone` has left the list.
    pub fn follows_without(&self, gone: &str) -> Result<bool> {
        let mut keys = self.book()?.keys;
        if let Some(old) = keys.computers.remove(gone).and_then(|entry| entry.public()) {
            keys.removed.insert(old.fingerprint());
        }
        let computers = circle(&keys).map(|(_, computers)| computers);
        Ok(computers
            .unwrap_or_default()
            .iter()
            .any(|(_, one)| *one == self.me.public))
    }

    /// Another computer has let this one in on this list, and its recovery key vouches for that: the code that both screens have shown if
    /// nobody was in between. Changes nothing and believes nothing yet, see [`Secrets::believe`].
    pub fn let_in_with(&self, list: &str) -> Result<Option<String>> {
        let keys = Keys::parse_from_others(list)?;
        let computers = circle(&keys)
            .map(|(_, computers)| computers)
            .unwrap_or_default();
        let me = computers.iter().find(|(_, one)| *one == self.me.public);
        Ok(me.map(|(name, _)| self.code_of(&keys, name, &self.me.public)))
    }

    /// Whether this computer is one of those on this list, as far as it believes that.
    pub fn is_in(&self, list: &str) -> Result<bool> {
        let memory = self.private.memory()?.unwrap_or_default();
        let keys = Keys::parse_from_others(list)?;
        let believes = memory.knows_somebody() || !self.is_pair();
        Ok(believes && trust::judge(&keys, &memory, &self.me.public).allowed)
    }

    /// The owner has seen that both screens show the same code. From now on this computer believes the recovery key on this list, and whoever
    /// follows from it.
    pub fn believe(&self, list: &str) -> Result<()> {
        let recovery = Keys::parse(list)?.recovery.ok_or(Error::NotSetUp)?;
        let memory = self.private.memory()?.unwrap_or_default();
        self.private.keep_memory(&Memory {
            removed: memory.removed,
            recovery: Some(recovery),
            ..Memory::default()
        })
    }
}
