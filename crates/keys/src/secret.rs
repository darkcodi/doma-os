//! Something secret in memory: a password, a token, a private key.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::de::{Error, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use zeroize::Zeroizing;

/// It never shows itself in a log or an error, and its place in memory is wiped when nobody needs it any more.
///
/// In a message it is Base64. That hides nothing. But JSON writes a quote or a line break with a backslash in front, and whoever reads
/// that puts the parts together in a place of its own, which nobody wipes.
#[derive(Clone, Default)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    /// Takes over the memory of a `String`. From a `&str` it is a copy, and the caller has to wipe their own.
    pub fn new(text: impl Into<String>) -> Secret {
        Secret(Zeroizing::new(text.into()))
    }

    /// The secret itself. Never for a log, an error, or words in a window that nobody has asked for.
    pub fn reveal(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Takes as long for a wrong one as for the right one, so that nobody can find out letter by letter.
impl PartialEq for Secret {
    fn eq(&self, other: &Secret) -> bool {
        let (a, b) = (self.0.as_bytes(), other.0.as_bytes());
        let different = a.iter().zip(b).fold(0, |sum, (a, b)| sum | (a ^ b));
        a.len() == b.len() && std::hint::black_box(different) == 0
    }
}

impl Eq for Secret {}

impl From<Zeroizing<String>> for Secret {
    fn from(text: Zeroizing<String>) -> Secret {
        Secret(text)
    }
}

/// For whoever shows it or puts it on the clipboard. It is the same place in memory, and still wiped.
impl From<Secret> for Zeroizing<String> {
    fn from(secret: Secret) -> Zeroizing<String> {
        secret.0
    }
}

impl From<&str> for Secret {
    fn from(text: &str) -> Secret {
        Secret::new(text)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(secret)")
    }
}

impl Serialize for Secret {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let mut text = Zeroizing::new(String::with_capacity(self.0.len().div_ceil(3) * 4));
        BASE64_STANDARD.encode_string(self.0.as_bytes(), &mut text);
        to.serialize_str(&text)
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Secret, D::Error> {
        struct Text;
        impl Visitor<'_> for Text {
            type Value = Secret;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("Base64")
            }

            fn visit_str<E: Error>(self, text: &str) -> Result<Secret, E> {
                // As large as it can get, so that it never moves and leaves a copy behind.
                let mut bytes = Zeroizing::new(vec![0; text.len().div_ceil(4) * 3]);
                let read = BASE64_STANDARD.decode_slice(text, &mut bytes);
                let length = read.map_err(|_| E::custom("that isn't Base64"))?;
                bytes.truncate(length);
                // Without the text in the error, as the usual one has it.
                let text = String::from_utf8(std::mem::take(&mut *bytes)).map_err(|error| {
                    drop(Zeroizing::new(error.into_bytes()));
                    E::custom("that isn't text")
                });
                Ok(Secret::new(text?))
            }
        }
        from.deserialize_str(Text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_travels_whole_and_never_shows_itself() {
        for text in ["", "a", "correct \"horse\"\n\\ ü", &"x".repeat(5000)] {
            let secret = Secret::new(text);
            let message = serde_json::to_string(&secret).unwrap();
            let back: Secret = serde_json::from_str(&message).unwrap();
            assert_eq!(back.reveal(), text);
            assert_eq!(back, secret);
            assert_eq!(format!("{secret:?}"), "(secret)");
        }
        assert_ne!(Secret::new("horse"), Secret::new("house"));
        assert_ne!(Secret::new("horse"), Secret::new("horses"));
    }

    #[test]
    fn nonsense_is_refused_without_repeating_it() {
        for wrong in ["\"hunter2!\"", "\"/w==\"", "7", "null"] {
            let error = serde_json::from_str::<Secret>(wrong).unwrap_err();
            assert!(!error.to_string().contains("hunter2"), "{error}");
        }
    }
}
