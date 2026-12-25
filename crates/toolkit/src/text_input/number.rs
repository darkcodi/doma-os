//! A field that holds a number.

use crate::{
    control::{Input, InputCx},
    event::{Key, KeyPress, Value, What},
};

/// The number there was before somebody typed.
#[derive(Debug, Default)]
struct Before(Option<f64>);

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

    /// Whether the text is a mistake. Nothing at all, a sign or a point can still become a number.
    pub(super) fn refuses(&self, text: &str) -> bool {
        !matches!(text.trim(), "" | "-" | "." | ",") && self.read(text).is_none()
    }

    /// Tells the app what is typed. While that is nothing it can have, the number from before is back.
    pub(super) fn tell(&self, text: &str, cx: &mut InputCx) {
        let before = *cx.state::<Before>().0.get_or_insert(self.value);
        self.tell_number(self.read(text).unwrap_or(before), cx);
    }

    pub(super) fn tell_number(&self, number: f64, cx: &mut InputCx) {
        if number != self.value {
            cx.tell(What::Change(Value::Number(number)));
        }
    }

    /// The number that is there now is meant.
    pub(super) fn accept(&self, cx: &mut InputCx) {
        cx.state::<Before>().0 = None;
    }

    /// The number after a key that goes further.
    pub(super) fn step(&self, press: &KeyPress) -> Option<Number> {
        let steps = match press.key {
            Key::Up => 1.0,
            Key::Down => -1.0,
            Key::PageUp => 10.0,
            Key::PageDown => -10.0,
            _ => return None,
        };
        if !press.mods.is_none() {
            return None;
        }
        // Three tenths are 0.3, not 0.30000000000000004.
        let digits = |number: f64| {
            let written = number.to_string();
            written.split_once('.').map_or(0, |(_, after)| after.len())
        };
        let digits = digits(self.value).max(digits(self.step));
        let next = self.value + steps * self.step;
        let next: f64 = format!("{next:.digits$}").parse().unwrap_or(next);
        Some(Number {
            // And nothing less than nothing is 0, not -0.
            value: next.clamp(self.least, self.most) + 0.0,
            ..*self
        })
    }
}

/// Whether a key types what no number has.
pub(super) fn is_no_digit(press: &KeyPress) -> bool {
    press.text.as_ref().is_some_and(|text| {
        !text
            .chars()
            .all(|letter| letter.is_ascii_digit() || ".,-".contains(letter))
    })
}

/// Whether typing ends with this input.
pub(super) fn ends_typing(input: &Input) -> bool {
    match input {
        Input::Blur => true,
        Input::Unused(press) => press.key == Key::Return,
        _ => false,
    }
}
