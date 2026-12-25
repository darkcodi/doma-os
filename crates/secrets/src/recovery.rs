//! The recovery key: made once, stored away from every device, and typed back by a tired person.

use crate::key::Own;
use crate::{Error, Result};
use bip39::{Language, Mnemonic};
use zeroize::Zeroizing;

/// Opens every secret of a profile.
///
/// It can be written down as [24 words](RecoveryKey::words) or as [one line of text](RecoveryKey::text). Both carry a
/// checksum and hold the same key, so either one can be typed back. The text is an ordinary age key: with it, the `age`
/// program opens the secrets without any help from Doma.
///
/// Doma keeps the public half only. Once this value is dropped, the owner's copy is the only one.
pub struct RecoveryKey(pub(crate) Own);

impl std::fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecoveryKey(…)")
    }
}

impl RecoveryKey {
    /// Makes a new one. Show it, have it typed back with [`RecoveryKey::parse`], and only then use it: until
    /// [`set_up`](crate::Secrets::set_up) or [`change_recovery_key`](crate::Secrets::change_recovery_key) is called with
    /// it, it opens nothing.
    pub fn generate() -> RecoveryKey {
        RecoveryKey(Own::generate())
    }

    /// 24 English words, separated by spaces.
    pub fn words(&self) -> Zeroizing<String> {
        match Mnemonic::from_entropy_in(Language::English, self.0.seed()) {
            Ok(words) => Zeroizing::new(words.words().collect::<Vec<_>>().join(" ")),
            Err(_) => unreachable!("32 bytes always make 24 words"),
        }
    }

    /// `AGE-SECRET-KEY-PQ-1…`
    pub fn text(&self) -> Zeroizing<String> {
        self.0.text()
    }

    /// Reads what the owner typed, in either form. Forgives capitals, line breaks, commas and numbered lists, and the
    /// first four letters of a word are enough.
    pub fn parse(typed: &str) -> Result<RecoveryKey> {
        let wrong = |text: String| Error::MistypedRecoveryKey(text);
        let compact: Zeroizing<String> = Zeroizing::new(
            typed
                .chars()
                .filter(|c| !c.is_whitespace())
                .flat_map(char::to_uppercase)
                .collect(),
        );
        if compact.starts_with("AGE-") {
            return Own::parse(&compact).map(RecoveryKey).ok_or_else(|| {
                wrong("A character in this recovery key is wrong or missing.".into())
            });
        }

        let lower = Zeroizing::new(typed.to_lowercase());
        let typed: Vec<&str> = lower
            .split(|c: char| !c.is_alphabetic())
            .filter(|word| !word.is_empty())
            .collect();
        let mut words = Vec::with_capacity(24);
        for (i, word) in typed.iter().enumerate() {
            words.push(find(word).map_err(|hint| {
                wrong(match hint {
                    Some(near) => format!(
                        "Word {} isn't one that Doma uses. Did you mean \"{near}\"?",
                        i + 1
                    ),
                    None => format!("Word {} isn't one that Doma uses.", i + 1),
                })
            })?);
        }
        if words.len() != 24 {
            return Err(wrong(format!(
                "A recovery key has 24 words. These are {}.",
                words.len()
            )));
        }
        let joined = Zeroizing::new(words.join(" "));
        let words = Mnemonic::parse_in_normalized(Language::English, &joined).map_err(|_| {
            wrong(
                "These words don't belong together. One of them is wrong, or two have changed places."
                    .into(),
            )
        })?;
        let (entropy, length) = words.to_entropy_array();
        let entropy = Zeroizing::new(entropy);
        let mut seed = Zeroizing::new([0; 32]);
        if length != seed.len() {
            return Err(Error::WrongRecoveryKey);
        }
        seed.copy_from_slice(&entropy[..32]);
        Own::from_seed(seed)
            .map(RecoveryKey)
            .ok_or(Error::WrongRecoveryKey)
    }
}

/// The word itself, or the one that its first four letters stand for. Otherwise a suggestion, if one is close.
fn find(typed: &str) -> std::result::Result<&'static str, Option<&'static str>> {
    let all = Language::English.word_list();
    if let Some(word) = all.iter().find(|word| **word == typed) {
        return Ok(word);
    }
    // No two words of the list share their first four letters.
    if typed.chars().count() == 4
        && let Some(word) = all.iter().find(|word| word.starts_with(typed))
    {
        return Ok(word);
    }
    Err(all
        .iter()
        .map(|word| (strsim::damerau_levenshtein(word, typed), *word))
        .min_by_key(|(distance, _)| *distance)
        .filter(|(distance, _)| *distance <= 2)
        .map(|(_, word)| word))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::Digest;

    fn message(typed: &str) -> String {
        RecoveryKey::parse(typed).unwrap_err().to_string()
    }

    #[test]
    fn both_forms_can_be_typed_back() {
        let key = RecoveryKey::generate();
        let words = key.words();
        assert_eq!(words.split(' ').count(), 24);
        for typed in [
            words.to_string(),
            words.to_uppercase(),
            format!("  {}\n", words.replace(' ', "\n")),
            words.replace(' ', ", "),
            words
                .split(' ')
                .enumerate()
                .map(|(i, w)| format!("{}. {w}\n", i + 1))
                .collect(),
            words
                .split(' ')
                .map(|w| w.chars().take(4).collect::<String>())
                .collect::<Vec<_>>()
                .join(" "),
            key.text().to_string(),
            key.text().to_lowercase(),
            format!("{} {}", &key.text()[..30], &key.text()[30..]),
        ] {
            assert_eq!(RecoveryKey::parse(&typed).unwrap().0.public, key.0.public);
        }
    }

    #[test]
    fn mistakes_are_named() {
        // The well-known example of all zeros, so that this test doesn't depend on chance.
        let good = "abandon ".repeat(23) + "art";
        assert!(RecoveryKey::parse(&good).is_ok());
        assert_eq!(
            message(&good.replacen("abandon", "abandom", 1)),
            "Word 1 isn't one that Doma uses. Did you mean \"abandon\"?"
        );
        assert_eq!(
            message(&good.replace("art", "xylophonist")),
            "Word 24 isn't one that Doma uses."
        );
        assert_eq!(
            message(&"abandon ".repeat(23)),
            "A recovery key has 24 words. These are 23."
        );
        assert_eq!(
            message(&"abandon ".repeat(24)),
            "These words don't belong together. One of them is wrong, or two have changed places."
        );
        assert_eq!(message(""), "A recovery key has 24 words. These are 0.");
        assert_eq!(
            message("AGE-SECRET-KEY-PQ-1QQQQ"),
            "A character in this recovery key is wrong or missing."
        );
    }

    #[test]
    fn swapped_words_are_noticed() {
        // Eight bits of checksum miss one swap in 256. The public half in keys.toml then catches it.
        let mut caught = 0;
        for i in 0..64u8 {
            let seed = Zeroizing::new(sha2::Sha256::digest([i]).into());
            let words = RecoveryKey(Own::from_seed(seed).unwrap()).words();
            let mut list: Vec<&str> = words.split(' ').collect();
            list.swap(3, 4);
            caught += usize::from(RecoveryKey::parse(&list.join(" ")).is_err());
        }
        assert!(caught >= 60, "{caught} of 64");
    }

    #[test]
    fn it_never_shows_up_in_a_log() {
        assert_eq!(format!("{:?}", RecoveryKey::generate()), "RecoveryKey(…)");
    }
}
