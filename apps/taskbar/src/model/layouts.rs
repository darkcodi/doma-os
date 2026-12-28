//! The keyboard layouts in the tray: two letters for the one in use, and a menu with all of them.

use super::menu::{Entry, Kind};
use super::tray::{Opens, Sign};
use super::{Act, plain};
use doma_profile::{Keyboard, NextLayout, Shortcut, next_layout_is_taken};

/// What the compositor and the profile say about them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layouts {
    /// Such as `English (US)`, in the order of the profile.
    pub names: Vec<String>,
    pub current: u32,
    pub keys: Keys,
}

/// What the profile says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keys {
    /// The owner wants to see the sign.
    pub shows: bool,
    /// What goes on to the next one, such as `Super+Space`. `None` if no key does, or if it has another meaning.
    pub next: Option<&'static str>,
}

impl Default for Keys {
    fn default() -> Self {
        Keys::of(&Keyboard::default(), &[])
    }
}

impl Keys {
    pub fn of(keyboard: &Keyboard, shortcuts: &[Shortcut]) -> Keys {
        let next = keyboard.next_layout;
        // A shortcut of one's own comes first.
        let taken = next_layout_is_taken(next, shortcuts);
        Keys {
            shows: keyboard.show_layout,
            next: (next != NextLayout::None && !taken).then(|| next.title()),
        }
    }
}

impl Layouts {
    pub fn name(&self) -> Option<&str> {
        self.names.get(self.current as usize).map(String::as_str)
    }

    /// Only if there is something to choose.
    pub fn sign(&self) -> Option<Sign> {
        let name = self.name()?;
        (self.keys.shows && self.names.len() > 1).then(|| Sign {
            opens: Opens::Panel,
            ..Sign::new("tray.layout", "", "Keyboard layout", name.into())
        })
    }

    pub fn menu(&self) -> Vec<Entry> {
        let one = |(at, name): (usize, &String)| {
            let at = at as u32;
            let name = plain(name, 60);
            Entry::new(format!("tray.layout.{}", at + 1), &name, Act::Layout(at))
                .kind(Kind::Layout(at == self.current))
        };
        let mut entries: Vec<Entry> = self.names.iter().enumerate().map(one).collect();
        entries.push(Entry::separator());
        if let Some(keys) = self.keys.next {
            entries.push(Entry::only(Kind::Note, format!("{keys} changes over")));
            entries.push(Entry::separator());
        }
        entries.push(Entry::new(
            "tray.layout.settings",
            "Keyboard…",
            Act::Settings("keyboard/layouts".into()),
        ));
        entries
    }
}
