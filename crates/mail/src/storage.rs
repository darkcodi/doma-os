//! Doma Keys keeps credentials, and answers as the desktop's Secret Service. Only
//! the real Mail gets them without a question. The private Mail folder holds
//! inbox headers, unfinished replies and the offline search index.

use crate::{Error, Inbox, Result, message::account};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;
use zeroize::{Zeroize, Zeroizing};

#[derive(Deserialize, Serialize)]
pub(crate) enum Credential {
    Password(String),
    Refresh { client: String, token: String },
}

impl Drop for Credential {
    fn drop(&mut self) {
        match self {
            Self::Password(p) | Self::Refresh { token: p, .. } => p.zeroize(),
        }
    }
}

impl Credential {
    pub(crate) fn password(input: &str) -> Result<Self> {
        // The browser can copy Google's groups with nonbreaking spaces.
        let value = input
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>();
        if value.len() != 16 || !value.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(Error::Password);
        }
        Ok(Self::Password(value))
    }
}

#[derive(Default)]
pub(crate) struct Passwords {
    // The test keyring encrypts a private file. No test can open the
    // desktop's Secret Service, even when a test forgets its bus.
    #[cfg(test)]
    pub(crate) file: Option<(PathBuf, oo7::Secret)>,
}

impl Passwords {
    fn with<T: Send>(
        &self,
        work: impl AsyncFnOnce(&oo7::Keyring) -> Result<T> + Send,
    ) -> Result<T> {
        let run = move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|_| Error::Keyring)?;
            rt.block_on(async {
                // Doma Keys lets everybody wait for 20 seconds while
                // somebody signs in, and then says that it is locked.
                tokio::time::timeout(Duration::from_secs(25), async {
                    #[cfg(test)]
                    let ring = {
                        let (path, key) = self.file.as_ref().ok_or(Error::Keyring)?;
                        oo7::Keyring::sandboxed_with_path(path, key.clone()).await
                    };
                    #[cfg(not(test))]
                    let ring = oo7::Keyring::host().await;
                    let ring = ring.map_err(|_| Error::Keyring)?;
                    if ring.is_locked().await.map_err(|_| Error::Keyring)? {
                        return Err(Error::Keyring);
                    }
                    work(&ring).await
                })
                .await
                .map_err(|_| Error::Keyring)?
            })
        };
        if tokio::runtime::Handle::try_current().is_ok() {
            std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .spawn_scoped(scope, run)
                    .map_err(|_| Error::Keyring)?
                    .join()
                    .map_err(|_| Error::Keyring)?
            })
        } else {
            run()
        }
    }

    fn attributes(address: &str) -> [(&str, &str); 2] {
        [("application", "doma-mail"), ("account", address)]
    }

    pub(crate) fn load(&self, address: &str) -> Result<Credential> {
        self.with(async |ring| {
            let items = ring
                .search_items(&Self::attributes(address))
                .await
                .map_err(|_| Error::Keyring)?;
            let saved = items
                .first()
                .ok_or(Error::SignIn)?
                .secret()
                .await
                .map_err(|_| Error::Keyring)?;
            serde_json::from_slice(saved.as_bytes()).map_err(|_| Error::SignIn)
        })
    }

    pub(crate) fn save(&self, address: &str, credential: &Credential) -> Result<()> {
        self.with(async |ring| {
            let bytes = Zeroizing::new(serde_json::to_vec(credential).map_err(|_| Error::Keyring)?);
            ring.create_item(
                &format!("Mail for {address}"),
                &Self::attributes(address),
                bytes,
                true,
            )
            .await
            .map_err(|_| Error::Keyring)
        })
    }

    pub(crate) fn forget(&self, address: &str) -> Result<()> {
        self.with(async |ring| {
            ring.delete(&Self::attributes(address))
                .await
                .map_err(|_| Error::Keyring)
        })
    }
}

pub(crate) fn home() -> Result<PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".local/state"))
        })
        .map(|dir| dir.join("doma/mail"))
        .ok_or(Error::Storage)
}

pub(crate) struct Storage(pub(crate) PathBuf);

/// Shares the lifetime of the local inbox. A late download must never
/// recreate an account folder after Remove account has erased it.
pub fn logo_folder(address: &str) -> Result<PathBuf> {
    if account(address)? != address {
        return Err(Error::Address);
    }
    Ok(Storage(home()?).folder(address).join("logos"))
}

impl Storage {
    #[cfg(test)]
    pub(crate) fn accounts(&self) -> Result<Vec<String>> {
        let addresses: Vec<String> = read(&self.0.join("accounts.json"))?.unwrap_or_default();
        if addresses.iter().any(|s| account(s).as_ref() != Ok(s)) {
            return Err(Error::Storage);
        }
        Ok(addresses)
    }

    #[cfg(test)]
    pub(crate) fn save_accounts(&self, addresses: &[String]) -> Result<()> {
        write(&self.0.join("accounts.json"), addresses)
    }

    pub(crate) fn folder(&self, address: &str) -> PathBuf {
        self.0.join(hex::encode(Sha256::digest(address)))
    }

    pub(crate) fn inbox(&self, address: &str) -> Result<Inbox> {
        let inbox: Inbox = read(&self.folder(address).join("inbox.json"))?.unwrap_or_default();
        if inbox
            .messages
            .iter()
            .any(|m| m.id.account != address || m.id.all_mail)
        {
            return Err(Error::Storage);
        }
        Ok(inbox)
    }

    pub(crate) fn save_inbox(&self, address: &str, inbox: &Inbox) -> Result<()> {
        write(&self.folder(address).join("inbox.json"), inbox)
    }

    pub(crate) fn erase(&self, address: &str) -> Result<()> {
        ignore_missing(fs::remove_dir_all(self.folder(address)))
    }
}

pub(crate) fn ignore_missing(result: io::Result<()>) -> Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(Error::Storage),
    }
}

pub(crate) fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(Error::Storage),
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(32 * 1024 * 1024)
                .read_to_end(&mut bytes)
                .map_err(|_| Error::Storage)?;
            serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| Error::Storage)
        }
    }
}

pub(crate) fn write<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    let dir = path.parent().ok_or(Error::Storage)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(dir)
        .map_err(|_| Error::Storage)?;
    if !fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return Err(Error::Storage);
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|_| Error::Storage)?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| Error::Storage)?;
    serde_json::to_writer(file.as_file_mut(), value).map_err(|_| Error::Storage)?;
    file.as_file().sync_all().map_err(|_| Error::Storage)?;
    file.persist(path).map_err(|_| Error::Storage)?;
    File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|_| Error::Storage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Header;

    #[test]
    fn account_files_are_private_and_a_mixed_inbox_cannot_be_shown() {
        let temp = tempfile::tempdir().unwrap();
        let store = Storage(temp.path().join("mail"));
        let first = "a@gmail.com";
        let second = "b@gmail.com";
        store.save_accounts(&[first.into(), second.into()]).unwrap();
        assert_eq!(store.accounts().unwrap(), [first, second]);
        assert_eq!(
            fs::metadata(&store.0).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(store.0.join("accounts.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let mut mail = Header::default();
        mail.id.account = first.into();
        let inbox = Inbox {
            messages: vec![mail],
            total: 1,
        };
        store.save_inbox(first, &inbox).unwrap();
        assert_eq!(store.inbox(first).unwrap(), inbox);
        assert_eq!(store.inbox(second).unwrap(), Inbox::default());
        store.save_inbox(second, &inbox).unwrap();
        assert_eq!(store.inbox(second), Err(Error::Storage));
        store.erase(second).unwrap();
        assert_eq!(store.inbox(first).unwrap(), inbox);
    }

    #[test]
    fn pasted_app_passwords_ignore_the_spacing_between_groups() {
        let password = Credential::password("abcd\u{a0}efgh ijkl\u{202f}mnop\n").unwrap();
        assert!(matches!(&password, Credential::Password(value) if value == "abcdefghijklmnop"));
        assert!(matches!(
            Credential::password("abcd efgh ijkl mno!"),
            Err(Error::Password)
        ));
    }

    #[test]
    fn the_keyring_replaces_a_revoked_password_and_forgets_only_one_account() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.keyring");
        let keys = Passwords {
            file: Some((path.clone(), oo7::Secret::random().unwrap())),
        };
        let a = "a@gmail.com";
        let b = "b@gmail.com";
        let first = Credential::password("abcd efgh abcd efgh").unwrap();
        let second = Credential::Refresh {
            token: "refresh-auth".into(),
            client: "abc".into(),
        };
        assert!(Credential::password("Google login").is_err());
        keys.save(a, &first).unwrap();
        keys.save(b, &first).unwrap();
        keys.save(a, &second).unwrap();
        assert!(
            matches!(&keys.load(a).unwrap(), Credential::Refresh { token, .. } if token == "refresh-auth")
        );
        assert!(
            matches!(&keys.load(b).unwrap(), Credential::Password(v) if v == "abcdefghabcdefgh")
        );
        let contents = fs::read(path).unwrap();
        assert!(!contents.windows(12).any(|v| v == b"refresh-auth"));
        keys.forget(a).unwrap();
        assert!(matches!(keys.load(a), Err(Error::SignIn)));
        assert!(keys.load(b).is_ok());
    }
}
