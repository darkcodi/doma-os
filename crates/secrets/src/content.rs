//! The secrets themselves: passwords, and files from the home folder.

use crate::cipher::{self, Closed};
use crate::disk::{Folder, Found, Over};
use crate::key::Public;
use crate::place::{Kind, Place, below_home, check_name, name_from};
use crate::trust::Belief;
use crate::{Error, For, RecoveryKey, Result, Secrets};
use rustix::fs::Mode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use zeroize::Zeroizing;

/// What [`Secrets::open_file`] may do with a file that is there already and says something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Replace<'a> {
    /// Leave it alone, so that the owner can be asked.
    Never,
    /// Replace it if it still has this content, such as the one this computer opened last. Then nobody has edited it.
    IfItIs(&'a [u8]),
    /// Replace it, because the owner said so.
    Always,
}

/// What [`Secrets::open_file`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Opened {
    Written,
    /// The file had this content already.
    Unchanged,
    /// There is another file, or another version of it. Nothing was changed. Ask the owner which one to keep.
    Differs,
}

/// One encrypted file of the repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Secret {
    /// Relative to the root of the repository.
    pub path: String,
    /// `~/.aws/credentials` for a file, `wifi-home` for a password.
    pub name: String,
    /// Whether it is a file from the home folder.
    pub is_file: bool,
    /// The only computer that gets it. `None` if all of them do.
    pub computer: Option<String>,
    /// The computers that can open it now, by name.
    pub can_read: Vec<String>,
    /// Whether this computer can open it.
    pub opens_here: bool,
}

/// A file as it lies in the repository.
#[derive(Clone, PartialEq, Eq)]
pub struct Stored {
    /// `~/.aws/credentials`
    pub name: String,
    /// Encrypted.
    pub bytes: Vec<u8>,
    /// It is a symbolic link, and its content says where it leads.
    pub is_link: bool,
    pub is_program: bool,
}

impl std::fmt::Debug for Stored {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stored")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Which side of a copy failed.
pub(crate) enum Copy {
    Reading(io::Error),
    Writing(io::Error),
}

/// Copies to the end. The buffer is wiped afterwards.
pub(crate) fn copy(from: &mut impl Read, to: &mut impl Write) -> Result<u64, Copy> {
    let mut buffer = Zeroizing::new(vec![0; 64 * 1024]);
    let mut total = 0;
    loop {
        match from.read(&mut buffer) {
            Ok(0) => return Ok(total),
            Ok(n) => {
                to.write_all(&buffer[..n]).map_err(Copy::Writing)?;
                total += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Copy::Reading(e)),
        }
    }
}

/// Identifies a content without keeping it.
type Hash = [u8; 32];

struct Hasher(Sha256);

impl Write for Hasher {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn hash(from: &mut impl Read) -> io::Result<Hash> {
    let mut hasher = Hasher(Sha256::new());
    match copy(from, &mut hasher) {
        Ok(_) => Ok(hasher.0.finalize().into()),
        Err(Copy::Reading(e) | Copy::Writing(e)) => Err(e),
    }
}

/// Changes whenever a program writes to the file.
fn stamp(file: &File) -> io::Result<[i64; 5]> {
    let about = file.metadata()?;
    Ok([
        about.size() as i64,
        about.mtime(),
        about.mtime_nsec(),
        about.ctime(),
        about.ctime_nsec(),
    ])
}

/// Where the content of a new secret comes from.
enum Source<'a> {
    Bytes(&'a [u8]),
    File(File),
    /// A file that another program changes this many more times while it is being read.
    #[cfg(test)]
    Restless(std::cell::Cell<i64>),
}

impl Source<'_> {
    fn hash(&mut self) -> io::Result<Hash> {
        match self {
            Source::Bytes(bytes) => Ok(Sha256::digest(bytes).into()),
            Source::File(file) => {
                file.rewind()?;
                hash(file)
            }
            #[cfg(test)]
            Source::Restless(_) => Ok([0; 32]),
        }
    }

    fn copy(&mut self, to: &mut impl Write) -> Result<(), Copy> {
        match self {
            Source::Bytes(bytes) => to.write_all(bytes).map_err(Copy::Writing),
            Source::File(file) => {
                file.rewind().map_err(Copy::Reading)?;
                copy(file, to).map(|_| ())
            }
            #[cfg(test)]
            Source::Restless(left) => {
                left.set(left.get() - 1);
                let text = format!("{} to go", left.get());
                to.write_all(text.as_bytes()).map_err(Copy::Writing)
            }
        }
    }

    fn stamp(&self) -> io::Result<[i64; 5]> {
        match self {
            Source::Bytes(_) => Ok([0; 5]),
            Source::File(file) => stamp(file),
            #[cfg(test)]
            Source::Restless(left) => Ok([left.get().max(0); 5]),
        }
    }
}

impl Secrets {
    fn new_readers(&self, belief: &Belief, to: &For) -> Result<Vec<Public>> {
        if belief.recovery.is_none() {
            return Err(Error::NotSetUp);
        }
        match to {
            For::All => belief.readers(None).ok_or(Error::NotSetUp),
            For::Computer(name) => belief
                .readers(Some(name))
                .ok_or_else(|| Error::NoKey(name.clone())),
        }
    }

    /// Encrypts, unless the repository has exactly this already. Otherwise every look at a file would be a change to
    /// commit, because the same content never encrypts to the same bytes twice.
    fn put(
        &self,
        belief: &Belief,
        to: &For,
        kind: Kind,
        mut from: Source,
        run: bool,
    ) -> Result<bool> {
        let readers = self.new_readers(belief, to)?;
        let readers: Vec<&Public> = readers.iter().collect();
        let place = Place::new(to, kind)?;
        let path = place.path();
        let failed = |e| Error::io(&self.root.path_of(&path), e);
        let reading = |e| Error::Other(format!("{} can't be read: {e}.", place.name()));

        if let Found::File(mut old) = self.root.look(&path)?
            && cipher::readers(BufReader::new(&old))
                .is_ok_and(|now| now == cipher::fingerprints(&readers))
            && (old.metadata().map_err(failed)?.mode() & 0o100 != 0) == run
        {
            old.rewind().map_err(failed)?;
            if let Ok(mut content) = cipher::open(&[&self.me], BufReader::new(old))
                && let Ok(old) = hash(&mut content)
                && old == from.hash().map_err(reading)?
            {
                return Ok(false);
            }
        }

        // A program may save the file at this moment. Half of the old and half of the new content is neither.
        for _ in 0..3 {
            let before = from.stamp().map_err(reading)?;
            let mode = if run { 0o755 } else { 0o644 };
            let draft = self.root.draft(&path, mode, 0o755)?;
            let mut output = cipher::encrypt(&readers, draft).map_err(failed)?;
            match from.copy(&mut output) {
                Ok(()) => {}
                Err(Copy::Reading(e)) => return Err(reading(e)),
                Err(Copy::Writing(e)) => return Err(failed(e)),
            }
            let draft = output.finish().map_err(failed)?;
            if from.stamp().map_err(reading)? == before {
                draft.place(Over::Anything)?;
                return Ok(true);
            }
        }
        Err(Error::BeingWritten(place.name()))
    }

    /// What another computer has stored may be newer than what is here. If this computer should be able to open it and
    /// can't, it doesn't know, and leaves it alone.
    fn check_seen(&self, belief: &Belief, to: &For, kinds: &[&Kind], title: &str) -> Result<()> {
        if let For::Computer(name) = to
            && self.name(belief).as_ref() != Some(name)
        {
            // It is only for that computer, so nobody else ever sees what was there.
            return Ok(());
        }
        for kind in kinds {
            let path = Place::new(to, (*kind).clone())?.path();
            if let Found::File(file) = self.root.look(&path)?
                && let Err(Closed::ForOthers) = cipher::open(&[&self.me], BufReader::new(file))
            {
                return Err(Error::Unseen(title.to_owned()));
            }
        }
        Ok(())
    }

    /// Encrypts a password. Returns false if the repository had the same one already.
    ///
    /// Replaces what is there, even if this computer can't open it. The owner has just typed the new one.
    ///
    /// The name is a file name in `secrets/`. [`password_name`](Secrets::password_name) makes one out of anything.
    /// NixOS decrypts passwords when it activates a system, so a change needs a build.
    pub fn encrypt_password(&self, name: &str, password: &[u8], to: &For) -> Result<bool> {
        check_name(name)?;
        let belief = self.allowed(name)?.belief;
        self.put(
            &belief,
            to,
            Kind::Password(name.to_owned()),
            Source::Bytes(password),
            false,
        )
    }

    /// Encrypts a file from the home folder, such as `~/.aws/credentials`. Returns false if the repository had the same
    /// content already.
    ///
    /// A symbolic link stays a link: only where it points is stored, and that is encrypted too. A folder has to be taken
    /// apart by the caller, who knows which files in it are excluded.
    ///
    /// If the repository has a version that this computer should be able to open and can't, this fails with
    /// [`Error::Unseen`] and changes nothing. That version may be the newer one, and the owner may not even know that
    /// there are two. [`remove_file`](Secrets::remove_file) takes it out if the one here is the right one.
    pub fn encrypt_file(&self, home: &Path, path: &str, to: &For) -> Result<bool> {
        let below = below_home(path)?;
        let belief = self.allowed(path)?.belief;
        let (file, link) = (Kind::File(below.to_owned()), Kind::Link(below.to_owned()));
        self.check_seen(&belief, to, &[&file, &link], path)?;
        let (kind, other, from, run) = match Folder::open(home)?.look(below)? {
            Found::Nothing => return Err(Error::Other(format!("There is no file {path}."))),
            Found::File(from) => {
                let mode = from
                    .metadata()
                    .map_err(|e| Error::io(&home.join(below), e))?
                    .mode();
                (file, link, Source::File(from), mode & 0o100 != 0)
            }
            Found::Link(target) => {
                let target = Source::Bytes(target.as_bytes());
                let changed = self.put(&belief, to, link, target, false)?;
                return Ok(self.take_out(to, file)? || changed);
            }
            Found::Folder => {
                return Err(Error::Other(format!(
                    "{path} is a folder. Only the files in it can be encrypted."
                )));
            }
            Found::Other => {
                return Err(Error::Other(format!(
                    "{path} isn't an ordinary file, so it can't be encrypted."
                )));
            }
        };
        let changed = self.put(&belief, to, kind, from, run)?;
        Ok(self.take_out(to, other)? || changed)
    }

    fn take_out(&self, to: &For, kind: Kind) -> Result<bool> {
        let place = Place::new(to, kind)?;
        self.root.remove(&place.path(), &place.folder())
    }

    /// Takes a password out of the repository. Earlier commits still have it, encrypted. Returns false if there was
    /// none.
    pub fn remove_password(&self, name: &str, to: &For) -> Result<bool> {
        check_name(name)?;
        self.take_out(to, Kind::Password(name.to_owned()))
    }

    /// Takes a file out of the repository. The one in the home folder stays. Returns false if there was none.
    pub fn remove_file(&self, path: &str, to: &For) -> Result<bool> {
        let below = below_home(path)?;
        let file = self.take_out(to, Kind::File(below.to_owned()))?;
        let link = self.take_out(to, Kind::Link(below.to_owned()))?;
        Ok(file || link)
    }

    /// The first of these places that has a secret. What is only for this computer comes before what is for all.
    fn first(&self, belief: &Belief, kinds: &[Kind], title: &str) -> Result<(Place, File)> {
        let mine = self.name(belief).map(For::Computer);
        for to in mine.into_iter().chain([For::All]) {
            for kind in kinds {
                let place = Place::new(&to, kind.clone())?;
                if let Found::File(file) = self.root.look(&place.path())? {
                    return Ok((place, file));
                }
            }
        }
        Err(Error::NotFound(title.to_owned()))
    }

    fn closed(why: Closed, title: &str) -> Error {
        match why {
            Closed::ForOthers => Error::NotAllowed(title.to_owned()),
            Closed::Damaged => Error::Damaged(title.to_owned()),
        }
    }

    fn read(&self, kinds: &[Kind], title: &str) -> Result<Zeroizing<Vec<u8>>> {
        let belief = self.allowed(title)?.belief;
        let (place, mut file) = self.first(&belief, kinds, title)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|e| Error::io(&self.root.path_of(&place.path()), e))?;
        cipher::open_all(&[&self.me], &bytes).map_err(|why| Secrets::closed(why, title))
    }

    /// Opens a password.
    pub fn read_password(&self, name: &str) -> Result<Zeroizing<Vec<u8>>> {
        check_name(name)?;
        self.read(&[Kind::Password(name.to_owned())], name)
    }

    /// Opens a file without writing it anywhere. For a symbolic link, the result is where it points.
    pub fn read_file(&self, path: &str) -> Result<Zeroizing<Vec<u8>>> {
        let below = below_home(path)?.to_owned();
        self.read(&[Kind::File(below.clone()), Kind::Link(below)], path)
    }

    /// Opens any version of a secret, such as one from an earlier commit. `path` is where it was in the repository, and
    /// only used for messages.
    pub fn decrypt(&self, path: &str, encrypted: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        cipher::open_all(&[&self.me], encrypted)
            .map_err(|why| Secrets::closed(why, &crate::describe(path)))
    }

    /// Opens a file and puts it in its place in the home folder, where only the owner can read it.
    ///
    /// The file appears there in one step. If the power fails, there is the old one or the new one, and never a part.
    /// Nothing is ever written through a symbolic link.
    pub fn open_file(&self, home: &Path, path: &str, replace: Replace) -> Result<Opened> {
        let below = below_home(path)?.to_owned();
        let belief = self.allowed(path)?.belief;
        let kinds = [Kind::File(below.clone()), Kind::Link(below.clone())];
        let (place, file) = self.first(&belief, &kinds, path)?;
        let home = Folder::open(home)?;
        match place.kind {
            Kind::Link(_) => self.open_link(&home, &below, path, file, replace),
            _ => self.open_content(&home, &below, path, file, replace),
        }
    }

    fn open_content(
        &self,
        home: &Folder,
        below: &str,
        title: &str,
        mut file: File,
        replace: Replace,
    ) -> Result<Opened> {
        let failed = |e| Error::io(&home.path_of(below), e);
        let damaged = |_| Error::Damaged(title.to_owned());
        let run = file.metadata().map_err(failed)?.mode() & 0o100 != 0;
        let mut open = |keys| {
            file.rewind().map_err(failed)?;
            let file = file.try_clone().map_err(failed)?;
            cipher::open(keys, BufReader::new(file)).map_err(|why| Secrets::closed(why, title))
        };
        let me = [&self.me];
        let new = hash(&mut open(&me)?).map_err(damaged)?;

        // What is there now. The same look decides below whether it is still there when the new one is ready.
        let look = || -> Result<Option<Option<Hash>>> {
            Ok(match home.look(below)? {
                Found::Nothing => None,
                Found::File(mut old) => Some(Some(hash(&mut old).map_err(failed)?)),
                Found::Link(_) => Some(None),
                Found::Folder | Found::Other => {
                    return Err(Error::Other(format!(
                        "{title} can't be written, because something else has that name."
                    )));
                }
            })
        };
        let old = look()?;
        if old == Some(Some(new)) {
            only_for_the_owner(home, below)?;
            return Ok(Opened::Unchanged);
        }
        let may_go = match replace {
            _ if old.is_none() => true,
            Replace::Never => false,
            Replace::IfItIs(content) => old == Some(Some(Sha256::digest(content).into())),
            Replace::Always => true,
        };
        if !may_go {
            return Ok(Opened::Differs);
        }

        let mode = if run { 0o700 } else { 0o600 };
        let mut draft = home.draft(below, mode, 0o700)?;
        match copy(&mut open(&me)?, &mut draft) {
            Ok(_) => {}
            Err(Copy::Reading(e)) => return Err(damaged(e)),
            Err(Copy::Writing(e)) => return Err(failed(e)),
        }
        let placed = if old.is_none() {
            draft.place(Over::Never)?
        } else {
            // Somebody may have saved the file in the meantime.
            look()? == old && draft.place(Over::Anything)?
        };
        Ok(if placed {
            Opened::Written
        } else {
            Opened::Differs
        })
    }

    fn open_link(
        &self,
        home: &Folder,
        below: &str,
        title: &str,
        mut file: File,
        replace: Replace,
    ) -> Result<Opened> {
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|e| Error::io(&home.path_of(below), e))?;
        let target =
            cipher::open_all(&[&self.me], &bytes).map_err(|why| Secrets::closed(why, title))?;
        let target = std::str::from_utf8(&target)
            .ok()
            .filter(|target| !target.is_empty() && !target.contains('\0'))
            .ok_or_else(|| Error::Damaged(title.to_owned()))?;
        let may_go = match home.look(below)? {
            Found::Nothing => false,
            Found::Link(old) if old == target => return Ok(Opened::Unchanged),
            Found::Link(old) => match replace {
                Replace::Never => return Ok(Opened::Differs),
                Replace::IfItIs(content) if content != old.as_bytes() => {
                    return Ok(Opened::Differs);
                }
                Replace::IfItIs(_) | Replace::Always => true,
            },
            Found::File(_) if replace == Replace::Always => true,
            Found::File(_) => return Ok(Opened::Differs),
            Found::Folder | Found::Other => {
                return Err(Error::Other(format!(
                    "{title} can't be written, because something else has that name."
                )));
            }
        };
        let over = if may_go { Over::Anything } else { Over::Never };
        Ok(if home.link(below, target, 0o700, over)? {
            Opened::Written
        } else {
            Opened::Differs
        })
    }

    /// The files for a computer as they lie in the repository, still encrypted, if `wanted` says yes to their names. Each one once: what is only for
    /// this computer comes before what is for all. Also for a computer that can't open them yet.
    ///
    /// For whoever has to look at a file before it goes anywhere. What is opened later is then what was looked at.
    pub fn stored(&self, computer: &str, wanted: impl Fn(&str) -> bool) -> Result<Vec<Stored>> {
        let mut found: Vec<Stored> = Vec::new();
        let mut places: Vec<Place> = self
            .paths()?
            .iter()
            .filter_map(|path| Place::parse(path))
            .filter(|place| !matches!(place.kind, Kind::Password(_)))
            .filter(|place| place.computer.as_deref().is_none_or(|own| own == computer))
            .filter(|place| wanted(&place.name()))
            .collect();
        places.sort_by_key(|place| place.computer.is_none());
        for place in places {
            let name = place.name();
            if found.iter().any(|known| known.name == name) {
                continue;
            }
            let failed = |e| Error::io(&self.root.path_of(&place.path()), e);
            let Found::File(mut file) = self.root.look(&place.path())? else {
                continue;
            };
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(failed)?;
            found.push(Stored {
                name,
                bytes,
                is_link: matches!(place.kind, Kind::Link(_)),
                is_program: file.metadata().map_err(failed)?.mode() & 0o100 != 0,
            });
        }
        Ok(found)
    }

    /// Opens one of [`stored`](Secrets::stored), with the key of this computer or with the recovery key.
    pub fn open_stored(
        &self,
        stored: &Stored,
        recovery: Option<&RecoveryKey>,
    ) -> Result<Zeroizing<Vec<u8>>> {
        let key = recovery.map_or(&self.me, |recovery| &recovery.0);
        cipher::open_all(&[key], &stored.bytes).map_err(|why| Secrets::closed(why, &stored.name))
    }

    /// Whether the file in the home folder is the same as the one that this computer has in the repository.
    pub fn is_stored(&self, home: &Path, path: &str) -> Result<bool> {
        let below = below_home(path)?.to_owned();
        let belief = self.allowed(path)?.belief;
        let kinds = [Kind::File(below.clone()), Kind::Link(below.clone())];
        let (place, file) = match self.first(&belief, &kinds, path) {
            Ok(found) => found,
            Err(Error::NotFound(_)) => return Ok(false),
            Err(error) => return Err(error),
        };
        let failed = |e| Error::io(&home.join(&below), e);
        let there = match (Folder::open(home)?.look(&below)?, place.kind) {
            (Found::File(mut there), Kind::File(_)) => hash(&mut there).map_err(failed)?,
            (Found::Link(target), Kind::Link(_)) => Sha256::digest(target.as_bytes()).into(),
            _ => return Ok(false),
        };
        let mut open = cipher::open(&[&self.me], BufReader::new(file))
            .map_err(|why| Secrets::closed(why, path))?;
        let stored = hash(&mut open).map_err(|_| Error::Damaged(path.to_owned()))?;
        Ok(stored == there)
    }

    /// Every secret in the repository, with the computers that can open it.
    pub fn list(&self) -> Result<Vec<Secret>> {
        let belief = self.book()?.belief;
        let mut list = Vec::new();
        for path in self.paths()? {
            let (Some(place), Found::File(mut file)) =
                (Place::parse(&path), self.root.look(&path)?)
            else {
                continue;
            };
            let readers = cipher::readers(BufReader::new(&file)).unwrap_or_default();
            file.rewind()
                .map_err(|e| Error::io(&self.root.path_of(&path), e))?;
            list.push(Secret {
                name: place.name(),
                is_file: !matches!(place.kind, Kind::Password(_)),
                can_read: belief
                    .computers
                    .iter()
                    .filter(|(_, public)| readers.contains(&public.fingerprint()))
                    .map(|(name, _)| name.clone())
                    .collect(),
                opens_here: cipher::open(&[&self.me], BufReader::new(file)).is_ok(),
                computer: place.computer,
                path,
            });
        }
        Ok(list)
    }

    /// The files that belong in this computer's home folder, such as `~/.aws/credentials`, whether it can open them yet
    /// or not. Sorted, and each one once.
    pub fn files(&self) -> Result<Vec<String>> {
        let me = self.name(&self.book()?.belief);
        let mut files: Vec<String> = self
            .paths()?
            .iter()
            .filter_map(|path| Place::parse(path))
            .filter(|place| !matches!(place.kind, Kind::Password(_)))
            .filter(|place| place.computer.is_none() || place.computer == me)
            .map(|place| place.name())
            .collect();
        files.sort();
        files.dedup();
        Ok(files)
    }

    /// Turns any text, such as the name of a Wi-Fi network, into a name for a password that isn't taken yet.
    pub fn password_name(&self, text: &str) -> Result<String> {
        let paths = self.paths()?;
        Ok(name_from(text, |name| {
            paths
                .iter()
                .filter_map(|path| Place::parse(path))
                .any(|place| place.kind == Kind::Password(name.to_owned()))
        }))
    }
}

/// Takes away what others may do with a file that has the right content already.
fn only_for_the_owner(home: &Folder, below: &str) -> Result<()> {
    if let Found::File(file) = home.look(below)? {
        let failed = |e: io::Error| Error::io(&home.path_of(below), e);
        let mode = file.metadata().map_err(failed)?.mode() & 0o7777;
        if mode & 0o077 != 0 {
            rustix::fs::fchmod(&file, Mode::from_raw_mode(mode & 0o700))
                .map_err(|e| failed(e.into()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_changes_while_it_is_read() {
        let (repo, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let secrets = Secrets::open(repo.path(), &state.path().join("key")).unwrap();
        secrets.set_up("desktop", &RecoveryKey::generate()).unwrap();
        let put = |changes| {
            let belief = secrets.book().unwrap().belief;
            let from = Source::Restless(std::cell::Cell::new(changes));
            secrets.put(&belief, &For::All, Kind::File("a".into()), from, false)
        };
        // It calms down in time, and what is stored was read in one go.
        assert!(put(2).unwrap());
        assert_eq!(*secrets.read_file("~/a").unwrap(), b"-1 to go");
        // It doesn't, and what was stored before stays.
        let error = put(1000).unwrap_err();
        assert_eq!(
            error.to_string(),
            "~/a is being written to by a program right now. Try again once the program is done."
        );
        assert_eq!(*secrets.read_file("~/a").unwrap(), b"-1 to go");
    }
}
