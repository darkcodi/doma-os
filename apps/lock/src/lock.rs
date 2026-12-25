//! The lock screen: a [`Card`] in front of a session that is out of sight.

use crate::card::{Attempt, Card, Do as Next, Note, wrong};
use crate::layouts::Layouts;
use crate::person::Person;
use crate::secret::Secret;
use crate::talk::Say;

/// What has to happen next.
#[derive(Debug, PartialEq)]
pub enum Do {
    /// Start `doma-check-password`.
    Begin(Attempt),
    Answer(Attempt, Secret),
    /// End it.
    Stop(Attempt),
    /// Ask the compositor to show the session again, and end. **The only way out of the lock screen.**
    Open,
}

#[derive(Debug)]
pub struct Lock {
    pub card: Card,
    pub person: Person,
    /// What this computer is called, if anybody knows.
    pub computer: Option<String>,
    pub layouts: Layouts,
    pub caps_lock: bool,
    asleep: bool,
}

impl Lock {
    pub fn new(person: Person, computer: Option<String>, layouts: Layouts) -> Lock {
        Lock {
            card: Card::default(),
            person,
            computer,
            layouts,
            caps_lock: false,
            asleep: false,
        }
    }

    pub fn typing(&mut self, text: Secret) {
        self.card.typing(text);
    }

    pub fn submit(&mut self) -> Vec<Do> {
        if self.asleep {
            return vec![];
        }
        let next = self.card.submit();
        self.follow(next)
    }

    pub fn cancel(&mut self) -> Vec<Do> {
        let next = self.card.cancel();
        self.follow(next)
    }

    pub fn hear(&mut self, attempt: Attempt, say: Say) -> Vec<Do> {
        let next = self.card.hear(attempt, say);
        self.follow(next)
    }

    pub fn took_too_long(&mut self, turn: u64) -> Vec<Do> {
        let next = self.card.took_too_long(turn);
        self.follow(next)
    }

    /// The computer is about to sleep.
    ///
    /// An attempt that is under way ends here. Otherwise its yes could arrive in the last moment before sleep, and whoever wakes
    /// the computer up would find it open.
    pub fn falls_asleep(&mut self) -> Vec<Do> {
        self.asleep = true;
        let next = self.card.forget(None);
        self.follow(next)
    }

    pub fn wakes_up(&mut self) {
        self.asleep = false;
    }

    /// `doma-check-password` can't be started or is gone.
    pub fn no_checker(&mut self, attempt: Attempt, why: &str) -> Vec<Do> {
        self.hear(attempt, Say::Failed { text: why.into() })
    }

    fn follow(&mut self, next: Vec<Next>) -> Vec<Do> {
        next.into_iter()
            .map(|next| match next {
                Next::Begin(attempt) => Do::Begin(attempt),
                Next::Answer(attempt, secret) => Do::Answer(attempt, secret),
                Next::Stop(attempt) => Do::Stop(attempt),
                Next::Granted => Do::Open,
            })
            .collect()
    }
}

/// When the compositor turns the lock screen away, which it does if another one is there already.
pub fn turned_away() -> Option<Note> {
    wrong("Another lock screen is there already.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock() -> Lock {
        Lock::new(
            Person::new("ana", Some("Ana")),
            Some("desktop".into()),
            Layouts::default(),
        )
    }

    fn begun(lock: &mut Lock, password: &str) -> Attempt {
        lock.typing(Secret::new(password));
        match lock.submit()[..] {
            [Do::Begin(attempt)] => attempt,
            ref other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_yes_opens_the_session() {
        let mut lock = lock();
        let attempt = begun(&mut lock, "amber");
        assert_eq!(lock.hear(attempt, Say::Granted), [Do::Open]);
        assert_eq!(lock.hear(attempt, Say::Granted), []);
    }

    #[test]
    fn a_yes_that_arrives_while_falling_asleep_opens_nothing() {
        let mut lock = lock();
        let attempt = begun(&mut lock, "amber");
        assert_eq!(lock.falls_asleep(), [Do::Stop(attempt)]);
        assert_eq!(lock.hear(attempt, Say::Granted), []);
        lock.wakes_up();
        assert_eq!(lock.hear(attempt, Say::Granted), []);
    }

    #[test]
    fn half_a_password_doesnt_wait_for_the_next_person() {
        let mut lock = lock();
        lock.typing(Secret::new("amb"));
        lock.falls_asleep();
        assert!(lock.card.typed().is_empty());
        // Keys that the keyboard still sends on the way down.
        assert_eq!(lock.submit(), []);
        lock.wakes_up();
        begun(&mut lock, "amber");
    }

    #[test]
    fn without_a_checker_it_stays_closed_and_says_why() {
        let mut lock = lock();
        let attempt = begun(&mut lock, "amber");
        assert_eq!(
            lock.no_checker(attempt, "doma-check-password is missing."),
            []
        );
        assert_eq!(lock.card.note(), wrong("doma-check-password is missing."));
        begun(&mut lock, "amber");
    }
}
