//! Whether a computer has made a value up, or a person, or whether it is only an example.

/// Words that stand where a key will be, and that no key has in it by accident.
const EXAMPLES: &[&str] = &[
    "example",
    "changeme",
    "change_me",
    "change-me",
    "placeholder",
    "your",
    "insert",
    "replace",
    "dummy",
    "fake",
    "sample",
    "redacted",
    "todo",
    "test",
    "mock",
    "notreal",
    "not-real",
    "not_real",
    "invalid",
    "secret",
    "password",
    "passwd",
    "token",
    "apikey",
    "api_key",
    "api-key",
    "xxxx",
    "....",
    "****",
    "____",
    "----",
    "demo",
    "hidden",
    "undefined",
    "something",
    "whatever",
    "encrypted",
    "deadbeef",
    "cafebabe",
    "lorem",
    "foobar",
];

/// An example, or what stands there until somebody puts a key in: `xxxx`, `${TOKEN}`, `<your key>`, `AKIAIOSFODNN7EXAMPLE`.
pub fn is_example(value: &[u8]) -> bool {
    let has = |part: &[u8]| value.windows(part.len()).any(|w| w == part);
    // `Test`, `TEST` or `test`. In a long key, `tEsT` comes by accident.
    let has_word = |word: &str| {
        let is_word = |w: &[u8]| {
            let is_one_case = w[1..].iter().all(|b| !b.is_ascii_uppercase())
                || w.iter().all(|b| !b.is_ascii_lowercase());
            is_one_case && w.eq_ignore_ascii_case(word.as_bytes())
        };
        value.windows(word.len()).any(is_word)
    };
    value
        .iter()
        .any(|b| matches!(b, b'<' | b'>' | b'{' | b'}' | b'\\') || !b.is_ascii_graphic())
        || [
            &b"$("[..],
            b"%(",
            b"%s",
            b"%d",
            b"@@",
            b"..",
            b"\xe2\x80\xa6",
        ]
        .iter()
        .any(|part| has(part))
        || value.starts_with(b"$")
        || EXAMPLES.iter().any(|word| has_word(word))
        || is_dull(value)
}

/// `aaaaaaaa`, `12345678`, `abcdefgh`, `0a1b2c3d4e5f`: what fingers type when any letters will do.
fn is_dull(value: &[u8]) -> bool {
    let mut seen = [false; 256];
    value.iter().for_each(|b| seen[*b as usize] = true);
    let different = seen.iter().filter(|b| **b).count();
    let next_to = |apart: usize| {
        let steps = value
            .windows(apart + 1)
            .filter(|w| w[0].abs_diff(w[apart]) <= 1)
            .count();
        steps * 5 >= value.len().saturating_sub(apart) * 2
    };
    different < value.len().min(40) / 4
        || value.len() >= 6 && (next_to(1) || next_to(2))
        || repeats(value)
}

/// The same few letters again and again.
fn repeats(value: &[u8]) -> bool {
    (2..=value.len() / 3).any(|long| value.windows(long + 1).all(|w| w[0] == w[long]))
}

/// Letters of different sorts change places as often as they do by chance, and there are hardly any words in it.
pub fn is_random(value: &[u8]) -> bool {
    if value.len() < 12 || is_example(value) {
        return false;
    }
    let sort = |b: u8| match b {
        b'a'..=b'z' => 0,
        b'A'..=b'Z' => 1,
        b'0'..=b'9' => 2,
        _ => 3,
    };
    let changes = value
        .windows(2)
        .filter(|w| sort(w[0]) != sort(w[1]))
        .count();
    let words: usize = parts(value)
        .filter(|part| is_words(part))
        .map(<[u8]>::len)
        .sum();
    changes * 10 >= (value.len() - 1) * 3 && words * 5 <= value.len() * 2
        || parts(value).any(has_many_digits)
}

fn parts(value: &[u8]) -> impl Iterator<Item = &[u8]> {
    value.split(|b| !b.is_ascii_alphanumeric())
}

/// Digits at three places of a long word, as in what has only small letters otherwise.
fn has_many_digits(part: &[u8]) -> bool {
    let runs = part
        .windows(2)
        .filter(|w| !w[0].is_ascii_digit() && w[1].is_ascii_digit())
        .count();
    part.len() >= 20 && runs >= 3
}

/// `Hello`, `config`, `GitHub2`, `someLongName`, `2026`.
fn is_words(part: &[u8]) -> bool {
    let digits = part.iter().rev().take_while(|b| b.is_ascii_digit()).count();
    let letters = &part[..part.len() - digits];
    if letters.is_empty() {
        return digits <= 4;
    }
    if digits > 4 || letters.iter().any(u8::is_ascii_digit) {
        return false;
    }
    let humps = 1 + letters
        .windows(2)
        .filter(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase())
        .count();
    // Every third letter of a word is a vowel, and every fifth of what a computer makes up.
    let vowels = letters
        .iter()
        .filter(|b| {
            matches!(
                b.to_ascii_lowercase(),
                b'a' | b'e' | b'i' | b'o' | b'u' | b'y'
            )
        })
        .count();
    letters.len() <= 3
        || letters.len() * 2 >= humps * 7 && vowels * 4 >= letters.len()
        || letters.iter().all(u8::is_ascii_uppercase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake;

    #[test]
    fn what_a_computer_makes_up_is_random() {
        let mut missed = 0;
        for seed in 0..500 {
            for (letters, long) in [
                (fake::WORD, 24),
                (fake::BASE64, 40),
                (fake::HEX, 32),
                (fake::LOWER, 32),
            ] {
                let value = fake::letters(seed, letters, long);
                missed += usize::from(!is_random(value.as_bytes()));
            }
        }
        // By chance, a few look like something else.
        assert!(missed < 20, "{missed} of 2000");
    }

    #[test]
    fn what_people_write_is_not() {
        for value in [
            "my-super-long-name",
            "correcthorsebatterystaple",
            "SomeLongTypeName",
            "MAX_RETRY_COUNT_2",
            "xxxxxxxxxxxxxxxx",
            "0123456789abcdef",
            "1234567890123456",
            "a1b2c3d4e5f6a7b8",
            "com.example.App2Go",
            "changeme123456789",
            "aaaaaaaaaaaaaaaaaaaa",
            "github.com/some/project",
            "abc123abc123abc123",
            "user@mail-host.org",
            "2026-12-30T10:00",
            "service-account-1",
            "utf8mb4_unicode_ci",
            "io.github.someApp.Name",
            "davmail.ssl.keyPass",
            "$2b$10$notakey",
            "${SECRET_VALUE}",
        ] {
            assert!(!is_random(value.as_bytes()), "{value}");
        }
    }
}
