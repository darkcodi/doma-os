//! What else the keys of the owner's computers vouch for, such as the key of Doma Keys.
//!
//! Anybody can encrypt something for a public key. So whoever opens a file that matters also has to know that one of the
//! owner's computers has made it.

use crate::cipher::{self, Closed};
use crate::key::Public;
use crate::trust::{self, Belief};
use crate::{Error, RecoveryKey, Result, Secrets};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use ed25519_dalek::SigningKey;
use std::io::Write;
use zeroize::Zeroizing;

/// `for_what` keeps a signature for one purpose from counting for another.
fn statement(for_what: &str, content: &[u8]) -> Vec<u8> {
    let start = format!("os.doma, {}, 1\n", for_what.replace('\n', " "));
    [start.as_bytes(), content].concat()
}

impl Secrets {
    /// This computer vouches for something.
    pub fn sign(&self, for_what: &str, content: &[u8]) -> String {
        self.me.sign_bytes(&statement(for_what, content))
    }

    /// Whether the recovery key or a computer that this one trusts has signed it.
    pub fn is_signed(&self, for_what: &str, content: &[u8], proof: &str) -> Result<bool> {
        let belief = self.book()?.belief;
        let statement = statement(for_what, content);
        let mut trusted = belief.recovery.iter().chain(belief.computers.values());
        Ok(trusted.any(|public| public.has_signed(&statement, proof)))
    }

    /// Which of the computers that this one trusts has signed it. The name is empty for the recovery key.
    pub fn signer(&self, for_what: &str, content: &[u8], proof: &str) -> Result<Option<String>> {
        Ok(signer(&self.book()?.belief, for_what, content, proof))
    }

    /// Whether somebody who knows nothing but the recovery key believes this signature, with this list.
    pub fn follows_from_words(
        &self,
        list: &str,
        for_what: &str,
        content: &[u8],
        proof: &str,
    ) -> Result<bool> {
        let recovery = self.book()?.belief.recovery.ok_or(Error::NotSetUp)?;
        let circle = Circle::of(&crate::keys::Keys::parse(list)?, recovery);
        Ok(circle.signer(for_what, content, proof).is_some())
    }

    /// Whether a list names the recovery key that this computer trusts. Then its computers and this one belong together, although neither
    /// may know the other yet.
    pub fn has_same_words(&self, list: &str) -> bool {
        let theirs = crate::keys::Keys::parse(list).unwrap_or_default().recovery;
        let mine = self.book().ok().and_then(|book| book.belief.recovery);
        matches!((theirs, mine), (Some(theirs), Some(mine)) if theirs.is(&mine))
    }

    /// The mark of the recovery key on its paper and on the screen, such as `7C429B16D830`. It says nothing about the words.
    pub fn recovery_id(&self) -> Result<Option<String>> {
        Ok(self.book()?.belief.recovery.as_ref().map(id))
    }

    /// Whether a list has this computer on it. Says nothing about whether the list is right.
    pub fn is_listed(&self, list: &str) -> bool {
        let keys = crate::keys::Keys::parse(list).unwrap_or_default();
        keys.computers
            .values()
            .any(|entry| entry.is(&self.me.public))
    }

    /// Encrypts something that only the recovery key opens, such as a copy of everything for a USB drive.
    pub fn encrypt_for_recovery(&self, content: &[u8]) -> Result<Vec<u8>> {
        let recovery = self.allowed("your recovery key")?.belief.recovery;
        let recovery: &Public = recovery.as_ref().ok_or(Error::NotSetUp)?;
        let failed = |e: std::io::Error| Error::Other(format!("This can't be encrypted: {e}."));
        let mut file = Vec::new();
        let mut writer = cipher::encrypt(&[recovery], &mut file).map_err(failed)?;
        writer.write_all(content).map_err(failed)?;
        writer.finish().map_err(failed)?;
        Ok(file)
    }
}

fn signer(belief: &Belief, for_what: &str, content: &[u8], proof: &str) -> Option<String> {
    let statement = statement(for_what, content);
    let recovery = belief.recovery.iter().map(|public| ("", public));
    let computers = belief.computers.iter();
    let mut trusted = recovery.chain(computers.map(|(name, public)| (name.as_str(), public)));
    trusted
        .find(|(_, public)| public.has_signed(&statement, proof))
        .map(|(name, _)| name.to_owned())
}

fn id(public: &Public) -> String {
    public.fingerprint()[..12].to_ascii_uppercase()
}

/// What the recovery key alone says about a list of computers, without a computer that knows any of them. For looking at a set before
/// anybody believes it.
pub struct Circle(Belief);

impl std::fmt::Debug for Circle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Circle").field(&self.computers()).finish()
    }
}

impl Circle {
    fn of(keys: &crate::keys::Keys, recovery: Public) -> Circle {
        Circle(Belief {
            computers: trust::follow(keys, &recovery, &keys.removed),
            recovery: Some(recovery),
            ..Belief::default()
        })
    }

    /// The computers that the recovery key has let in, or one that it let in.
    pub fn computers(&self) -> Vec<String> {
        self.0.computers.keys().cloned().collect()
    }

    /// See [`Secrets::signer`].
    pub fn signer(&self, for_what: &str, content: &[u8], proof: &str) -> Option<String> {
        signer(&self.0, for_what, content, proof)
    }
}

/// The names on a list. **Nobody has checked any of them.**
pub fn names_on(list: &str) -> Vec<String> {
    let keys = crate::keys::Keys::parse(list).unwrap_or_default();
    let names = keys.computers.into_keys();
    names
        .filter(|name| crate::keys::check_computer(name).is_ok())
        .collect()
}

impl RecoveryKey {
    /// [`Error::WrongRecoveryKey`] if the list belongs to another one.
    pub fn circle(&self, list: &str) -> Result<Circle> {
        let keys = crate::keys::Keys::parse_from_others(list)?;
        if !keys
            .recovery
            .as_ref()
            .is_some_and(|key| key.is(&self.0.public))
        {
            return Err(Error::WrongRecoveryKey);
        }
        Ok(Circle::of(&keys, self.0.public.clone()))
    }

    /// See [`Secrets::recovery_id`].
    pub fn id(&self) -> String {
        id(&self.0.public)
    }

    pub fn sign(&self, for_what: &str, content: &[u8]) -> String {
        self.0.sign_bytes(&statement(for_what, content))
    }

    /// Opens what [`Secrets::encrypt_for_recovery`] made.
    pub fn open(&self, file: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        cipher::open_all(&[&self.0], file).map_err(|why| match why {
            Closed::ForOthers => Error::WrongRecoveryKey,
            Closed::Damaged => Error::Damaged("This file".into()),
        })
    }

    /// An SSH key that follows from the words. The Git host may let it read the owner's repository. Then the paper with
    /// the words is enough to get everything back, also if every computer is lost and the password of the Git host is
    /// among what has to come back.
    ///
    /// Nobody can work out the words from it.
    pub fn git_key(&self) -> GitKey {
        GitKey(SigningKey::from_bytes(&Zeroizing::new(
            age_core::primitives::hkdf(
                &[],
                b"os.doma recovery, SSH key for the Git host, 1",
                self.0.seed(),
            ),
        )))
    }
}

/// An SSH key as OpenSSH knows them.
pub struct GitKey(SigningKey);

impl std::fmt::Debug for GitKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GitKey({})", self.public())
    }
}

const COMMENT: &str = "doma-recovery";

impl GitKey {
    fn public_part(&self) -> Vec<u8> {
        let verifier = self.0.verifying_key();
        [text(b"ssh-ed25519"), text(verifier.as_bytes())].concat()
    }

    /// The line for the Git host.
    pub fn public(&self) -> String {
        let part = BASE64_STANDARD.encode(self.public_part());
        format!("ssh-ed25519 {part} {COMMENT}")
    }

    /// The file that `ssh -i` takes. Only for the moment in which everything comes back.
    pub fn file(&self) -> Zeroizing<String> {
        let public = self.public_part();
        let pair = Zeroizing::new(self.0.to_keypair_bytes());
        // Two equal numbers, which show ssh that it has read the key right. It isn't encrypted, so any will do.
        let mut private = Zeroizing::new(vec![0; 8]);
        private.extend_from_slice(&public);
        private.extend_from_slice(&Zeroizing::new(text(pair.as_slice())));
        private.extend_from_slice(&text(COMMENT.as_bytes()));
        for i in 1.. {
            if private.len().is_multiple_of(8) {
                break;
            }
            private.push(i);
        }
        let whole = Zeroizing::new(
            [
                &b"openssh-key-v1\0"[..],
                &text(b"none"),
                &text(b"none"),
                &text(b""),
                &1u32.to_be_bytes(),
                &text(&public),
                &Zeroizing::new(text(&private)),
            ]
            .concat(),
        );
        let base = Zeroizing::new(BASE64_STANDARD.encode(whole.as_slice()));
        let mut file = Zeroizing::new(String::with_capacity(base.len() * 2));
        file.push_str("-----BEGIN OPENSSH PRIVATE KEY-----\n");
        for line in base.as_bytes().chunks(70) {
            file.push_str(std::str::from_utf8(line).unwrap_or_default());
            file.push('\n');
        }
        file.push_str("-----END OPENSSH PRIVATE KEY-----\n");
        file
    }
}

/// SSH puts the length before each text.
fn text(bytes: &[u8]) -> Vec<u8> {
    let length = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    [&length.to_be_bytes(), bytes].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::For;

    #[test]
    fn a_signature_counts_for_one_purpose_and_from_the_owners_computers_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let recovery = RecoveryKey::generate();
        let pc = Secrets::open(&root, &dir.path().join("pc/key")).unwrap();
        pc.set_up("pc", &recovery).unwrap();
        pc.encrypt_password("x", b"y", &For::All).unwrap();
        for proof in [pc.sign("a", b"one"), recovery.sign("a", b"one")] {
            assert!(pc.is_signed("a", b"one", &proof).unwrap());
            assert!(!pc.is_signed("b", b"one", &proof).unwrap());
            assert!(!pc.is_signed("a", b"two", &proof).unwrap());
        }
        let stranger = RecoveryKey::generate().sign("a", b"one");
        assert!(!pc.is_signed("a", b"one", &stranger).unwrap());
        assert!(!pc.is_signed("a", b"one", "nonsense").unwrap());

        let file = pc.encrypt_for_recovery(b"everything").unwrap();
        assert_eq!(*recovery.open(&file).unwrap(), b"everything");
        assert!(RecoveryKey::generate().open(&file).is_err());
    }

    #[test]
    fn ssh_reads_the_key_of_the_paper() {
        let words = "abandon ".repeat(23) + "art";
        let key = RecoveryKey::parse(&words).unwrap().git_key();
        // Fixed on purpose. If this changes, the key that the Git host knows is worth nothing any more.
        assert_eq!(
            key.public(),
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKzrStsN5wH/mR3/j/Xe7iAVkYehy8DoFRG78dwV5I7Y doma-recovery"
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        std::fs::write(&path, key.file().as_bytes()).unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .unwrap();
        let said = std::process::Command::new("ssh-keygen")
            .args(["-y", "-P", "", "-f"])
            .arg(&path)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&said.stdout).trim(),
            key.public(),
            "{}",
            String::from_utf8_lossy(&said.stderr)
        );
    }
}
