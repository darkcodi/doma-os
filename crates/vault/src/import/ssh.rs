//! SSH keys: files of OpenSSH, and the ones that 1Password writes.
//!
//! 1Password writes Ed25519 keys as PKCS #8 with a wrong mark before the public half, which strict programs refuse. So
//! this doesn't go by the structure, but looks for the 32 bytes of the key and works out the public half itself.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use ed25519_dalek::SigningKey;
use zeroize::Zeroizing;

/// What a file with a private key says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshKey {
    /// `ssh-ed25519`, `ssh-rsa` and so on. Empty if only the key itself could tell.
    pub kind: String,
    /// The line for a server, without a comment.
    pub public: Option<String>,
    /// It has a passphrase. The owner has to type it once, and `ssh-keygen` can take it away.
    pub locked: bool,
    /// The 32 bytes, for an Ed25519 key without a passphrase.
    pub(crate) seed: Option<Zeroizing<[u8; 32]>>,
}

/// Reads the text of a private key. `None` if it is none.
pub fn ssh_key(text: &str) -> Option<SshKey> {
    let start = text.find("-----BEGIN ")?;
    let (label, rest) = text[start + 11..].split_once("-----")?;
    let body = rest.split("-----END ").next()?;
    // Old files have lines such as `Proc-Type: 4,ENCRYPTED` in front.
    let locked = body.contains("ENCRYPTED") || label.contains("ENCRYPTED");
    let base: Zeroizing<String> = Zeroizing::new(
        body.lines()
            .filter(|line| !line.contains(':'))
            .flat_map(|line| line.chars().filter(|c| !c.is_whitespace()))
            .collect(),
    );
    let bytes = Zeroizing::new(BASE64_STANDARD.decode(base.as_bytes()).ok()?);
    match label {
        "OPENSSH PRIVATE KEY" => openssh(&bytes),
        "PRIVATE KEY" => pkcs8(&bytes),
        "RSA PRIVATE KEY" | "EC PRIVATE KEY" | "ENCRYPTED PRIVATE KEY" => Some(SshKey {
            kind: match label {
                "RSA PRIVATE KEY" => "ssh-rsa".into(),
                _ => String::new(),
            },
            public: None,
            locked,
            seed: None,
        }),
        _ => None,
    }
}

/// Takes one text with its length from the front.
fn take<'a>(from: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (length, rest) = from.split_first_chunk::<4>()?;
    let (text, rest) = rest.split_at_checked(u32::from_be_bytes(*length) as usize)?;
    *from = rest;
    Some(text)
}

fn openssh(bytes: &[u8]) -> Option<SshKey> {
    let mut rest = bytes.strip_prefix(b"openssh-key-v1\0")?;
    let cipher = take(&mut rest)?;
    take(&mut rest)?;
    take(&mut rest)?;
    let (_, more) = rest.split_first_chunk::<4>()?;
    rest = more;
    let public = take(&mut rest)?;
    let kind = String::from_utf8(take(&mut &*public)?.to_vec()).ok()?;
    let locked = cipher != b"none";
    let private = take(&mut rest)?;
    let seed = (!locked && kind == "ssh-ed25519")
        .then(|| {
            let mut private = private.get(8..)?;
            take(&mut private)?;
            take(&mut private)?;
            seed(take(&mut private)?.get(..32)?)
        })
        .flatten();
    Some(SshKey {
        public: Some(format!("{kind} {}", BASE64_STANDARD.encode(public))),
        kind,
        locked,
        seed,
    })
}

fn seed(bytes: &[u8]) -> Option<Zeroizing<[u8; 32]>> {
    let mut seed = Zeroizing::new([0; 32]);
    (bytes.len() == 32).then(|| seed.copy_from_slice(bytes))?;
    Some(seed)
}

fn pkcs8(bytes: &[u8]) -> Option<SshKey> {
    // The number of Ed25519, and then the key as a text in a text.
    const ED25519: &[u8] = &[0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20];
    const RSA: &[u8] = &[
        0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01,
    ];
    let find = |what: &[u8]| bytes.windows(what.len()).position(|w| w == what);
    let seed = find(ED25519)
        .and_then(|at| bytes.get(at + ED25519.len()..at + ED25519.len() + 32))
        .and_then(seed);
    let kind = match (&seed, find(RSA)) {
        (Some(_), _) => "ssh-ed25519",
        (None, Some(_)) => "ssh-rsa",
        // Another kind, such as ECDSA. The agent has to say whether it can use it.
        _ if bytes.len() > 30 => "",
        _ => return None,
    };
    Some(SshKey {
        kind: kind.into(),
        public: seed.as_ref().map(|seed| public_of(seed)),
        locked: false,
        seed,
    })
}

fn public_of(seed: &[u8; 32]) -> String {
    let public = SigningKey::from_bytes(seed).verifying_key();
    let mut bytes = vec![0, 0, 0, 11];
    bytes.extend_from_slice(b"ssh-ed25519");
    bytes.extend_from_slice(&[0, 0, 0, 32]);
    bytes.extend_from_slice(public.as_bytes());
    format!("ssh-ed25519 {}", BASE64_STANDARD.encode(bytes))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::process::Command;

    /// An Ed25519 key as 1Password writes it: `a1 23 03 21 00` before the public half, where RFC 8410 wants `81 21 00`.
    pub(crate) fn of_1password(seed: &[u8; 32]) -> String {
        let public = SigningKey::from_bytes(seed).verifying_key();
        let mut der = vec![0x30, 0x53, 0x02, 0x01, 0x01, 0x30, 0x05, 0x06, 0x03, 0x2b];
        der.extend([0x65, 0x70, 0x04, 0x22, 0x04, 0x20]);
        der.extend(seed);
        der.extend([0xa1, 0x23, 0x03, 0x21, 0x00]);
        der.extend(public.as_bytes());
        let base = BASE64_STANDARD.encode(der);
        let lines: Vec<&str> = base
            .as_bytes()
            .chunks(64)
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            lines.join("\n")
        )
    }

    #[test]
    fn keys_of_openssh() {
        let dir = tempfile::tempdir().unwrap();
        for (kind, passphrase, shown) in [
            ("ed25519", "", "ssh-ed25519"),
            ("ed25519", "secret words", "ssh-ed25519"),
            ("rsa", "", "ssh-rsa"),
            ("ecdsa", "", "ecdsa-sha2-nistp256"),
        ] {
            let path = dir.path().join(format!("{kind}{}", passphrase.len()));
            let made = Command::new("ssh-keygen")
                .args(["-q", "-t", kind, "-N", passphrase, "-C", "x", "-f"])
                .arg(&path)
                .status()
                .unwrap();
            assert!(made.success());
            let key = ssh_key(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let public = std::fs::read_to_string(path.with_extension("pub")).unwrap();
            let public = public.trim().strip_suffix(" x").unwrap();
            assert_eq!(key.kind, shown);
            assert_eq!(key.public.as_deref(), Some(public));
            assert_eq!(key.locked, !passphrase.is_empty());
            if let Some(seed) = &key.seed {
                assert_eq!(public_of(seed), public);
            }
            assert_eq!(key.seed.is_some(), kind == "ed25519" && !key.locked);
        }
    }

    #[test]
    fn a_key_of_1password() {
        let text = of_1password(&[7; 32]);
        let key = ssh_key(&text).unwrap();
        assert_eq!(key.kind, "ssh-ed25519");
        assert_eq!(**key.seed.as_ref().unwrap(), [7; 32]);
        assert_eq!(key.public, Some(public_of(&[7; 32])));
    }

    #[test]
    fn nonsense_is_no_key() {
        for text in [
            "",
            "ssh-ed25519 AAAA",
            "-----BEGIN PRIVATE KEY-----",
            "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----",
            "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----",
        ] {
            assert_eq!(ssh_key(text), None, "{text}");
        }
    }
}
