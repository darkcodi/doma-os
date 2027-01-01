//! When the app of 1Password may ask the owner. **Its question comes in front of everything, so nearly every one of them follows a click.**

use doma_keys::one_password::{AtApp, Trouble};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

const DAY: SignedDuration = SignedDuration::from_hours(24);

/// Something that happens at most once in 24 hours, also across restarts. **Only add fields.**
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct OnceADay {
    last: Option<Timestamp>,
    /// The clock says that `last` is still to come, and it has said so since then. It was set back, or a battery is empty and it is right again
    /// in a moment. So the day counts from here, and `last` stays for when the clock is right.
    behind: Option<Timestamp>,
}

impl OnceADay {
    pub fn is_over(&mut self, now: Timestamp) -> bool {
        let Some(last) = self.last else {
            return true;
        };
        let since = match last <= now {
            true => {
                self.behind = None;
                last
            }
            false => *self.behind.insert(self.behind.unwrap_or(now).min(now)),
        };
        now.duration_since(since) >= DAY
    }

    pub fn happens(&mut self, now: Timestamp) {
        *self = OnceADay {
            last: Some(now),
            behind: None,
        };
    }
}

/// What the disk has of [`Asking`]. **Only add fields.**
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Asked {
    /// The last time that the question came up, whatever came of it.
    day: OnceADay,
    has_said_no: bool,
}

/// What a question is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum For {
    Click,
    Field,
    SignIn,
}

/// | What happens | May it ask? |
/// | --- | --- |
/// | Somebody signs in to the computer | Once, if the last question is 24 hours ago |
/// | The screen is unlocked, the service has started again, somebody is back | **Never** |
/// | A click on **Ask again** or **Look now**, and the first setup | Once |
/// | A click into a field of a site where nothing fits | Once for each opening, and not after a no |
/// | The app wasn't open, or its switch was off | The question never came up. Once the app is open, it goes on by itself, if the last question is 24 hours ago |
///
/// The service has one of them and asks it in `Helps::sign_in`. Nobody knows for certain whether the app would let Doma in without a question,
/// so nobody tries that.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asking {
    asked: Asked,
    by_itself: bool,
    click: bool,
    field: bool,
    has_asked_at_field: bool,
    /// A sign-in goes on.
    asks: Option<For>,
    /// The app has heard of it, so its question can be on the screen.
    is_at_app: bool,
    /// Why it stays silent.
    last: Option<AtApp>,
}

impl Asking {
    /// Doma Keys has opened. `self` is from before it closed, and `asked` from the disk.
    pub fn opens(&mut self, asked: Asked, is_sign_in: bool) {
        // Nobody had the time to write down a question that a lock has cut off.
        let is_known = self.asked.day.last.is_some();
        *self = Asking {
            asked: if is_known { self.asked } else { asked },
            by_itself: is_sign_in,
            last: self.last.take(),
            ..Asking::default()
        };
    }

    /// For the disk.
    pub fn asked(&self) -> Asked {
        self.asked
    }

    /// The owner has clicked.
    pub fn is_wanted(&mut self) {
        self.click = true;
    }

    /// Somebody has just signed in to the computer, and Doma Keys was open before this was known.
    pub fn has_signed_in(&mut self) {
        self.by_itself = true;
    }

    /// Somebody is at a field, and nothing fits. Whether it may ask for them.
    pub fn is_at_field(&mut self) -> bool {
        let may = !self.asked.has_said_no && !self.has_asked_at_field;
        self.field |= may;
        may
    }

    /// Somebody has clicked, and no sign-in has used that yet.
    pub fn is_awaited(&self) -> bool {
        self.click || self.field
    }

    /// Whether it may ask now. A yes counts for one question.
    pub fn takes(&mut self, now: Timestamp) -> bool {
        let (click, field) = (self.click, self.field);
        let by_itself = self.by_itself && self.asked.day.is_over(now);
        (self.click, self.field, self.by_itself) = (false, false, false);
        self.is_at_app = false;
        self.asks = match (click, field, by_itself) {
            (true, ..) => Some(For::Click),
            (_, true, _) => Some(For::Field),
            (.., true) => Some(For::SignIn),
            _ => None,
        };
        self.has_asked_at_field |= self.asks == Some(For::Field);
        self.asks.is_some()
    }

    /// The sign-in is on its way to the app.
    pub fn is_at_app(&mut self) {
        self.is_at_app = self.asks.is_some();
    }

    /// The question is on the screen.
    pub fn comes_up(&mut self, now: Timestamp) {
        self.asked.day.happens(now);
    }

    /// Doma Keys closes, perhaps in the middle of a question.
    pub fn closes(&mut self, now: Timestamp) {
        self.ends(Some(&Trouble::Stopped), now);
    }

    /// What came of the sign-in for which [`Asking::takes`] was a yes. `None`: it is in.
    pub fn ends(&mut self, trouble: Option<&Trouble>, now: Timestamp) {
        let Some(asks) = self.asks.take() else {
            return;
        };
        self.last = None;
        let came_up = match trouble {
            None => true,
            // Nobody has seen a question.
            Some(Trouble::App(
                AtApp::NotYet
                | AtApp::NotInstalled
                | AtApp::NotOpen
                | AtApp::SwitchedOff
                | AtApp::InARoom
                | AtApp::Stranger(_)
                | AtApp::HungUp,
            )) => false,
            Some(Trouble::App(at)) => {
                self.last = Some(at.clone());
                true
            }
            Some(_) => self.is_at_app,
        };
        if came_up {
            self.asked.day.happens(now);
            self.asked.has_said_no = self.last == Some(AtApp::SaidNo);
        } else if asks == For::Field {
            self.has_asked_at_field = false;
        } else {
            self.by_itself = true;
        }
    }

    /// A look is over, and a click from before it is no reason for a question an hour later.
    pub fn has_looked(&mut self, is_same: bool) {
        (self.click, self.field) = (false, false);
        self.by_itself &= !is_same;
    }

    /// Why nothing goes on if [`Asking::takes`] was a no.
    pub fn why_not(&self) -> Trouble {
        let or = match self.asked.has_said_no {
            true => AtApp::SaidNo,
            false => AtApp::RanOut,
        };
        Trouble::App(self.last.clone().unwrap_or(or))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(at: AtApp) -> Option<Trouble> {
        Some(Trouble::App(at))
    }

    fn hour(hours: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + hours * 3600).unwrap()
    }

    /// As after a restart: only what the disk has is left.
    fn starts(asking: &Asking, is_sign_in: bool) -> Asking {
        let text = serde_json::to_string(&asking.asked()).unwrap();
        let mut new = Asking::default();
        new.opens(serde_json::from_str(&text).unwrap(), is_sign_in);
        new
    }

    #[test]
    fn only_a_sign_in_to_the_computer_asks_by_itself_and_once_a_day() {
        let mut asking = starts(&Asking::default(), true);
        assert!(asking.takes(hour(0)));
        asking.ends(None, hour(0));
        assert!(!asking.takes(hour(0)));
        for lock in 1..100 {
            asking.closes(hour(lock));
            let asked = asking.asked();
            asking.opens(asked, false);
            assert!(!asking.takes(hour(lock)));
            assert_eq!(asking.why_not(), Trouble::App(AtApp::RanOut));
            assert!(!starts(&asking, false).takes(hour(lock)));
        }
        assert!(!starts(&asking, true).takes(hour(23)));
        assert!(starts(&asking, true).takes(hour(24)));
    }

    #[test]
    fn a_no_lasts_at_every_field_until_the_next_click() {
        let mut asking = starts(&Asking::default(), false);
        assert!(asking.is_at_field() && asking.takes(hour(0)));
        asking.ends(None, hour(0));
        assert!(!asking.is_at_field() && !asking.takes(hour(1)), "once");
        let mut asking = starts(&asking, false);
        assert!(asking.is_at_field() && asking.takes(hour(1)));
        asking.ends(at(AtApp::SaidNo).as_ref(), hour(1));
        let mut asking = starts(&asking, false);
        assert!(!asking.is_at_field() && !asking.takes(hour(2)));
        assert_eq!(asking.why_not(), Trouble::App(AtApp::SaidNo));
        asking.is_wanted();
        assert!(asking.takes(hour(2)));
        asking.ends(None, hour(2));
        assert!(asking.is_at_field());
        // The look was fine without a question, and nobody is there any more.
        asking.has_looked(true);
        assert!(!asking.takes(hour(3)));
    }

    #[test]
    fn it_goes_on_by_itself_once_the_app_is_open_but_not_twice_a_day() {
        let mut asking = Asking::default();
        asking.is_wanted();
        for why in [AtApp::NotYet, AtApp::NotOpen, AtApp::SwitchedOff] {
            assert!(asking.takes(hour(0)));
            asking.ends(at(why).as_ref(), hour(0));
            asking.has_looked(false);
        }
        assert!(asking.takes(hour(0)));
        asking.ends(at(AtApp::Silent).as_ref(), hour(0));
        assert!(!asking.takes(hour(0)));
        assert_eq!(asking.why_not(), Trouble::App(AtApp::Silent));
        asking.is_wanted();
        assert!(asking.takes(hour(1)));
        asking.ends(at(AtApp::NotOpen).as_ref(), hour(1));
        assert!(!asking.takes(hour(2)), "the app has opened");
    }

    #[test]
    fn a_question_that_a_lock_cuts_off_counts() {
        let mut asking = starts(&Asking::default(), true);
        assert!(asking.takes(hour(0)));
        asking.closes(hour(0));
        asking.opens(Asked::default(), true);
        assert!(asking.takes(hour(0)), "it never got to the app");
        asking.is_at_app();
        asking.closes(hour(0));
        asking.opens(Asked::default(), true);
        assert!(!asking.takes(hour(1)));
    }

    #[test]
    fn a_clock_that_was_set_back_neither_silences_it_nor_lets_it_ask_again_and_again() {
        let mut asking = starts(&Asking::default(), true);
        assert!(asking.takes(hour(0)));
        asking.ends(None, hour(0));
        // A month back, and a sign-in every hour.
        for at in 0..24 {
            asking = starts(&asking, true);
            assert!(!asking.takes(hour(at - 720)), "{at}");
        }
        // The clock is right again, and it was never a day.
        assert!(!starts(&asking, true).takes(hour(23)));
        assert!(starts(&asking, true).takes(hour(24 - 720)));
        assert!(starts(&asking, true).takes(hour(24)));
    }
}
