//! Closing a file for everybody who doesn't have the key of the vault.
//!
//! The name of the file belongs to what is sealed. So whoever carries the files can't give one entry the name of
//! another, and can't make one of their own.

use crate::{Error, Result};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const START: &[u8] = b"DOMA KEYS 1\n";
/// How every sealed file begins, whatever version it has.
const ANY: &[u8] = b"DOMA KEYS ";
/// The random number that makes the same content look different each time.
const NONCE: usize = 24;
const ID: usize = 8;

/// The key that opens every entry.
#[derive(Clone)]
pub struct VaultKey {
    key: Zeroizing<[u8; 32]>,
    /// Says which key a file needs, and nothing about the key.
    id: [u8; ID],
}

impl std::fmt::Debug for VaultKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "VaultKey({})", hex::encode(self.id))
    }
}

/// Why a file doesn't open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    /// It was sealed with another key, such as the one from before a computer was removed.
    OtherKey,
    /// It isn't whole, has another name, or nobody with the key has made it.
    Damaged,
}

/// Whether a newer Doma has sealed this in a way that this one doesn't know.
pub fn is_newer(file: &[u8]) -> bool {
    let version = file
        .strip_prefix(ANY)
        .and_then(|rest| rest.split(|b| *b == b'\n').next());
    let version =
        version.and_then(|version| std::str::from_utf8(version).ok()?.parse::<u32>().ok());
    version.is_some_and(|version| version > 1)
}

/// Whether a file is from a newer Doma, and not `other` with a damaged first line.
pub(crate) fn has_newer_start(file: &[u8], other: &[u8]) -> bool {
    is_newer(file) && file.get(START.len()..) != other.get(START.len()..)
}

pub(crate) fn random<const N: usize>() -> Result<Zeroizing<[u8; N]>> {
    let mut bytes = Zeroizing::new([0; N]);
    let got = rustix::rand::getrandom(bytes.as_mut_slice(), rustix::rand::GetRandomFlags::empty());
    match got {
        Ok(got) if got == N => Ok(bytes),
        _ => Err(Error::Other("This computer has no random numbers.".into())),
    }
}

impl VaultKey {
    pub fn generate() -> Result<VaultKey> {
        Ok(VaultKey::from_bytes(random()?))
    }

    pub fn from_bytes(key: Zeroizing<[u8; 32]>) -> VaultKey {
        let mut hash = Sha256::new();
        hash.update(b"os.doma keys, name of a vault key, 1\n");
        hash.update(key.as_slice());
        let mut id = [0; ID];
        id.copy_from_slice(&hash.finalize()[..ID]);
        VaultKey { key, id }
    }

    pub fn bytes(&self) -> &[u8; 32] {
        &self.key
    }

    /// Whether a file was sealed with this key.
    pub fn is_for(&self, file: &[u8]) -> bool {
        let rest = file.strip_prefix(START);
        rest.is_some_and(|rest| rest.starts_with(&self.id))
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&*self.key).into())
    }

    /// `name` is where the file will be.
    pub fn seal(&self, name: &str, content: &[u8]) -> Result<Vec<u8>> {
        let nonce = random::<NONCE>()?;
        let padded = padded(content);
        let sealed = self
            .cipher()
            .encrypt(
                &XNonce::from(*nonce),
                Payload {
                    msg: &padded,
                    aad: about(name).as_bytes(),
                },
            )
            .map_err(|_| Error::Other("An entry couldn't be sealed.".into()))?;
        Ok([START, &self.id, nonce.as_slice(), &sealed].concat())
    }

    pub fn open(&self, name: &str, file: &[u8]) -> Result<Zeroizing<Vec<u8>>, Closed> {
        let rest = file.strip_prefix(START).ok_or(Closed::Damaged)?;
        let (id, rest) = rest.split_at_checked(ID).ok_or(Closed::Damaged)?;
        let (nonce, sealed) = rest.split_at_checked(NONCE).ok_or(Closed::Damaged)?;
        if id != self.id {
            return Err(Closed::OtherKey);
        }
        let nonce: [u8; NONCE] = nonce.try_into().map_err(|_| Closed::Damaged)?;
        let opened = self.cipher().decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: sealed,
                aad: about(name).as_bytes(),
            },
        );
        let opened = Zeroizing::new(opened.map_err(|_| Closed::Damaged)?);
        let (length, content) = opened.split_at_checked(4).ok_or(Closed::Damaged)?;
        let length = u32::from_be_bytes(length.try_into().map_err(|_| Closed::Damaged)?);
        let content = content.get(..length as usize).ok_or(Closed::Damaged)?;
        Ok(Zeroizing::new(content.to_vec()))
    }
}

fn about(name: &str) -> String {
    format!("os.doma keys, file, 1\n{name}")
}

/// Fills up to a multiple of 512 bytes, so that the size of a file doesn't tell how long a password is.
fn padded(content: &[u8]) -> Zeroizing<Vec<u8>> {
    let step = if content.len() < 4096 { 512 } else { 4096 };
    let whole = (content.len() + 4).next_multiple_of(step);
    let mut padded = Zeroizing::new(Vec::with_capacity(whole));
    padded.extend_from_slice(
        &u32::try_from(content.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    padded.extend_from_slice(content);
    padded.resize(whole, 0);
    padded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_key_and_the_right_name_open_it() {
        let (key, other) = (VaultKey::generate().unwrap(), VaultKey::generate().unwrap());
        for content in [&b""[..], b"secret", &[7; 5000]] {
            let file = key.seal("a", content).unwrap();
            assert_eq!(*key.open("a", &file).unwrap(), content);
            assert_eq!(key.open("b", &file).unwrap_err(), Closed::Damaged);
            assert_eq!(other.open("a", &file).unwrap_err(), Closed::OtherKey);
            assert_ne!(file, key.seal("a", content).unwrap());
        }
    }

    #[test]
    fn a_changed_or_cut_file_never_opens() {
        let key = VaultKey::generate().unwrap();
        let file = key.seal("a", b"a password that matters").unwrap();
        for i in 0..file.len() {
            assert!(key.open("a", &file[..i]).is_err(), "cut at {i}");
            let mut wrong = file.clone();
            wrong[i] ^= 1;
            assert!(key.open("a", &wrong).is_err(), "changed at {i}");
        }
    }

    #[test]
    fn a_newer_file_says_so() {
        let file = VaultKey::generate().unwrap().seal("a", b"x").unwrap();
        assert!(!is_newer(&file) && !is_newer(b"") && !is_newer(b"DOMA KEYS x\n"));
        assert!(is_newer(b"DOMA KEYS 2\nwhatever"));
    }

    #[test]
    fn the_size_doesnt_tell_the_length() {
        let key = VaultKey::generate().unwrap();
        let size = |length| key.seal("a", &vec![b'x'; length]).unwrap().len();
        assert_eq!(size(1), size(500));
        assert_ne!(size(1), size(600));
    }
}
