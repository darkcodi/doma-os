//! Takes over what apps have saved in oo7, at the first sign-in with Doma Keys. The files are encrypted with the password of the
//! sign-in, and oo7's own library reads them.
//!
//! The files stay where they are, because an older version of Doma still wants them. If one of them has changed since, somebody
//! has gone back to such a version for a while, and then it is taken over once more: of two entries for the same thing, the
//! newer one counts.

use crate::vault::{Saved, Vault};
use oo7::file::UnlockedKeyring;
use std::collections::BTreeMap;
use zeroize::Zeroizing;

/// Larger than any that somebody has.
pub const MOST: u64 = 64 << 20;

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// So many entries are new or newer here.
    Taken(usize),
    /// Nothing has changed since the last time.
    Known,
    /// It opens with another password.
    OtherPassword,
}

/// `file`: what is in one of the files.
pub async fn take(vault: &Vault, file: &[u8], password: &[u8]) -> Result<Outcome, String> {
    let checksum = checksum(file);
    if vault.has_taken(&checksum) {
        return Ok(Outcome::Known);
    }
    let text = |e: &dyn std::fmt::Display| e.to_string();
    // The library only reads files. This one is gone at the end, and no other user can look into it.
    let folder = Scratch::new().map_err(|e| text(&e))?;
    let copy = folder.0.join("old.keyring");
    std::fs::write(&copy, file).map_err(|e| text(&e))?;
    let password = oo7::Secret::blob(password);
    let ring = match UnlockedKeyring::load(&copy, Some(password)).await {
        Ok(ring) => ring,
        Err(oo7::file::Error::IncorrectSecret) => return Ok(Outcome::OtherPassword),
        Err(e) => return Err(text(&e)),
    };
    let there = vault.saved();
    let mut taken = 0;
    for item in ring.all_items().await.map_err(|e| text(&e))? {
        let item = match item {
            Ok(item) => item,
            // Nobody could read this one before either.
            Err(e) => {
                tracing::warn!("An entry of oo7 can't be read: {e}");
                continue;
            }
        };
        let attributes: BTreeMap<_, _> = item.attributes().clone().into_iter().collect();
        let kind = attributes.get(oo7::CONTENT_TYPE_ATTRIBUTE).cloned();
        let old = Saved {
            label: item.label().into(),
            secret: Zeroizing::new(item.secret().as_bytes().to_vec()),
            kind: kind.unwrap_or_else(|| "text/plain".into()),
            created: item.created().as_secs(),
            modified: item.modified().as_secs(),
            attributes,
            by: None,
        };
        let same = there
            .iter()
            .find(|(_, one)| one.attributes == old.attributes);
        if same.is_some_and(|(_, one)| one.modified >= old.modified) {
            continue;
        }
        let name = same.map(|(name, _)| name.as_str());
        vault.save(name, old).map_err(|e| text(&e))?;
        taken += 1;
    }
    // Last, so that a power cut before this does all of it again.
    vault.note_taken(checksum).map_err(|e| text(&e))?;
    Ok(Outcome::Taken(taken))
}

/// Not against anybody: it only has to notice a change.
fn checksum(file: &[u8]) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    file.hash(&mut hasher);
    format!("{:016x}-{}", hasher.finish(), file.len())
}

struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> std::io::Result<Scratch> {
        use std::os::unix::fs::DirBuilderExt;
        let name = format!("doma-keys-{}", hex::encode(crate::slots::random::<8>()));
        let path = std::env::temp_dir().join(name);
        std::fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Scratch(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn oo7(folder: &std::path::Path, items: &[(&str, &str)]) -> Vec<u8> {
        let path = folder.join("login.keyring");
        let password = Some(oo7::Secret::text("amber"));
        let ring = UnlockedKeyring::load(&path, password).await.unwrap();
        for (account, secret) in items {
            let secret = oo7::Secret::text(secret);
            ring.create_item("Mail", &[("account", *account)], secret, true)
                .await
                .unwrap();
        }
        ring.write().await.unwrap();
        std::fs::read(path).unwrap()
    }

    #[tokio::test]
    async fn everything_of_oo7_arrives_once_and_what_is_newer_wins() {
        let folder = tempfile::tempdir().unwrap();
        let vault = Vault::at(folder.path().join("vault"), "monday").unwrap();
        vault.signed_in(b"amber").unwrap();
        let file = oo7(folder.path(), &[("mail", "sesame"), ("chat", "open")]).await;
        let other = take(&vault, &file, b"ember").await;
        assert_eq!(other, Ok(Outcome::OtherPassword));
        assert_eq!(take(&vault, &file, b"amber").await, Ok(Outcome::Taken(2)));
        assert_eq!(take(&vault, &file, b"amber").await, Ok(Outcome::Known));
        let find = |account: &str| {
            let mut saved = vault.saved().into_iter();
            saved
                .find(|(_, one)| one.attributes["account"] == account)
                .unwrap()
        };
        let (name, mut mail) = find("mail");
        assert_eq!(**mail.secret, *b"sesame");

        // Here it was changed, in an hour from now. Then the older Doma got another entry.
        mail.secret = Zeroizing::new(b"newer".to_vec());
        mail.modified += 3600;
        vault.save(Some(&name), mail).unwrap();
        let file = oo7(folder.path(), &[("news", "late")]).await;
        assert_eq!(take(&vault, &file, b"amber").await, Ok(Outcome::Taken(1)));
        assert_eq!(**find("mail").1.secret, *b"newer");
        assert_eq!(**find("news").1.secret, *b"late");
        assert_eq!(vault.saved().len(), 3);
        assert!(take(&vault, b"nonsense", b"amber").await.is_err());
    }
}
