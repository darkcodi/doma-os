//! A field that holds a number.

use crate::{
    control::{Input, InputCx},
    event::{Key, Value, What},
};

/// A number and what it can be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Number {
    pub value: f64,
    pub least: f64,
    pub most: f64,
    /// How far `Up` and `Down` go.
    pub step: f64,
}

impl Number {
    pub(super) fn written(&self) -> String {
        self.value.to_string()
    }

    /// The number a text says, if it is one that is allowed.
    pub(super) fn read(&self, text: &str) -> Option<f64> {
        let number: f64 = text.trim().replace(',', ".").parse().ok()?;
        (self.least..=self.most).contains(&number).then_some(number)
    }

    /// Whether what is typed can stay as it is: it says this number, or isn't a number yet.
    pub(super) fn leaves(&self, text: &str) -> bool {
        self.read(text).is_none_or(|number| number == self.value)
    }

    pub(super) fn tell(&self, text: &str, cx: &mut InputCx) {
        if let Some(number) = self.read(text).filter(|number| *number != self.value) {
            cx.tell(What::Change(Value::Number(number)));
        }
    }

    /// Steps, and letters that no number has.
    pub(super) fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let Input::Key(press) = input else {
            return false;
        };
        let steps = match press.key {
            Key::Up => 1.0,
            Key::Down => -1.0,
            Key::PageUp => 10.0,
            Key::PageDown => -10.0,
            _ => {
                return press.text.as_ref().is_some_and(|text| {
                    !text
                        .chars()
                        .all(|letter| letter.is_ascii_digit() || ".,-".contains(letter))
                });
            }
        };
        if !press.mods.is_none() {
            return false;
        }
        let next = (self.value + steps * self.step).clamp(self.least, self.most);
        if next != self.value {
            cx.tell(What::Change(Value::Number(next)));
        }
        true
    }
}
