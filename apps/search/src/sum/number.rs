//! Numbers as people write them.

use num_bigint::BigInt;
use num_integer::Integer;
use num_rational::BigRational;
use num_traits::{Signed, Zero};

/// How numbers are written where the owner lives. It decides only what `1,500` means, and which sign an answer uses
/// that has none to follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Notation {
    /// 1,500.25
    #[default]
    Point,
    /// 1.500,25
    Comma,
}

impl Notation {
    /// For a language such as `de_DE.UTF-8`.
    pub fn for_language(language: &str) -> Notation {
        const POINT: &[&str] = &[
            "", "c", "posix", "en", "ja", "zh", "ko", "th", "he", "hi", "bn", "ta", "te", "ml",
            "mr", "gu", "kn", "pa", "ur", "ga", "cy", "gd", "mt", "ms", "fil", "tl", "sw", "am",
            "ne", "si", "my", "km",
        ];
        const POINT_TOO: &[&str] = &[
            "de_CH", "de_LI", "fr_CH", "it_CH", "es_MX", "es_GT", "es_HN", "es_NI", "es_PA",
            "es_PE", "es_PR", "es_SV", "es_US", "es_DO",
        ];
        let place = language.split(['.', '@']).next().unwrap_or_default();
        let place = place.replace('-', "_");
        let name = place.split('_').next().unwrap_or_default().to_lowercase();
        if POINT.contains(&name.as_str()) || POINT_TOO.contains(&place.as_str()) {
            Notation::Point
        } else {
            Notation::Comma
        }
    }

    /// The sign for the answer. It follows the text if that has made a choice.
    pub(super) fn of(self, typed: &str) -> char {
        let decides = |mark: char| {
            typed.match_indices(mark).any(|(at, _)| {
                let digits = typed[at + 1..]
                    .bytes()
                    .take_while(u8::is_ascii_digit)
                    .count();
                digits != 3 && digits != 0
            })
        };
        match (decides('.'), decides(','), self) {
            (true, false, _) => '.',
            (false, true, _) => ',',
            (_, _, Notation::Point) => '.',
            (_, _, Notation::Comma) => ',',
        }
    }
}

/// Reads the number that the text starts with, and says how long it is.
///
/// Thousands may be apart by a sign or a space: `1,000,000.5`, `1.000.000,5` and `1 000 000`.
pub(super) fn read(text: &str, notation: Notation) -> Option<(BigRational, usize)> {
    let bytes = text.as_bytes();
    let digits_at = |at: usize| {
        bytes[at..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let mut len = bytes
        .iter()
        .take_while(|b| b.is_ascii_digit() || **b == b'.' || **b == b',')
        .count();
    let mut run = text[..len].to_string();
    // `10 000`. Exactly three digits follow, or it is another number.
    if (1..=3).contains(&len) && digits_at(0) == len {
        while let Some(space) = text[len..].chars().next().filter(|c| c.is_whitespace()) {
            let next = len + space.len_utf8();
            if digits_at(next) != 3 {
                break;
            }
            run.push_str(&text[next..next + 3]);
            len = next + 3;
        }
        // What follows can still have a part behind the point.
        if run.len() > 3
            && let Some(mark) = bytes.get(len).filter(|b| **b == b'.' || **b == b',')
        {
            let behind = digits_at(len + 1);
            run.push(*mark as char);
            run.push_str(&text[len + 1..len + 1 + behind]);
            len += 1 + behind;
            return whole_and_rest(&run.replace(',', "."), '.').map(|n| (n, len));
        }
    }

    let count = |mark: char| run.matches(mark).count();
    let decimal = match (count('.'), count(',')) {
        (0, 0) => None,
        (1, 0) => (notation == Notation::Point || !is_thousands(&run, '.')).then_some('.'),
        (0, 1) => (notation == Notation::Comma || !is_thousands(&run, ',')).then_some(','),
        // The last one of the two is the decimal sign, and there is only one of it.
        (points, commas) if points > 0 && commas > 0 => {
            let last = if run.rfind('.') > run.rfind(',') {
                '.'
            } else {
                ','
            };
            if count(last) != 1 {
                return None;
            }
            Some(last)
        }
        _ => None,
    };
    let mark = decimal.unwrap_or('.');
    let grouping = if mark == '.' && decimal.is_some() {
        ','
    } else {
        '.'
    };
    let whole = match decimal {
        Some(mark) => run.split(mark).next().unwrap_or_default(),
        None => &run,
    };
    let number = if decimal.is_none() {
        let sign = if run.contains(',') { ',' } else { '.' };
        if run.contains(sign) && !is_thousands(&run, sign) {
            return None;
        }
        run.replace(sign, "")
    } else {
        if whole.contains(grouping) && !is_thousands(whole, grouping) {
            return None;
        }
        run.replace(grouping, "")
    };
    whole_and_rest(&number, mark).map(|n| (n, len))
}

/// `1,000` and `12.345.678`, but not `0,500` or `1,00`.
fn is_thousands(text: &str, mark: char) -> bool {
    let mut groups = text.split(mark);
    let first = groups.next().unwrap_or_default();
    (1..=3).contains(&first.len()) && !first.starts_with('0') && groups.all(|g| g.len() == 3)
}

fn whole_and_rest(number: &str, mark: char) -> Option<BigRational> {
    let (whole, rest) = number.split_once(mark).unwrap_or((number, ""));
    if whole.is_empty() && rest.is_empty() {
        return None;
    }
    let digits: BigInt = format!("0{whole}{rest}").parse().ok()?;
    Some(BigRational::new(
        digits,
        BigInt::from(10).pow(rest.len() as u32),
    ))
}

pub(super) struct Shown {
    pub text: String,
    pub copy: String,
    pub exact: bool,
}

/// Longer whole numbers are shown as a power of ten.
const LONGEST_WHOLE: usize = 32;
/// An exact number may have this many decimals before it is rounded.
const LONGEST_REST: u32 = 15;
/// Digits behind the point once a number is rounded.
const ROUNDED: u32 = 8;

pub(super) fn show(number: &BigRational, mark: char) -> Shown {
    if number.is_zero() {
        return plain("0".into(), true);
    }
    let whole = number.to_integer().abs().to_string();
    let small = number.abs() < BigRational::new(1.into(), BigInt::from(10).pow(12));
    if whole.len() > LONGEST_WHOLE || small {
        return scientific(number, mark);
    }
    if let Some(decimals) = decimals(number).filter(|d| *d <= LONGEST_REST) {
        return plain(fixed(number, decimals, mark), true);
    }
    // Below 1, the zeros behind the point say nothing yet.
    let mut places = ROUNDED;
    let tenth = BigRational::new(1.into(), 10.into());
    let mut probe = number.abs() * BigRational::from_integer(10.into());
    while probe < BigRational::from_integer(1.into()) {
        probe /= &tenth;
        places += 1;
    }
    plain(fixed(number, places, mark), false)
}

fn plain(text: String, exact: bool) -> Shown {
    Shown {
        copy: text.clone(),
        text,
        exact,
    }
}

/// How many decimals write this number in full. `None` for a third.
fn decimals(number: &BigRational) -> Option<u32> {
    let mut left = number.denom().clone();
    let mut count = |factor: u32| {
        let factor = BigInt::from(factor);
        let mut times = 0;
        while left.is_multiple_of(&factor) {
            left /= &factor;
            times += 1;
        }
        times
    };
    let most = count(2).max(count(5));
    (left == BigInt::from(1)).then_some(most)
}

/// Rounded to this many decimals, halves away from zero, without zeros at the end.
fn fixed(number: &BigRational, places: u32, mark: char) -> String {
    let scaled = number.abs() * BigRational::from_integer(BigInt::from(10).pow(places));
    let digits = scaled.round().to_integer().to_string();
    let digits = format!("{digits:0>width$}", width = places as usize + 1);
    let (whole, rest) = digits.split_at(digits.len() - places as usize);
    let rest = rest.trim_end_matches('0');
    let sign = if number.is_negative() { "-" } else { "" };
    if rest.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}{mark}{rest}")
    }
}

/// `1.2676506 × 10^30`, and `1.2676506e30` for the clipboard.
fn scientific(number: &BigRational, mark: char) -> Shown {
    let ten = BigRational::from_integer(10.into());
    let digits = |n: &BigInt| n.abs().to_string().len() as i64;
    let mut exponent = digits(number.numer()) - digits(number.denom());
    let mut head = number / ten.pow(exponent as i32);
    if head.abs() < BigRational::from_integer(1.into()) {
        head *= &ten;
        exponent -= 1;
    }
    let mut text = fixed(&head, ROUNDED, mark);
    if text.trim_start_matches('-') == "10" {
        text = text.replace("10", "1");
        exponent += 1;
    }
    let exact = decimals(&head).is_some_and(|d| d <= ROUNDED);
    Shown {
        copy: format!("{text}e{exponent}"),
        text: format!("{text} × 10^{exponent}"),
        exact,
    }
}
