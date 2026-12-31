//! The two halves of a key. The private half is 32 random bytes, and everything else follows from them: the age key
//! that opens secrets, and the signing key that vouches for other computers.

use crate::disk::{Folder, Found, Over};
use crate::{Error, Result};
use age::pq;
use age::secrecy::ExposeSecret;
use bech32::Hrp;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::Path;
use zeroize::Zeroizing;

/// How age begins a private key.
const PRIVATE: Hrp = Hrp::parse_unchecked("age-secret-key-pq-");

/// Names what a key is asked to sign, so that a signature for one purpose never counts for another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Computer,
    Recovery,
}

/// A private key. Never printed, and wiped from memory when it is dropped.
#[derive(Clone)]
pub(crate) struct Own {
    seed: Zeroizing<[u8; 32]>,
    pub age: pq::Identity,
    signer: SigningKey,
    pub public: Public,
}

/// The public half: the age key that secrets are encrypted for, and the key that checks signatures.
#[derive(Clone)]
pub(crate) struct Public {
    /// `age1pq1…`
    pub key: String,
    /// 64 hexadecimal digits.
    pub signer: String,
    pub age: pq::Recipient,
    verifier: VerifyingKey,
}

impl PartialEq for Public {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.signer == other.signer
    }
}
impl Eq for Public {}

impl std::fmt::Debug for Public {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Public({})", self.fingerprint())
    }
}

impl Own {
    pub fn generate() -> Own {
        // age has the system's random numbers at hand. Its text form is the only way to the bytes.
        let text = pq::Identity::generate().to_string();
        match Own::parse(text.expose_secret()) {
            Some(own) => own,
            None => unreachable!("age reads the keys it writes"),
        }
    }

    pub fn from_seed(seed: Zeroizing<[u8; 32]>) -> Option<Own> {
        let text = text_of(&seed);
        let age: pq::Identity = text.parse().ok()?;
        let signer = SigningKey::from_bytes(&Zeroizing::new(age_core::primitives::hkdf(
            &[],
            b"os.doma secrets, signing key, 1",
            seed.as_slice(),
        )));
        let recipient = age.to_public();
        let verifier = signer.verifying_key();
        let public = Public {
            key: recipient.to_string(),
            signer: hex::encode(verifier.as_bytes()),
            age: recipient,
            verifier,
        };
        Some(Own {
            seed,
            age,
            signer,
            public,
        })
    }

    /// Reads `AGE-SECRET-KEY-PQ-1…`. The text carries a checksum.
    pub fn parse(text: &str) -> Option<Own> {
        let parsed =
            bech32::primitives::decode::CheckedHrpstring::new::<bech32::Bech32>(text).ok()?;
        if parsed.hrp() != PRIVATE {
            return None;
        }
        let mut seed = Zeroizing::new([0; 32]);
        let mut bytes = parsed.byte_iter();
        if bytes.len() != seed.len() {
            return None;
        }
        seed.fill_with(|| bytes.next().unwrap_or_default());
        Own::from_seed(seed)
    }

    pub fn seed(&self) -> &[u8; 32] {
        &self.seed
    }

    /// The form that every age program reads.
    pub fn text(&self) -> Zeroizing<String> {
        text_of(&self.seed)
    }

    pub fn sign_bytes(&self, statement: &[u8]) -> String {
        hex::encode(self.signer.sign(statement).to_bytes())
    }

    /// Vouches that this name belongs to this key.
    pub fn vouch(&self, role: Role, name: &str, public: &Public) -> String {
        self.sign_bytes(&statement(role, name, public))
    }
}

fn text_of(seed: &[u8; 32]) -> Zeroizing<String> {
    match bech32::encode_upper::<bech32::Bech32>(PRIVATE, seed) {
        Ok(text) => Zeroizing::new(text),
        Err(_) => unreachable!("32 bytes are far below the limit"),
    }
}

/// Every part is on a line of its own, and none of them can contain a line break.
fn statement(role: Role, name: &str, public: &Public) -> Vec<u8> {
    let role = match role {
        Role::Computer => "computer",
        Role::Recovery => "recovery",
    };
    format!(
        "os.doma secrets, may read, 1\n{role}\n{name}\n{}\n{}\n",
        public.key, public.signer
    )
    .into_bytes()
}

impl Public {
    /// Only accepts the exact form that Doma writes, so that one key never has two spellings.
    pub fn parse(key: &str, signer: &str) -> Option<Public> {
        let age: pq::Recipient = key.parse().ok()?;
        let bytes: [u8; 32] = hex::decode(signer).ok()?.try_into().ok()?;
        let verifier = VerifyingKey::from_bytes(&bytes).ok()?;
        if verifier.is_weak() || age.to_string() != key || hex::encode(bytes) != signer {
            return None;
        }
        Some(Public {
            key: key.to_owned(),
            signer: signer.to_owned(),
            age,
            verifier,
        })
    }

    /// Whether this key vouched for that one.
    pub fn vouched(&self, role: Role, name: &str, public: &Public, proof: &str) -> bool {
        self.has_signed(&statement(role, name, public), proof)
    }

    pub fn has_signed(&self, statement: &[u8], proof: &str) -> bool {
        let Some(bytes) = hex::decode(proof)
            .ok()
            .and_then(|b| <[u8; 64]>::try_from(b).ok())
        else {
            return false;
        };
        self.verifier
            .verify_strict(statement, &Signature::from_bytes(&bytes))
            .is_ok()
    }

    /// Identifies the key in lists and in the header of an encrypted file. 128 bits.
    pub fn fingerprint(&self) -> String {
        let mut hash = Sha256::new();
        hash.update(b"os.doma secrets, fingerprint, 1\n");
        hash.update(self.key.as_bytes());
        hash.update(b"\n");
        hash.update(self.signer.as_bytes());
        hex::encode(&hash.finalize()[..16])
    }

    /// The short code that both screens show.
    ///
    /// Whoever controls the Git host could try keys until one has the same code, and then swap it in. Twelve digits and
    /// a deliberately slow function put that out of reach: at 50 ms each, a trillion tries take over a thousand years.
    pub fn code(&self) -> String {
        let about = format!("{}\n{}", self.key, self.signer);
        slow_digits(&about, b"os.doma secrets, code, 1")
    }
}

/// Twelve digits that say what this is, and take a noticeable moment.
pub(crate) fn slow_digits(about: &str, for_what: &[u8]) -> String {
    let mut out = [0; 16];
    let done = scrypt::Params::new(15, 8, 1)
        .is_ok_and(|params| scrypt::scrypt(about.as_bytes(), for_what, &params, &mut out).is_ok());
    // A code that is the same for everyone would be worse than none.
    assert!(done, "the parameters are fixed and valid");
    let number = u128::from_be_bytes(out) % 1_000_000_000_000;
    let digits = format!("{number:012}");
    format!("{} {} {}", &digits[..4], &digits[4..8], &digits[8..])
}

/// Reads this computer's key, or makes one if there is none yet. `first` is done before there is a new key.
pub(crate) fn load_or_make(
    path: &Path,
    first: impl FnOnce(&Folder, &str) -> Result<()>,
) -> Result<Own> {
    match load(path)? {
        Some(own) => Ok(own),
        None => {
            make_folder(path)?;
            let (folder, name) = split(path)?;
            first(&folder, &name)?;
            let own = Own::generate();
            if write(path, &own, Over::Never)? {
                Ok(own)
            } else {
                // Another program was faster. One computer has one key.
                load(path)?
                    .ok_or_else(|| Error::Other(format!("{} keeps disappearing.", path.display())))
            }
        }
    }
}

fn load(path: &Path) -> Result<Option<Own>> {
    let (folder, name) = match split(path) {
        Ok(parts) => parts,
        Err(Error::Io { error, .. }) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let file = match folder.look(&name)? {
        Found::Nothing => return Ok(None),
        Found::File(file) => file,
        _ => {
            return Err(Error::Other(format!(
                "{} has to be an ordinary file.",
                path.display()
            )));
        }
    };
    let about = file.metadata().map_err(|e| Error::io(path, e))?;
    if about.mode() & 0o077 != 0 {
        return Err(Error::Other(format!(
            "{0} can be read by other people on this computer. Run: chmod 600 {0}",
            path.display()
        )));
    }
    let mut text = Zeroizing::new(String::new());
    file.take(16 * 1024)
        .read_to_string(&mut text)
        .map_err(|e| Error::io(path, e))?;
    first_key(&text).map(Some).ok_or_else(|| {
        Error::Other(format!(
            "{0} doesn't hold a key that Doma can read. Move it away, and Doma makes a new key.",
            path.display()
        ))
    })
}

/// The key in the text of such a file.
pub(crate) fn first_key(text: &str) -> Option<Own> {
    let mut lines = text.lines().map(str::trim);
    lines
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .and_then(Own::parse)
}

pub(crate) fn content(own: &Own) -> Zeroizing<String> {
    Zeroizing::new(format!(
        "# The key of this computer. It opens your secrets, so never copy it anywhere.\n{}\n",
        *own.text()
    ))
}

fn make_folder(path: &Path) -> Result<()> {
    match path.parent() {
        Some(folder) => std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)
            .map_err(|e| Error::io(folder, e)),
        None => Ok(()),
    }
}

/// Writes a private key that only the owner can read. Returns false if there is a file already and it may not go.
pub(crate) fn write(path: &Path, own: &Own, over: Over) -> Result<bool> {
    let (folder, name) = split(path)?;
    let mut draft = folder.draft(&name, 0o600, 0o700)?;
    draft
        .write_all(content(own).as_bytes())
        .map_err(|e| Error::io(path, e))?;
    draft.place(over)
}

pub(crate) fn split(path: &Path) -> Result<(Folder, String)> {
    let name = path.file_name().and_then(|n| n.to_str());
    match (path.parent(), name) {
        (Some(folder), Some(name)) if !folder.as_os_str().is_empty() => {
            Ok((Folder::open(folder)?, name.to_owned()))
        }
        _ => Err(Error::Other(format!(
            "{} isn't a full path to a file.",
            path.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_form_is_the_one_age_uses() {
        let own = Own::generate();
        assert!(own.text().starts_with("AGE-SECRET-KEY-PQ-1"));
        assert_eq!(*own.text(), own.age.to_string().expose_secret());
        assert!(own.public.key.starts_with("age1pq1"));
        assert_eq!(Own::parse(&own.text()).unwrap().public, own.public);
    }

    #[test]
    fn a_mistyped_private_key_is_noticed() {
        let text = Own::generate().text();
        for i in [20, 40, text.len() - 1] {
            let mut wrong = text.as_bytes().to_vec();
            wrong[i] = if wrong[i] == b'Q' { b'P' } else { b'Q' };
            assert!(Own::parse(std::str::from_utf8(&wrong).unwrap()).is_none());
        }
        assert!(Own::parse("AGE-SECRET-KEY-1QQQ").is_none());
        assert!(Own::parse("").is_none());
    }

    #[test]
    fn everything_follows_from_the_seed() {
        // Fixed on purpose. If one of these changes, nobody can open their secrets or compare a code any more.
        let own = Own::from_seed(Zeroizing::new([7; 32])).unwrap();
        assert_eq!(
            own.public.signer,
            "7f96ebd96d15e0a7d7c52b8c0ac4f3dbd8355b2581857b5d3cc2ed9bc1d822ea"
        );
        assert_eq!(own.public.fingerprint(), "32db40ba09db98db9a2ca0cdae2b5e8b");
        assert_eq!(own.public.code(), "7394 3385 1164");
    }

    #[test]
    fn a_code_covers_both_public_keys() {
        let (a, b) = (Own::generate().public, Own::generate().public);
        let mixed = Public::parse(&a.key, &b.signer).unwrap();
        assert_eq!(a.code(), a.code());
        assert_eq!(a.code().len(), 14);
        assert_ne!(a.code(), b.code());
        assert_ne!(a.code(), mixed.code());
        assert_ne!(b.code(), mixed.code());
        assert_ne!(a.fingerprint(), mixed.fingerprint());
    }

    #[test]
    fn a_signature_counts_for_one_statement_only() {
        let (a, b, c) = (Own::generate(), Own::generate(), Own::generate());
        let proof = a.vouch(Role::Computer, "nas", &b.public);
        assert!(a.public.vouched(Role::Computer, "nas", &b.public, &proof));
        assert!(!a.public.vouched(Role::Computer, "nas2", &b.public, &proof));
        assert!(!a.public.vouched(Role::Recovery, "nas", &b.public, &proof));
        assert!(!a.public.vouched(Role::Computer, "nas", &c.public, &proof));
        assert!(!c.public.vouched(Role::Computer, "nas", &b.public, &proof));
        for junk in ["", "zz", &proof[2..]] {
            assert!(!a.public.vouched(Role::Computer, "nas", &b.public, junk));
        }
    }

    #[test]
    fn a_public_key_has_one_spelling() {
        let public = Own::generate().public;
        assert!(Public::parse(&public.key, &public.signer).is_some());
        assert!(Public::parse(&public.key.to_uppercase(), &public.signer).is_none());
        assert!(Public::parse(&public.key, &public.signer.to_uppercase()).is_none());
        assert!(Public::parse(&public.key, &"0".repeat(64)).is_none());
        assert!(Public::parse("age1pq1", &public.signer).is_none());
    }
}
