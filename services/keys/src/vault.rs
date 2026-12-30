//! Open or closed, and the entries on the disk: one file for each, with a random name, sealed with the key of the vault.

use crate::slots::{Key, Slots, random, seal, unseal};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;
use tokio::sync::watch;
use zeroize::{Zeroize, Zeroizing};

/// A password that an app has saved.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub label: String,
    pub attributes: BTreeMap<String, String>,
    pub secret: Zeroizing<Vec<u8>>,
    /// What the app says that it is.
    pub kind: String,
    pub created: u64,
    pub modified: u64,
    /// The program that has made it. Nobody knows that of what came from oo7.
    pub by: Option<String>,
}

/// Which files of oo7 are in here already, by a checksum of what was in them.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Taken(Vec<String>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// There is none yet.
    New,
    Closed,
    /// Somebody types or has typed a password, and it is being tried.
    Opening,
    Open,
    /// The password that signs in doesn't open it. The one before does, or the 24 words.
    OtherPassword,
}

struct Inside {
    key: Option<Key>,
    slots: Slots,
    saved: BTreeMap<String, Saved>,
}

/// The one of this computer. It can be shared, and nothing in it waits for a program or a person.
#[derive(Clone)]
pub struct Vault {
    folder: PathBuf,
    boot: String,
    inside: Arc<Mutex<Inside>>,
    state: Arc<watch::Sender<State>>,
}

pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs())
}

/// Beside it, and then in its place, so that one of the two is always there.
fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let beside = path.with_extension("new");
    let _ = std::fs::remove_file(&beside);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&beside)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(&beside, path)?;
    std::fs::File::open(path.parent().unwrap_or(path))?.sync_all()
}

impl Vault {
    /// `boot` says which start of the computer this is.
    pub fn at(folder: impl Into<PathBuf>, boot: impl Into<String>) -> std::io::Result<Vault> {
        let folder = folder.into();
        std::fs::create_dir_all(folder.join("apps"))?;
        let slots: Slots = match std::fs::read(folder.join("slots.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Slots::default(),
            Err(e) => return Err(e),
        };
        let state = match slots.slots.is_empty() {
            true => State::New,
            false => State::Closed,
        };
        Ok(Vault {
            folder,
            boot: boot.into(),
            inside: Arc::new(Mutex::new(Inside {
                key: None,
                slots,
                saved: BTreeMap::new(),
            })),
            state: Arc::new(watch::Sender::new(state)),
        })
    }

    fn inside(&self) -> MutexGuard<'_, Inside> {
        self.inside
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn state(&self) -> State {
        *self.state.borrow()
    }

    /// Waits while a password is being tried.
    pub async fn settled(&self) -> State {
        let mut state = self.state.subscribe();
        let settled = state.wait_for(|state| *state != State::Opening).await;
        settled.map_or(State::Closed, |state| *state)
    }

    /// So that whoever asks from now on waits for the answer. Before [`Vault::signed_in`], which takes its time.
    pub fn begins(&self) {
        self.state.send_if_modified(|state| {
            let begins = *state != State::Open;
            if begins {
                *state = State::Opening;
            }
            begins
        });
    }

    /// Somebody has signed in with this password, and PAM says that it is right. Takes about half a second.
    pub fn signed_in(&self, password: &[u8]) -> std::io::Result<State> {
        self.unlock(password, true)
    }

    /// `trusted`: PAM has checked it. Otherwise it is what somebody claims, and it makes no vault.
    pub fn unlock(&self, password: &[u8], trusted: bool) -> std::io::Result<State> {
        let mut inside = self.inside();
        let (state, done) = self.try_to(&mut inside, password, trusted);
        self.state.send_replace(state);
        done.map(|()| state)
    }

    fn try_to(
        &self,
        inside: &mut Inside,
        password: &[u8],
        trusted: bool,
    ) -> (State, std::io::Result<()>) {
        if inside.key.is_some() {
            return (State::Open, Ok(()));
        }
        if inside.slots.slots.is_empty() {
            if !trusted {
                return (State::New, Ok(()));
            }
            let key = Key::new(random());
            inside.slots.add(password, &key, &self.boot);
            let kept = self.keep_slots(&inside.slots);
            inside.saved = self.read_all(&key);
            inside.key = Some(key);
            return (State::Open, kept);
        }
        let Some((key, place)) = inside.slots.open(password) else {
            return (State::OtherPassword, Ok(()));
        };
        let kept = match trusted && inside.slots.settle(place, &self.boot) {
            true => self.keep_slots(&inside.slots),
            false => Ok(()),
        };
        inside.saved = self.read_all(&key);
        inside.key = Some(key);
        (State::Open, kept)
    }

    /// The account has another password. Only root says that. `false`: it is closed, and only the old one opens it.
    pub fn changed(&self, password: &[u8]) -> std::io::Result<bool> {
        let mut inside = self.inside();
        let Some(key) = inside.key.clone() else {
            return Ok(false);
        };
        // The same one again would push out the one before.
        if inside
            .slots
            .open(password)
            .is_some_and(|(_, place)| place == 0)
        {
            return Ok(true);
        }
        inside.slots.add(password, &key, &self.boot);
        self.keep_slots(&inside.slots)?;
        Ok(true)
    }

    /// Forgets the key and everything it has opened.
    pub fn close(&self) {
        let mut inside = self.inside();
        inside.key = None;
        inside.saved.clear();
        let new = inside.slots.slots.is_empty();
        self.state
            .send_replace(if new { State::New } else { State::Closed });
    }

    /// For the shelf of systemd, so that a restart of the service asks nobody for a password.
    pub fn key(&self) -> Option<Key> {
        self.inside().key.clone()
    }

    /// The key from that shelf. `false`: it isn't the one of this vault.
    pub fn opened_with(&self, key: Key) -> bool {
        let mut inside = self.inside();
        let known = std::fs::read(self.folder.join("check"))
            .ok()
            .and_then(|check| unseal(&key, b"check", &check));
        if known.is_none() {
            return false;
        }
        inside.saved = self.read_all(&key);
        inside.key = Some(key);
        self.state.send_replace(State::Open);
        true
    }

    fn keep_slots(&self, slots: &Slots) -> std::io::Result<()> {
        write(
            &self.folder.join("slots.json"),
            &serde_json::to_vec_pretty(slots)?,
        )
    }

    fn read_all(&self, key: &Key) -> BTreeMap<String, Saved> {
        let check = self.folder.join("check");
        if !check.exists()
            && let Err(e) = write(&check, &seal(key, b"check", b""))
        {
            tracing::warn!("{}: {e}", check.display());
        }
        let files = std::fs::read_dir(self.folder.join("apps"));
        let files = files
            .into_iter()
            .flatten()
            .flatten()
            .map(|file| file.path());
        let sealed = files.filter(|path| path.extension().is_some_and(|kind| kind == "sealed"));
        sealed
            .filter_map(|path| {
                let name = path.file_stem()?.to_str()?.to_owned();
                let saved = self.read::<Saved>(key, &path, &name);
                if saved.is_none() {
                    tracing::warn!("{} can't be opened.", path.display());
                }
                Some((name, saved?))
            })
            .collect()
    }

    fn read<T: DeserializeOwned>(&self, key: &Key, path: &Path, name: &str) -> Option<T> {
        let plain = unseal(key, name.as_bytes(), &std::fs::read(path).ok()?)?;
        serde_json::from_slice(&plain).ok()
    }

    /// Everything that apps have saved. Nothing while it is closed.
    pub fn saved(&self) -> Vec<(String, Saved)> {
        let inside = self.inside();
        let saved = inside.saved.iter();
        saved
            .map(|(name, saved)| (name.clone(), saved.clone()))
            .collect()
    }

    pub fn one(&self, name: &str) -> Option<Saved> {
        self.inside().saved.get(name).cloned()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.join("apps").join(format!("{name}.sealed"))
    }

    /// `name`: the one that it replaces. Returns its name once the disk has it.
    pub fn save(&self, name: Option<&str>, saved: Saved) -> std::io::Result<String> {
        let mut inside = self.inside();
        let closed = || std::io::Error::other("Doma Keys is closed.");
        let key = inside.key.clone().ok_or_else(closed)?;
        let name = match name {
            Some(name) if inside.saved.contains_key(name) => name.to_owned(),
            Some(_) => return Err(std::io::ErrorKind::NotFound.into()),
            None => hex::encode(random::<8>()),
        };
        let mut plain = serde_json::to_vec(&saved)?;
        let sealed = seal(&key, name.as_bytes(), &plain);
        plain.zeroize();
        write(&self.path(&name), &sealed)?;
        inside.saved.insert(name.clone(), saved);
        Ok(name)
    }

    pub fn delete(&self, name: &str) -> std::io::Result<()> {
        let mut inside = self.inside();
        if inside.saved.remove(name).is_none() {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        std::fs::remove_file(self.path(name))
    }

    /// Whether what had this checksum was taken over.
    pub fn has_taken(&self, checksum: &str) -> bool {
        self.taken().0.iter().any(|one| one == checksum)
    }

    pub fn note_taken(&self, checksum: String) -> std::io::Result<()> {
        let mut taken = self.taken();
        taken.0.push(checksum);
        write(
            &self.folder.join("taken.json"),
            &serde_json::to_vec(&taken)?,
        )
    }

    fn taken(&self) -> Taken {
        let bytes = std::fs::read(self.folder.join("taken.json")).unwrap_or_default();
        serde_json::from_slice(&bytes).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail() -> Saved {
        Saved {
            label: "Mail".into(),
            secret: Zeroizing::new(b"sesame".to_vec()),
            ..Saved::default()
        }
    }

    #[test]
    fn what_is_saved_is_there_after_a_restart_and_the_disk_has_none_of_it_in_plain() {
        let folder = tempfile::tempdir().unwrap();
        let vault = Vault::at(folder.path(), "monday").unwrap();
        assert_eq!(vault.unlock(b"ember", false).unwrap(), State::New);
        assert!(vault.save(None, mail()).is_err());
        assert_eq!(vault.signed_in(b"amber").unwrap(), State::Open);
        let name = vault.save(None, mail()).unwrap();
        let on_disk = std::fs::read(vault.path(&name)).unwrap();
        for word in [&b"sesame"[..], b"Mail", b"label"] {
            assert!(!on_disk.windows(word.len()).any(|part| part == word));
        }

        let again = Vault::at(folder.path(), "tuesday").unwrap();
        assert_eq!(again.state(), State::Closed);
        assert!(
            !again.changed(b"new").unwrap(),
            "nobody can while it is closed"
        );
        assert_eq!(again.unlock(b"ember", false).unwrap(), State::OtherPassword);
        assert!(again.saved().is_empty());
        assert_eq!(again.signed_in(b"amber").unwrap(), State::Open);
        assert_eq!(again.saved(), [(name, mail())]);
        again.close();
        assert!(again.saved().is_empty() && again.key().is_none());
    }

    #[test]
    fn a_new_password_opens_it_next_time_and_so_does_the_old_one_after_a_power_cut() {
        let folder = tempfile::tempdir().unwrap();
        let vault = Vault::at(folder.path(), "monday").unwrap();
        vault.signed_in(b"amber").unwrap();
        assert!(vault.changed(b"correct horse").unwrap());
        for password in [&b"correct horse"[..], b"amber"] {
            let again = Vault::at(folder.path(), "monday").unwrap();
            assert_eq!(again.signed_in(password).unwrap(), State::Open);
        }
        let after = Vault::at(folder.path(), "tuesday").unwrap();
        assert_eq!(after.signed_in(b"correct horse").unwrap(), State::Open);
        let after = Vault::at(folder.path(), "tuesday").unwrap();
        assert_eq!(after.signed_in(b"amber").unwrap(), State::OtherPassword);
    }
}
