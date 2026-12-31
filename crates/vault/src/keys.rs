//! The key that opens every entry: this computer's own copy of it, the one in the set, and who has signed it.

use crate::seal::VaultKey;
use crate::{Error, Result};
use doma_secrets::Secrets;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use zeroize::Zeroizing;

/// What the signature under a key says that it is.
pub const SIGNED_AS: &str = "key of Doma Keys";

/// What is in `vault.age`.
#[derive(Serialize, Deserialize)]
pub struct Written {
    /// One more each time that there is another key, such as after a computer was removed.
    pub generation: u32,
    key: Zeroizing<String>,
    pub proofs: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub struct Current {
    pub generation: u32,
    pub key: VaultKey,
}

/// `vault-key`: this computer's own copy. So no list that comes from somewhere can close the vault here.
///
/// **An earlier key stays in it until the last file under it is sealed anew.** Otherwise a power cut in the middle would leave files that
/// nobody can open.
#[derive(Serialize, Deserialize)]
pub struct OwnKeys {
    /// The one that counts first.
    keys: Vec<OwnKey>,
    /// This computer is about to take another one off the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removing: Option<Removing>,
}

/// What has to be finished after a power cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removing {
    /// Empty if nobody goes, and there only has to be another key.
    pub computer: String,
    pub at: u64,
    pub has_new_key: bool,
}

#[derive(Serialize, Deserialize)]
struct OwnKey {
    generation: u32,
    key: Zeroizing<String>,
}

impl OwnKeys {
    pub fn new<'a>(
        keys: impl Iterator<Item = &'a Current>,
        removing: Option<&Removing>,
    ) -> OwnKeys {
        let own = |current: &Current| OwnKey {
            generation: current.generation,
            key: current.text(),
        };
        OwnKeys {
            keys: keys.map(own).collect(),
            removing: removing.cloned(),
        }
    }

    pub fn open(&self) -> Option<(Current, Vec<Current>)> {
        let mut keys = self
            .keys
            .iter()
            .map(|own| Current::of(own.generation, &own.key));
        let current = keys.next().flatten()?;
        Some((current, keys.flatten().collect()))
    }
}

impl Written {
    pub fn new(current: &Current, proofs: BTreeSet<String>) -> Written {
        Written {
            generation: current.generation,
            key: current.text(),
            proofs,
        }
    }

    pub fn parse(content: &[u8]) -> Option<Written> {
        serde_json::from_slice(content).ok()
    }

    /// What a signature is for.
    pub fn statement(&self) -> Zeroizing<Vec<u8>> {
        let generation = self.generation.to_string();
        Zeroizing::new([generation.as_bytes(), b"\n", self.key.as_bytes()].concat())
    }

    pub fn current(&self) -> Option<Current> {
        Current::of(self.generation, &self.key)
    }

    /// Whether the recovery key or a computer that this one trusts has signed it.
    pub fn is_trusted(&self, secrets: &Secrets) -> bool {
        let statement = self.statement();
        let mut proofs = self.proofs.iter();
        proofs.any(|proof| {
            let signer = secrets.signer(SIGNED_AS, &statement, proof);
            signer.unwrap_or_default().is_some()
        })
    }
}

impl Current {
    pub fn first() -> Result<Current> {
        Ok(Current {
            generation: 1,
            key: VaultKey::generate()?,
        })
    }

    pub fn next(&self) -> Result<Current> {
        let generation = self.generation.checked_add(1);
        Ok(Current {
            generation: generation
                .ok_or_else(|| Error::Other("There were too many keys.".into()))?,
            key: VaultKey::generate()?,
        })
    }

    fn of(generation: u32, text: &str) -> Option<Current> {
        let mut key = Zeroizing::new([0; 32]);
        hex::decode_to_slice(text.as_bytes(), key.as_mut_slice()).ok()?;
        Some(Current {
            generation,
            key: VaultKey::from_bytes(key),
        })
    }

    fn text(&self) -> Zeroizing<String> {
        Zeroizing::new(hex::encode(self.key.bytes()))
    }

    pub fn is(&self, other: &Current) -> bool {
        self.key.bytes() == other.key.bytes()
    }

    /// Which of two keys counts. If two computers were removed at the same moment, both sides choose the same one.
    pub fn wins_over(&self, other: &Current) -> bool {
        (self.generation, other.key.bytes()) > (other.generation, self.key.bytes())
    }
}
