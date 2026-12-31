//! What waits for a click, because nobody does so much by hand in one day. Somebody who has taken over the account at 1Password can't empty
//! Doma Keys with that, and a computer that has gone wrong can't empty 1Password.

use super::{Does, Known, Look, Work};
use doma_keys::Id;
use doma_keys::field;
use doma_keys::one_password::Many;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

const DAY: SignedDuration = SignedDuration::from_hours(24);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Much {
    DeletedThere,
    PasswordsThere,
    DeletedHere,
    PasswordsHere,
    NewHere,
}

impl Much {
    fn is_deletion(self) -> bool {
        matches!(self, Much::DeletedThere | Much::DeletedHere)
    }

    /// More than this in a day.
    fn most(self) -> usize {
        if self.is_deletion() { 10 } else { 20 }
    }
}

impl Known {
    /// Whether these are too many without a click, together with those of the last 24 hours. **A click begins a new day.** `total` is how many
    /// there are at all: of a few entries, a tenth is much.
    pub(super) fn is_much(&mut self, what: Much, ids: &[Id], total: usize, now: Timestamp) -> bool {
        let new = ids.iter().filter(|id| !self.agreed.contains(*id)).count();
        let lately = self.lately.entry(what).or_default();
        // The clock could have been wrong.
        lately.retain(|at| now.duration_since(*at).abs() < DAY);
        if new < ids.len() {
            lately.clear();
        }
        let all = lately.len() + new;
        new > 0 && (all > what.most() || what.is_deletion() && all >= 3 && all * 10 > total)
    }

    pub(super) fn did(&mut self, what: Much, id: &Id, now: Timestamp) {
        if !self.agreed.contains(id) {
            self.lately.entry(what).or_default().push(now);
        }
    }
}

impl Work {
    /// Which password is another one now, if any, and it isn't the first time.
    pub(super) fn password(&self) -> Option<Much> {
        let has_had = self.entry.common.fields.contains_key(field::PASSWORD);
        match self.does {
            Does::Merges if has_had && self.merged.takes(field::PASSWORD) => {
                Some(Much::PasswordsThere)
            }
            Does::Merges if has_had && self.merged.sends(field::PASSWORD) => {
                Some(Much::PasswordsHere)
            }
            _ => None,
        }
    }
}

impl Look<'_> {
    /// Takes out what waits for the owner. **What is new still comes.**
    pub(super) fn holds_back(&mut self, work: &mut Vec<Work>, total: usize) {
        let mut much = |what: Much, is_it: &dyn Fn(&Work) -> bool| -> Vec<Id> {
            let some = work.iter().filter(|one| is_it(one));
            let some: Vec<Id> = some.map(|one| one.id.clone()).collect();
            match self.known.is_much(what, &some, total, self.now) {
                true => some,
                false => Vec::new(),
            }
        };
        let is = |what: Much| move |one: &Work| one.password() == Some(what);
        let many = Many {
            passwords_there: much(Much::PasswordsThere, &is(Much::PasswordsThere)),
            passwords_here: much(Much::PasswordsHere, &is(Much::PasswordsHere)),
            deleted_here: much(Much::DeletedHere, &|one| one.does == Does::Archives),
            ..Many::default()
        };
        work.retain(|one| !many.all().any(|id| *id == one.id));
        self.outcome.asks = Many {
            deleted_there: std::mem::take(&mut self.outcome.asks.deleted_there),
            ..many
        };
    }
}
