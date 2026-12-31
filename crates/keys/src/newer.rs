//! Words that only a newer Doma knows. A window, a command or the add-on can be older than the service, and one new word must not make a
//! whole message unreadable.

/// Reads the words that this Doma knows, and takes `$other` for everything else. The type has `#[serde(remote = "Self")]`, which gives it
/// the reading and writing that is used in here. **Never for a type with a secret in it,** because the text is read twice.
macro_rules! or_newer {
    ($type:ty, $other:expr) => {
        impl serde::Serialize for $type {
            fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                <$type>::serialize(self, to)
            }
        }

        impl<'de> serde::Deserialize<'de> for $type {
            fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<$type, D::Error> {
                let words = serde_json::Value::deserialize(from)?;
                Ok(<$type>::deserialize(words).unwrap_or($other))
            }
        }
    };
}
pub(crate) use or_newer;
