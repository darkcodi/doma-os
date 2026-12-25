//! The keyboard layouts that can be typed on here, and which one is in use.
//!
//! A password typed in the wrong layout looks like a wrong password, and the dots don't show why. So wherever a password is
//! typed and there is more than one layout, the one in use can be read and changed.

use doma_toolkit::ViewCx;

/// The names come from the keyboard itself, so nothing is offered that it doesn't have.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layouts {
    /// Such as `English (US)`.
    names: Vec<String>,
    current: usize,
}

impl Layouts {
    /// `current` counts from 0. A number that isn't in the list is the first one.
    pub fn new(names: &[String], current: u32) -> Layouts {
        let current = current as usize;
        Layouts {
            names: names.to_vec(),
            current: if current < names.len() { current } else { 0 },
        }
    }

    pub fn of(cx: &ViewCx) -> Layouts {
        Layouts::new(cx.keyboard_layouts(), cx.keyboard_layout())
    }

    /// The name of the one in use, if there is anything to choose.
    pub fn choice(&self) -> Option<&str> {
        let name = self.names.get(self.current)?;
        (self.names.len() > 1).then_some(name)
    }

    /// The one after the one in use, and after the last one the first.
    pub fn next(&self) -> u32 {
        ((self.current + 1) % self.names.len().max(1)) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layouts(names: &[&str], current: u32) -> Layouts {
        let names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
        Layouts::new(&names, current)
    }

    #[test]
    fn one_layout_offers_no_choice() {
        assert_eq!(layouts(&["German"], 0).choice(), None);
        // Before there is a keyboard.
        assert_eq!(
            (layouts(&[], 0).choice(), layouts(&[], 0).next()),
            (None, 0)
        );
    }

    #[test]
    fn after_the_last_one_comes_the_first() {
        let three = ["English (US)", "German", "French"];
        assert_eq!(layouts(&three, 0).next(), 1);
        assert_eq!(layouts(&three, 2).next(), 0);
        assert_eq!(layouts(&three, 2).choice(), Some("French"));
    }

    #[test]
    fn a_layout_that_isnt_there_is_the_first() {
        let two = layouts(&["English (US)", "German"], 7);
        assert_eq!((two.choice(), two.next()), (Some("English (US)"), 1));
    }
}
