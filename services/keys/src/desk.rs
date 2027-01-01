//! The lists and balloons that wait for a click, and the desk that shows them.

use doma_keys::firefox::{Choice, Offer};
use doma_keys::one_password::Standing;
use doma_keys::{Event, Feed, Id, Status};
use std::collections::{BTreeMap, VecDeque};
use std::os::fd::OwnedFd;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// So many numbers of lists that were closed before they opened.
const MOST: usize = 64;

/// The window, wherever it was.
const ANYWHERE: Event = Event::Open {
    id: None,
    unlocks: false,
};

/// A list that shows: whether it is a balloon, and who waits for the click.
type Waits = (bool, Sender<Option<usize>>);

#[derive(Default)]
struct Inside {
    feed: Option<Arc<Feed>>,
    lists: BTreeMap<u64, Waits>,
    /// How many rows have come to a list since it opened.
    more: BTreeMap<u64, usize>,
    closed: VecDeque<u64>,
    /// For the Secret Service, one for each desk that has come.
    buses: VecDeque<Vec<OwnedFd>>,
    /// The window was opened for something that the owner should know, and it waits for a desk.
    opens: bool,
    /// It was opened for that already.
    has_said: bool,
    /// What the desk knows, or has to hear when it comes: 1Password waits for the owner.
    /// 1Password waits for the owner. The status is for a desk that has to say so and isn't there yet.
    needs_you: Option<Option<Status>>,
    /// Another number for each sign-in. The desk of the one before says nothing about the next.
    session: u64,
    has_ended: bool,
}

#[derive(Default)]
pub struct Desk {
    inside: Mutex<Inside>,
    rings: Condvar,
}

impl Desk {
    fn inside(&self) -> MutexGuard<'_, Inside> {
        self.inside.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A new one takes the place of the one before, whose lists nobody sees any more.
    pub fn comes(&self, bus: Vec<OwnedFd>) -> Arc<Feed> {
        let feed = Arc::new(Feed::default());
        let mut inside = self.inside();
        inside.lists.clear();
        if let Some(before) = inside.feed.replace(feed.clone()) {
            before.close();
        }
        if !bus.is_empty() {
            inside.buses.push_back(bus);
        }
        if std::mem::take(&mut inside.opens) {
            feed.send(ANYWHERE);
        }
        if let Some(status) = inside.needs_you.as_mut().and_then(Option::take) {
            feed.send(Event::Status(status));
        }
        self.rings.notify_all();
        feed
    }

    /// The desk hears when 1Password waits for the owner, and when that is over. **Nothing of what is in between,** because a look every two
    /// minutes is no news for it. It shows a balloon each time, so `may_tell` has to say yes first.
    pub fn hears_of_1password(&self, status: &Status, may_tell: impl FnOnce() -> bool) {
        let mut inside = self.inside();
        let is_news = match (status.one_password, &inside.needs_you) {
            _ if !status.is_open() => false,
            (Standing::WantsYou, None) => true,
            (Standing::Same | Standing::Off, Some(_)) => true,
            _ => false,
        };
        if is_news {
            let waits = status.one_password == Standing::WantsYou;
            let says = (!waits || may_tell()).then(|| status.clone());
            let later = match (&inside.feed, says) {
                (Some(desk), Some(status)) => {
                    desk.send(Event::Status(status));
                    None
                }
                (_, says) => says,
            };
            inside.needs_you = waits.then_some(later);
        }
    }

    /// The number of the session, for [`Desk::stays_away`].
    pub fn session(&self) -> u64 {
        self.inside().session
    }

    /// Somebody has signed out, or signs in. The desk for the next session is still on its way.
    pub fn next_session(&self) {
        let mut inside = self.inside();
        inside.session += 1;
        (inside.opens, inside.has_said) = (false, false);
        inside.needs_you = None;
        self.rings.notify_all();
    }

    /// Whether no other has come within this time after `gone`, in the same session.
    pub fn stays_away(&self, gone: Option<&Arc<Feed>>, session: u64, patience: Duration) -> bool {
        let mut inside = self.inside();
        let is_it = |feed: &Arc<Feed>| gone.is_some_and(|gone| Arc::ptr_eq(feed, gone));
        if inside.feed.as_ref().is_some_and(is_it) {
            inside.feed = None;
            inside.lists.clear();
        }
        let until = Instant::now() + patience;
        while inside.feed.is_none() && !inside.has_ended && inside.session == session {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            let waited = self.rings.wait_timeout(inside, left);
            inside = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        false
    }

    pub fn is_there(&self) -> bool {
        self.inside().feed.is_some()
    }

    /// For the Secret Service. `None` once the service ends.
    pub fn next_bus(&self) -> Option<Vec<OwnedFd>> {
        let mut inside = self.inside();
        loop {
            if inside.has_ended {
                return None;
            }
            // The session bus of a desk that has gone again answers nobody.
            if let Some(bus) = inside.buses.pop_back() {
                inside.buses.clear();
                return Some(bus);
            }
            inside = self
                .rings
                .wait(inside)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub fn end(&self) {
        let mut inside = self.inside();
        inside.has_ended = true;
        inside.lists.clear();
        self.rings.notify_all();
    }

    /// Shows a list and waits for the click.
    pub fn offer(&self, offer: Offer) -> Option<usize> {
        let chosen = {
            let mut inside = self.inside();
            // Whoever wanted it doesn't any more.
            if let Some(at) = inside.closed.iter().position(|one| *one == offer.number) {
                inside.closed.remove(at);
                return None;
            }
            let desk = inside.feed.clone()?;
            let is_balloon = offer.place.is_balloon();
            // Whoever waits for the one before hears that at once.
            inside.lists.retain(|_, (other, _)| *other != is_balloon);
            let (send, chosen) = channel();
            inside.lists.insert(offer.number, (is_balloon, send));
            if !desk.send(Event::Offer(offer.clone())) {
                inside.lists.remove(&offer.number);
                return None;
            }
            chosen
        };
        let chosen = chosen.recv_timeout(offer.place.patience()).ok().flatten();
        self.is_over(offer.number);
        let more = self.inside().more.remove(&offer.number).unwrap_or_default();
        chosen.filter(|row| *row < offer.choices.len() + more)
    }

    /// More rows at the end of a list that is open.
    pub fn add_rows(&self, offer: u64, more: Vec<Choice>) {
        let mut inside = self.inside();
        if !inside.lists.contains_key(&offer) {
            return;
        }
        *inside.more.entry(offer).or_default() += more.len();
        if let Some(desk) = &inside.feed {
            desk.send(Event::Rows { offer, more });
        }
    }

    fn is_over(&self, offer: u64) -> bool {
        let mut inside = self.inside();
        let was_there = inside.lists.remove(&offer).is_some();
        if let Some(desk) = &inside.feed {
            desk.send(Event::Gone { offer });
        }
        was_there
    }

    pub fn close(&self, offer: u64) {
        if !self.is_over(offer) {
            let mut inside = self.inside();
            inside.closed.push_back(offer);
            if inside.closed.len() > MOST {
                inside.closed.pop_front();
            }
        }
    }

    /// Everything that shows goes away, such as when the screen locks.
    pub fn close_all(&self) {
        let mut inside = self.inside();
        let lists = std::mem::take(&mut inside.lists);
        if let Some(desk) = &inside.feed {
            for offer in lists.into_keys() {
                desk.send(Event::Gone { offer });
            }
        }
    }

    pub fn chosen(&self, offer: u64, row: Option<usize>) {
        if let Some((_, waits)) = self.inside().lists.remove(&offer) {
            let _ = waits.send(row);
        }
    }

    pub fn open(&self, id: Option<Id>) {
        self.tell(Event::Open { id, unlocks: false });
    }

    pub fn open_to_unlock(&self) {
        self.tell(Event::Open {
            id: None,
            unlocks: true,
        });
    }

    pub fn tell(&self, event: Event) {
        if let Some(desk) = &self.inside().feed {
            desk.send(event);
        }
    }

    /// Opens the window for something that the owner should know, now or once the desk is there. **Only once,** until they sign in again or
    /// [`Desk::is_right`]: whoever has closed that window knows it.
    pub fn open_soon(&self) {
        let mut inside = self.inside();
        if std::mem::replace(&mut inside.has_said, true) {
            return;
        }
        match &inside.feed {
            Some(desk) => {
                desk.send(ANYWHERE);
            }
            None => inside.opens = true,
        }
    }

    /// Nothing is wrong any more.
    pub fn is_right(&self) {
        let mut inside = self.inside();
        (inside.opens, inside.has_said) = (false, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_keys::firefox::{Choice, Place, What};

    fn list(place: Place) -> Offer {
        Offer::new(place, 1, "shop.example", vec![Choice::new(What::Login)])
    }

    fn shown(feed: &Feed) -> u64 {
        loop {
            if let Some(Event::Offer(offer)) = feed.next() {
                return offer.number;
            }
        }
    }

    #[test]
    fn the_desk_hears_once_that_1password_waits() {
        let desk = Desk::default();
        let with = |one_password| Status {
            state: doma_keys::State::Open,
            one_password,
            ..Status::default()
        };
        let next = |feed: &Feed| match feed.next() {
            Some(Event::Status(status)) => status.one_password,
            other => panic!("{other:?}"),
        };
        // Before anybody is there to show it.
        desk.hears_of_1password(&with(Standing::WantsYou), || true);
        let feed = desk.comes(Vec::new());
        assert_eq!(next(&feed), Standing::WantsYou);
        for standing in [Standing::Looks, Standing::WantsYou, Standing::Waits] {
            desk.hears_of_1password(&with(standing), || true);
        }
        // Locked, it says nothing about 1Password.
        desk.hears_of_1password(&Status::default(), || true);
        desk.hears_of_1password(&with(Standing::Same), || true);
        assert_eq!(next(&feed), Standing::Same);
        desk.hears_of_1password(&with(Standing::Same), || true);
        desk.hears_of_1password(&with(Standing::WantsYou), || true);
        assert_eq!(next(&feed), Standing::WantsYou);

        // Another desk in the same session says nothing again, and neither does this one on the same day.
        let feed = desk.comes(Vec::new());
        desk.hears_of_1password(&with(Standing::Same), || true);
        assert_eq!(next(&feed), Standing::Same);
        desk.hears_of_1password(&with(Standing::WantsYou), || false);
        desk.hears_of_1password(&with(Standing::WantsYou), || panic!("it was a no already"));
        desk.hears_of_1password(&with(Standing::Same), || true);
        assert_eq!(next(&feed), Standing::Same);
    }

    #[test]
    fn a_list_waits_for_its_own_click_and_ends_with_the_next_one() {
        let desk = Arc::new(Desk::default());
        assert_eq!(
            desk.offer(list(Place::Pointer)),
            None,
            "nobody could see it"
        );
        let feed = desk.comes(Vec::new());
        let ask = |offer: Offer| {
            let desk = desk.clone();
            std::thread::spawn(move || desk.offer(offer))
        };
        let first = ask(list(Place::Pointer));
        let number = shown(&feed);
        desk.chosen(number + 100, Some(0));
        let balloon = ask(list(Place::Balloon));
        let balloon_number = shown(&feed);
        // Another list takes the place of the first one, and leaves the balloon.
        let second = ask(list(Place::Pointer));
        assert_eq!(first.join().unwrap(), None);
        desk.chosen(shown(&feed), Some(7));
        assert_eq!(second.join().unwrap(), None, "it has no such row");
        desk.chosen(balloon_number, Some(0));
        assert_eq!(balloon.join().unwrap(), Some(0));

        // The page has stopped waiting before the list was there.
        let late = list(Place::Pointer);
        desk.close(late.number);
        assert_eq!(desk.offer(late), None);
        // The desk goes, and with it what it showed.
        let last = ask(list(Place::Pointer));
        shown(&feed);
        assert!(desk.stays_away(Some(&feed), 0, Duration::ZERO));
        assert_eq!(last.join().unwrap(), None);
    }

    #[test]
    fn another_desk_takes_the_place_of_one_that_has_gone() {
        let desk = Arc::new(Desk::default());
        desk.open_soon();
        let first = desk.comes(Vec::new());
        assert_eq!(first.next(), Some(ANYWHERE));
        let second = desk.comes(Vec::new());
        assert_eq!(first.next(), None);
        second.send(Event::Changed);
        assert_eq!(second.next(), Some(Event::Changed), "once is enough");
        assert!(!desk.stays_away(Some(&first), 0, Duration::ZERO));
        let waits = {
            let (desk, second) = (desk.clone(), second.clone());
            std::thread::spawn(move || desk.stays_away(Some(&second), 0, Duration::from_secs(60)))
        };
        desk.comes(Vec::new());
        assert!(!waits.join().unwrap());
        desk.end();
        assert!(desk.next_bus().is_none());
    }
}
