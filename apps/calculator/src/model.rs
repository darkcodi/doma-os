//! What the buttons do.
//!
//! It works as the calculator of Windows 2000 does in its standard view: from left to right, whatever comes first in
//! mathematics, and `=` again repeats the last operation. Numbers are fractions, so a third times three is one.

use doma_numbers::{Notation, parse, root, rounded};
use num_rational::BigRational;
use num_traits::Zero;

/// A button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Button {
    Digit(u8),
    Point,
    /// `+/-`
    Sign,
    Do(Operation),
    Equals,
    Percent,
    Root,
    /// `1/x`
    Reciprocal,
    Backspace,
    /// `CE`: only the number that shows.
    ClearEntry,
    /// `C`: everything but the memory.
    Clear,
    MemoryClear,
    MemoryRecall,
    MemoryStore,
    MemoryAdd,
}

/// What needs two numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Operation {
    Add,
    Subtract,
    Multiply,
    Divide,
}

/// Why there is no number. `C` goes on from there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    ByZero,
    BelowZero,
    TooLarge,
    TooSmall,
}

impl Trouble {
    pub fn words(self) -> &'static str {
        match self {
            Trouble::ByZero => "Cannot divide by zero",
            Trouble::BelowZero => "Cannot take the root of a negative number",
            Trouble::TooLarge => "The number is too large",
            Trouble::TooSmall => "The number is too small",
        }
    }
}

/// So many digits can be typed, and an answer has no more.
pub const DIGITS: usize = 32;
/// A number that isn't exact, such as a root, is kept with more digits than show. So the root of 2 times itself is 2.
const KEPT: usize = 40;
const OF_A_ROOT: usize = 50;
/// A fraction with more binary digits than this isn't kept exactly any more, because each step would take longer.
const LONG: u64 = 4096;
/// There is an end at 10^10000 and at its fraction.
const LARGEST_BITS: i64 = 33_219;

#[derive(Debug, Clone, PartialEq, Default)]
struct Number {
    value: BigRational,
    /// Something was rounded on the way.
    rough: bool,
}

impl Number {
    fn new(value: BigRational, rough: bool) -> Result<Number, Trouble> {
        if value.is_zero() {
            return Ok(Number::default());
        }
        let (above, below) = (value.numer().bits(), value.denom().bits());
        match above as i64 - below as i64 {
            size if size > LARGEST_BITS => return Err(Trouble::TooLarge),
            size if size < -LARGEST_BITS => return Err(Trouble::TooSmall),
            _ => {}
        }
        if rough || above + below > LONG {
            let value = rounded(&value, KEPT).number();
            return Ok(Number { value, rough: true });
        }
        Ok(Number { value, rough })
    }

    fn with(&self, other: &Number, value: BigRational) -> Result<Number, Trouble> {
        Number::new(value, self.rough || other.rough)
    }
}

impl Operation {
    fn of(self, left: &Number, right: &Number) -> Result<Number, Trouble> {
        let (a, b) = (&left.value, &right.value);
        let value = match self {
            Operation::Add => a + b,
            Operation::Subtract => a - b,
            Operation::Multiply => a * b,
            Operation::Divide if b.is_zero() => return Err(Trouble::ByZero),
            Operation::Divide => a / b,
        };
        left.with(right, value)
    }
}

/// The state behind the display.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Calculator {
    /// How numbers are written here.
    notation: Notation,
    /// What is being typed, with a point as decimal sign. `None` while the display shows an answer.
    typed: Option<String>,
    /// The number that shows, once it isn't typed any more.
    shown: Number,
    /// The first number of the operation, or the last answer.
    left: Number,
    operation: Option<Operation>,
    /// The operation still waits to be done.
    waits: bool,
    /// The last button was an operation, so the next one takes its place.
    just_chosen: bool,
    /// After `=`: the second number, which another `=` uses again.
    again: Option<Number>,
    memory: Number,
    trouble: Option<Trouble>,
}

impl Calculator {
    pub fn new(notation: Notation) -> Calculator {
        Calculator {
            notation,
            ..Calculator::default()
        }
    }

    pub fn press(&mut self, button: Button) {
        if self.trouble.is_some() {
            // Nothing goes on from here but the beginning.
            if matches!(button, Button::Clear | Button::ClearEntry) {
                self.clear();
            }
        } else if let Err(trouble) = self.work(button) {
            self.clear();
            self.trouble = Some(trouble);
        }
    }

    fn work(&mut self, button: Button) -> Result<(), Trouble> {
        match button {
            Button::Digit(digit) => {
                let typed = self.typing();
                if typed == "0" {
                    typed.clear();
                }
                if typed.bytes().filter(u8::is_ascii_digit).count() < DIGITS {
                    typed.push(char::from(b'0' + digit.min(9)));
                }
                return Ok(());
            }
            Button::Point => {
                let typed = self.typing();
                if !typed.contains('.') {
                    typed.push('.');
                }
                return Ok(());
            }
            // Only what was typed can be taken back.
            Button::Backspace => {
                if let Some(typed) = &mut self.typed {
                    typed.pop();
                    if matches!(typed.as_str(), "" | "-" | "-0") {
                        *typed = "0".into();
                    }
                }
                return Ok(());
            }
            Button::Sign => {
                if let Some(typed) = &mut self.typed {
                    match typed.strip_prefix('-') {
                        Some(rest) => *typed = rest.into(),
                        None if typed != "0" => typed.insert(0, '-'),
                        None => {}
                    }
                    return Ok(());
                }
            }
            Button::ClearEntry => {
                self.typed = None;
                self.typing();
                return Ok(());
            }
            Button::Clear => {
                self.clear();
                return Ok(());
            }
            _ => {}
        }
        self.finish_typing();
        let one = || BigRational::from_integer(1.into());
        let shown = &self.shown;
        match button {
            Button::Do(operation) => return self.choose(operation),
            Button::Equals => return self.equals(),
            Button::MemoryClear => {
                self.memory = Number::default();
                return Ok(());
            }
            Button::MemoryStore => {
                self.memory = shown.clone();
                return Ok(());
            }
            Button::MemoryAdd => {
                self.memory = Operation::Add.of(&self.memory, shown)?;
                return Ok(());
            }
            Button::MemoryRecall => self.shown = self.memory.clone(),
            Button::Sign => self.shown.value = -shown.value.clone(),
            // Of the first number: 200 + 10 % is 200 + 20.
            Button::Percent => {
                let hundred = BigRational::from_integer(100.into());
                self.shown = self
                    .left
                    .with(shown, &self.left.value * &shown.value / hundred)?;
            }
            Button::Root => {
                let (value, exact) = root(&shown.value, OF_A_ROOT).ok_or(Trouble::BelowZero)?;
                self.shown = Number {
                    value,
                    rough: shown.rough || !exact,
                };
            }
            Button::Reciprocal if shown.value.is_zero() => return Err(Trouble::ByZero),
            Button::Reciprocal => {
                self.shown = Number::new(one() / &shown.value, shown.rough)?;
            }
            _ => {}
        }
        self.just_chosen = false;
        Ok(())
    }

    /// `+`, `-`, `*` or `/`. It does the one before, and waits for its own second number.
    fn choose(&mut self, operation: Operation) -> Result<(), Trouble> {
        if !self.just_chosen {
            if let Some(before) = self.operation.filter(|_| self.waits) {
                self.shown = before.of(&self.left, &self.shown)?;
            }
            self.left = self.shown.clone();
        }
        self.operation = Some(operation);
        self.waits = true;
        self.just_chosen = true;
        self.again = None;
        Ok(())
    }

    fn equals(&mut self) -> Result<(), Trouble> {
        if let Some(operation) = self.operation {
            let (left, right) = match self.again.take() {
                // Once more, with the answer or with what was typed since.
                Some(right) => (&self.shown, right),
                None => (&self.left, self.shown.clone()),
            };
            self.shown = operation.of(left, &right)?;
            self.again = Some(right);
        }
        self.left = self.shown.clone();
        self.waits = false;
        self.just_chosen = false;
        Ok(())
    }

    /// Everything from the beginning, but not the memory.
    fn clear(&mut self) {
        *self = Calculator {
            memory: std::mem::take(&mut self.memory),
            ..Calculator::new(self.notation)
        };
    }

    fn typing(&mut self) -> &mut String {
        self.just_chosen = false;
        self.typed.get_or_insert_with(|| "0".into())
    }

    fn finish_typing(&mut self) {
        if let Some(typed) = self.typed.take() {
            let value = parse(&typed, Notation::Point).unwrap_or_default();
            self.shown = Number {
                value,
                rough: false,
            };
        }
    }

    /// Takes a number from the clipboard, as if it had been typed. Anything else changes nothing.
    pub fn paste(&mut self, text: &str) {
        if self.trouble.is_some() {
            return;
        }
        let number = parse(text, self.notation).and_then(|value| Number::new(value, false).ok());
        if let Some(number) = number {
            self.typed = None;
            self.shown = number;
            self.just_chosen = false;
        }
    }

    pub fn trouble(&self) -> Option<Trouble> {
        self.trouble
    }

    /// What the display shows, with or without signs between the thousands.
    pub fn display(&self, grouped: bool) -> String {
        if let Some(trouble) = self.trouble {
            return trouble.words().into();
        }
        let text = match &self.typed {
            Some(typed) => typed.clone(),
            None => written(&self.shown.value),
        };
        self.as_here(&text, grouped)
    }

    /// For the clipboard: the number without signs between the thousands. `None` if there is none.
    pub fn copy(&self) -> Option<String> {
        self.trouble.is_none().then(|| self.display(false))
    }

    /// What is in the memory. `None` if that is nothing.
    pub fn memory(&self) -> Option<String> {
        let memory = &self.memory.value;
        (!memory.is_zero()).then(|| self.as_here(&written(memory), false))
    }

    /// Puts in the signs that are used here.
    fn as_here(&self, text: &str, grouped: bool) -> String {
        let digits = text.trim_start_matches('-');
        let sign = &text[..text.len() - digits.len()];
        let end = digits.find(['.', 'e']).unwrap_or(digits.len());
        let (whole, rest) = digits.split_at(end);
        let mut all = String::from(sign);
        for (at, digit) in whole.chars().enumerate() {
            if grouped && at > 0 && (whole.len() - at).is_multiple_of(3) {
                all.push(self.notation.grouping());
            }
            all.push(digit);
        }
        let mark = self.notation.mark().to_string();
        all.push_str(&rest.replacen('.', &mark, 1));
        all
    }
}

/// With a point, and as the original writes it: in full if 32 digits are enough for that, and otherwise as `1.5e+40`.
fn written(number: &BigRational) -> String {
    /// After so many zeros, digits at the end are worth more than the place of the point.
    const ZEROS: i64 = 2;
    let most = DIGITS as i64;
    let mut round = rounded(number, DIGITS);
    let decimals = |digits: &str, point: i64| digits.len() as i64 - point;
    if decimals(&round.digits, round.point) > most && (-ZEROS..=0).contains(&round.point) {
        round = rounded(number, (most + round.point) as usize);
    }
    let (digits, point) = (&round.digits, round.point);
    if digits.is_empty() {
        return "0".into();
    }
    if point > most || decimals(digits, point) > most {
        return format!("{}e{:+}", round.head('.'), point - 1);
    }
    let sign = if round.negative { "-" } else { "" };
    if point <= 0 {
        let zeros = "0".repeat(point.unsigned_abs() as usize);
        return format!("{sign}0.{zeros}{digits}");
    }
    let whole = point as usize;
    if digits.len() <= whole {
        format!("{sign}{digits:0<whole$}")
    } else {
        format!("{sign}{}.{}", &digits[..whole], &digits[whole..])
    }
}

#[cfg(test)]
mod tests;
