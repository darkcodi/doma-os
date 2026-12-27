//! Sums, worked out exactly.
//!
//! Every number is a fraction of whole numbers of any length, so `0.1 + 0.2` is `0.3` and nothing is rounded on the way.
//! Only what is shown at the end may be. The answer then says `≈` instead of `=`.
//!
//! A sum may be half typed: `12*7+` answers what stands there so far.

mod units;

use doma_numbers as number;
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, Signed, ToPrimitive, Zero};
use units::{Dimension, Unit};

pub use doma_numbers::Notation;

/// Longer text than this is no sum anybody types.
const LONGEST: usize = 200;
/// Numbers with more binary digits than this would take noticeable time, and nobody could read them.
const LARGEST: u64 = 50_000;

/// The result of a sum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// `84`, or `8.04672 km`.
    pub text: String,
    /// What was worked out: `12*7 =`, or `1/3 ≈` if the text is rounded.
    pub asked: String,
    /// What goes to the clipboard. The number alone, so that it can be pasted into a table.
    pub copy: String,
    pub exact: bool,
}

/// Works out what was typed, if it is a sum. A number by itself, a date or a word isn't one.
pub fn answer(typed: &str, notation: Notation) -> Option<Answer> {
    let typed = typed.trim().trim_end_matches('=').trim_end();
    if typed.is_empty() || typed.len() > LONGEST || is_date(typed) {
        return None;
    }
    let tokens = read(typed, notation)?;
    let finished = tokens.len() - unfinished(&tokens);
    let mut parser = Parser {
        tokens: &tokens[..finished],
        at: 0,
        worked: false,
        depth: 0,
    };
    let value = parser.conversion()?;
    if parser.at != finished || !parser.worked {
        return None;
    }

    let used = tokens[..finished].last().map_or(0, |t| t.end);
    let open = tokens[..finished].iter().fold(0i32, |open, t| match t.is {
        Is::Open => open + 1,
        Is::Close => open - 1,
        _ => open,
    });
    let mark = notation.of(typed);
    let number = if value.percent {
        &value.number * BigRational::from_integer(BigInt::from(100))
    } else {
        value.number.clone()
    };
    let shown = number::show(&number, mark);
    let mut text = shown.text.clone();
    if value.percent {
        text.push('%');
    } else if let Some(unit) = value.unit {
        text.push(' ');
        text.push_str(unit.label(number.abs().is_one()));
    }
    Some(Answer {
        text,
        asked: format!(
            "{}{} {}",
            &typed[..used],
            ")".repeat(open.max(0) as usize),
            if shown.exact { "=" } else { "≈" }
        ),
        copy: shown.copy,
        exact: shown.exact,
    })
}

/// `2026-12-24` is a day, or the beginning of a file name.
fn is_date(typed: &str) -> bool {
    let parts: Vec<&str> = typed.split('-').collect();
    matches!(parts[..], [year, month, day]
        if year.len() == 4 && month.len() == 2 && day.len() == 2
        && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit())))
}

#[derive(Debug, Clone, PartialEq)]
enum Is {
    Number(BigRational),
    Unit(&'static Unit),
    /// `in` is an inch or the word before the unit that is wanted.
    In,
    /// `to`, `as`: the unit that is wanted follows.
    To,
    Of,
    Plus,
    Minus,
    Times,
    Over,
    Power,
    Percent,
    Open,
    Close,
}

#[derive(Debug, Clone)]
struct Token {
    is: Is,
    /// Where it ends in the text.
    end: usize,
}

/// Splits the text. `None` if there is anything in it that no sum contains.
fn read(typed: &str, notation: Notation) -> Option<Vec<Token>> {
    let mut tokens: Vec<Token> = Vec::new();
    let mut at = 0;
    while let Some(c) = typed[at..].chars().next() {
        let rest = &typed[at..];
        let (is, len) = match c {
            c if c.is_whitespace() => {
                at += c.len_utf8();
                continue;
            }
            '0'..='9' | '.' | ',' => {
                let (number, len) = number::read(rest, notation)?;
                (Is::Number(number), len)
            }
            '+' => (Is::Plus, 1),
            '-' if rest.starts_with("->") => (Is::To, 2),
            '-' | '−' | '–' => (Is::Minus, c.len_utf8()),
            '*' if rest.starts_with("**") => (Is::Power, 2),
            '*' | '×' | '·' => (Is::Times, c.len_utf8()),
            '/' | '÷' | ':' => (Is::Over, c.len_utf8()),
            '^' => (Is::Power, 1),
            '%' => (Is::Percent, 1),
            '(' => (Is::Open, 1),
            ')' => (Is::Close, 1),
            '→' => (Is::To, c.len_utf8()),
            c if c.is_alphabetic() || c == '°' => word(rest)?,
            _ => return None,
        };
        at += len;
        tokens.push(Token { is, end: at });
    }
    (!tokens.is_empty()).then_some(tokens)
}

fn word(rest: &str) -> Option<(Is, usize)> {
    // The longest unit counts: `km/h` before `km`, and `fl oz` before nothing at all.
    if let Some((unit, len)) = units::read(rest) {
        let is = if rest[..len].eq_ignore_ascii_case("in") {
            Is::In
        } else {
            Is::Unit(unit)
        };
        return Some((is, len));
    }
    let len = rest
        .find(|c: char| !c.is_alphabetic())
        .unwrap_or(rest.len());
    let is = match rest[..len].to_lowercase().as_str() {
        "x" => Is::Times,
        "to" | "as" | "into" => Is::To,
        "of" => Is::Of,
        _ => return None,
    };
    Some((is, len))
}

/// How many tokens at the end still wait for what comes next.
fn unfinished(tokens: &[Token]) -> usize {
    let mut end = tokens.len();
    while end > 0 {
        let waits = match &tokens[end - 1].is {
            Is::Plus | Is::Minus | Is::Times | Is::Over | Is::Power | Is::Open => true,
            Is::To | Is::Of => true,
            // `10 cm in` waits for a unit. `10 in` is ten inches.
            Is::In => end > 1 && !matches!(tokens[end - 2].is, Is::Number(_) | Is::In | Is::To),
            _ => false,
        };
        if !waits {
            break;
        }
        end -= 1;
    }
    tokens.len() - end
}

#[derive(Debug, Clone)]
struct Value {
    number: BigRational,
    unit: Option<&'static Unit>,
    /// `number` is the fraction: 10% is 1/10.
    percent: bool,
}

impl Value {
    fn plain(number: BigRational) -> Value {
        Value {
            number,
            unit: None,
            percent: false,
        }
    }

    /// Too long numbers end the sum here, before the next step makes them longer still.
    fn checked(self) -> Option<Value> {
        let bits = self.number.numer().bits() + self.number.denom().bits();
        (bits <= LARGEST).then_some(self)
    }
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    /// Something was worked out. `5 km` alone is no sum.
    worked: bool,
    depth: u32,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Is> {
        self.tokens.get(self.at).map(|t| &t.is)
    }

    fn take(&mut self, is: &Is) -> bool {
        let there = self.peek() == Some(is);
        self.at += usize::from(there);
        there
    }

    /// `5 km + 300 m to mi`
    fn conversion(&mut self) -> Option<Value> {
        let value = self.sum()?;
        let inches = self.at > 0 && self.tokens[self.at - 1].is == Is::In;
        // `5 in cm` leaves out the word between.
        let asked = self.take(&Is::To) || self.take(&Is::In) || inches;
        let unit = match self.peek() {
            Some(Is::Unit(unit)) if asked => *unit,
            Some(Is::In) if asked => units::inch(),
            _ => return Some(value),
        };
        self.at += 1;
        self.worked = true;
        let from = value.unit?;
        Value {
            number: from.convert(&value.number, unit)?,
            unit: Some(unit),
            percent: false,
        }
        .checked()
    }

    fn sum(&mut self) -> Option<Value> {
        let mut left = self.product()?;
        loop {
            let minus = match self.peek() {
                Some(Is::Plus) => false,
                Some(Is::Minus) => true,
                _ => return Some(left),
            };
            self.at += 1;
            let right = self.product()?;
            self.worked = true;
            left = add(left, right, minus)?.checked()?;
        }
    }

    fn product(&mut self) -> Option<Value> {
        let mut left = self.signed()?;
        loop {
            let over = match self.peek() {
                Some(Is::Times) => false,
                Some(Is::Over) => true,
                // `10% of 250`. Nothing else is "of" something.
                Some(Is::Of) if left.percent => false,
                // `2(3+4)` and `(1+2)(3+4)`. Two numbers in a row are a mistake.
                Some(Is::Open) => {
                    self.at -= 1;
                    false
                }
                _ => return Some(left),
            };
            self.at += 1;
            let right = self.signed()?;
            self.worked = true;
            left = if over {
                divide(left, right)?
            } else {
                multiply(left, right)?
            }
            .checked()?;
        }
    }

    /// The sign goes with the whole power: `-2^2` is -4.
    fn signed(&mut self) -> Option<Value> {
        let mut minus = false;
        loop {
            match self.peek() {
                Some(Is::Minus) => minus = !minus,
                Some(Is::Plus) => {}
                _ => break,
            }
            self.at += 1;
        }
        let mut value = self.power()?;
        if minus {
            value.number = -value.number;
        }
        Some(value)
    }

    fn power(&mut self) -> Option<Value> {
        let base = self.single()?;
        if !self.take(&Is::Power) {
            return Some(base);
        }
        self.depth += 1;
        let exponent = self.signed();
        self.depth -= 1;
        let exponent = exponent?;
        self.worked = true;
        power(base, exponent)?.checked()
    }

    /// A number with its unit, or brackets.
    fn single(&mut self) -> Option<Value> {
        let mut value = match self.peek()? {
            Is::Number(number) => {
                let number = number.clone();
                self.at += 1;
                self.measured(number)?
            }
            Is::Open => {
                self.at += 1;
                self.depth += 1;
                let inside = self.conversion()?;
                self.depth -= 1;
                // At the very end, brackets close by themselves.
                if !self.take(&Is::Close) && self.at != self.tokens.len() {
                    return None;
                }
                inside
            }
            _ => return None,
        };
        while self.take(&Is::Percent) {
            if value.unit.is_some() || value.percent {
                return None;
            }
            value.number /= BigRational::from_integer(BigInt::from(100));
            value.percent = true;
        }
        Some(value)
    }

    /// `5 ft 3 in` is one length.
    fn measured(&mut self, number: BigRational) -> Option<Value> {
        let Some(unit) = self.unit() else {
            return Some(Value::plain(number));
        };
        let mut value = Value {
            number,
            unit: Some(unit),
            percent: false,
        };
        let mut last = unit;
        while let Some(Is::Number(next)) = self.peek() {
            let next = next.clone();
            self.at += 1;
            let smaller = self.unit()?;
            if smaller.dimension != unit.dimension
                || unit.dimension == Dimension::Temperature
                || smaller.size() >= last.size()
            {
                return None;
            }
            value.number += smaller.convert(&next, unit)?;
            last = smaller;
            self.worked = true;
        }
        Some(value)
    }

    fn unit(&mut self) -> Option<&'static Unit> {
        let unit = match self.peek()? {
            Is::Unit(unit) => *unit,
            Is::In => units::inch(),
            _ => return None,
        };
        self.at += 1;
        Some(unit)
    }
}

fn add(left: Value, right: Value, minus: bool) -> Option<Value> {
    let amount = match (left.unit, right.unit) {
        // As on every pocket calculator: 200 + 10% is 220.
        _ if right.percent && !left.percent => &left.number * &right.number,
        (None, None) => right.number,
        // 20 °C + 5 °C could mean several things, and none of them is 25 °C for sure.
        (Some(a), Some(_)) if a.dimension == Dimension::Temperature => return None,
        (Some(a), Some(b)) => b.convert(&right.number, a)?,
        _ => return None,
    };
    Some(Value {
        number: if minus {
            left.number - amount
        } else {
            left.number + amount
        },
        unit: left.unit,
        percent: left.percent && right.percent,
    })
}

fn multiply(left: Value, right: Value) -> Option<Value> {
    let mut number = &left.number * &right.number;
    let unit = match (left.unit, right.unit) {
        (Some(a), Some(b)) => {
            // 3 m × 4 m is an area.
            let square = a.squared()?;
            number = &left.number * b.convert(&right.number, a)?;
            Some(square)
        }
        (a, b) => a.or(b),
    };
    if unit.is_some_and(|u| u.dimension == Dimension::Temperature) {
        return None;
    }
    Some(Value {
        number,
        unit,
        percent: false,
    })
}

fn divide(left: Value, right: Value) -> Option<Value> {
    if right.number.is_zero() {
        return None;
    }
    let (divisor, unit) = match (left.unit, right.unit) {
        (None, Some(_)) => return None,
        (Some(a), _) if a.dimension == Dimension::Temperature => return None,
        // 10 km / 2 km is 5.
        (Some(a), Some(b)) => (b.convert(&right.number, a)?, None),
        (unit, None) => (right.number, unit),
    };
    Some(Value::plain(left.number / divisor)).map(|v| Value { unit, ..v })
}

fn power(base: Value, exponent: Value) -> Option<Value> {
    if base.unit.is_some() || exponent.unit.is_some() || exponent.percent {
        return None;
    }
    // A root is hardly ever a fraction, so it can't be exact.
    if !exponent.number.is_integer() {
        return None;
    }
    let times = exponent.number.to_integer().to_i32()?;
    if base.number.is_zero() && times < 0 {
        return None;
    }
    let bits = base.number.numer().bits().max(base.number.denom().bits());
    let is_one = base.number.abs().is_one() || base.number.is_zero();
    if !is_one && bits.saturating_mul(u64::from(times.unsigned_abs())) > LARGEST {
        return None;
    }
    // Ones and zeros stay short, but only the sign of the exponent matters then.
    let times = if is_one {
        times.signum() * (times.abs() % 2 + 2 * i32::from(times != 0))
    } else {
        times
    };
    Some(Value::plain(base.number.pow(times)))
}

#[cfg(test)]
mod tests;
