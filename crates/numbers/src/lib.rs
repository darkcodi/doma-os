//! Numbers as people write them, and exact on the inside.
//!
//! Every number is a fraction of whole numbers of any length, so `0.1 + 0.2` is `0.3`. Search and Calculator work with these.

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
    /// As the region of this computer is set.
    pub fn here() -> Notation {
        let language = ["LC_ALL", "LC_NUMERIC", "LANG"]
            .iter()
            .filter_map(|name| std::env::var(name).ok())
            .find(|value| !value.is_empty());
        Notation::for_language(&language.unwrap_or_default())
    }

    /// The decimal sign.
    pub fn mark(self) -> char {
        match self {
            Notation::Point => '.',
            Notation::Comma => ',',
        }
    }

    /// What stands between the thousands.
    pub fn grouping(self) -> char {
        match self {
            Notation::Point => ',',
            Notation::Comma => '.',
        }
    }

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
    pub fn of(self, typed: &str) -> char {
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
            (_, _, notation) => notation.mark(),
        }
    }
}

/// Reads the number that the text starts with, and says how long it is.
///
/// Thousands may be apart by a sign or a space: `1,000,000.5`, `1.000.000,5` and `1 000 000`.
pub fn read(text: &str, notation: Notation) -> Option<(BigRational, usize)> {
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

/// A number as Search shows it.
pub struct Shown {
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

/// Writes a number in full if that is short enough, and otherwise rounded or as a power of ten.
pub fn show(number: &BigRational, mark: char) -> Shown {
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
    let rounded = rounded(number, ROUNDED as usize + 1);
    let head = rounded.head(mark);
    let exponent = rounded.point - 1;
    Shown {
        copy: format!("{head}e{exponent}"),
        text: format!("{head} × 10^{exponent}"),
        exact: rounded.exact,
    }
}

/// A number with so many digits and no more: 0.`digits` × 10^`point`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rounded {
    pub negative: bool,
    /// Without zeros at the beginning and at the end. Empty for zero.
    pub digits: String,
    /// Where the point is, counted from the first digit: 1 in `1.5`, 3 in `150`, 0 in `0.15` and -1 in `0.015`.
    pub point: i64,
    /// Nothing got lost.
    pub exact: bool,
}

/// Rounded to so many digits, halves away from zero, wherever the point is.
pub fn rounded(number: &BigRational, digits: usize) -> Rounded {
    let negative = number.is_negative();
    if number.is_zero() {
        return Rounded {
            negative,
            digits: String::new(),
            point: 0,
            exact: true,
        };
    }
    let number = number.abs();
    // One of two powers of ten is the next one above it.
    let near = length(number.numer()) - length(number.denom());
    let mut point = near + i64::from(number >= tens(near));
    let moved = number * tens(digits as i64 - point);
    let whole = moved.round().to_integer().to_string();
    // 9.99 can become 10.
    point += whole.len() as i64 - digits as i64;
    Rounded {
        negative,
        digits: whole.trim_end_matches('0').to_owned(),
        point,
        exact: moved.is_integer(),
    }
}

impl Rounded {
    /// `-1.5` for a number such as -150 or -0.015: with one digit before the point.
    pub fn head(&self, mark: char) -> String {
        let sign = if self.negative { "-" } else { "" };
        let (first, rest) = self.digits.split_at(self.digits.len().min(1));
        match rest {
            "" => format!("{sign}{first}"),
            rest => format!("{sign}{first}{mark}{rest}"),
        }
    }

    pub fn number(&self) -> BigRational {
        let digits: BigInt = self.digits.parse().unwrap_or_default();
        let number =
            BigRational::from_integer(digits) * tens(self.point - self.digits.len() as i64);
        if self.negative { -number } else { number }
    }
}

/// The square root, and whether it is exact. If it isn't, it has at least so many digits. `None` below zero.
pub fn root(number: &BigRational, digits: usize) -> Option<(BigRational, bool)> {
    if number.is_negative() {
        return None;
    }
    let whole = |number: &BigInt| {
        let root = number.sqrt();
        (&root * &root == *number).then_some(root)
    };
    if let (Some(above), Some(below)) = (whole(number.numer()), whole(number.denom())) {
        return Some((BigRational::new(above, below), true));
    }
    let long = length(number.numer()) - length(number.denom());
    let places = (digits as i64 + 1 - long / 2).max(0);
    let root = (number * tens(2 * places)).to_integer().sqrt();
    Some((BigRational::from_integer(root) * tens(-places), false))
}

/// How many digits a whole number has.
fn length(number: &BigInt) -> i64 {
    number.magnitude().to_string().len() as i64
}

fn tens(exponent: i64) -> BigRational {
    let power = BigInt::from(10).pow(exponent.unsigned_abs() as u32);
    if exponent < 0 {
        BigRational::new_raw(1.into(), power)
    } else {
        BigRational::from_integer(power)
    }
}

/// Longer text than this is no number anybody copies.
const LONGEST: usize = 1000;
/// Nor are larger ones.
const HIGHEST: i64 = 10_000;

/// Reads a text that is one number and nothing else: `1,234.50`, ` 12 ` or `-3.5e4`.
pub fn parse(text: &str, notation: Notation) -> Option<BigRational> {
    let text = text.trim();
    if text.len() > LONGEST {
        return None;
    }
    let minus = text.strip_prefix(['-', '−']);
    let rest = minus.or_else(|| text.strip_prefix('+')).unwrap_or(text);
    let (number, len) = read(rest, notation)?;
    let exponent: i64 = match &rest[len..] {
        "" => 0,
        more => more.strip_prefix(['e', 'E'])?.parse().ok()?,
    };
    if exponent.abs() > HIGHEST {
        return None;
    }
    let number = number * tens(exponent);
    Some(if minus.is_some() { -number } else { number })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(text: &str) -> BigRational {
        parse(text, Notation::Point).unwrap_or_else(|| panic!("{text} is a number"))
    }

    fn fraction(above: i64, below: i64) -> BigRational {
        BigRational::new(above.into(), below.into())
    }

    #[test]
    fn one_number_is_read_however_it_is_written() {
        for (text, above, below) in [
            ("12", 12, 1),
            (" 12 \n", 12, 1),
            ("1,234.50", 2469, 2),
            ("1.234,50", 2469, 2),
            ("1 234", 1234, 1),
            ("1\u{a0}234.5", 2469, 2),
            ("1,234", 1234, 1),
            ("-3.5e4", -35_000, 1),
            ("−7", -7, 1),
            ("+7", 7, 1),
            ("2E-2", 1, 50),
            ("1e+3", 1000, 1),
            (".5", 1, 2),
        ] {
            let read = parse(text, Notation::Point);
            assert_eq!(read, Some(fraction(above, below)), "{text}");
        }
        assert_eq!(
            parse("1,234", Notation::Comma),
            Some(fraction(1234, 1000)),
            "where a comma is the decimal sign"
        );
    }

    #[test]
    fn anything_else_is_no_number() {
        let long = "1".repeat(1001);
        for text in [
            "",
            " ",
            "-",
            ".",
            "e5",
            "1e",
            "1e5.5",
            "1e99999",
            "12 apples",
            "$5",
            "1+2",
            "--5",
            "1,23,4",
            "1.2.3",
            "0x10",
            "NaN",
            "inf",
            "5%",
            &long,
        ] {
            assert_eq!(parse(text, Notation::Point), None, "{text}");
        }
    }

    #[test]
    fn a_number_is_rounded_to_its_first_digits() {
        let of = |number: &BigRational, digits| {
            let rounded = rounded(number, digits);
            (rounded.digits, rounded.point, rounded.exact)
        };
        let is = |digits: &str, point, exact| (digits.to_owned(), point, exact);
        assert_eq!(of(&fraction(1, 3), 4), is("3333", 0, false));
        assert_eq!(of(&fraction(1, 30), 4), is("3333", -1, false));
        assert_eq!(of(&fraction(2, 3), 4), is("6667", 0, false));
        assert_eq!(of(&number("150"), 4), is("15", 3, true));
        assert_eq!(of(&number("99.996"), 4), is("1", 3, false));
        assert_eq!(of(&number("0.1"), 4), is("1", 0, true));
        assert_eq!(of(&number("1"), 4), is("1", 1, true));
        assert_eq!(of(&number("0"), 4), is("", 0, true));
        for text in ["-150", "0.015", "1e40", "7", "-1e-40"] {
            assert_eq!(rounded(&number(text), 32).number(), number(text), "{text}");
        }
        assert_eq!(rounded(&number("-0.0152"), 9).head(','), "-1,52");
    }

    #[test]
    fn roots_are_exact_where_they_can_be() {
        assert_eq!(root(&number("0"), 9), Some((number("0"), true)));
        assert_eq!(root(&number("144"), 9), Some((number("12"), true)));
        assert_eq!(root(&number("0.25"), 9), Some((number("0.5"), true)));
        assert_eq!(root(&fraction(4, 9), 9), Some((fraction(2, 3), true)));
        assert_eq!(root(&number("-1"), 9), None);
        for text in ["2", "2e41", "3e-41", "1e9999", "123456789.123"] {
            let (root, exact) = root(&number(text), 50).expect("not below zero");
            assert!(!exact, "{text}");
            let squared = rounded(&(&root * &root), 45).number();
            assert_eq!(squared, number(text), "{text}");
        }
    }
}
