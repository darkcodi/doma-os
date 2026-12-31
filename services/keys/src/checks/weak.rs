//! How long somebody has to guess. It counts what people do: a word, a name, a year, a row of keys. A password from the generator has no
//! such parts, so there each letter counts in full.

/// In bits, which is how often the number of guesses doubles. Eight letters and digits that a program has drawn have 47.
const ENOUGH: f64 = 45.0;

/// What a list of the usual ones begins with. They are found first, also with a few digits or signs behind them.
const USUAL: &[&str] = &[
    "password",
    "passwort",
    "passwd",
    "pass",
    "qwerty",
    "qwertz",
    "azerty",
    "admin",
    "administrator",
    "root",
    "user",
    "login",
    "welcome",
    "willkommen",
    "letmein",
    "iloveyou",
    "monkey",
    "dragon",
    "master",
    "secret",
    "geheim",
    "test",
    "changeme",
    "default",
    "guest",
    "hello",
    "hallo",
    "abc",
    "sunshine",
    "princess",
    "football",
    "baseball",
    "shadow",
    "superman",
    "batman",
    "starwars",
    "trustno",
    "whatever",
    "freedom",
    "computer",
    "internet",
    "michael",
    "jordan",
    "charlie",
    "daniel",
    "ashley",
    "jessica",
    "thomas",
    "summer",
    "sommer",
    "winter",
    "spring",
    "autumn",
    "schatz",
];

/// Rows of keys and letters that somebody runs a finger along.
const ROWS: &[&str] = &[
    "abcdefghijklmnopqrstuvwxyz",
    "01234567890",
    "qwertyuiop",
    "qwertzuiop",
    "asdfghjkl",
    "zxcvbnm",
    "yxcvbnm",
    "1qaz2wsx3edc4rfv",
];

/// Nobody needs more to be safe, and looking for repetitions in a whole book takes hours.
const MOST: usize = 64;

pub fn is_weak(password: &str) -> bool {
    bits(password) < ENOUGH
}

fn bits(password: &str) -> f64 {
    let letters: Vec<char> = password.chars().take(MOST).collect();
    // `P@ssw0rd`, as people think that nobody thinks of it.
    let plain: Vec<char> = letters.iter().map(|c| plain(*c)).collect();
    let small: Vec<char> = letters.iter().map(|c| small(*c)).collect();
    let worth = Worth::of(&letters);
    let (mut at, mut bits) = (0, 0.0);
    // The first one of a part counts in full, and what follows from it doesn't.
    while at < letters.len() {
        let (length, more) = [
            usual(&plain[at..]),
            row(&small[at..]),
            again(&small[at..]),
            year(&letters[at..]),
            word(&letters[at..]),
        ]
        .into_iter()
        .flatten()
        .max_by(|(length, worth), (other, less)| length.cmp(other).then(less.total_cmp(worth)))
        .unwrap_or_else(|| (1, worth.one(letters[at])));
        bits += more;
        at += length;
    }
    bits
}

fn small(letter: char) -> char {
    letter.to_lowercase().next().unwrap_or(letter)
}

fn plain(letter: char) -> char {
    match letter {
        '@' | '4' => 'a',
        '0' => 'o',
        '1' | '!' => 'i',
        '3' => 'e',
        '$' | '5' => 's',
        '7' => 't',
        letter => small(letter),
    }
}

/// How much a letter is worth that nothing says anything about. That depends on what else is in the password: eight digits are fewer
/// choices than eight letters and digits.
struct Worth {
    choices: f64,
}

impl Worth {
    fn of(letters: &[char]) -> Worth {
        let has = |is: fn(&char) -> bool| letters.iter().any(is);
        let sorts = [
            (has(char::is_ascii_lowercase), 26.0),
            (has(char::is_ascii_uppercase), 26.0),
            (has(char::is_ascii_digit), 10.0),
        ];
        let there = sorts.iter().filter(|(is_there, _)| *is_there);
        Worth {
            choices: there.map(|(_, choices)| choices).sum::<f64>().max(1.0),
        }
    }

    fn one(&self, letter: char) -> f64 {
        let choices: f64 = match letter {
            letter if letter.is_ascii_alphanumeric() => self.choices,
            ' '..='~' => 33.0,
            _ => 200.0,
        };
        choices.log2()
    }
}

type Part = Option<(usize, f64)>;

fn usual(rest: &[char]) -> Part {
    let begins = |word: &&&str| {
        let mut own = rest.iter();
        word.chars().all(|letter| own.next() == Some(&letter))
    };
    let longest = USUAL.iter().filter(begins).max_by_key(|word| word.len())?;
    // One of about a hundred, and a bit for how it is written.
    Some((longest.len(), 8.0))
}

/// Three and more in a row of the keyboard, forwards or backwards.
fn row(rest: &[char]) -> Part {
    let along = |row: &mut dyn Iterator<Item = char>| {
        let row: Vec<char> = row.collect();
        let from = row.iter().position(|letter| Some(letter) == rest.first())?;
        let same = row[from..].iter().zip(rest).take_while(|(a, b)| a == b);
        Some(same.count())
    };
    let both = ROWS
        .iter()
        .flat_map(|text| [along(&mut text.chars()), along(&mut text.chars().rev())]);
    let length = both.flatten().max()?;
    (length >= 3).then_some((length, 7.0))
}

/// `aaaa` and `abcabc`: what is repeated counts once.
fn again(rest: &[char]) -> Part {
    let blocks = (1..=rest.len() / 2).filter_map(|length| {
        let first = &rest[..length];
        let times = rest
            .chunks(length)
            .take_while(|block| *block == first)
            .count();
        (times > 2 || times == 2 && length > 2).then_some((length, times))
    });
    let (length, times) = blocks.max_by_key(|(length, times)| length * times)?;
    let once: String = rest[..length].iter().collect();
    Some((length * times, bits(&once) + 2.0))
}

/// 1900 to 2099.
fn year(rest: &[char]) -> Part {
    let four: String = rest.iter().take(4).collect();
    let is_one = four.len() == 4 && four.bytes().all(|b| b.is_ascii_digit());
    (is_one && (four.starts_with("19") || four.starts_with("20"))).then_some((4, 6.0))
}

/// Something that can be said aloud, with at most the first letter large. Letters that a program has drawn hardly ever look like that.
fn word(rest: &[char]) -> Part {
    let first = *rest.first()?;
    let more = rest[1..].iter().take_while(|letter| letter.is_lowercase());
    let length = 1 + more.count();
    if !first.is_alphabetic() || length < 4 {
        return None;
    }
    let is_vowel = |letter: &char| "aeiouyäöüéèàáíóú".contains(small(*letter));
    let letters = &rest[..length];
    let vowels = letters.iter().filter(|letter| is_vowel(letter)).count();
    let run = letters
        .split(is_vowel)
        .map(<[char]>::len)
        .max()
        .unwrap_or(0);
    let can_be_said = vowels * 10 >= length * 3 && vowels * 5 <= length * 4 && run <= 3;
    // About as much as in a language: the longer a word, the less the next letter says.
    let worth = 5.0 + 1.6 * length as f64;
    can_be_said.then_some((length, worth))
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_keys::{Recipe, generate};

    #[test]
    fn what_people_choose_is_weak() {
        for password in [
            "sam123",
            "password",
            "P@ssw0rd!",
            "Password2026!",
            "Sommer2023!",
            "qwertz123456",
            "aaaaaaaaaaaa",
            "github2024",
            "abcabcabc",
            "12345678",
            "482910",
            "horsebattery",
            "Schatz1987",
            "letmein!!",
            "x",
            "xqzvkp",
            "Michael.1990",
            "asdfghjkl1",
            "zxcvbnm,./",
            "abc123def456",
            "9876543210",
        ] {
            assert!(is_weak(password), "{password}: {}", bits(password));
        }
    }

    #[test]
    fn what_a_program_draws_and_long_sentences_arent() {
        for password in [
            "x7Kq9mPz",
            "correct horse battery staple",
            "correct-horse-battery-staple",
            "w8Lr3nQyU5-tHj6c",
            "Tr0ub4dor&3xKq",
            "8f3a9c1e7b2d4f60",
            "ich gehe jeden Tag um 7 zum Bäcker",
        ] {
            assert!(!is_weak(password), "{password}: {}", bits(password));
        }
        for _ in 0..2_000 {
            for length in [16, 20] {
                let recipe = Recipe {
                    length,
                    ..Recipe::default()
                };
                let new = generate(&recipe).unwrap();
                assert!(
                    !is_weak(new.reveal()),
                    "{}: {}",
                    new.reveal(),
                    bits(new.reveal())
                );
            }
        }
    }

    #[test]
    fn odd_ones_dont_stop_it() {
        assert!(is_weak(""));
        assert!(is_weak(&"ab".repeat(30)));
        assert!(is_weak(&"a".repeat(1 << 20)));
        let _ = bits(&"abcabd".repeat(200_000));
    }
}
