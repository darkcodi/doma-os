//! SSH keys: made in here or taken over, and what they sign.
//!
//! A key is kept as `ssh-add` hands it over, which is also how it stands in a file of OpenSSH. So nothing in here has to read such
//! files or ask for their passphrase: `ssh-add` does that, and the way back to a file is short.

use crate::wire::{Reader, Writer};
use aws_lc_rs::rand::{self, SystemRandom};
use aws_lc_rs::signature::{
    self, ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, ECDSA_P384_SHA384_FIXED,
    ECDSA_P384_SHA384_FIXED_SIGNING, ECDSA_P521_SHA512_FIXED, ECDSA_P521_SHA512_FIXED_SIGNING,
    EcdsaKeyPair, EcdsaSigningAlgorithm, EcdsaVerificationAlgorithm, Ed25519KeyPair, KeyPair,
    RsaKeyPair, RsaPublicKeyComponents,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use zeroize::Zeroizing;

const ED25519: &str = "ssh-ed25519";
const RSA: &str = "ssh-rsa";
/// What a program may ask for in the flags of a request.
pub const RSA_SHA256: u32 = 2;
pub const RSA_SHA512: u32 = 4;

type Curve = (
    &'static str,
    usize,
    &'static EcdsaSigningAlgorithm,
    &'static EcdsaVerificationAlgorithm,
);
const CURVES: [Curve; 3] = [
    (
        "nistp256",
        32,
        &ECDSA_P256_SHA256_FIXED_SIGNING,
        &ECDSA_P256_SHA256_FIXED,
    ),
    (
        "nistp384",
        48,
        &ECDSA_P384_SHA384_FIXED_SIGNING,
        &ECDSA_P384_SHA384_FIXED,
    ),
    (
        "nistp521",
        66,
        &ECDSA_P521_SHA512_FIXED_SIGNING,
        &ECDSA_P521_SHA512_FIXED,
    ),
];

fn curve(kind: &str) -> Option<Curve> {
    let name = kind.strip_prefix("ecdsa-sha2-")?;
    CURVES.into_iter().find(|curve| curve.0 == name)
}

/// A private key. Nothing outside of this file sees the bytes, except [`Key::file`].
#[derive(Clone)]
pub struct Key {
    kind: String,
    fields: Zeroizing<Vec<u8>>,
    pub public: Vec<u8>,
    pub comment: String,
}

impl Key {
    pub fn new(comment: &str) -> Option<Key> {
        let mut seed = Zeroizing::new([0u8; 32]);
        rand::fill(&mut *seed).ok()?;
        let pair = Ed25519KeyPair::from_seed_unchecked(&*seed).ok()?;
        let public = pair.public_key().as_ref();
        let both = Zeroizing::new([&*seed, public].concat());
        let fields = Zeroizing::new(Writer::default().string(public).string(&both).0);
        Key::from_parts(ED25519, &fields, comment)
    }

    /// Reads a key and its comment from a message of `ssh-add`, up to where its limits begin. A key that can't sign is refused right here.
    pub fn read(from: &mut Reader) -> Option<Key> {
        let kind = from.text()?;
        let start = from.rest();
        let fields = match kind {
            ED25519 => 2,
            RSA => 6,
            _ if curve(kind).is_some() => 3,
            _ => return None,
        };
        for _ in 0..fields {
            from.string()?;
        }
        let fields = &start[..start.len() - from.rest().len()];
        let comment = String::from_utf8_lossy(from.string()?).into_owned();
        let key = Key::from_parts(kind, fields, &comment)?;
        key.sign(b"", RSA_SHA256)?;
        Some(key)
    }

    fn from_parts(kind: &str, fields: &[u8], comment: &str) -> Option<Key> {
        let mut read = Reader::new(fields);
        let public = Writer::default().string(kind.as_bytes());
        let public = match kind {
            ED25519 => public.string(read.string()?),
            RSA => {
                let (modulus, exponent) = (read.large()?, read.large()?);
                public.large(exponent).large(modulus)
            }
            _ => public.string(read.string()?).string(read.string()?),
        };
        Some(Key {
            kind: kind.into(),
            fields: Zeroizing::new(fields.to_vec()),
            public: public.0,
            comment: comment.into(),
        })
    }

    /// A signature as SSH writes it, or nothing for an algorithm that is too old.
    pub fn sign(&self, data: &[u8], flags: u32) -> Option<Vec<u8>> {
        let mut read = Reader::new(&self.fields);
        let random = SystemRandom::new();
        let (name, signature) = match self.kind.as_str() {
            ED25519 => {
                let (public, both) = (read.string()?, read.string()?);
                let pair =
                    Ed25519KeyPair::from_seed_and_public_key(both.get(..32)?, public).ok()?;
                (ED25519, pair.sign(data).as_ref().to_vec())
            }
            RSA => {
                let (name, how) = match flags {
                    f if f & RSA_SHA512 != 0 => ("rsa-sha2-512", &signature::RSA_PKCS1_SHA512),
                    f if f & RSA_SHA256 != 0 => ("rsa-sha2-256", &signature::RSA_PKCS1_SHA256),
                    _ => return None,
                };
                let pair = self.rsa()?;
                let mut signature = vec![0; pair.public_modulus_len()];
                pair.sign(how, &random, data, &mut signature).ok()?;
                (name, signature)
            }
            kind => {
                let (_, size, how, _) = curve(kind)?;
                let (_, public, secret) = (read.string()?, read.string()?, read.large()?);
                let mut padded = Zeroizing::new(vec![0; size.checked_sub(secret.len())?]);
                padded.extend(secret);
                let pair =
                    EcdsaKeyPair::from_private_key_and_public_key(how, &padded, public).ok()?;
                let signature = pair.sign(&random, data).ok()?;
                let (r, s) = signature.as_ref().split_at(size);
                (kind, Writer::default().large(r).large(s).0)
            }
        };
        Some(
            Writer::default()
                .string(name.as_bytes())
                .string(&signature)
                .0,
        )
    }

    fn rsa(&self) -> Option<RsaKeyPair> {
        let mut read = Reader::new(&self.fields);
        let (n, e, d) = (read.large()?, read.large()?, read.large()?);
        let (inverse, p, q) = (read.large()?, read.large()?, read.large()?);
        let components = aws_lc_rs::rsa::KeyPairComponents {
            public_key: RsaPublicKeyComponents { n, e },
            d,
            p,
            q,
            dP: &*rest(d, p)?,
            dQ: &*rest(d, q)?,
            qInv: inverse,
        };
        RsaKeyPair::from_components(&components).ok()
    }

    /// The line that a server or GitHub wants.
    pub fn line(&self) -> String {
        format!(
            "{} {} {}",
            self.kind,
            STANDARD.encode(&self.public),
            self.comment
        )
    }

    /// The whole key as a file of OpenSSH without a passphrase, for the export.
    pub fn file(&self) -> Option<Zeroizing<String>> {
        let mut check = [0u8; 4];
        rand::fill(&mut check).ok()?;
        let check = u32::from_be_bytes(check);
        let mut secret = Writer::default()
            .number(check)
            .number(check)
            .string(self.kind.as_bytes());
        secret.0.extend(&*self.fields);
        let mut secret = Zeroizing::new(secret.string(self.comment.as_bytes()).0);
        let mut filler = 1;
        while !secret.len().is_multiple_of(8) {
            secret.push(filler);
            filler += 1;
        }
        let mut all = Writer(b"openssh-key-v1\0".to_vec());
        all = all
            .string(b"none")
            .string(b"none")
            .string(b"")
            .number(1)
            .string(&self.public)
            .string(&secret);
        let text = Zeroizing::new(STANDARD.encode(Zeroizing::new(all.0)));
        let mut file = Zeroizing::new("-----BEGIN OPENSSH PRIVATE KEY-----\n".to_owned());
        for line in text.as_bytes().chunks(70) {
            file.push_str(std::str::from_utf8(line).ok()?);
            file.push('\n');
        }
        file.push_str("-----END OPENSSH PRIVATE KEY-----\n");
        Some(file)
    }
}

/// What is left of `number` after dividing by `prime - 1`. `ssh-add` leaves this out, and the library wants it.
fn rest(number: &[u8], prime: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let mut by = Zeroizing::new(prime.to_vec());
    *by.last_mut()? &= !1;
    // One byte more, because doubling can carry over.
    by.insert(0, 0);
    let mut left = Zeroizing::new(vec![0u8; by.len()]);
    for bit in number
        .iter()
        .flat_map(|byte| (0..8).rev().map(move |i| byte >> i & 1))
    {
        let mut carry = bit;
        for byte in left.iter_mut().rev() {
            (*byte, carry) = (*byte << 1 | carry, *byte >> 7);
        }
        if **left >= **by {
            let mut borrow = false;
            for (byte, take) in left.iter_mut().zip(by.iter()).rev() {
                let (first, under) = byte.overflowing_sub(*take);
                let (second, again) = first.overflowing_sub(borrow.into());
                (*byte, borrow) = (second, under || again);
            }
        }
    }
    Some(left)
}

/// Whether the owner of a public key has signed this. Doma asks that about servers.
pub fn signed_by(public: &[u8], signature: &[u8], data: &[u8]) -> bool {
    let check = || {
        let (mut public, mut signature) = (Reader::new(public), Reader::new(signature));
        let (kind, how, signature) = (public.text()?, signature.text()?, signature.string()?);
        match kind {
            ED25519 if how == ED25519 => {
                signature::UnparsedPublicKey::new(&signature::ED25519, public.string()?)
                    .verify(data, signature)
            }
            RSA => {
                let how = match how {
                    "rsa-sha2-256" => &signature::RSA_PKCS1_2048_8192_SHA256,
                    "rsa-sha2-512" => &signature::RSA_PKCS1_2048_8192_SHA512,
                    _ => return None,
                };
                let (e, n) = (public.large()?, public.large()?);
                RsaPublicKeyComponents { n, e }.verify(how, data, signature)
            }
            _ if how == kind => {
                let (_, size, _, how) = curve(kind)?;
                let (_, point) = (public.string()?, public.string()?);
                let mut read = Reader::new(signature);
                let mut both = Vec::new();
                for part in [read.large()?, read.large()?] {
                    both.resize(both.len() + size.checked_sub(part.len())?, 0);
                    both.extend(part);
                }
                signature::UnparsedPublicKey::new(how, point).verify(data, &both)
            }
            _ => return None,
        }
        .ok()
    };
    check().is_some()
}
