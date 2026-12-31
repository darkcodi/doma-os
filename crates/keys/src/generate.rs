//! New passwords, for the Generator and for **New password…** in Firefox.

use crate::Secret;
use zeroize::Zeroizing;

/// Without those that look like others: no `l`, `I`, `O`, `0` or `1`.
const LETTERS: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ";
const DIGITS: &[u8] = b"23456789";
/// Every site takes these, and a double-click selects them all together in few programs.
const SIGNS: &[u8] = b"-_.!*+=@#%";

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Recipe {
    pub length: usize,
    pub digits: bool,
    pub signs: bool,
}

impl Default for Recipe {
    /// About 115 bits.
    fn default() -> Recipe {
        Recipe {
            length: 20,
            digits: true,
            signs: false,
        }
    }
}

/// A new password with something of everything that the recipe wants, because sites insist on that. Its length is at least 4 and at most
/// 128.
pub fn generate(recipe: &Recipe) -> std::io::Result<Secret> {
    let mut sets = vec![LETTERS];
    if recipe.digits {
        sets.push(DIGITS);
    }
    if recipe.signs {
        sets.push(SIGNS);
    }
    let all = sets.concat();
    let length = recipe.length.clamp(4, 128);
    loop {
        let mut text = Zeroizing::new(String::with_capacity(length));
        for _ in 0..length {
            text.push(all[below(all.len())?] as char);
        }
        // Drawing again until it fits is the same as choosing evenly among all that fit.
        if sets
            .iter()
            .all(|set| text.bytes().any(|one| set.contains(&one)))
        {
            return Ok(text.into());
        }
    }
}

/// An even choice.
fn below(count: usize) -> std::io::Result<usize> {
    // What is left over at the end would make the first ones a little more likely.
    let most = 256 - 256 % count;
    let mut byte = Zeroizing::new([0u8]);
    loop {
        rustix::rand::getrandom(byte.as_mut_slice(), rustix::rand::GetRandomFlags::empty())?;
        if usize::from(byte[0]) < most {
            return Ok(usize::from(byte[0]) % count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_has_something_of_everything() {
        let recipe = Recipe {
            length: 4,
            digits: true,
            signs: true,
        };
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..500 {
            let new = generate(&recipe).unwrap();
            let text = new.reveal();
            assert_eq!(text.len(), 4);
            for set in [LETTERS, DIGITS, SIGNS] {
                assert!(text.bytes().any(|one| set.contains(&one)), "{text}");
            }
            seen.extend(text.bytes());
        }
        assert_eq!(seen.len(), LETTERS.len() + DIGITS.len() + SIGNS.len());
        let usual = generate(&Recipe::default()).unwrap();
        assert_eq!(usual.reveal().len(), 20);
        assert_ne!(usual, generate(&Recipe::default()).unwrap());
    }
}
