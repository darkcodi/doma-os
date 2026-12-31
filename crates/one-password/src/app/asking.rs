//! When the app of 1Password may ask the owner. **Its question comes in front of everything, so a look that nobody has asked for brings it up at most
//! once,** and a no lasts until somebody clicks.

use doma_keys::one_password::{AtApp, Trouble};

/// | What happens | May it ask? |
/// | --- | --- |
/// | Doma Keys has opened | Once |
/// | Somebody comes back after they were away. Then 1Password has locked, too | Once, but not after a no |
/// | A click on **Ask again** or **Look now** | Once |
/// | The app wasn't open, or its switch was off | The question never came up, so the next try still may. And if it was allowed before, it may again |
///
/// The service has one of them and asks it in `Helps::sign_in`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asking {
    may: bool,
    has_said_no: bool,
    /// Why it stays silent.
    last: Option<AtApp>,
}

impl Asking {
    /// Doma Keys has opened, or the owner has clicked.
    pub fn is_wanted(&mut self) {
        *self = Asking {
            may: true,
            ..Asking::default()
        };
    }

    /// Nobody was there for a while, and now somebody is.
    pub fn somebody_is_back(&mut self) {
        self.may |= !self.has_said_no;
    }

    /// Whether it may ask now. A yes counts for one question.
    pub fn takes(&mut self) -> bool {
        std::mem::take(&mut self.may)
    }

    /// What came of the sign-in for which [`Asking::takes`] was a yes. `None`: it is in.
    pub fn ends(&mut self, trouble: Option<&Trouble>) {
        self.last = None;
        let Some(Trouble::App(at)) = trouble else {
            return;
        };
        match at {
            // Nobody has seen a question.
            AtApp::NotYet
            | AtApp::NotInstalled
            | AtApp::NotOpen
            | AtApp::SwitchedOff
            | AtApp::InARoom
            | AtApp::Stranger(_)
            | AtApp::HungUp => self.may = true,
            at => {
                self.has_said_no = *at == AtApp::SaidNo;
                self.last = Some(at.clone());
            }
        }
    }

    /// Why nothing goes on if [`Asking::takes`] was a no.
    pub fn why_not(&self) -> Trouble {
        Trouble::App(self.last.clone().unwrap_or(AtApp::RanOut))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(at: AtApp) -> Option<Trouble> {
        Some(Trouble::App(at))
    }

    #[test]
    fn nobody_is_asked_twice_for_the_same_thing() {
        let mut asking = Asking::default();
        assert!(!asking.takes());
        asking.is_wanted();
        assert!(asking.takes());
        asking.ends(None);
        // It has run out. Looks go on every two minutes, and none of them asks.
        for _ in 0..3 {
            assert!(!asking.takes());
            assert_eq!(asking.why_not(), Trouble::App(AtApp::RanOut));
        }
        asking.somebody_is_back();
        assert!(asking.takes() && !asking.takes());
    }

    #[test]
    fn a_no_lasts_until_the_next_click() {
        let mut asking = Asking::default();
        asking.is_wanted();
        assert!(asking.takes());
        asking.ends(at(AtApp::SaidNo).as_ref());
        asking.somebody_is_back();
        assert!(!asking.takes());
        assert_eq!(asking.why_not(), Trouble::App(AtApp::SaidNo));
        asking.is_wanted();
        assert!(asking.takes());
    }

    #[test]
    fn it_goes_on_by_itself_once_the_app_is_open() {
        let mut asking = Asking::default();
        asking.is_wanted();
        for why in [AtApp::NotYet, AtApp::NotOpen, AtApp::SwitchedOff] {
            assert!(asking.takes());
            asking.ends(at(why).as_ref());
        }
        assert!(asking.takes());
        asking.ends(at(AtApp::Silent).as_ref());
        assert!(!asking.takes());
        assert_eq!(asking.why_not(), Trouble::App(AtApp::Silent));
    }
}
