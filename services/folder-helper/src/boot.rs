//! What happens at every boot, before anyone can sign in.

use crate::copy::Copier;
use crate::disk::{self, Mounts, Skip};
use crate::error::{Error, Result, Say};
use crate::helper::{Helper, deep};
use crate::job::{Cancel, Job, Quiet, Step};
use crate::keep::{Original, Task, Use};
use crate::list::{List, topmost};
use crate::notes::{self, Kind, Note, Stage};
use crate::path::HomePath;
use crate::people::{self, Person};
use crate::place::{Conflict, Spot, folders_like, merge};
use crate::roots::{self, Marker};
use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::Mode;
use rustix::io::Errno;
use std::collections::HashSet;

impl Helper {
    /// Finishes moves, mounts the kept folders and clears away the others. Goes on after every problem, and returns
    /// them all: one damaged folder must not hide the rest.
    pub fn boot(&self) -> Vec<Error> {
        let mut problems = Vec::new();
        let result = deep(|| {
            self.boot_all(&mut problems);
            Ok(())
        });
        problems.extend(result.err());
        for problem in &problems {
            tracing::error!("{problem}");
        }
        problems
    }

    fn boot_all(&self, problems: &mut Vec<Error>) {
        let mut note = |result: Result<()>| problems.extend(result.err());
        let cancel = match Cancel::new().or_say(|| "Too many files are open".into()) {
            Ok(cancel) => cancel,
            Err(e) => return note(Err(e)),
        };
        let job = Job {
            report: &Quiet,
            cancel: &cancel,
            steps: &*self.steps,
        };
        // Notes the age of the previous roots while it is certain.
        note(self.previous().map(|_| ()));
        // A root that wasn't replaced this time. Nothing is mounted in it, whatever its marker says.
        let reused = self.is_root_reused(job).unwrap_or_else(|e| {
            note(Err(e));
            false
        });
        match self.moves().and_then(|m| Ok((notes::all(&m)?, m))) {
            Ok((all, moves)) => {
                for mut found in all {
                    note(self.resume(&mut found, &moves, reused, job));
                }
                note(notes::sweep(&moves));
            }
            Err(e) => note(Err(e)),
        }
        let people = match self.people_here() {
            Ok(people) => people,
            Err(e) => return note(Err(e)),
        };
        for person in people {
            note(self.make_home(&person));
            let stopped = match self.list(&person) {
                // Clearing puts files where the last boot's temporary files are. This time there are none.
                Ok(list) if !reused => topmost(&list.stopped),
                _ => Vec::new(),
            };
            for path in stopped {
                note(self.clear(&person, &path, job));
            }
            match self.list(&person) {
                Ok(list) => {
                    let shown = match reused {
                        true => topmost(&list.stored()),
                        false => list.top_rules(),
                    };
                    for path in shown {
                        note(self.show(&person, &path));
                    }
                    let mut missing = Vec::new();
                    for path in &list.carried {
                        let result = self.carry(&person, path, &list, job);
                        if result.is_err() {
                            missing.push(path.to_string());
                        }
                        note(result);
                    }
                    note(self.root().and_then(|root| {
                        self.change_marker(&root, |m| {
                            if !m.ready.contains(&person.name) {
                                m.ready.push(person.name.clone());
                            }
                            m.missing.remove(&person.name);
                            if !missing.is_empty() {
                                m.missing.insert(person.name.clone(), missing);
                            }
                        })
                    }));
                }
                Err(e) => note(Err(e)),
            }
        }
        note(self.erase_old_roots());
    }

    /// Whether the root of the boot before is in use again. Nothing is mounted in it, whatever its marker says. The
    /// marker keeps its ID, because notes refer to it, and what has arrived there is still there.
    fn is_root_reused(&self, job: Job<'_>) -> Result<bool> {
        let root = self.root()?;
        let Some(mut marker) = Marker::read(&root)?.filter(|m| !self.is_this_boot(m)) else {
            return Ok(false);
        };
        tracing::warn!("The root wasn't replaced at this boot, so nothing was cleared away.");
        marker.boot = self.clock.boot();
        marker.write(&root, job.steps)?;
        Ok(true)
    }

    /// Everybody whose folders this computer keeps: the owner, and whoever has a list.
    pub(crate) fn people_here(&self) -> Result<Vec<Person>> {
        let root = self.root()?;
        let owner = people::system(&root)?;
        let lists = List::users(self.folders()?)?;
        Ok(people::all(&root)?
            .into_iter()
            .filter(|p| lists.contains(&p.name) || owner.as_ref().is_some_and(|o| o.uid == p.uid))
            .collect())
    }

    /// The clean root may not have the home folder yet.
    fn make_home(&self, person: &Person) -> Result<()> {
        let root = self.root()?;
        if disk::open_folder(&root, person.home.as_bytes(), Mounts::Cross).is_ok() {
            return Ok(());
        }
        let say = || format!("The home folder of {} can't be made", person.name);
        let (above, name) = crate::path::split(person.home.as_bytes());
        let mut folder = disk::open_folder(&root, b"", Mounts::Cross).or_say(say)?;
        for part in above.split(|b| *b == b'/').filter(|p| !p.is_empty()) {
            let part = String::from_utf8_lossy(part);
            folder = disk::own_folder(&folder, &part, 0o755).or_say(say)?;
        }
        let name = String::from_utf8_lossy(name);
        let home = disk::own_folder(&folder, &name, 0o700).or_say(say)?;
        disk::chown(&home, person.uid, person.gid).or_say(say)
    }

    /// Goes on with a move that a power cut interrupted.
    pub(crate) fn resume(
        &self,
        note: &mut Note,
        moves: &OwnedFd,
        reused: bool,
        job: Job<'_>,
    ) -> Result<()> {
        if !reused && note.root == self.marker()?.id {
            // It began in this boot, so this isn't the start of the computer. The service goes on with it.
            return Ok(());
        }
        let person = self.person_of(note)?;
        let path = note.path()?;
        tracing::info!("The move of {path} was interrupted. Going on with it.");
        if note.kind == Kind::Clear {
            return self.resume_clearing(&person, &path, note, moves, job);
        }
        let Some(root) = self.root_with(&note.root)? else {
            // The original is gone. What is complete in persistent storage stays complete.
            return if note.step >= Stage::Mounted {
                self.change_list(&person, |list| match note.stopped {
                    true => list.stop(&path),
                    false => list.keep(&path),
                })?;
                note.remove(moves)
            } else {
                Err(Error::failed(format!(
                    "The root that had {path} isn't there any more, so the move can't be finished. What was copied is in {}.",
                    self.places
                        .persistent
                        .join("doma/moves")
                        .join(&note.id)
                        .display()
                )))
            };
        };
        let kept = Marker::read(&root)?
            .map(|m| m.kept(&person.name))
            .unwrap_or_default();
        if note.step == Stage::Noted && kept.iter().any(|k| k.covers(&path)) {
            // It was kept in another way since, such as together with its parent. The original is old by now.
            return note.remove(moves);
        }
        // Folders that were mounted below this one. What is under them in the root is old.
        let skip = Skip::new(
            kept.iter()
                .filter_map(|k| path.below(k))
                .map(|below| below.as_bytes().to_vec()),
        );
        let folder = disk::open_folder(&root, person.home.as_bytes(), Mounts::Refuse)
            .and_then(|home| disk::open_folder(home, path.relative().as_bytes(), Mounts::Refuse));
        let folder = match folder {
            Ok(folder) => Some(folder),
            // Renamed or deleted by its owner before the power went out.
            Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => None,
            Err(e) => return Err(e).or_say(|| format!("The original of {path} can't be opened")),
        };
        let task = Task {
            person: &person,
            path: &path,
            skip: &skip,
            job,
        };
        let manifest = match (note.step, &folder) {
            (Stage::Noted, None) => return note.remove(moves),
            (Stage::Noted, Some(folder)) => {
                // What is there may be half of a file. Btrfs shares the data, so starting over costs next to nothing.
                notes::remove_copy(moves, &note.id);
                self.copy_in(task, folder, note, moves, Use::Nobody)?
            }
            (Stage::Compared, _) => Default::default(),
            _ => self.read_manifest(note)?,
        };
        let original = Original::Previous {
            root: &root,
            folder,
        };
        self.finish(task, note, original, manifest, false)
    }

    /// Finds the root with this ID: usually the newest of the previous ones, or the one in use if it wasn't replaced.
    pub(crate) fn root_with(&self, id: &str) -> Result<Option<OwnedFd>> {
        let here = self.root()?;
        if Marker::read(&here)?.is_some_and(|m| m.id == id) {
            return Ok(Some(here));
        }
        let Some((folder, all)) = self.previous()? else {
            return Ok(None);
        };
        for old in all {
            let root = roots::open(&folder, &old.name)
                .or_say(|| format!("The previous root {} can't be opened", old.name))?;
            if Marker::read(&root)?.is_some_and(|m| m.id == id) {
                return Ok(Some(root));
            }
        }
        Ok(None)
    }

    /// Mounts one kept folder. Makes an empty one if there is none yet, so that what a program puts there later stays.
    fn show(&self, person: &Person, path: &HomePath) -> Result<()> {
        let say = || format!("{path} can't be mounted");
        let owner = (person.uid, person.gid);
        let relative = path.relative().as_bytes();
        let storage = self.storage(person)?;
        folders_like(&storage, relative, None, owner, false).or_say(say)?;
        if self.is_shown(person, path)? {
            return Ok(());
        }
        let root = self.root()?;
        let home = person.open_home(&root)?;
        let place = folders_like(&home, relative, Some(&storage), owner, true).or_say(say)?;
        if !disk::names(&place).or_say(say)?.is_empty() {
            tracing::warn!(
                "{path} had files in it before it was mounted. They are hidden until the next boot."
            );
        }
        // The note only keeps what is under the mount out of **Cleared away**. With a full disk it can't be written, and a
        // folder that looks empty would be much worse: its owner couldn't even make room.
        if let Err(e) = self.change_marker(&root, |marker| {
            marker.add(&person.name, path);
        }) {
            tracing::warn!("{e}");
        }
        self.mount(person, path, &place)
    }

    /// Moves the files of a folder without a rule to the previous root, where they go the way of all temporary files.
    fn clear(&self, person: &Person, path: &HomePath, job: Job<'_>) -> Result<()> {
        let done = |list: &mut List| list.stopped.retain(|s| !path.covers(s));
        let list = self.list(person)?;
        // It has a rule again, or a folder above it does.
        if list.keeps(path) {
            self.change_list(person, done)?;
            return Ok(());
        }
        let list = self.list_to_be(person)?;
        if list.keeps(path) {
            // It is on its way back, and that isn't finished yet.
            return Ok(());
        }
        let storage = self.storage(person)?;
        let from = match disk::open_folder(&storage, path.relative().as_bytes(), Mounts::Refuse) {
            Ok(from) => from,
            Err(Errno::NOENT) => {
                self.change_list(person, done)?;
                return Ok(());
            }
            Err(e) => return Err(e).or_say(|| format!("{path} can't be cleared away")),
        };
        let previous = self.previous()?;
        let Some((folder, newest)) =
            previous.and_then(|(f, all)| Some((f, all.into_iter().next()?)))
        else {
            // It stays where it is. The next boot has a previous root.
            tracing::warn!(
                "{path} isn't kept any more, but there is no previous root to put it in."
            );
            return Ok(());
        };
        let moves = self.moves()?;
        let mut note = Note {
            version: 1,
            kind: Kind::Clear,
            user: person.name.clone(),
            uid: person.uid,
            path: path.to_string(),
            step: Stage::Noted,
            started: self.clock.now().to_string(),
            root: newest.name.clone(),
            stopped: false,
            listed: false,
            id: disk::fresh_id().or_say(|| "No random number can be read".into())?,
        };
        note.save(&moves, job.steps)?;
        let say = || format!("{path} can't be cleared away");
        let old = roots::open(&folder, &newest.name).or_say(say)?;
        let desk = self.desk(&old, &note.id)?;
        let to = disk::own_folder(&desk, "files", 0o700).or_say(say)?;
        let skip = rules_below(&list, path);
        let mut copier = Copier::new(job, skip, path.to_string());
        if !copier.copy(from.as_fd(), to.as_fd())? {
            return Err(Error::failed(format!(
                "{path} can't be cleared away, because something keeps changing it. The next boot tries again."
            )));
        }
        job.steps.at(Step::Clearing).or_say(say)?;
        self.sync(&old)?;
        note.advance(Stage::Copied, &moves, job.steps)?;
        self.finish_clearing(person, path, &mut note, &moves, job)
    }

    /// The list as it will be when every move is done. Files that are on their way are in persistent storage before their
    /// folder has a rule, and must not be cleared away because of that.
    fn list_to_be(&self, person: &Person) -> Result<List> {
        let mut list = self.list(person)?;
        for note in notes::all(&self.moves()?)? {
            if note.kind == Kind::Keep && note.user == person.name && note.uid == person.uid {
                list.folders.extend(note.path());
            }
        }
        Ok(list)
    }

    fn resume_clearing(
        &self,
        person: &Person,
        path: &HomePath,
        note: &mut Note,
        moves: &OwnedFd,
        job: Job<'_>,
    ) -> Result<()> {
        let old = self
            .old_roots()?
            .and_then(|folder| roots::open(&folder, &note.root).ok());
        if self.list_to_be(person)?.keeps(path) {
            // Its owner has kept it again since the clearing went wrong. What is in persistent storage now is theirs. If some
            // of it was removed already, it is complete in the previous root, under **Cleared away**.
            if let Some(old) = old {
                self.clean_desk(&old, &note.id);
            }
            return note.remove(moves);
        }
        match (note.step, old) {
            // Nothing has left persistent storage yet, so clearing starts over with the newest root.
            (Stage::Noted, old) => {
                if let Some(old) = old {
                    self.clean_desk(&old, &note.id);
                }
                note.remove(moves)
            }
            (Stage::Copied, None) => note.remove(moves),
            _ => self.finish_clearing(person, path, note, moves, job),
        }
    }

    /// From the complete copy to the end. The files leave persistent storage last.
    fn finish_clearing(
        &self,
        person: &Person,
        path: &HomePath,
        note: &mut Note,
        moves: &OwnedFd,
        job: Job<'_>,
    ) -> Result<()> {
        let say = || format!("{path} can't be cleared away");
        if note.step == Stage::Copied {
            let old = self
                .old_roots()?
                .ok_or(Errno::NOENT)
                .and_then(|folder| roots::open(&folder, &note.root))
                .or_say(say)?;
            let desk = self.desk(&old, &note.id)?;
            // Without a copy, it is in its place already.
            if disk::look(&desk, c"files").or_say(say)?.is_some() {
                self.place_cleared(person, path, &old, &desk, job)?;
            }
            self.change_marker(&old, |marker| marker.remove(&person.name, path))?;
            self.clean_desk(&old, &note.id);
            self.sync(&old)?;
            note.advance(Stage::Mounted, moves, job.steps)?;
            job.steps.at(Step::Cleared).or_say(say)?;
        }
        let list = self.list_to_be(person)?;
        let (folder, name) = self.storage_for(person, path, None)?;
        let name = disk::c_name(name.as_bytes()).or_say(say)?;
        disk::remove_except(&folder, &name, &rules_below(&list, path), job.steps).or_say(say)?;
        job.steps.at(Step::Removed).or_say(say)?;
        self.change_list(person, |list| list.stopped.retain(|s| !path.covers(s)))?;
        note.remove(moves)
    }

    fn place_cleared(
        &self,
        person: &Person,
        path: &HomePath,
        old: &OwnedFd,
        desk: &OwnedFd,
        job: Job<'_>,
    ) -> Result<()> {
        let say = || format!("{path} can't be cleared away");
        let owner = (person.uid, person.gid);
        let storage = self.storage(person)?;
        let (above, name) = crate::path::split(person.home.as_bytes());
        let (folder, name) = match path.split() {
            None => (
                folders_like(old, above, None, (0, 0), true).or_say(say)?,
                name,
            ),
            Some((folder, name)) => {
                let home = folders_like(old, person.home.as_bytes(), None, owner, true);
                let relative = folder.relative().as_bytes();
                let folder = home
                    .and_then(|home| folders_like(&home, relative, Some(&storage), owner, true))
                    .or_say(say)?;
                (folder, name.as_bytes())
            }
        };
        let name = disk::c_name(name).or_say(say)?;
        let was_mounted =
            Marker::read(old)?.is_some_and(|m| m.kept(&person.name).iter().any(|k| k.covers(path)));
        if was_mounted {
            // What is there was hidden under the mount: the original from before the folder was kept. Every file of it
            // is in the kept folder, unless its owner has deleted it since.
            disk::remove(&folder, &name, job.steps).or_say(say)?;
        }
        merge(
            Spot::new(desk, c"files"),
            Spot::new(&folder, &name),
            Conflict::OwnName,
            &Default::default(),
            job.steps,
        )
        .or_say(say)
    }

    /// Brings one file or folder over from the previous root. It is in the owner's repository, so it has to survive,
    /// although nothing keeps the folder it is in.
    ///
    /// An error means that not everything has arrived. The root before stays until it has.
    fn carry(&self, person: &Person, path: &HomePath, list: &List, job: Job<'_>) -> Result<()> {
        let root = self.root()?;
        if list.keeps(path) || self.marker()?.has_all(&person.name, path) {
            return Ok(());
        }
        let not_cleared = |stopped: &HomePath| {
            Error::failed(format!(
                "{path} can't be brought over completely, because {stopped} isn't cleared away yet."
            ))
        };
        // What the previous root has there is from before the folder was kept.
        if let Some(stopped) = list.stopped.iter().find(|s| s.covers(path)) {
            return Err(not_cleared(stopped));
        }
        let say = || format!("{path} can't be brought over from the previous root");
        let Some((folder, all)) = self.previous()? else {
            return Ok(());
        };
        let mut brought = Vec::new();
        for old in all {
            let old = roots::open(&folder, &old.name).or_say(say)?;
            let marker = Marker::read(&old)?.unwrap_or_default();
            // Kept folders inside this one are in persistent storage and mounted already.
            let elsewhere = list.rules().into_iter().chain(list.stopped.iter().cloned());
            let skip = Skip::new(
                elsewhere
                    .filter_map(|p| Some(path.below(&p)?.as_bytes().to_vec()))
                    .chain(marker.kept_below(&person.name, path)),
            );
            if self.carry_from(
                &old,
                &root,
                person,
                path,
                &skip,
                list.regular.contains(path),
                job,
            )? {
                brought.push(old);
            }
            // If everything had arrived in that root, its owner has deleted since what isn't there. If not, the power went
            // out before it could arrive, or something went wrong, and an older root has the rest.
            if marker.has_all(&person.name, path) {
                break;
            }
        }
        if !brought.is_empty() {
            self.sync(&root)?;
        }
        if let Some(stopped) = list.stopped.iter().find(|s| path.covers(s)) {
            return Err(not_cleared(stopped));
        }
        // It has moved on, so it isn't something that was cleared away.
        for old in brought {
            self.change_marker(&old, |marker| {
                marker.add(&person.name, path);
            })?;
        }
        Ok(())
    }

    /// Adds what one previous root has at this path. What is there already is newer and stays. Returns whether that root
    /// had anything.
    #[allow(clippy::too_many_arguments)]
    fn carry_from(
        &self,
        old: &OwnedFd,
        root: &OwnedFd,
        person: &Person,
        path: &HomePath,
        skip: &Skip,
        regular: bool,
        job: Job<'_>,
    ) -> Result<bool> {
        let say = || format!("{path} can't be brought over from the previous root");
        let Some((above, name)) = path.split() else {
            return Ok(false);
        };
        let above = above.relative().as_bytes();
        let name = disk::c_name(name.as_bytes()).or_say(say)?;
        // A root that lost power early has no home folder yet.
        let Ok(model) = person.open_home(old) else {
            return Ok(false);
        };
        let from = match disk::open_folder(&model, above, Mounts::Refuse) {
            Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => return Ok(false),
            from => from.or_say(say)?,
        };
        let Some(stat) = disk::look(&from, &name).or_say(say)? else {
            return Ok(false);
        };
        // A file rule never becomes permission to copy a directory or a link.
        if regular && !stat.is_file() {
            return Ok(false);
        }
        let id = disk::fresh_id().or_say(say)?;
        let desk = self.desk(root, &id)?;
        let result = (|| -> Result<()> {
            self.copy_to_desk(&from, &name, &stat, &desk, skip, path, job)?;
            job.steps.at(Step::Returning).or_say(say)?;
            let home = person.open_home(root)?;
            let owner = (person.uid, person.gid);
            let to = folders_like(&home, above, Some(&model), owner, false).or_say(say)?;
            merge(
                Spot::new(&desk, &name),
                Spot::new(&to, &name),
                Conflict::Leave,
                &Default::default(),
                job.steps,
            )
            .or_say(say)
        })();
        self.clean_desk(root, &id);
        result.map(|()| true)
    }

    /// Previous roots with included files that haven't all arrived in this one. They stay, whatever the days say.
    pub(crate) fn still_to_come(
        &self,
        folder: &OwnedFd,
        all: &[roots::OldRoot],
    ) -> Result<HashSet<String>> {
        let mut names = HashSet::new();
        let here = self.marker()?;
        for person in self.people_here()? {
            let list = self.list(&person)?;
            for path in list.carried.iter().filter(|p| !list.keeps(p)) {
                let mut arrived = here.has_all(&person.name, path);
                for old in all {
                    if arrived {
                        break;
                    }
                    names.insert(old.name.clone());
                    let root = roots::open(folder, &old.name)
                        .or_say(|| format!("The previous root {} can't be opened", old.name))?;
                    arrived = Marker::read(&root)?.is_some_and(|m| m.has_all(&person.name, path));
                }
            }
        }
        Ok(names)
    }

    /// Copies a file or folder with everything in it to a place where only root can see it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn copy_to_desk(
        &self,
        from: &OwnedFd,
        name: &std::ffi::CStr,
        stat: &disk::Stat,
        desk: &OwnedFd,
        skip: &Skip,
        shown: &dyn std::fmt::Display,
        job: Job<'_>,
    ) -> Result<()> {
        let say = || format!("{shown} can't be copied");
        let mut copier = Copier::new(job, skip.clone(), shown.to_string());
        if stat.is_folder() {
            let from = disk::open_folder(from, name.to_bytes(), Mounts::Refuse).or_say(say)?;
            rustix::fs::mkdirat(desk, name, Mode::from_raw_mode(0o700)).or_say(say)?;
            let to = disk::open_folder(desk, name.to_bytes(), Mounts::Refuse).or_say(say)?;
            if copier.copy(from.as_fd(), to.as_fd())? {
                return Ok(());
            }
        } else {
            let (from, to) = (from.as_fd(), desk.as_fd());
            let copied = copier.copy_one(from, to, to, name, name.to_bytes(), stat)?;
            if copied.is_some_and(|k| k.settled) {
                return Ok(());
            }
        }
        Err(Error::failed(format!(
            "{shown} changed while it was copied. Try again."
        )))
    }
}

/// Folders below this one that still have a rule. They stay in persistent storage.
fn rules_below(list: &List, path: &HomePath) -> Skip {
    Skip::new(
        list.rules()
            .iter()
            .filter_map(|rule| path.below(rule))
            .map(|below| below.as_bytes().to_vec()),
    )
}
