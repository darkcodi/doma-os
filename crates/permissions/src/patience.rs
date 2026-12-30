//! How often one app may ask. The permission service and the portal both go by it. Whoever clicks **Don't allow** three times in a row has said enough: the next question of that app waits a
//! minute, the one after that two, then four. So nobody gives in only to have quiet, and an app that starts itself again gains nothing.
//! And an app with many questions lets the others have their turn.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// So many times in a row an app may hear a no before it has to wait, and so many questions it may ask while another one waits.
const IN_A_ROW: u32 = 3;
const FIRST_PAUSE: Duration = Duration::from_secs(60);
/// No pause is longer than 64 of the first one.
const MOST_DOUBLED: u32 = 6;

#[derive(Debug, Default)]
pub struct Patience {
    noes: HashMap<String, (u32, Option<Instant>)>,
    /// Who was asked about last, and how often in a row.
    turn: (String, u32),
}

impl Patience {
    /// The owner has answered a question of this app.
    pub fn answered(&mut self, app: &str, yes: bool, now: Instant) {
        if yes {
            return self.forgive(app);
        }
        // It holds only apps that the owner has said no to.
        let (noes, until) = self.noes.entry(app.into()).or_default();
        *noes += 1;
        *until = noes.checked_sub(IN_A_ROW).map(|more| {
            let times = 2u32.pow(more.min(MOST_DOUBLED));
            now + FIRST_PAUSE * times
        });
    }

    /// A question was open and nobody was there. It counts like a no, but whoever comes back doesn't find a pause of an hour.
    pub fn nobody_came(&mut self, app: &str, now: Instant) {
        const LONGEST: u32 = IN_A_ROW + 3;
        if self.noes.get(app).is_none_or(|(noes, _)| *noes < LONGEST) {
            self.answered(app, false, now);
        } else if let Some((_, until)) = self.noes.get_mut(app) {
            *until = (*until).max(Some(now + FIRST_PAUSE * 8));
        }
    }

    /// The owner has said yes, or has been in its properties.
    pub fn forgive(&mut self, app: &str) {
        self.noes.remove(app);
    }

    /// Until when nobody is asked about this app. `None`: it may ask.
    pub fn pauses(&self, app: &str, now: Instant) -> Option<Instant> {
        let (_, until) = self.noes.get(app)?;
        until.filter(|until| *until > now)
    }

    /// Of those that could be asked about now, the oldest first, the one whose turn it is.
    pub fn next<'a>(&mut self, apps: impl Iterator<Item = &'a str> + Clone) -> Option<usize> {
        let had_enough = |app: &str| self.turn.0 == app && self.turn.1 >= IN_A_ROW;
        let other = apps.clone().position(|app| !had_enough(app));
        let place = other.or_else(|| apps.clone().next().map(|_| 0))?;
        let app = apps.clone().nth(place)?;
        match self.turn.0 == app {
            true => self.turn.1 = self.turn.1.saturating_add(1),
            false => self.turn = (app.into(), 1),
        }
        Some(place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_that_nobody_sees_never_ends_in_a_long_pause() {
        let mut patience = Patience::default();
        let now = Instant::now();
        for minutes in [0, 0, 1, 2, 4, 8, 8, 8] {
            patience.nobody_came("a", now);
            let until = patience.pauses("a", now).unwrap_or(now);
            assert_eq!((until - now).as_secs() / 60, minutes);
        }
        patience.answered("a", true, now);
        assert_eq!(patience.pauses("a", now), None);
    }

    #[test]
    fn who_hears_no_three_times_waits_longer_each_time() {
        let mut patience = Patience::default();
        let now = Instant::now();
        let pause = |patience: &Patience| {
            let until = patience.pauses("a", now);
            until.map(|until| (until - now).as_secs() / 60)
        };
        let no = |patience: &mut Patience| patience.answered("a", false, now);
        no(&mut patience);
        no(&mut patience);
        assert_eq!(pause(&patience), None);
        for minutes in [1, 2, 4, 8, 16, 32, 64, 64] {
            no(&mut patience);
            assert_eq!(pause(&patience), Some(minutes));
        }
        assert_eq!(patience.pauses("b", now), None, "it is about one app");
        let later = now + Duration::from_secs(65 * 60);
        assert_eq!(patience.pauses("a", later), None);
        patience.answered("a", true, now);
        no(&mut patience);
        assert_eq!(pause(&patience), None, "it begins anew");
    }

    #[test]
    fn nobody_waits_for_ever_behind_another_app() {
        let mut patience = Patience::default();
        let waiting = ["a", "a", "a", "a", "a", "b"];
        let mut next = |waiting: &[&str]| patience.next(waiting.iter().copied());
        assert_eq!(
            [(); 5].map(|()| next(&waiting)),
            [Some(0), Some(0), Some(0), Some(5), Some(0)]
        );
        for _ in 0..5 {
            assert_eq!(next(&["a"]), Some(0), "with nobody else, it goes on");
        }
        assert_eq!(next(&[]), None);
    }
}
