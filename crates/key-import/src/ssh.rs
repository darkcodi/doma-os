//! SSH keys: files of OpenSSH, the older forms, and the ones that 1Password writes. All of them become a file of OpenSSH without a
//! passphrase, because that is what Doma Keys keeps.
//!
//! 1Password writes Ed25519 keys as PKCS #8 with a wrong mark before the public half, which strict programs refuse. So this reads only as
//! far as the private half and works out the public one itself.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use doma_keys::Secret;
use ed25519_dalek::SigningKey;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// A key that can move in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshKey {
    /// `ssh-ed25519`, `ssh-rsa` and so on.
    pub kind: String,
    /// The line for a server, without a comment.
    pub public: String,
    /// What its owner has written behind it, such as `sam@pc`.
    pub comment: String,
    /// The file of OpenSSH, without a passphrase.
    pub file: Secret,
}

impl SshKey {
    /// For [`doma_keys::field::FROM`]: the same key has the same one, wherever it comes from.
    pub fn origin(&self) -> String {
        format!("ssh:{}", self.fingerprint())
    }

    /// `SHA256:…`, as `ssh-keygen -l` shows it.
    pub fn fingerprint(&self) -> String {
        let bytes = self.public.split(' ').nth(1).unwrap_or_default();
        let sum = Sha256::digest(BASE64_STANDARD.decode(bytes).unwrap_or_default());
        let text = BASE64_STANDARD.encode(sum);
        format!("SHA256:{}", text.trim_end_matches('='))
    }
}

/// Why a file with a private key doesn't open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    /// It isn't a private key, or it is damaged.
    NoKey,
    /// It has a passphrase, and here is none.
    Locked,
    WrongPassphrase,
    /// Encrypted in a form from before 2014.
    OldForm,
    /// It is in a security key, and the file has only its name.
    InHardware,
    /// DSA, which no server takes any more.
    TooOld,
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Unread::NoKey => "This key can't be read.",
            Unread::Locked => "This key has a passphrase.",
            Unread::WrongPassphrase => "That isn't the passphrase of this key.",
            Unread::OldForm => {
                "This key has a passphrase in an old form. The command “ssh-keygen -p -f FILE” writes it anew, and then it can come in."
            }
            Unread::InHardware => "This key is in a security key, and it can't leave that.",
            Unread::TooOld => "This is a DSA key. No server takes those any more.",
        })
    }
}

/// Reads the text of a private key. It gets `passphrase` only if it has one.
pub fn ssh_key(text: &str, passphrase: Option<&Secret>) -> Result<SshKey, Unread> {
    let (label, body) = parts(text).ok_or(Unread::NoKey)?;
    // Old files have lines such as `Proc-Type: 4,ENCRYPTED` in front.
    if body.contains("ENCRYPTED") || label.contains("ENCRYPTED") {
        return Err(Unread::OldForm);
    }
    let base: Zeroizing<String> = {
        let mut base = Zeroizing::new(String::with_capacity(body.len()));
        base.extend(body.chars().filter(|c| !c.is_whitespace()));
        base
    };
    let mut bytes = Zeroizing::new(vec![0; base.len()]);
    let length = BASE64_STANDARD.decode_slice(base.as_bytes(), &mut bytes);
    bytes.truncate(length.map_err(|_| Unread::NoKey)?);
    let whole = match label {
        "OPENSSH PRIVATE KEY" => return openssh(&bytes, text, passphrase),
        "PRIVATE KEY" => pkcs8(&bytes),
        "RSA PRIVATE KEY" => rsa(&bytes),
        "EC PRIVATE KEY" => ecdsa(&bytes, None),
        "DSA PRIVATE KEY" => return Err(Unread::TooOld),
        _ => None,
    };
    let whole = whole.ok_or(Unread::NoKey)?;
    let file = whole.file("").ok_or(Unread::NoKey)?;
    whole.key(String::new(), file).ok_or(Unread::NoKey)
}

/// What stands behind BEGIN, and what comes up to END.
fn parts(text: &str) -> Option<(&str, &str)> {
    let start = text.find("-----BEGIN ")?;
    let (label, rest) = text[start + 11..].split_once("-----")?;
    let (body, _) = rest.split_once("-----END ")?;
    Some((label, body))
}

/// Whether this text begins as a private key does, whatever comes after that.
pub fn is_ssh_key(text: &str) -> bool {
    parts(text).is_some_and(|(label, _)| label.ends_with("PRIVATE KEY"))
}

/// A key, taken apart as OpenSSH has it.
struct Whole {
    kind: String,
    /// The public half as it travels.
    public: Vec<u8>,
    /// The numbers behind the kind in the private part.
    fields: Zeroizing<Vec<u8>>,
}

impl Whole {
    fn key(self, comment: String, file: Zeroizing<String>) -> Option<SshKey> {
        Some(SshKey {
            public: format!("{} {}", self.kind, BASE64_STANDARD.encode(&self.public)),
            kind: self.kind,
            comment,
            file: file.into(),
        })
    }

    /// The key as a file of OpenSSH without a passphrase.
    fn file(&self, comment: &str) -> Option<Zeroizing<String>> {
        let mut check = [0u8; 4];
        rustix::rand::getrandom(&mut check, rustix::rand::GetRandomFlags::empty()).ok()?;
        let mut private = Bytes::with_room(self.fields.len() + self.kind.len() + comment.len());
        // Twice the same number tells whether a passphrase was the right one.
        private.0.extend(check);
        private.0.extend(check);
        private.text(self.kind.as_bytes());
        private.0.extend(self.fields.iter());
        private.text(comment.as_bytes());
        for filler in 1.. {
            if private.0.len().is_multiple_of(8) {
                break;
            }
            private.0.push(filler);
        }
        let mut all = Bytes::with_room(private.0.len() + self.public.len());
        all.0.extend(b"openssh-key-v1\0");
        for text in [&b"none"[..], b"none", b""] {
            all.text(text);
        }
        all.0.extend(1u32.to_be_bytes());
        all.text(&self.public);
        all.text(&private.0);
        let mut base = Zeroizing::new(String::with_capacity(all.0.len().div_ceil(3) * 4));
        BASE64_STANDARD.encode_string(&*all.0, &mut base);
        let mut file = Zeroizing::new(String::with_capacity(base.len() * 2 + 100));
        file.push_str("-----BEGIN OPENSSH PRIVATE KEY-----\n");
        for line in base.as_bytes().chunks(70) {
            file.push_str(std::str::from_utf8(line).ok()?);
            file.push('\n');
        }
        file.push_str("-----END OPENSSH PRIVATE KEY-----\n");
        Some(file)
    }
}

/// Bytes with their length in front, as SSH has everything. With enough room from the beginning, so that it never moves and leaves a copy
/// behind.
struct Bytes(Zeroizing<Vec<u8>>);

impl Bytes {
    fn with_room(length: usize) -> Bytes {
        Bytes(Zeroizing::new(Vec::with_capacity(length + 256)))
    }

    fn text(&mut self, text: &[u8]) {
        self.0.extend((text.len() as u32).to_be_bytes());
        self.0.extend(text);
    }

    /// A number, highest byte first. A zero in front says that it isn't below zero.
    fn number(&mut self, number: &[u8]) {
        let from = number.iter().take_while(|byte| **byte == 0).count();
        let number = &number[from..];
        let sign = usize::from(number.first().is_some_and(|first| first & 0x80 != 0));
        self.0.extend(((number.len() + sign) as u32).to_be_bytes());
        self.0.extend(&[0][..sign]);
        self.0.extend(number);
    }
}

/// Takes one text with its length from the front.
fn take<'a>(from: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (length, rest) = from.split_first_chunk::<4>()?;
    let (text, rest) = rest.split_at_checked(u32::from_be_bytes(*length) as usize)?;
    *from = rest;
    Some(text)
}

fn openssh(bytes: &[u8], text: &str, passphrase: Option<&Secret>) -> Result<SshKey, Unread> {
    let bad = Unread::NoKey;
    let mut rest = bytes.strip_prefix(b"openssh-key-v1\0").ok_or(bad)?;
    let cipher = take(&mut rest).ok_or(bad)?;
    let _derived = take(&mut rest).ok_or(bad)?;
    let mut settings = take(&mut rest).ok_or(bad)?;
    // One key in each file. Nobody writes more.
    let more = rest.strip_prefix(&1u32.to_be_bytes()).ok_or(bad)?;
    rest = more;
    let public = take(&mut rest).ok_or(bad)?;
    let kind = String::from_utf8(take(&mut &*public).ok_or(bad)?.to_vec()).map_err(|_| bad)?;
    if kind.starts_with("sk-") {
        return Err(Unread::InHardware);
    }
    if kind == "ssh-dss" {
        return Err(Unread::TooOld);
    }
    let sealed = take(&mut rest).ok_or(bad)?;
    let is_locked = cipher != b"none";
    let mut private = Zeroizing::new(sealed.to_vec());
    if is_locked {
        let passphrase = passphrase.filter(|text| !text.is_empty());
        let passphrase = passphrase.ok_or(Unread::Locked)?;
        let salt = take(&mut settings).ok_or(bad)?;
        let rounds = settings.first_chunk::<4>().ok_or(bad)?;
        let rounds = u32::from_be_bytes(*rounds);
        unlock(cipher, passphrase, salt, rounds, &mut private)?;
    }
    let (check, mut inside) = private.split_at_checked(8).ok_or(bad)?;
    if check[..4] != check[4..] {
        return Err(if is_locked {
            Unread::WrongPassphrase
        } else {
            bad
        });
    }
    if take(&mut inside) != Some(kind.as_bytes()) {
        return Err(bad);
    }
    let start = inside;
    let count = match kind.as_str() {
        "ssh-ed25519" => 2,
        "ssh-rsa" => 6,
        _ if kind.starts_with("ecdsa-sha2-") => 3,
        _ => return Err(bad),
    };
    for _ in 0..count {
        take(&mut inside).ok_or(bad)?;
    }
    let fields = &start[..start.len() - inside.len()];
    let comment = String::from_utf8_lossy(take(&mut inside).ok_or(bad)?).into_owned();
    let whole = Whole {
        kind,
        public: public.to_vec(),
        fields: Zeroizing::new(fields.to_vec()),
    };
    let file = match is_locked {
        true => whole.file(&comment).ok_or(bad)?,
        // As it is, without what stands around it.
        false => {
            let from = text.find("-----BEGIN ").unwrap_or(0);
            const END: &str = "-----END OPENSSH PRIVATE KEY-----";
            let to = text.find(END).ok_or(bad)? + END.len();
            let mut file = Zeroizing::new(String::with_capacity(to - from + 1));
            file.push_str(&text[from..to]);
            file.push('\n');
            file
        }
    };
    whole.key(comment, file).ok_or(bad)
}

/// Opens the private part in its place.
fn unlock(
    cipher: &[u8],
    passphrase: &Secret,
    salt: &[u8],
    rounds: u32,
    sealed: &mut [u8],
) -> Result<(), Unread> {
    use aes::Aes256;
    use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
    // Each round takes some milliseconds. OpenSSH does 24, and a file could ask for days.
    if rounds == 0 || rounds > 2_000 || !sealed.len().is_multiple_of(16) {
        return Err(Unread::NoKey);
    }
    let mut derived = Zeroizing::new([0u8; 48]);
    bcrypt_pbkdf::bcrypt_pbkdf(
        passphrase.reveal().as_bytes(),
        salt,
        rounds,
        derived.as_mut_slice(),
    )
    .map_err(|_| Unread::NoKey)?;
    let (key, start) = derived.split_at(32);
    let aes = Aes256::new_from_slice(key).map_err(|_| Unread::NoKey)?;
    match cipher {
        b"aes256-ctr" => {
            let start = start.try_into().map_err(|_| Unread::NoKey)?;
            let mut counter = u128::from_be_bytes(start);
            for block in sealed.chunks_mut(16) {
                let mut mask = aes::Block::from(counter.to_be_bytes());
                aes.encrypt_block(&mut mask);
                block
                    .iter_mut()
                    .zip(mask)
                    .for_each(|(byte, mask)| *byte ^= mask);
                counter = counter.wrapping_add(1);
            }
        }
        // Until OpenSSH 7.6.
        b"aes256-cbc" => {
            let mut before: [u8; 16] = start.try_into().map_err(|_| Unread::NoKey)?;
            for block in sealed.chunks_mut(16) {
                let own: [u8; 16] = (&*block).try_into().map_err(|_| Unread::NoKey)?;
                let mut open = aes::Block::from(own);
                aes.decrypt_block(&mut open);
                for (byte, (open, before)) in block.iter_mut().zip(open.iter().zip(before)) {
                    *byte = open ^ before;
                }
                before = own;
            }
        }
        _ => return Err(Unread::OldForm),
    }
    Ok(())
}

/// One value of DER: its sort, and what is in it.
fn value<'a>(from: &mut &'a [u8]) -> Option<(u8, &'a [u8])> {
    let (&[sort, length], rest) = from.split_first_chunk::<2>()?;
    let (length, rest) = match length {
        0..=0x7f => (usize::from(length), rest),
        0x81..=0x83 => {
            let (bytes, rest) = rest.split_at_checked(usize::from(length & 0x7f))?;
            let length = bytes
                .iter()
                .fold(0, |all, byte| all << 8 | usize::from(*byte));
            (length, rest)
        }
        _ => return None,
    };
    let (inside, rest) = rest.split_at_checked(length)?;
    *from = rest;
    Some((sort, inside))
}

/// The next value, which has to be of this sort.
fn of_sort<'a>(from: &mut &'a [u8], sort: u8) -> Option<&'a [u8]> {
    value(from)
        .filter(|(own, _)| *own == sort)
        .map(|(_, inside)| inside)
}

const NUMBER: u8 = 0x02;
const BITS: u8 = 0x03;
const TEXT: u8 = 0x04;
const NAME: u8 = 0x06;
const LIST: u8 = 0x30;

fn pkcs8(bytes: &[u8]) -> Option<Whole> {
    // Not `of_sort` for the whole: 1Password's length can be wrong as well, and only the beginning counts.
    let mut inside = of_sort(&mut &*bytes, LIST)?;
    of_sort(&mut inside, NUMBER)?;
    let mut algorithm = of_sort(&mut inside, LIST)?;
    let name = of_sort(&mut algorithm, NAME)?;
    let private = of_sort(&mut inside, TEXT)?;
    match name {
        [0x2b, 0x65, 0x70] => {
            let seed: &[u8; 32] = of_sort(&mut &*private, TEXT)?.try_into().ok()?;
            Some(ed25519(seed))
        }
        [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01] => rsa(private),
        [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01] => ecdsa(private, of_sort(&mut algorithm, NAME)),
        _ => None,
    }
}

fn ed25519(seed: &[u8; 32]) -> Whole {
    let public = SigningKey::from_bytes(seed).verifying_key();
    let mut both = Zeroizing::new([0; 64]);
    both[..32].copy_from_slice(seed);
    both[32..].copy_from_slice(public.as_bytes());
    let mut fields = Bytes::with_room(100);
    fields.text(public.as_bytes());
    fields.text(both.as_slice());
    let mut own = Bytes::with_room(100);
    own.text(b"ssh-ed25519");
    own.text(public.as_bytes());
    Whole {
        kind: "ssh-ed25519".into(),
        public: own.0.to_vec(),
        fields: fields.0,
    }
}

fn rsa(bytes: &[u8]) -> Option<Whole> {
    let mut inside = of_sort(&mut &*bytes, LIST)?;
    let mut number = || of_sort(&mut inside, NUMBER);
    number()?;
    let (n, e, d, p, q) = (number()?, number()?, number()?, number()?, number()?);
    let _ = (number()?, number()?);
    let inverse = number()?;
    let mut fields = Bytes::with_room(bytes.len());
    for part in [n, e, d, inverse, p, q] {
        fields.number(part);
    }
    let mut own = Bytes::with_room(n.len());
    own.text(b"ssh-rsa");
    own.number(e);
    own.number(n);
    Some(Whole {
        kind: "ssh-rsa".into(),
        public: own.0.to_vec(),
        fields: fields.0,
    })
}

/// `curve` is the name from around it, as PKCS #8 has it.
fn ecdsa(bytes: &[u8], curve: Option<&[u8]>) -> Option<Whole> {
    let mut inside = of_sort(&mut &*bytes, LIST)?;
    of_sort(&mut inside, NUMBER)?;
    let secret = of_sort(&mut inside, TEXT)?;
    let (mut named, mut point) = (curve, None);
    while let Some((sort, mut inside)) = value(&mut inside) {
        match sort {
            0xa0 => named = of_sort(&mut inside, NAME).or(named),
            // The first byte says how many bits at the end don't count.
            0xa1 => point = of_sort(&mut inside, BITS)?.strip_prefix(&[0]),
            _ => {}
        }
    }
    let name = match named? {
        [0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07] => "nistp256",
        [0x2b, 0x81, 0x04, 0x00, 0x22] => "nistp384",
        [0x2b, 0x81, 0x04, 0x00, 0x23] => "nistp521",
        _ => return None,
    };
    let point = point.filter(|point| point.first() == Some(&4))?;
    let kind = format!("ecdsa-sha2-{name}");
    let mut fields = Bytes::with_room(bytes.len());
    fields.text(name.as_bytes());
    fields.text(point);
    fields.number(secret);
    let mut own = Bytes::with_room(point.len());
    own.text(kind.as_bytes());
    own.text(name.as_bytes());
    own.text(point);
    Some(Whole {
        kind,
        public: own.0.to_vec(),
        fields: fields.0,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn in_lines(label: &str, bytes: &[u8]) -> String {
        let base = BASE64_STANDARD.encode(bytes);
        let lines = base.as_bytes().chunks(64);
        let lines: Vec<&str> = lines
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        format!(
            "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
            lines.join("\n")
        )
    }

    /// An Ed25519 key as 1Password writes it: `a1 23 03 21 00` before the public half, where RFC 8410 wants `81 21 00`.
    pub(crate) fn of_1password(seed: &[u8; 32]) -> String {
        let public = SigningKey::from_bytes(seed).verifying_key();
        let mut der = vec![0x30, 0x53, 0x02, 0x01, 0x01, 0x30, 0x05, 0x06, 0x03, 0x2b];
        der.extend([0x65, 0x70, 0x04, 0x22, 0x04, 0x20]);
        der.extend(seed);
        der.extend([0xa1, 0x23, 0x03, 0x21, 0x00]);
        der.extend(public.as_bytes());
        in_lines("PRIVATE KEY", &der)
    }

    fn keygen(words: &[&str], file: &Path) -> String {
        let done = Command::new("ssh-keygen")
            .args(words)
            .arg("-f")
            .arg(file)
            .output()
            .unwrap();
        assert!(done.status.success(), "{words:?}: {done:?}");
        String::from_utf8(done.stdout).unwrap()
    }

    /// What `ssh-keygen` makes out of the private half, which has to be what we say.
    fn public_by_openssh(folder: &Path, key: &SshKey) -> String {
        use std::os::unix::fs::PermissionsExt;
        let file = folder.join("again");
        std::fs::write(&file, key.file.reveal()).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let line = keygen(&["-y", "-P", ""], &file);
        line.split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn every_kind_and_every_form_becomes_a_file_of_openssh() {
        let folder = tempfile::tempdir().unwrap();
        let wrong = Secret::new("wrong");
        for (kind, bits) in [
            ("ed25519", ""),
            ("rsa", "2048"),
            ("ecdsa", "256"),
            ("ecdsa", "384"),
            ("ecdsa", "521"),
        ] {
            for (passphrase, form) in [
                ("", "openssh"),
                ("secret words", "openssh"),
                ("secret words", "cbc"),
                ("", "PEM"),
                ("", "PKCS8"),
                ("secret words", "PEM"),
                ("secret words", "PKCS8"),
            ] {
                if kind == "ed25519" && !matches!(form, "openssh" | "cbc") {
                    continue;
                }
                let path = folder
                    .path()
                    .join(format!("{kind}{bits}{form}{}", passphrase.len()));
                let mut words = vec!["-q", "-t", kind, "-N", passphrase, "-C", "sam@pc"];
                if !bits.is_empty() {
                    words.extend(["-b", bits]);
                }
                match form {
                    "openssh" => {}
                    "cbc" => words.extend(["-Z", "aes256-cbc"]),
                    form => words.extend(["-m", form]),
                }
                keygen(&words, &path);
                let text = std::fs::read_to_string(&path).unwrap();
                assert!(is_ssh_key(&text));
                if !passphrase.is_empty() {
                    let is_new = matches!(form, "openssh" | "cbc");
                    let (without, with_wrong) = match is_new {
                        true => (Unread::Locked, Unread::WrongPassphrase),
                        false => (Unread::OldForm, Unread::OldForm),
                    };
                    assert_eq!(ssh_key(&text, None), Err(without), "{kind} {form}");
                    assert_eq!(ssh_key(&text, Some(&wrong)), Err(with_wrong));
                    if !is_new {
                        continue;
                    }
                }
                let key = ssh_key(&text, Some(&Secret::new(passphrase))).unwrap();
                let public = std::fs::read_to_string(path.with_extension("pub")).unwrap();
                assert_eq!(
                    Some(key.public.as_str()),
                    public.trim().strip_suffix(" sam@pc")
                );
                assert_eq!(public_by_openssh(folder.path(), &key), key.public);
                assert!(!key.file.reveal().contains("ENCRYPTED"));
                if matches!(form, "openssh" | "cbc") {
                    assert_eq!(key.comment, "sam@pc");
                }
                let shown = keygen(&["-l"], &path);
                assert!(shown.contains(&key.fingerprint()), "{shown}");
            }
        }
    }

    #[test]
    fn a_key_of_1password() {
        let folder = tempfile::tempdir().unwrap();
        let key = ssh_key(&of_1password(&[7; 32]), None).unwrap();
        assert_eq!(key.kind, "ssh-ed25519");
        assert_eq!(public_by_openssh(folder.path(), &key), key.public);
    }

    #[test]
    fn nonsense_is_no_key() {
        for text in [
            "",
            "ssh-ed25519 AAAA",
            "-----BEGIN PRIVATE KEY-----",
            "-----BEGIN PRIVATE KEY-----\nMAA=\n-----END PRIVATE KEY-----",
            "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----",
            "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----",
        ] {
            assert_eq!(ssh_key(text, None), Err(Unread::NoKey), "{text}");
        }
        assert_eq!(
            ssh_key(
                "-----BEGIN DSA PRIVATE KEY-----\nMAA=\n-----END DSA PRIVATE KEY-----",
                None
            ),
            Err(Unread::TooOld)
        );
    }

    /// Each byte of a key cut off or changed: it says no, and never ends the program.
    #[test]
    fn a_damaged_key_is_refused() {
        let whole = ssh_key(&of_1password(&[9; 32]), None).unwrap();
        let text = whole.file.reveal();
        for end in 0..text.len() {
            assert!(ssh_key(&text[..end], None).is_err() || end >= text.len() - 1);
        }
        let (_, body) = parts(text).unwrap();
        let body: String = body.split_whitespace().collect();
        let bytes = BASE64_STANDARD.decode(body).unwrap();
        for at in 0..bytes.len() {
            let mut changed = bytes.clone();
            changed[at] ^= 0xff;
            let _ = ssh_key(&in_lines("OPENSSH PRIVATE KEY", &changed), None);
        }
    }
}
