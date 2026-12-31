//! When Doma looks at 1Password. **1Password tells nobody that something is new,** so somebody has to ask. One look without news is two short
//! requests and a fifth of a second of work.
//!
//! | When | How soon |
//! | --- | --- |
//! | Somebody clicks into a field to sign in, and nothing fits | At once |
//! | The same, and something fits | At once, if the last look is more than 30 seconds ago |
//! | Doma Keys has opened, its window has opened, the computer was asleep, the network is back, somebody is there again | At once, if the last look is more than 30 seconds ago |
//! | Something has changed here | After 5 seconds, so that somebody who types has finished |
//! | The entries of the other computers have come, and something was waiting for that ([`crate::Outcome::holds`]) | At once |
//! | In between, while somebody is there | Every 2 minutes. With a service account every 15, because a whole account has only 1,000 requests a day |
//!
//! This is the only thing in Doma that repeats, because the owner wants it the same all the time. **It stops when nobody is there:** with a
//! locked screen, after a while without the pointer and the keyboard, and without a network.

use std::time::{Duration, Instant};

/// A look this long ago is as good as a new one.
const FRESH: Duration = Duration::from_secs(30);
/// Even at a click. A page can ask as often as it likes.
const LEAST: Duration = Duration::from_secs(3);
const TYPES: Duration = Duration::from_secs(5);
const OFTEN: Duration = Duration::from_secs(2 * 60);
const SELDOM: Duration = Duration::from_secs(15 * 60);
/// After [`doma_keys::one_password::Trouble::TooMany`], and twice as long each time after that.
const BREAK: Duration = Duration::from_secs(10 * 60);
const LONGEST_BREAK: Duration = Duration::from_secs(4 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Somebody is at a field of a site.
    Field {
        /// There is a login for this site already.
        fits: bool,
    },
    /// Doma Keys or its window has opened, the computer has woken up, or somebody is back.
    Here,
    /// The network is back.
    Network,
    /// Something is another one than before, and it wasn't 1Password.
    Changed,
    /// The set of the other computers is here, and items were waiting for it.
    Others,
    /// **Look now**, or the owner has just answered a question about 1Password.
    Asked,
}

impl Reason {
    /// Somebody sits there and waits for something new. The service calls [`crate::Known::try_everything`] before such a look.
    pub fn is_eager(self) -> bool {
        matches!(self, Reason::Asked | Reason::Field { .. })
    }
}

/// It only counts. Whoever has it sleeps for [`When::next`], and wakes up early for a [`Reason`].
#[derive(Debug, Clone, Default)]
pub struct When {
    /// The next look.
    due: Option<Instant>,
    last: Option<Instant>,
    is_here: bool,
    /// See [`When::is_service_account`].
    is_seldom: bool,
    has_no_network: bool,
    /// How often in a row 1Password wanted a break, and until when.
    breaks: u32,
    until: Option<Instant>,
}

impl When {
    /// The account can ask only so often a day.
    pub fn is_service_account(&mut self, yes: bool) {
        self.is_seldom = yes;
    }

    /// Somebody uses the computer, or nobody does any more.
    pub fn somebody_is_there(&mut self, yes: bool, now: Instant) {
        if yes && !self.is_here {
            self.is_here = true;
            self.wants(Reason::Here, now);
        }
        self.is_here = yes;
    }

    pub fn wants(&mut self, reason: Reason, now: Instant) {
        let after_last = |least: Duration| self.last.map_or(now, |last| (last + least).max(now));
        let due = match reason {
            Reason::Asked | Reason::Others => now,
            Reason::Field { fits: false } => after_last(LEAST),
            Reason::Network => {
                self.has_no_network = false;
                now
            }
            Reason::Changed => now + TYPES,
            // A fresh one is enough.
            Reason::Field { fits: true } | Reason::Here => {
                let is_fresh = self.last.is_some_and(|last| now - last < FRESH);
                if is_fresh {
                    return;
                }
                now
            }
        };
        self.due = Some(match (self.due, reason) {
            // Somebody still types.
            (Some(old), Reason::Changed) if old > now && old <= now + TYPES => due,
            (Some(old), _) => old.min(due),
            (None, _) => due,
        });
    }

    /// How long until the next look. Zero: now. `None`: nothing is planned, so whoever waits sleeps until there is a reason.
    pub fn next(&self, now: Instant) -> Option<Duration> {
        let between = if self.is_seldom { SELDOM } else { OFTEN };
        let regular = self
            .last
            .filter(|_| self.is_here)
            .map(|last| last + between);
        let next = [self.due, regular].into_iter().flatten().min()?;
        if self.has_no_network {
            return None;
        }
        let next = self.until.map_or(next, |until| next.max(until));
        Some(next.saturating_duration_since(now))
    }

    /// A look begins. What comes from now on is a reason for another one.
    pub fn begins(&mut self) {
        self.due = None;
    }

    /// It is over. `None`: everything is the same. Something of it can still wait here for [`Reason::Asked`].
    pub fn ends(&mut self, trouble: Option<&doma_keys::one_password::Trouble>, now: Instant) {
        use doma_keys::one_password::Trouble;
        self.last = Some(now);
        self.until = None;
        match trouble {
            Some(Trouble::NoNetwork) => self.has_no_network = true,
            Some(Trouble::TooMany) => {
                let longer = 2u32.saturating_pow(self.breaks);
                self.until = Some(now + BREAK.saturating_mul(longer).min(LONGEST_BREAK));
                self.breaks += 1;
            }
            _ => self.breaks = 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_keys::one_password::Trouble;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn a_click_into_a_field_doesnt_wait_and_a_page_cant_make_it_busy() {
        let (mut when, start) = (When::default(), Instant::now());
        assert_eq!(when.next(start), None);
        when.wants(Reason::Field { fits: false }, start);
        assert_eq!(when.next(start), Some(Duration::ZERO));
        when.begins();
        when.ends(None, start + SECOND);
        for _ in 0..100 {
            when.wants(Reason::Field { fits: false }, start + 2 * SECOND);
        }
        assert_eq!(when.next(start + 2 * SECOND), Some(2 * SECOND));
        when.begins();
        // Something fits already, and what is here is ten seconds old.
        when.wants(Reason::Field { fits: true }, start + 11 * SECOND);
        assert_eq!(when.next(start + 11 * SECOND), None);
        when.wants(Reason::Field { fits: true }, start + 40 * SECOND);
        assert_eq!(when.next(start + 40 * SECOND), Some(Duration::ZERO));
    }

    #[test]
    fn it_goes_on_only_while_somebody_is_there() {
        let (mut when, start) = (When::default(), Instant::now());
        when.somebody_is_there(true, start);
        assert_eq!(when.next(start), Some(Duration::ZERO));
        when.begins();
        when.ends(None, start);
        assert_eq!(when.next(start), Some(OFTEN));
        when.is_service_account(true);
        assert_eq!(when.next(start), Some(SELDOM));
        when.somebody_is_there(false, start);
        assert_eq!(when.next(start), None);
        when.somebody_is_there(true, start + 100 * SECOND);
        assert_eq!(when.next(start + 100 * SECOND), Some(Duration::ZERO));
    }

    #[test]
    fn a_change_waits_until_somebody_has_finished_typing() {
        let (mut when, start) = (When::default(), Instant::now());
        when.wants(Reason::Changed, start);
        when.wants(Reason::Changed, start + 4 * SECOND);
        assert_eq!(when.next(start + 4 * SECOND), Some(TYPES));
        // Something more urgent isn't put off by that.
        when.wants(Reason::Asked, start + 4 * SECOND);
        when.wants(Reason::Changed, start + 4 * SECOND);
        assert_eq!(when.next(start + 4 * SECOND), Some(Duration::ZERO));
    }

    #[test]
    fn without_a_network_and_in_a_break_nothing_happens() {
        let (mut when, start) = (When::default(), Instant::now());
        when.somebody_is_there(true, start);
        when.begins();
        when.ends(Some(&Trouble::NoNetwork), start);
        when.wants(Reason::Changed, start);
        assert_eq!(when.next(start), None);
        when.wants(Reason::Network, start + SECOND);
        assert_eq!(when.next(start + SECOND), Some(Duration::ZERO));
        for expected in [BREAK, 2 * BREAK, 4 * BREAK] {
            when.begins();
            when.ends(Some(&Trouble::TooMany), start);
            when.wants(Reason::Field { fits: false }, start);
            assert_eq!(when.next(start), Some(expected));
        }
        when.ends(None, start);
        assert_eq!(when.next(start), Some(LEAST));
    }
}
