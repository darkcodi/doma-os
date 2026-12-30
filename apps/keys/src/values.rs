//! Values that somebody looks at or has copied. **Each of them is here for a minute at most,** and none of them is anywhere else in this
//! program for longer than a view lives.

use doma_keys::{Digits, Id, Secret};
use jiff::Timestamp;
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

/// How long a value shows, and how long it is on the clipboard.
pub const MINUTE: Duration = Duration::from_secs(60);

/// Wiped once nobody has it any more. The clipboard only borrows it.
pub type Text = Arc<Zeroizing<String>>;

/// Which value it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Which {
    pub id: Id,
    pub field: String,
    /// An earlier value, from this time.
    pub since: Option<Timestamp>,
}

pub struct Shown {
    pub which: Which,
    pub text: Text,
    number: u64,
}

pub struct Copied {
    pub text: Text,
    /// `Password of GitHub`
    pub what: String,
    number: u64,
}

/// The one-time code of the chosen entry, and when it was told.
pub struct Code {
    pub id: Id,
    pub digits: Digits,
    told: Timestamp,
}

impl Code {
    /// So many seconds it counts from now on. 0: there is another one.
    pub fn left(&self, now: Timestamp) -> u32 {
        let gone = now.duration_since(self.told).as_secs().max(0);
        self.digits
            .left
            .saturating_sub(u32::try_from(gone).unwrap_or(u32::MAX))
    }
}

#[derive(Default)]
pub struct Values {
    shown: Vec<Shown>,
    copied: Option<Copied>,
    pub code: Option<Code>,
    last: u64,
}

impl Values {
    /// It shows from now on. Hide it after a [`MINUTE`] with this number.
    pub fn show(&mut self, which: Which, secret: Secret) -> u64 {
        self.shown.retain(|shown| shown.which != which);
        self.last += 1;
        self.shown.push(Shown {
            which,
            text: Arc::new(secret.into()),
            number: self.last,
        });
        self.last
    }

    pub fn hide(&mut self, which: &Which) {
        self.shown.retain(|shown| shown.which != *which);
    }

    /// A minute is over. An older number than that of the value says nothing: it was shown again meanwhile.
    pub fn is_over(&mut self, number: u64) {
        self.shown.retain(|shown| shown.number != number);
        self.copied.take_if(|copied| copied.number == number);
    }

    pub fn shown(&self, which: &Which) -> Option<&Text> {
        let mut shown = self.shown.iter();
        shown
            .find(|shown| shown.which == *which)
            .map(|shown| &shown.text)
    }

    /// It is on the clipboard from now on, in place of the last one.
    pub fn copy(&mut self, what: String, secret: Secret) -> (Text, u64) {
        self.last += 1;
        let text: Text = Arc::new(secret.into());
        self.copied = Some(Copied {
            text: text.clone(),
            what,
            number: self.last,
        });
        (text, self.last)
    }

    pub fn copied(&self) -> Option<&Copied> {
        self.copied.as_ref()
    }

    pub fn told(&mut self, id: Id, digits: Digits, now: Timestamp) {
        self.code = Some(Code {
            id,
            digits,
            told: now,
        });
    }

    /// Something else is on the clipboard.
    pub fn forget_copied(&mut self) {
        self.copied = None;
    }

    /// Another entry is chosen. What was copied stays, because somebody wants to paste it.
    pub fn hide_all(&mut self) {
        self.shown.clear();
        self.code = None;
    }

    /// The screen is locked, or Doma Keys is.
    pub fn forget(&mut self) {
        self.hide_all();
        self.copied = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn which(field: &str) -> Which {
        Which {
            id: Id::parse(&"0".repeat(32)).unwrap(),
            field: field.into(),
            since: None,
        }
    }

    #[test]
    fn each_value_has_a_minute_of_its_own() {
        let mut values = Values::default();
        let first = values.show(which("password"), Secret::new("horse"));
        let second = values.show(which("password"), Secret::new("horse"));
        values.is_over(first);
        assert_eq!(***values.shown(&which("password")).unwrap(), "horse");
        values.is_over(second);
        assert!(values.shown(&which("password")).is_none());
    }

    #[test]
    fn the_clipboard_loses_it_with_the_window() {
        let mut values = Values::default();
        let (text, _) = values.copy("Password of GitHub".into(), Secret::new("horse"));
        let borrowed = Arc::downgrade(&text);
        drop(text);
        assert!(borrowed.upgrade().is_some());
        values.hide_all();
        assert!(borrowed.upgrade().is_some());
        values.forget();
        assert!(borrowed.upgrade().is_none());
    }
}
