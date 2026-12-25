//! What the three models have in common.

use std::fmt;

use zeroize::Zeroizing;

/// Names a request, so that a late answer isn't taken for the answer to a newer one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ticket(u64);

#[derive(Debug, Default)]
pub(super) struct Tickets(u64);

impl Tickets {
    pub fn next(&mut self) -> Ticket {
        self.0 += 1;
        Ticket(self.0)
    }
}

/// Why something didn't work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The network didn't take the password, or no network could. The sentence is for the owner.
    WrongPassword(String),
    /// Anything else, as a sentence for the owner.
    Said(String),
}

impl Failure {
    pub fn said(text: impl Into<String>) -> Self {
        Failure::Said(text.into())
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Failure::WrongPassword(text) | Failure::Said(text)) = self;
        f.write_str(text)
    }
}

/// A password on its way from the field to the system. It never shows up in a log, and is wiped when it is dropped.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Password(Zeroizing<String>);

impl Password {
    pub fn new(text: impl Into<String>) -> Self {
        Password(Zeroizing::new(text.into()))
    }

    /// The text itself. Hand it to whoever needs it and to nobody else.
    pub fn reveal(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.is_empty() {
            "Password(empty)"
        } else {
            "Password(hidden)"
        })
    }
}

/// The switch at the top of a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Switch {
    pub on: bool,
    pub enabled: bool,
}

/// What the big list of a page shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body<Row> {
    /// Words in place of rows, and whether **Try again** makes sense.
    Words {
        text: String,
        again: bool,
    },
    Rows(Vec<Row>),
}

impl<Row> Body<Row> {
    pub(super) fn words(text: impl Into<String>) -> Self {
        Body::Words {
            text: text.into(),
            again: false,
        }
    }

    pub(super) fn failed(text: impl Into<String>) -> Self {
        Body::Words {
            text: text.into(),
            again: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    /// The control ID.
    pub id: &'static str,
    pub text: &'static str,
    pub enabled: bool,
    /// `Return` presses it.
    pub default: bool,
}

impl Button {
    pub(super) fn new(id: &'static str, text: &'static str) -> Self {
        Button {
            id,
            text,
            enabled: true,
            default: false,
        }
    }

    pub(super) fn default(self) -> Self {
        Button {
            default: true,
            ..self
        }
    }

    pub(super) fn when(self, enabled: bool) -> Self {
        Button { enabled, ..self }
    }
}

/// What the radio of a page can do right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Radio {
    /// This computer has none.
    Missing,
    /// Switched off by a key or a switch on the computer itself, which no program can undo.
    Blocked,
    Off,
    On,
}

/// What a page knows about the system behind it.
#[derive(Debug, Clone, PartialEq)]
pub enum Known<T> {
    /// Nobody has answered yet.
    NotYet,
    /// Nobody will: the sentence says why.
    Gone(String),
    Seen(T),
}

impl<T> Known<T> {
    pub fn seen(&self) -> Option<&T> {
        match self {
            Known::Seen(seen) => Some(seen),
            _ => None,
        }
    }

    pub(super) fn seen_mut(&mut self) -> Option<&mut T> {
        match self {
            Known::Seen(seen) => Some(seen),
            _ => None,
        }
    }
}

/// Names come from strangers: anybody near you can call a network or a phone whatever they like. Nothing invisible gets
/// through, and nothing that starts a new line or turns the direction of the text around. The two joiners stay, because
/// Persian and many emoji need them.
pub(super) fn plain(name: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(u32::from(c),
                0xad | 0x61c | 0x115f..=0x1160 | 0x180b..=0x180f | 0x200b | 0x200e..=0x200f | 0x2028..=0x202e | 0x2060..=0x206f
                | 0x3164 | 0xfeff | 0xffa0 | 0xfff0..=0xfffb | 0xe0000..=0xe0fff)
    };
    name.chars()
        .map(|c| if hidden(c) { '\u{fffd}' } else { c })
        .collect()
}

/// Puts new entries where they belong and leaves the others where they are, because a list that sorts itself anew moves away
/// under the pointer. `fresh` is in the best order and has every entry once.
pub(super) fn settle<K: PartialEq + Clone>(order: &mut Vec<K>, fresh: &[K]) {
    order.retain(|key| fresh.contains(key));
    let mut before: Option<&K> = None;
    for key in fresh {
        if !order.contains(key) {
            let at = before
                .and_then(|before| order.iter().position(|other| other == before))
                .map_or(0, |at| at + 1);
            order.insert(at, key.clone());
        }
        before = Some(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_never_shows_up_in_a_log() {
        let password = Password::new("correct horse");
        assert_eq!(format!("{password:?}"), "Password(hidden)");
        assert_eq!(password.reveal(), "correct horse");
    }

    #[test]
    fn rows_stay_where_they_are() {
        let mut order = vec!["b", "d", "a"];
        settle(&mut order, &["a", "b", "c", "d"]);
        assert_eq!(order, ["b", "c", "d", "a"]);
        settle(&mut order, &["x", "a", "c"]);
        assert_eq!(order, ["x", "c", "a"]);
        settle(&mut order, &[]);
        assert!(order.is_empty());
    }

    #[test]
    fn names_of_strangers_stay_on_their_line() {
        assert_eq!(plain("Café 家"), "Café 家");
        assert_eq!(plain("a\nb\u{202e}c"), "a\u{fffd}b\u{fffd}c");
    }
}
