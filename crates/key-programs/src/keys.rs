//! SSH keys: made in here or taken over, and what they sign.
//!
//! A key is kept as `ssh-add` hands it over, which is also how it stands in a file of OpenSSH. So nothing in here has to know older files or
//! ask for a passphrase: `ssh-add` does that, see `move_in.rs`.

use crate::wire::{Reader, Writer};
use aws_lc_rs::digest::{SHA256, SHA512, digest};
use aws_lc_rs::rand::{self, SystemRandom};
use aws_lc_rs::signature::{
    self, ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, ECDSA_P384_SHA384_FIXED,
    ECDSA_P384_SHA384_FIXED_SIGNING, ECDSA_P521_SHA512_FIXED, ECDSA_P521_SHA512_FIXED_SIGNING,
    EcdsaKeyPair, EcdsaSigningAlgorithm, EcdsaVerificationAlgorithm, Ed25519KeyPair, KeyPair,
    ML_DSA_44, ML_DSA_44_SIGNING, ParsedPublicKey, PqdsaKeyPair, PqdsaVerifier, RsaKeyPair,
    RsaPublicKeyComponents,
};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use doma_keys::{NewEntry, Secret, field};
use zeroize::Zeroizing;

const ED25519: &str = "ssh-ed25519";
const RSA: &str = "ssh-rsa";
/// Two keys in one, of which the first also holds against a quantum computer. `ssh` 10.6 asks a server for this one first, and GitLab has it
/// (`draft-miller-sshm-mldsa44-ed25519-composite-sigs`).
const BOTH: &str = "ssh-mldsa44-ed25519";
const BOTH_NAME: &[u8] = b"COMPSIG-MLDSA44-Ed25519-SHA512";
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

/// `SHA256:…`, as `ssh-keygen -l` shows a public key.
pub fn checksum(public: &[u8]) -> String {
    let sum = digest(&SHA256, public);
    format!("SHA256:{}", STANDARD_NO_PAD.encode(sum.as_ref()))
}

/// The bytes in the line of a public key: `ssh-ed25519 AAAA… name`.
pub fn public_of(line: &str) -> Option<Vec<u8>> {
    let mut words = line.split_whitespace();
    let (kind, text) = (words.next()?, words.next()?);
    let public = STANDARD.decode(text).ok()?;
    (Reader::new(&public).text()? == kind).then_some(public)
}

/// `Ed25519`, `RSA, 4096 bits`
pub fn kind_of(public: &[u8]) -> String {
    let mut read = Reader::new(public);
    let kind = read.text().unwrap_or_default();
    match kind {
        ED25519 => "Ed25519".into(),
        BOTH => "ML-DSA with Ed25519".into(),
        RSA => {
            let modulus = read.large().and_then(|_| read.large()).unwrap_or_default();
            format!("RSA, {} bits", modulus.len() * 8)
        }
        kind => match kind.strip_prefix("ecdsa-sha2-nistp") {
            Some(bits) => format!("ECDSA, {bits} bits"),
            None => kind.into(),
        },
    }
}

/// Brings an SSH key into the one form in which it is kept, before anything is compared: [`Key::file`], the public half that belongs to it,
/// whatever came along, and [`Key::origin`] if nobody says where it is from.
pub fn tidy(entry: &mut NewEntry) -> Result<(), String> {
    let private = entry.get(field::PRIVATE_KEY).cloned();
    let Some(private) = private.filter(|_| entry.kind == doma_keys::Kind::SshKey) else {
        return Ok(());
    };
    let key = Key::from_file(private.reveal());
    let file = key.as_ref().and_then(Key::file);
    let (Some(key), Some(file)) = (key, file) else {
        return Err("Doma Keys can't read this SSH key. It has to be a file of OpenSSH.".into());
    };
    let origin = match entry.get(field::FROM) {
        Some(origin) => origin.clone(),
        None => Secret::new(key.origin()),
    };
    for (name, value) in [
        (field::PRIVATE_KEY, Secret::new(file.as_str())),
        (field::PUBLIC_KEY, Secret::new(key.line())),
        (field::FROM, origin),
    ] {
        entry.fields.retain(|(field, _)| field != name);
        entry.fields.push((name.into(), value));
    }
    Ok(())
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

    /// Reads a file of OpenSSH without a passphrase, as [`Key::file`] writes it.
    pub fn from_file(text: &str) -> Option<Key> {
        let (_, text) = text.split_once("-----BEGIN OPENSSH PRIVATE KEY-----")?;
        let (text, _) = text.split_once("-----END OPENSSH PRIVATE KEY-----")?;
        let mut packed = Zeroizing::new(String::with_capacity(text.len()));
        packed.extend(text.split_whitespace());
        // It never grows, so no copy of the key stays behind.
        let mut bytes = Zeroizing::new(vec![0; packed.len() / 4 * 3 + 3]);
        let count = STANDARD.decode_slice(&*packed, &mut bytes).ok()?;
        let mut read = Reader::new(bytes[..count].strip_prefix(b"openssh-key-v1\0")?);
        let is_open = read.text()? == "none" && read.text()? == "none";
        let (_, keys, public) = (read.string()?, read.number()?, read.string()?);
        let mut secret = Reader::new(read.string()?);
        if !is_open || keys != 1 || secret.number()? != secret.number()? {
            return None;
        }
        Key::read(&mut secret).filter(|key| key.public == public)
    }

    /// Reads a key and its comment from a message of `ssh-add`, up to where its limits begin. A key that can't sign is refused right here, and
    /// so is one whose halves don't belong together.
    pub fn read(from: &mut Reader) -> Option<Key> {
        let kind = from.text()?;
        let start = from.rest();
        let fields = match kind {
            ED25519 | BOTH => 2,
            RSA => 6,
            _ if curve(kind).is_some() => 3,
            _ => return None,
        };
        for _ in 0..fields {
            // The numbers of a key with 16384 bits. Working with longer ones would take a program's word for minutes.
            (from.string()?.len() <= 2100).then_some(())?;
        }
        let fields = &start[..start.len() - from.rest().len()];
        let comment = String::from_utf8_lossy(from.string()?).into_owned();
        let key = Key::from_parts(kind, fields, &comment)?;
        let signature = key.sign(b"", RSA_SHA256)?;
        signed_by(&key.public, &signature, b"").then_some(key)
    }

    fn from_parts(kind: &str, fields: &[u8], comment: &str) -> Option<Key> {
        let mut read = Reader::new(fields);
        let public = Writer::default().string(kind.as_bytes());
        let public = match kind {
            ED25519 | BOTH => public.string(read.string()?),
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
            BOTH => {
                let (_, seeds) = (read.string()?, read.string()?);
                let (first, second) = seeds.split_at_checked(32)?;
                let whole = for_both(data);
                let pair = PqdsaKeyPair::from_seed(&ML_DSA_44_SIGNING, first).ok()?;
                let mut signature = vec![0; ML_DSA_44_SIGNING.signature_len()];
                pair.sign_with_context(&whole, BOTH_NAME, &mut signature)
                    .ok()?;
                let pair = Ed25519KeyPair::from_seed_unchecked(second).ok()?;
                signature.extend(pair.sign(&whole).as_ref());
                (BOTH, signature)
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

    /// The line that a server or GitHub wants, without a name behind it.
    pub fn line(&self) -> String {
        format!("{} {}", self.kind, STANDARD.encode(&self.public))
    }

    /// [`field::FROM`] of its entry. The same key is the same entry, wherever it comes from.
    pub fn origin(&self) -> String {
        format!("ssh:{}", checksum(&self.public))
    }

    /// The whole key as a file of OpenSSH without a passphrase and without a name. **The same key always has the same text,** so two computers
    /// that both have it don't take it for two. OpenSSH puts a random number in there, which only tells it whether a passphrase was right.
    pub fn file(&self) -> Option<Zeroizing<String>> {
        let check = digest(&SHA256, &self.public);
        let check = check.as_ref().get(..4)?;
        // Room for all of it, so that it never moves and leaves a copy behind.
        let room = |bytes: usize| Writer(Vec::with_capacity(bytes));
        let mut secret = room(self.fields.len() + 128);
        secret.0.extend([check, check].concat());
        let mut secret = secret.string(self.kind.as_bytes());
        secret.0.extend(&*self.fields);
        let mut secret = Zeroizing::new(secret.string(b"").0);
        let mut filler = 1;
        while !secret.len().is_multiple_of(8) {
            secret.push(filler);
            filler += 1;
        }
        let mut all = room(secret.len() + self.public.len() + 128);
        all.0.extend(b"openssh-key-v1\0");
        let all = all
            .string(b"none")
            .string(b"none")
            .string(b"")
            .number(1)
            .string(&self.public)
            .string(&secret);
        let text = Zeroizing::new(STANDARD.encode(Zeroizing::new(all.0)));
        let mut file = Zeroizing::new(String::with_capacity(text.len() * 71 / 70 + 128));
        file.push_str("-----BEGIN OPENSSH PRIVATE KEY-----\n");
        for line in text.as_bytes().chunks(70) {
            file.push_str(std::str::from_utf8(line).ok()?);
            file.push('\n');
        }
        file.push_str("-----END OPENSSH PRIVATE KEY-----\n");
        Some(file)
    }
}

/// What both halves of [`BOTH`] sign.
fn for_both(data: &[u8]) -> Vec<u8> {
    let sum = digest(&SHA512, data);
    [
        &b"CompositeAlgorithmSignatures2025"[..],
        BOTH_NAME,
        // No context.
        &[0],
        sum.as_ref(),
    ]
    .concat()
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
            BOTH if how == BOTH => {
                let public = public.string()?;
                let (first, second) =
                    public.split_at_checked(ML_DSA_44_SIGNING.public_key_len())?;
                let (one, two) = signature.split_at_checked(ML_DSA_44_SIGNING.signature_len())?;
                let whole = for_both(data);
                let key = ParsedPublicKey::new(&ML_DSA_44, first).ok()?;
                let holds = PqdsaVerifier::new(&key).ok()?;
                holds.verify_with_context(&whole, BOTH_NAME, one).ok()?;
                signature::UnparsedPublicKey::new(&signature::ED25519, second).verify(&whole, two)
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
