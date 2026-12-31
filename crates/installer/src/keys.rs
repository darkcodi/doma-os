//! The entries of Doma Keys (docs/DOMA_KEYS.md) on their way to the new computer.
//!
//! The owner types the 24 words once, in this setup. They also make the SSH key with which this computer can read the repository although
//! nobody there knows it yet, if the owner has told the Git host about that key. So the paper alone is enough after everything was lost.
//!
//! What this leaves on the new disk is one file, sealed with the password of the account, for the first sign-in. **The words are in none of
//! it,** and this program forgets them.

use crate::desktop;
use crate::error::{Error, Kind, Result, at};
use crate::home::root_file;
use crate::job::Job;
use crate::places::Places;
use crate::secret::Secret;
use doma_history::{Options, Repository};
use doma_secrets::RecoveryKey;
use doma_vault::{Files, InMemory, Set, Vault};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;

/// What the repository has of Doma Keys, as the words show it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeysThere {
    pub entries: usize,
    /// Who has written it last. Empty if nobody knows.
    pub by: String,
    /// When, in the form of RFC 3339.
    pub at: Option<String>,
    pub computers: Vec<String>,
    /// The words or one of these computers have made it. Otherwise a stranger could have.
    pub is_vouched: bool,
}

const PAPER_KEY: &str = "paper-key";

/// For the end of the setup.
pub(crate) const NOTE: &str = "Doma Keys has your entries after the first sign-in. Passwords that apps have saved aren't among them, so Mail \
    and others ask you to sign in once more.";

fn wrong(error: doma_vault::Error) -> Error {
    match error {
        doma_vault::Error::Secrets(error) => error.into(),
        error => Error::other(error.to_string()),
    }
}

/// Runs something with the key that follows from the words. The file is gone afterwards, whatever comes of it.
pub(crate) fn with_paper<T>(
    places: &Places,
    words: &RecoveryKey,
    work: impl FnOnce(Options) -> T,
) -> Result<T> {
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let path = places.work.join(PAPER_KEY);
    let file = Gone(path.clone());
    root_file(&path, words.git_key().file().as_bytes(), 0o600)?;
    let options = Options {
        key: Some(path),
        ..desktop::options(places, None, "Doma")
    };
    let done = work(options);
    drop(file);
    Ok(done)
}

/// The set of Doma Keys in this repository. A repository without one, or one that says nothing about it, is no reason to stop.
pub(crate) fn get(repository: &Repository, address: &str, job: &Job) -> Option<Files> {
    match repository.get_sealed(address, &job.git) {
        Ok(there) => Some(there.files).filter(|files| !files.is_empty()),
        Err(error) => {
            tracing::warn!("Nobody knows whether the repository has entries of Doma Keys: {error}");
            None
        }
    }
}

pub(crate) fn look(files: &Files, words: &Secret) -> Result<KeysThere> {
    let set = Set::open(files, &RecoveryKey::parse(words.expose())?).map_err(wrong)?;
    let entries = set.count();
    let written = set.written;
    let time = |at: &doma_vault::Stamp| {
        let time = jiff::Timestamp::from_millisecond(i64::try_from(at.time).ok()?).ok()?;
        Some(time.to_string())
    };
    Ok(KeysThere {
        entries,
        at: written.as_ref().and_then(time),
        by: written.map(|at| at.by).unwrap_or_default(),
        computers: set.computers,
        is_vouched: set.is_vouched,
    })
}

/// Comes in with the words, still in memory, so that nothing is wrong with them once the disk changes. Returns the file for the first
/// sign-in.
pub(crate) fn pack(
    places: &Places,
    files: &Files,
    computer: &str,
    words: &Secret,
    password: &Secret,
) -> Result<Vec<u8>> {
    let folder = places.work.join("keys");
    let _ = std::fs::remove_dir_all(&folder);
    let own = Arc::<InMemory>::default();
    let now = jiff::Timestamp::now().as_millisecond();
    let now = u64::try_from(now).unwrap_or(1);
    let packed = Vault::begin(&folder, own.clone(), computer).and_then(|mut vault| {
        let words = RecoveryKey::parse(words.expose())?;
        vault.enter(Some(&words), files, now)?;
        vault.pack(&*own, password.expose().as_bytes(), now)
    });
    let _ = std::fs::remove_dir_all(&folder);
    packed.map_err(wrong)
}

/// Puts that file where `doma-keys-service` looks at the first sign-in. The service gets the folder when it starts.
pub(crate) fn leave(places: &Places, arrival: &[u8]) -> Result<()> {
    let folder = places.persistent().join("system/var/lib/doma-keys");
    std::fs::create_dir_all(&folder).map_err(at(&folder))?;
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))
        .map_err(at(&folder))?;
    root_file(&folder.join("arrive"), arrival, 0o600)
}

/// Whether another key could still open the repository.
pub(crate) fn is_about_the_key(error: &doma_history::Error) -> bool {
    matches!(
        error,
        doma_history::Error::NotLetIn { .. }
            | doma_history::Error::NoRepository(_)
            | doma_history::Error::NoKey(_)
    )
}

pub(crate) fn not_there() -> Error {
    Error::new(
        Kind::Gone,
        "There are no entries of Doma Keys in this repository.",
        "",
    )
}
