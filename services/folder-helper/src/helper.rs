//! The helper as a whole: what it works on, and what all of its jobs share.

use crate::disk::{self, Mounts};
use crate::error::{Error, Result, Say};
use crate::job::{Cancel, Steps, Why};
use crate::list::List;
use crate::mounter::Mounter;
use crate::path::HomePath;
use crate::people::{self, Person};
use crate::place::folders_like;
use crate::roots::{Clock, Marker, OldRoot, own_folder};
use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::{FlockOperation, OFlags};
use rustix::io::Errno;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

/// How many moves one person can have going at once.
const MOST_MOVES: usize = 16;

/// Where the parts of the disk are. A test has them all in one folder.
#[derive(Debug, Clone)]
pub struct Places {
    /// The clean root of this boot.
    pub root: PathBuf,
    pub persistent: PathBuf,
    /// The previous roots, one folder each.
    pub old_roots: PathBuf,
}

impl Default for Places {
    fn default() -> Self {
        Places {
            root: "/".into(),
            persistent: "/persistent".into(),
            old_roots: "/run/doma/old-roots".into(),
        }
    }
}

/// Does everything that the service offers. All methods can run at the same time.
pub struct Helper {
    pub(crate) places: Places,
    pub(crate) mounter: Arc<dyn Mounter>,
    pub(crate) steps: Arc<dyn Steps>,
    pub(crate) clock: Arc<dyn Clock>,
    active: Mutex<Vec<Active>>,
    /// Held while a list or a marker is read, changed and written. Never during a move.
    lists: Mutex<()>,
    /// Held while something in the previous roots goes away.
    pub(crate) erasing: Mutex<()>,
}

/// A move that is going on.
struct Active {
    user: String,
    path: HomePath,
    cancel: Arc<Cancel>,
}

/// Takes a move off the list when it ends, however it ends.
pub(crate) struct Turn<'a> {
    helper: &'a Helper,
    user: String,
    path: HomePath,
}

impl Turn<'_> {
    /// Ends the turn, and says whether somebody has stopped the move. Nobody can stop it after that.
    pub fn end(self) -> Option<Why> {
        let mut active = lock(&self.helper.active);
        let at = active
            .iter()
            .position(|a| a.user == self.user && a.path == self.path)?;
        active.swap_remove(at).cancel.why()
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        lock(&self.helper.active).retain(|a| a.user != self.user || a.path != self.path);
    }
}

/// A thread that has panicked leaves nothing half done behind these locks.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Helper {
    pub fn new(
        places: Places,
        mounter: Arc<dyn Mounter>,
        steps: Arc<dyn Steps>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Helper {
            places,
            mounter,
            steps,
            clock,
            active: Mutex::default(),
            lists: Mutex::default(),
            erasing: Mutex::default(),
        }
    }

    /// Makes sure that only one helper works on this disk, and waits for the one before it to end. The lock lasts as
    /// long as the returned value.
    pub fn only_one(&self) -> Result<OwnedFd> {
        let doma = self.doma()?;
        let file = rustix::fs::openat(
            &doma,
            c"folders.lock",
            OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            rustix::fs::Mode::from_raw_mode(0o600),
        )
        .or_say(|| "The helper's own lock can't be opened".into())?;
        loop {
            match rustix::fs::flock(&file, FlockOperation::LockExclusive) {
                Err(Errno::INTR) => {}
                result => {
                    result.or_say(|| "The helper's own lock can't be taken".into())?;
                    return Ok(file);
                }
            }
        }
    }

    /// Who asks, by the user ID that the bus vouches for.
    pub fn caller(&self, uid: u32) -> Result<Person> {
        people::caller(&self.root()?, uid)
    }

    pub(crate) fn root(&self) -> Result<OwnedFd> {
        disk::open_own(&self.places.root).or_say(|| "The root folder can't be opened".into())
    }

    pub(crate) fn persistent(&self) -> Result<OwnedFd> {
        disk::open_own(&self.places.persistent)
            .or_say(|| format!("{} can't be opened", self.places.persistent.display()))
    }

    pub(crate) fn doma(&self) -> Result<OwnedFd> {
        disk::own_folder(self.persistent()?, "doma", 0o755).or_say(|| self.own_place("doma"))
    }

    pub(crate) fn folders(&self) -> Result<OwnedFd> {
        disk::own_folder(self.doma()?, "folders", 0o700).or_say(|| self.own_place("doma/folders"))
    }

    pub(crate) fn moves(&self) -> Result<OwnedFd> {
        disk::own_folder(self.doma()?, "moves", 0o700).or_say(|| self.own_place("doma/moves"))
    }

    fn own_place(&self, name: &str) -> String {
        format!(
            "{}/{name} can't be opened",
            self.places.persistent.display()
        )
    }

    /// Where the kept folders of all people are.
    pub(crate) fn storages(&self) -> Result<OwnedFd> {
        disk::own_folder(self.persistent()?, "home", 0o755).or_say(|| self.own_place("home"))
    }

    /// Where the kept folders of this person are. Their owner gets there through the mounts only, so nobody can change
    /// a path in here while the helper works on it.
    pub(crate) fn storage(&self, person: &Person) -> Result<OwnedFd> {
        disk::own_folder(self.storages()?, &person.name, 0o700)
            .or_say(|| self.own_place(&format!("home/{}", person.name)))
    }

    /// The previous roots, writable for this process only. `None` if there are none on this system yet.
    pub(crate) fn old_roots(&self) -> Result<Option<OwnedFd>> {
        let folder = match disk::open_own(&self.places.old_roots) {
            Ok(folder) => folder,
            Err(Errno::NOENT) => return Ok(None),
            Err(e) => return Err(e).or_say(|| "The previous roots can't be opened".into()),
        };
        self.mounter
            .writable(folder)
            .map(Some)
            .or_say(|| "The previous roots can't be written to".into())
    }

    /// The previous roots, the newest first, together with their folder.
    pub(crate) fn previous(&self) -> Result<Option<(OwnedFd, Vec<OldRoot>)>> {
        let Some(folder) = self.old_roots()? else {
            return Ok(None);
        };
        let _lists = lock(&self.lists);
        let roots = crate::roots::list(&folder, &self.doma()?, &*self.clock)?;
        Ok(Some((folder, roots)))
    }

    /// The list of this person as it is now.
    pub fn list(&self, person: &Person) -> Result<List> {
        let _lists = lock(&self.lists);
        self.read_list(person)
    }

    fn read_list(&self, person: &Person) -> Result<List> {
        let list = List::read(&self.folders()?, &person.name)?;
        Ok(match list {
            Some(list) if list.uid.is_some_and(|uid| uid != person.uid) => {
                return Err(Error::denied(format!(
                    "The kept folders of {} belong to an earlier user of that name.",
                    person.name
                )));
            }
            Some(mut list) => {
                list.uid = Some(person.uid);
                list
            }
            None => List::new(&person.name, person.uid),
        })
    }

    /// Changes the list of this person in one step.
    pub(crate) fn change_list(
        &self,
        person: &Person,
        change: impl FnOnce(&mut List),
    ) -> Result<List> {
        let _lists = lock(&self.lists);
        let mut list = self.read_list(person)?;
        change(&mut list);
        list.write(&self.folders()?, &*self.steps)?;
        Ok(list)
    }

    /// The marker of the root in use.
    pub(crate) fn marker(&self) -> Result<Marker> {
        let _lists = lock(&self.lists);
        Marker::of_this_boot(&self.root()?, &*self.clock, &*self.steps)
    }

    /// Changes the marker of the root in use, or of a previous one, in one step.
    pub(crate) fn change_marker(
        &self,
        root: &OwnedFd,
        change: impl FnOnce(&mut Marker),
    ) -> Result<()> {
        let _lists = lock(&self.lists);
        let before = Marker::of_this_boot(root, &*self.clock, &*self.steps)?;
        let mut marker = before.clone();
        change(&mut marker);
        if marker != before {
            marker.write(root, &*self.steps)?;
        }
        Ok(())
    }

    /// A folder for a half-finished copy, on the file system of a root's home folders.
    pub(crate) fn desk(&self, root: &OwnedFd, id: &str) -> Result<OwnedFd> {
        own_folder(root)
            .and_then(|own| disk::own_folder(own, id, 0o700))
            .or_say(|| "There is no room to prepare a copy".into())
    }

    /// Removes that folder with everything in it.
    pub(crate) fn clean_desk(&self, root: &OwnedFd, id: &str) {
        match own_folder(root) {
            Ok(own) => crate::notes::remove_copy(&own, id),
            Err(e) => tracing::warn!("A copy that isn't needed any more can't be removed: {e}"),
        }
    }

    /// Whether programs see the kept copy at this path right now.
    pub(crate) fn is_shown(&self, person: &Person, path: &HomePath) -> Result<bool> {
        let say = || format!("{path} can't be opened");
        let flags = OFlags::PATH | OFlags::DIRECTORY;
        let kept = disk::open(
            self.storage(person)?,
            path.relative().as_bytes(),
            flags,
            Mounts::Refuse,
        );
        let Ok(kept) = kept else {
            return Ok(false);
        };
        let home = person.open_home(self.root()?)?;
        let seen = match disk::open(&home, path.relative().as_bytes(), flags, Mounts::Cross) {
            Ok(place) => self.mounter.seen(place).or_say(say)?,
            Err(_) => return Ok(false),
        };
        let seen = disk::stat_open(&seen).or_say(say)?;
        Ok(seen.same_place(&disk::stat_open(&kept).or_say(say)?))
    }

    /// Opens the folder in persistent storage that has this one in it, and makes the folders that lead there. They get
    /// what the folders in `model` have.
    pub(crate) fn storage_for(
        &self,
        person: &Person,
        path: &HomePath,
        model: Option<&OwnedFd>,
    ) -> Result<(OwnedFd, String)> {
        let Some((folder, name)) = path.split() else {
            return Ok((self.storages()?, person.name.clone()));
        };
        let storage = self.storage(person)?;
        let owner = (person.uid, person.gid);
        let folder = folders_like(&storage, folder.relative().as_bytes(), model, owner, true)
            .or_say(|| format!("The place for {path} in persistent storage can't be made"))?;
        Ok((folder, name.to_string()))
    }

    /// Writes everything on this file system to the disk. After that, a power cut can't take it back.
    pub(crate) fn sync(&self, fd: impl AsFd) -> Result<()> {
        rustix::fs::syncfs(fd).or_say(|| "The files can't be written to the disk".into())
    }

    /// Notes that a move has begun. Refuses a second one for the same files.
    pub(crate) fn begin(
        &self,
        person: &Person,
        path: &HomePath,
        cancel: &Arc<Cancel>,
    ) -> Result<Turn<'_>> {
        let mut active = lock(&self.active);
        let own: Vec<&Active> = active.iter().filter(|a| a.user == person.name).collect();
        if let Some(other) = own
            .iter()
            .find(|a| a.path.covers(path) || path.covers(&a.path))
        {
            return Err(Error::busy(if other.path == *path {
                format!("{path} is on its way already.")
            } else {
                format!("{} is on its way. Try again when it is kept.", other.path)
            }));
        }
        if own.len() >= MOST_MOVES {
            return Err(Error::busy(
                "Many folders are on their way already. Try again when they are kept.",
            ));
        }
        active.push(Active {
            user: person.name.clone(),
            path: path.clone(),
            cancel: cancel.clone(),
        });
        Ok(Turn {
            helper: self,
            user: person.name.clone(),
            path: path.clone(),
        })
    }

    /// Stops the move of exactly this folder, if there is one.
    pub(crate) fn stop_move(&self, person: &Person, path: &HomePath) -> bool {
        let active = lock(&self.active);
        let found = active
            .iter()
            .find(|a| a.user == person.name && a.path == *path);
        if let Some(found) = found {
            found.cancel.cancel(Why::Stopped);
        }
        found.is_some()
    }

    /// Whether a move is going on.
    pub fn is_busy(&self) -> bool {
        !lock(&self.active).is_empty()
    }

    /// Interrupts all moves, because the helper has to end. The next boot finishes them.
    pub fn interrupt(&self) {
        for active in lock(&self.active).iter() {
            active.cancel.cancel(Why::Interrupted);
        }
    }
}

/// Runs something on a thread with a large stack. Folders can be a thousand levels deep, and every level needs some.
pub(crate) fn deep<T: Send>(work: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("folders".into())
            .stack_size(64 << 20)
            .spawn_scoped(scope, work)
            .map_err(|_| Error::failed("There isn't enough memory. Close some programs and try again."))?
            .join()
            .unwrap_or_else(|_| {
                Err(Error::failed(
                    "The folder helper has a mistake in it. Please report this. Your files are where they were.",
                ))
            })
    })
}
