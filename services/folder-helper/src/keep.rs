//! **Keep after restart**, **Stop keeping**, and the list as a whole.
//!
//! The steps are those in docs/ARCHITECTURE.md, "What survives a restart":
//!
//! 1. Write a note.
//! 2. Copy, compare, and copy again whatever changed in the meantime.
//! 3. Wait until no program has files open in the folder.
//! 4. Mount the copy in place of the original.
//! 5. Compare with the hidden original once more.
//! 6. Write the rule and remove the note.
//!
//! Until the note says that the copy is complete, nothing refers to the copy, and undoing means removing it. From then
//! on there is no way back, only forward: whatever goes wrong, the note stays, and the next boot does the rest.

use crate::copy::{Copier, Manifest};
use crate::disk::{self, Mounts, Skip};
use crate::error::{Error, Result, Say};
use crate::helper::{Helper, deep};
use crate::holders::{self, Held, Target, Watch, Woken};
use crate::job::{Cancel, Job, Phase, Report, Step, Why};
use crate::late::Late;
use crate::list::{PROFILE, always, topmost};
use crate::notes::{self, Kind, Note, Stage};
use crate::path::HomePath;
use crate::people::Person;
use crate::place::{Conflict, Spot, folders_like, merge};
use crate::roots::Marker;
use crate::views::Origin;
use rustix::fd::{AsFd, OwnedFd};
use rustix::io::Errno;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

const MANIFEST: &str = "manifest";
const FILES: &str = "files";

/// Why a folder is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wish {
    /// Somebody chose **Keep after restart** for a folder they see.
    Click,
    /// It is in the list that somebody edited. The folder may not exist yet.
    Entry,
    /// The same, but other folders of that list wait for their turn. One that is in use comes last.
    Early,
}

/// What to do about programs that use the folder while it is copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    /// There are none, because it is in a previous root.
    Nobody,
    /// Ask to close them, and wait.
    Wait,
    /// Leave the folder for later.
    Later,
}

/// Where the original of a move is.
pub(crate) enum Original<'a> {
    /// Under the mount, on the root in use. Programs may have files open in it.
    Hidden(OwnedFd),
    /// In a previous root, where nobody can change it. The marker of that root learns that the folder is kept.
    Previous {
        root: &'a OwnedFd,
        folder: Option<OwnedFd>,
    },
}

/// One folder on its way.
#[derive(Clone, Copy)]
pub(crate) struct Task<'a> {
    pub person: &'a Person,
    pub path: &'a HomePath,
    /// What is in persistent storage already, below the folder.
    pub skip: &'a Skip,
    pub job: Job<'a>,
}

impl Task<'_> {
    fn step(&self, step: Step, verb: &str) -> Result<()> {
        self.job
            .steps
            .at(step)
            .or_say(|| format!("{} can't be {verb}", self.path))
    }
}

impl Helper {
    /// Keeps a folder. Returns when every file in it is safe, which can take as long as a program has files open there.
    pub fn keep(
        &self,
        person: &Person,
        path: &HomePath,
        report: &dyn Report,
        cancel: &Arc<Cancel>,
    ) -> Result<()> {
        self.keep_as(person, path, Wish::Click, report, cancel)
    }

    fn keep_as(
        &self,
        person: &Person,
        path: &HomePath,
        wish: Wish,
        report: &dyn Report,
        cancel: &Arc<Cancel>,
    ) -> Result<()> {
        let turn = self.begin(person, path, cancel)?;
        let begin = Instant::now();
        let result = self.keep_now(person, path, wish, report, cancel);
        match &result {
            Ok(()) => tracing::info!(
                "{path} is kept. That took {:.1} s.",
                begin.elapsed().as_secs_f64()
            ),
            // Whoever sent a whole list tries it once more, with patience.
            Err(_) if wish == Wish::Early => {}
            Err(e) => tracing::warn!("{e}"),
        }
        // Whoever changed their mind in the last moment was told that it worked, so it has to.
        if turn.end() == Some(Why::Stopped) && result.is_ok() {
            let _ = self.stop_keeping(person, path);
            return Err(until_reboot(path));
        }
        result
    }

    fn keep_now(
        &self,
        person: &Person,
        path: &HomePath,
        wish: Wish,
        report: &dyn Report,
        cancel: &Cancel,
    ) -> Result<()> {
        let job = Job {
            report,
            cancel,
            steps: &*self.steps,
        };
        // Earlier moves of this folder that didn't get to their end.
        let moves = self.moves()?;
        let here = self.marker()?.id;
        let mut wish = wish;
        let mut begun = None;
        for mut note in notes::about(&moves, &person.name, path)? {
            if note.root != here {
                if note.step < Stage::Mounted && self.root_with(&note.root)?.is_none() {
                    // Its original is gone, so there is nothing to wait for. What was copied stays for whoever looks.
                    continue;
                }
                // The boot couldn't finish this. The files are in a previous root, and what is in the home folder now is
                // empty or new. Keeping only that would look as if all was well.
                note.stopped = false;
                deep(|| self.resume(&mut note, &moves, false, job))
                    .map_err(|e| self.explain(e, job))?;
                // The home folder may not even have this folder yet.
                if wish == Wish::Click {
                    wish = Wish::Entry;
                }
            } else if note.step == Stage::Noted {
                begun = Some(note);
            } else {
                note.stopped = false;
                return deep(|| self.finish_here(person, &mut note, job, wish != Wish::Early));
            }
        }
        let list = self.list(person)?;
        if let Some(top) = list.cover(path) {
            if self.is_shown(person, &top)? {
                // Its files are in persistent storage already. Without a rule it was about to be cleared.
                if !list.keeps(path) {
                    self.check_kept(person, path, wish)?;
                }
                // A folder that is kept with its parent needs no rule, unless somebody wrote one.
                if !list.keeps(path) || wish != Wish::Click {
                    self.change_list(person, |list| list.keep(path))?;
                }
                return begun.map_or(Ok(()), |note| note.remove(&moves));
            }
            if top != *path && list.keeps(&top) {
                return Err(Error::busy(format!(
                    "{top} is kept, but something went wrong when the computer started. Restart it, then try again."
                )));
            }
        }
        deep(|| self.move_in(person, path, wish, begun, job))
    }

    /// Looks at a folder that is in persistent storage, below a folder that has lost its rule.
    fn check_kept(&self, person: &Person, path: &HomePath, wish: Wish) -> Result<()> {
        let storage = self.storage(person)?;
        let folder = disk::open_folder(&storage, path.relative().as_bytes(), Mounts::Refuse);
        match folder {
            Err(Errno::NOENT) if wish != Wish::Click => {
                let relative = path.relative().as_bytes();
                disk::make_folders(&storage, relative, person.uid, person.gid)
                    .map(|_| ())
                    .or_say(|| format!("{path} can't be made"))
            }
            Err(e) => Err(self.not_a_folder(person, path, e)),
            Ok(_) => Ok(()),
        }
    }

    /// Says why a path can't be kept.
    fn not_a_folder(&self, person: &Person, path: &HomePath, e: Errno) -> Error {
        match e {
            Errno::NOENT => Error::not_found(format!("{path} doesn't exist.")),
            Errno::NOTDIR => Error::refused(format!("{path} is a file. Only folders can be kept.")),
            Errno::LOOP => Error::refused(self.about_link(person, path)),
            Errno::XDEV => Error::refused(format!(
                "{path} is on a drive of its own, so a restart doesn't touch it."
            )),
            e => Error::failed(format!(
                "{path} can't be opened: {}.",
                crate::error::reason(e)
            )),
        }
    }

    /// `~/Sample is a link. Keep the folder it leads to: ~/Real.`
    fn about_link(&self, person: &Person, path: &HomePath) -> String {
        let somewhere = format!("{path} goes through a link. Keep the folder it leads to instead.");
        let Ok(home) = self.root().and_then(|root| person.open_home(root)) else {
            return somewhere;
        };
        // Find the first part that is a link. This is only for the message, so nothing is opened through it.
        let mut at = String::new();
        for name in path.relative().split('/') {
            let folder = disk::open_folder(&home, at.as_bytes(), Mounts::Refuse);
            let link = if at.is_empty() {
                name.to_string()
            } else {
                format!("{at}/{name}")
            };
            let target = folder.and_then(|folder| rustix::fs::readlinkat(folder, name, Vec::new()));
            if let Ok(target) = target {
                let Ok(target) = target.into_string() else {
                    return somewhere;
                };
                let absolute = match target.strip_prefix('/') {
                    Some(rest) => rest.to_string(),
                    None if at.is_empty() => format!("{}/{target}", person.home),
                    None => format!("{}/{at}/{target}", person.home),
                };
                let inside = absolute
                    .strip_prefix(&format!("{}/", person.home))
                    .and_then(|rest| HomePath::parse(&format!("~/{rest}")).ok());
                return match inside {
                    Some(real) => {
                        format!("~/{link} is a link. Keep the folder it leads to: {real}.")
                    }
                    None => format!("~/{link} is a link that leads outside your home folder."),
                };
            }
            at = link;
        }
        somewhere
    }

    /// Folders below this one that are in persistent storage already. Their files stay where they are.
    fn stored_below(&self, person: &Person, path: &HomePath) -> Result<Skip> {
        let mut skip = Vec::new();
        for stored in topmost(&self.list(person)?.stored()) {
            if let Some(below) = path.below(&stored)
                && self.is_shown(person, &stored)?
            {
                skip.push(below.as_bytes().to_vec());
            }
        }
        Ok(Skip::new(skip))
    }

    /// Opens a folder that is about to be kept, and makes sure that this person may have it.
    fn open_new(&self, person: &Person, path: &HomePath) -> Result<OwnedFd> {
        let home = person.open_home(self.root()?)?;
        let folder = disk::open_folder(&home, path.relative().as_bytes(), Mounts::Refuse)
            .map_err(|e| self.not_a_folder(person, path, e))?;
        let stat = disk::stat_open(&folder).or_say(|| format!("{path} can't be read"))?;
        if stat.uid != person.uid {
            return Err(Error::denied(format!(
                "{path} belongs to somebody else, so it can't be kept. Make it yours first."
            )));
        }
        Ok(folder)
    }

    fn new_note(&self, person: &Person, path: &HomePath, wish: Wish) -> Result<Note> {
        Ok(Note {
            version: 1,
            kind: Kind::Keep,
            user: person.name.clone(),
            uid: person.uid,
            path: path.to_string(),
            step: Stage::Noted,
            started: self.clock.now().to_string(),
            root: self.marker()?.id,
            stopped: false,
            listed: wish != Wish::Click,
            id: disk::fresh_id().or_say(|| "No random number can be read".into())?,
        })
    }

    /// `begun` is a note about this very move, from an attempt that hadn't copied everything.
    fn move_in(
        &self,
        person: &Person,
        path: &HomePath,
        wish: Wish,
        begun: Option<Note>,
        job: Job<'_>,
    ) -> Result<()> {
        let moves = self.moves()?;
        if wish != Wish::Click {
            self.make_missing(person, path)?;
        }
        let folder = match self.open_new(person, path) {
            Ok(folder) => folder,
            Err(e) => {
                if let Some(note) = begun {
                    note.remove(&moves)?;
                }
                return Err(e);
            }
        };
        let skip = self.stored_below(person, path)?;
        let mut note = match begun {
            Some(mut note) => {
                notes::remove_copy(&moves, &note.id);
                note.listed &= wish != Wish::Click;
                note
            }
            None => self.new_note(person, path, wish)?,
        };
        let task = Task {
            person,
            path,
            skip: &skip,
            job,
        };
        let used = match wish {
            Wish::Early => Use::Later,
            _ => Use::Wait,
        };
        let copied = self.copy_in(task, &folder, &mut note, &moves, used);
        let manifest = match copied {
            Ok(manifest) => manifest,
            Err(e) if note.step == Stage::Noted => {
                let why = job.cancel.why();
                let is_listed = wish != Wish::Click && why.is_none();
                if why == Some(Why::Interrupted) || is_listed {
                    // The owner still wants it. The next boot starts over from the original. Without the note, the folder
                    // would be gone by then, and the list would bring back an empty one.
                    notes::remove_copy(&moves, &note.id);
                } else if let Err(e) = note.remove(&moves) {
                    // It would only keep the folder after all.
                    tracing::error!("{e}");
                }
                return Err(e);
            }
            Err(e) => return Err(safe_but_unfinished(e)),
        };
        let wait = wish != Wish::Early;
        self.finish(task, &mut note, Original::Hidden(folder), manifest, wait)
            .map_err(|e| self.explain(e, job))
    }

    /// Makes a folder of the list that isn't there. If it was kept before, it looks as it did then.
    fn make_missing(&self, person: &Person, path: &HomePath) -> Result<()> {
        let home = person.open_home(self.root()?)?;
        let there = disk::open_folder(&home, path.relative().as_bytes(), Mounts::Refuse);
        if there.is_err_and(|e| e == Errno::NOENT) {
            let (storage, owner) = (self.storage(person)?, (person.uid, person.gid));
            let relative = path.relative().as_bytes();
            folders_like(&home, relative, Some(&storage), owner, false)
                .or_say(|| format!("{path} can't be made"))?;
        }
        Ok(())
    }

    /// An error after the copy was complete. The owner has to know that nothing is lost and what happens next.
    fn explain(&self, e: Error, job: Job<'_>) -> Error {
        match job.cancel.why() {
            Some(_) => e,
            None => safe_but_unfinished(e),
        }
    }

    /// Steps 1 to 3. When this returns, the complete copy is on the disk and the note says so.
    pub(crate) fn copy_in(
        &self,
        task: Task<'_>,
        folder: &OwnedFd,
        note: &mut Note,
        moves: &OwnedFd,
        used: Use,
    ) -> Result<Manifest> {
        let Task {
            person, path, job, ..
        } = task;
        note.save(moves, job.steps)?;
        task.step(Step::Noted, "kept")?;
        let copy = disk::own_folder(moves, &note.id, 0o700)
            .and_then(|own| disk::own_folder(own, FILES, 0o700))
            .or_say(|| format!("{path} can't be copied"))?;
        let mut copier =
            Copier::new(job, task.skip.clone(), path.to_string()).reporting(path.to_string());
        copier.measure(folder.as_fd())?;
        copier.copy(folder.as_fd(), copy.as_fd())?;

        let mut absolute = format!("/{}", person.home);
        if !path.is_home() {
            absolute = format!("{absolute}/{}", path.relative());
        }
        let origin = match used {
            Use::Nobody => None,
            _ => origin(path, folder)?,
        };
        let mut waiting = Waiting::new(path, job);
        let mut rounds = 0;
        loop {
            let held = if used == Use::Nobody {
                Held::default()
            } else {
                let place = Some(absolute.clone().into_bytes());
                waiting.look(&Target::new(copier.inodes(), place).at(origin.clone()))?
            };
            if !held.is_empty() {
                if used == Use::Later {
                    return Err(Error::busy(format!(
                        "{path} is in use by {}.",
                        held.names()
                    )));
                }
                copier.doubt(&held.inodes);
                if waiting.wait(&held)? == Woken::Cancelled {
                    return Err(self.cancelled(path, job));
                }
                continue;
            }
            // Nobody has anything open, so this usually finds nothing to do. A program that saves again and again can
            // go on for ever, and step 5 catches what it saves in the last moment.
            if copier.round(folder.as_fd(), copy.as_fd())? || rounds >= 3 {
                break;
            }
            rounds += 1;
        }
        task.step(Step::Checked, "kept")?;
        if job.cancel.why().is_some() {
            return Err(self.cancelled(path, job));
        }
        if used != Use::Nobody {
            self.still_there(person, path, folder)?;
        }

        let own = disk::open_folder(moves, note.id.as_bytes(), Mounts::Refuse)
            .or_say(|| format!("{path} can't be copied"))?;
        disk::write_whole(&own, MANIFEST, &copier.manifest.to_bytes(), job.steps)
            .or_say(|| format!("{path} can't be copied"))?;
        // The note must never be ahead of the files.
        self.sync(moves)?;
        note.advance(Stage::Copied, moves, job.steps)?;
        task.step(Step::Copied, "kept")?;
        Ok(copier.manifest)
    }

    fn cancelled(&self, path: &HomePath, job: Job<'_>) -> Error {
        match job.cancel.why() {
            Some(Why::Interrupted) => not_yet(path),
            _ => Error::refused(format!("{path} isn't kept. Nothing was changed.")),
        }
    }

    /// Opens the folder at this path, and makes sure that it is still the one that was copied.
    fn still_there(&self, person: &Person, path: &HomePath, copied: &OwnedFd) -> Result<OwnedFd> {
        let home = person.open_home(self.root()?)?;
        let copied = disk::stat_open(copied).or_say(|| format!("{path} can't be read"))?;
        disk::open_folder(&home, path.relative().as_bytes(), Mounts::Refuse)
            .ok()
            .filter(|now| disk::stat_open(now).is_ok_and(|now| now.same_place(&copied)))
            .ok_or_else(|| {
                Error::refused(format!(
                    "{path} was moved or removed while it was copied, so it isn't kept."
                ))
            })
    }

    /// Steps 4 to 6, from wherever the note says that they are.
    ///
    /// `wait` says whether to wait for programs that still write to a hidden original. Without it, the note stays for
    /// the next boot.
    pub(crate) fn finish(
        &self,
        task: Task<'_>,
        note: &mut Note,
        original: Original<'_>,
        mut manifest: Manifest,
        wait: bool,
    ) -> Result<()> {
        let Task {
            person, path, job, ..
        } = task;
        let step = |step| task.step(step, "put in place");
        let moves = self.moves()?;
        job.report
            .moving(&path.to_string(), Phase::Switching, 0, 0, "");
        if note.step == Stage::Copied {
            let root = self.root()?;
            let used = match &original {
                Original::Hidden(_) => &root,
                Original::Previous { root, .. } => root,
            };
            self.place(task, note, &moves, &manifest, used)?;
            self.sync(&moves)?;
            step(Step::Placed)?;
            self.change_marker(used, |marker| {
                marker.add(&person.name, path);
            })?;
            note.advance(Stage::Mounted, &moves, job.steps)?;
            step(Step::Switching)?;
        }
        if let Original::Hidden(folder) = &original
            && !self.is_shown(person, path)?
        {
            let place = self.still_there(person, path, folder)?;
            self.mount(person, path, &place)?;
            step(Step::Mounted)?;
        }
        if note.step == Stage::Mounted {
            let (folder, patience) = match &original {
                Original::Hidden(folder) if wait => (Some(folder), Some(Patience::Wait)),
                Original::Hidden(folder) => (Some(folder), Some(Patience::Leave)),
                Original::Previous { folder, .. } => (folder.as_ref(), None),
            };
            if let Some(folder) = folder
                && !self.catch_up(task, note, folder, &mut manifest, patience)?
            {
                // Only this boot knows which program still writes to the original. The next one compares again.
                self.write_rule(person, path, note)?;
                return Err(match note.stopped {
                    true => until_reboot(path),
                    false => Error::refused(format!(
                        "{path} is kept, but a program still has files open in it. Restart the computer to finish."
                    )),
                });
            }
            self.sync(&moves)?;
            note.advance(Stage::Compared, &moves, job.steps)?;
            step(Step::Compared)?;
        }
        self.write_rule(person, path, note)?;
        step(Step::Listed)?;
        note.remove(&moves)?;
        step(Step::Finished)
    }

    /// Step 6, or its opposite if the owner has changed their mind meanwhile.
    fn write_rule(&self, person: &Person, path: &HomePath, note: &Note) -> Result<()> {
        self.change_list(person, |list| match note.stopped {
            true => list.stop(path),
            false => list.keep(path),
        })
        .map(|_| ())
    }

    /// Gives the copy its final place in persistent storage.
    fn place(
        &self,
        task: Task<'_>,
        note: &Note,
        moves: &OwnedFd,
        manifest: &Manifest,
        root: &OwnedFd,
    ) -> Result<()> {
        let Task {
            person, path, job, ..
        } = task;
        let say = || format!("{path} can't be put in place");
        let own = disk::open_folder(moves, note.id.as_bytes(), Mounts::Refuse).or_say(say)?;
        // The folders on the way look as they did in the root that had the original.
        let home = person.open_home(root).ok();
        let (folder, name) = self.storage_for(person, path, home.as_ref())?;
        let name = disk::c_name(name.as_bytes()).or_say(say)?;
        merge(
            Spot::new(&own, c"files"),
            Spot::new(&folder, &name),
            Conflict::OwnName,
            manifest,
            job.steps,
        )
        .or_say(say)
    }

    /// Shows the kept copy in place of this folder, and makes sure that it is there and nowhere else.
    pub(crate) fn mount(&self, person: &Person, path: &HomePath, place: &OwnedFd) -> Result<()> {
        let say = || format!("{path} can't be mounted");
        let kept = disk::open_folder(
            self.storage(person)?,
            path.relative().as_bytes(),
            Mounts::Refuse,
        )
        .or_say(say)?;
        let mounted = self
            .mounter
            .mount(kept.as_fd(), place.as_fd())
            .or_say(say)?;
        if self.is_shown(person, path)? {
            return Ok(());
        }
        // Somebody renamed the folder in the very moment between the last look and the mount.
        self.mounter.unmount(mounted).or_say(say)?;
        Err(Error::failed(format!(
            "{path} was moved while it was put in place."
        )))
    }

    /// Step 5. Returns `false` if a program still has files of the original open and nobody waits for it.
    /// `patience` is `None` for an original that no program can reach.
    fn catch_up(
        &self,
        task: Task<'_>,
        note: &mut Note,
        original: &OwnedFd,
        manifest: &mut Manifest,
        patience: Option<Patience>,
    ) -> Result<bool> {
        let Task {
            person, path, job, ..
        } = task;
        let say = || format!("{path} can't be compared once more");
        let moves = self.moves()?;
        let desk = disk::open_folder(&moves, note.id.as_bytes(), Mounts::Refuse)
            .and_then(|own| disk::own_folder(own, "late", 0o700))
            .or_say(say)?;
        let kept = disk::open_folder(
            self.storage(person)?,
            path.relative().as_bytes(),
            Mounts::Refuse,
        )
        .or_say(say)?;
        let mut waiting = Waiting::new(path, job);
        let mut doubted: HashSet<u64> = HashSet::new();
        let origin = match patience {
            Some(_) => origin(path, original)?,
            None => None,
        };
        // Whether nobody had anything open any more when this last looked. Only a comparison that began after that can be
        // the last one: a program can save a file and end between the comparison and the look for programs. Nobody can
        // come in later, because the way there is hidden.
        let mut is_free = patience.is_none();
        // From here on, stopping only means not to wait any longer. A late file is brought over in any case.
        let calm = Cancel::new().or_say(say)?;
        loop {
            let mut late = Late {
                job: Job {
                    cancel: &calm,
                    ..job
                },
                original,
                kept: &kept,
                desk: &desk,
                manifest,
                skip: task.skip,
                shown: path.to_string(),
                owner: (person.uid, person.gid),
            };
            let found = late.look()?;
            let inodes = found.inodes.clone();
            let count = late.apply(found.late)?;
            if is_free && count == 0 {
                return Ok(true);
            }
            if let Some(patience) = patience {
                let held = waiting.look(&Target::new(inodes, None).at(origin.clone()))?;
                is_free = held.is_empty();
                if !is_free {
                    if patience == Patience::Leave {
                        return Ok(false);
                    }
                    doubted.extend(held.inodes.iter().map(|i| i.1));
                    if waiting.wait(&held)? == Woken::Cancelled {
                        if job.cancel.why() == Some(Why::Stopped) {
                            note.stopped = true;
                            note.save(&moves, job.steps)?;
                        }
                        return Ok(false);
                    }
                    continue;
                }
            }
            for known in manifest.0.values_mut() {
                if !known.stat.is_folder() && doubted.contains(&known.stat.inode) {
                    known.settled = false;
                }
            }
            doubted.clear();
        }
    }

    /// Reads what a move had copied before it was interrupted.
    pub(crate) fn read_manifest(&self, note: &Note) -> Result<Manifest> {
        let moves = self.moves()?;
        let name = format!("{}/{MANIFEST}", note.id);
        let text = disk::read_whole(&moves, &name, 1 << 32)
            .or_say(|| format!("What was copied of {} can't be read", note.path))?;
        text.and_then(|text| Manifest::from_bytes(&text))
            .ok_or_else(|| {
                Error::failed(format!(
                    "What was copied of {} is damaged. The copy is in {}.",
                    note.path,
                    self.places
                        .persistent
                        .join("doma/moves")
                        .join(&note.id)
                        .display()
                ))
            })
    }

    /// Finishes a move whose original is on the root in use, after the helper ended in the middle.
    fn finish_here(
        &self,
        person: &Person,
        note: &mut Note,
        job: Job<'_>,
        wait: bool,
    ) -> Result<()> {
        let path = note.path()?;
        if note.step == Stage::Compared {
            self.write_rule(person, &path, note)?;
            return note.remove(&self.moves()?);
        }
        let manifest = self.read_manifest(note)?;
        let folder = self.hidden(person, &path)?;
        let skip = self.stored_below(person, &path)?;
        let task = Task {
            person,
            path: &path,
            skip: &skip,
            job,
        };
        self.finish(task, note, Original::Hidden(folder), manifest, wait)
            .map_err(|e| self.explain(e, job))
    }

    /// Opens the original under the mount.
    ///
    /// The mount hides it from every path, but not from a second view of the root that has no mounts in it.
    fn hidden(&self, person: &Person, path: &HomePath) -> Result<OwnedFd> {
        let say = || format!("The original of {path} can't be opened");
        let root = self.root()?;
        let bare = self.mounter.without_mounts(root.as_fd()).or_say(say)?;
        let home = person.open_home(&bare)?;
        disk::open_folder(&home, path.relative().as_bytes(), Mounts::Refuse).or_say(say)
    }

    /// Goes on with moves that the helper left in the middle when it ended in this boot. Those that hadn't got far wait
    /// for the next boot, because starting over needs somebody who listens.
    pub fn go_on(&self) {
        let work = || -> Result<()> {
            let here = self.marker()?.id;
            let moves = self.moves()?;
            for note in notes::all(&moves)? {
                if note.kind != Kind::Keep || note.root != here {
                    continue;
                }
                match self.go_on_with(&note, &moves) {
                    Ok(true) => tracing::info!("Finished keeping {}", note.path),
                    Ok(false) => {}
                    Err(e) => tracing::warn!("{} waits for the next restart: {e}", note.path),
                }
            }
            Ok(())
        };
        if let Err(e) = work() {
            tracing::error!("Interrupted moves can't be finished: {e}");
        }
    }

    /// Returns whether the move is finished now.
    fn go_on_with(&self, note: &Note, moves: &OwnedFd) -> Result<bool> {
        let person = self.person_of(note)?;
        let cancel = Arc::new(Cancel::new().or_say(|| "Too many files are open".into())?);
        // Requests are answered already. If one of them is about this folder, the note is its own or it has seen to it.
        let Ok(_turn) = self.begin(&person, &note.path()?, &cancel) else {
            return Ok(false);
        };
        let Some(mut note) = notes::all(moves)?.into_iter().find(|n| n.id == note.id) else {
            return Ok(false);
        };
        if note.step == Stage::Noted {
            notes::remove_copy(moves, &note.id);
            return Ok(false);
        }
        let job = Job {
            report: &crate::job::Quiet,
            cancel: &cancel,
            steps: &*self.steps,
        };
        deep(|| self.finish_here(&person, &mut note, job, false)).map(|()| true)
    }

    /// Whose move this is. The name alone isn't enough, because an account can be made again.
    pub(crate) fn person_of(&self, note: &Note) -> Result<Person> {
        crate::people::all(&self.root()?)?
            .into_iter()
            .find(|p| p.name == note.user && p.uid == note.uid)
            .ok_or_else(|| Error::denied(format!("There is no user {} here any more.", note.user)))
    }

    /// Takes away the rule of a folder. It stays as it is until the next boot, which clears it away.
    pub fn stop_keeping(&self, person: &Person, path: &HomePath) -> Result<()> {
        let own = always().into_iter().find(|own| own.covers(path));
        if let Some(own) = own
            && !self.list(person)?.folders.contains(path)
        {
            return Err(Error::refused(if own.to_string() == PROFILE {
                "Doma's own profile is in this folder, so it is always kept."
            } else {
                "What Doma remembers about this computer is in this folder, so it is always kept."
            }));
        }
        if self.stop_move(person, path) {
            return Ok(());
        }
        // A move that waits for the next boot.
        let moves = self.moves()?;
        let mut waited = false;
        for mut note in notes::about(&moves, &person.name, path)? {
            waited = true;
            if note.step == Stage::Noted {
                note.remove(&moves)?;
            } else {
                note.stopped = true;
                note.save(&moves, &*self.steps)?;
            }
        }
        let list = self.list(person)?;
        if !list.folders.contains(path) {
            if waited {
                return Ok(());
            }
            let parent = list.rules().into_iter().find(|rule| rule.covers(path));
            return Err(match parent {
                Some(parent) => Error::refused(format!(
                    "{path} is kept with {parent}. Stop keeping {parent}, or leave it."
                )),
                None => Error::not_found(format!("{path} isn't kept.")),
            });
        }
        self.change_list(person, |list| list.stop(path)).map(|_| ())
    }

    /// Makes the list say exactly this. New folders are moved, and missing ones are stopped.
    pub fn set_list(
        &self,
        person: &Person,
        paths: &[HomePath],
        report: &dyn Report,
        cancel: &Arc<Cancel>,
    ) -> Result<()> {
        // The profile is kept anyway, and has no entry.
        let own = HomePath::parse(PROFILE)?;
        let mut wanted: Vec<HomePath> = Vec::new();
        for path in paths {
            if *path != own && !wanted.contains(path) {
                wanted.push(path.clone());
            }
        }
        let mut new = wanted.clone();
        new.sort_by_key(|p| p.relative().matches('/').count());
        let present = self.list(person)?.folders;
        let mut problems: Vec<Error> = Vec::new();
        new.retain(|p| !present.contains(p));
        if let Err(e) = self.announce(person, &new) {
            problems.push(e);
        }
        // First what is gained, then what is lost: a folder that moves to its parent's rule must never be without one.
        // A folder in use holds up only itself, so it waits until all others are done.
        let mut waiting = Vec::new();
        let mut left = new.iter();
        for path in left.by_ref() {
            match self.keep_as(person, path, Wish::Early, report, cancel) {
                Ok(()) => {}
                // There is something left to do, so once more, and with patience.
                Err(e) if cancel.why().is_none() && self.is_noted(person, path)? => {
                    tracing::info!("{e} The other folders go first.");
                    waiting.push(path);
                }
                Err(e) => problems.push(e),
            }
            if cancel.why().is_some() {
                break;
            }
        }
        let mut waiting = waiting.into_iter().chain(left);
        while cancel.why().is_none()
            && let Some(path) = waiting.next()
        {
            if let Err(e) = self.keep_as(person, path, Wish::Entry, report, cancel) {
                problems.push(e);
            }
        }
        problems.extend(waiting.map(not_yet));
        // Folders that this list doesn't have any more, and those that an earlier list wanted and that never came to it.
        let mut lost: Vec<HomePath> = present;
        for note in notes::all(&self.moves()?)? {
            if note.kind == Kind::Keep && note.user == person.name && note.listed {
                lost.extend(note.path());
            }
        }
        for path in each_once(lost).iter().filter(|p| !wanted.contains(p)) {
            if let Err(e) = self.stop_keeping(person, path) {
                problems.push(e);
            }
        }
        self.change_list(person, |list| {
            let place = |p: &HomePath| wanted.iter().position(|w| w == p);
            list.folders.sort_by_key(|p| place(p).unwrap_or(usize::MAX));
        })?;
        match problems.len() {
            0 => Ok(()),
            1 => Err(problems.remove(0)),
            _ => Err(Error {
                code: problems[0].code,
                message: problems
                    .iter()
                    .map(|p| p.message.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            }),
        }
    }

    /// Writes a note about every new folder of a list before the first one moves. If the computer restarts in the middle,
    /// the next boot finishes them all. A folder that isn't there yet is made for that: a program can save something in it
    /// long before its turn comes.
    fn announce(&self, person: &Person, new: &[HomePath]) -> Result<()> {
        let (list, moves) = (self.list(person)?, self.moves()?);
        let mut notes = Vec::new();
        for path in topmost(new) {
            let is_kept = match list.cover(&path) {
                Some(top) => self.is_shown(person, &top)?,
                None => false,
            };
            if is_kept || self.is_noted(person, &path)? {
                continue;
            }
            // A folder that can't be kept gets its message when its turn comes.
            let there = self.make_missing(person, &path);
            if there.and_then(|()| self.open_new(person, &path)).is_err() {
                continue;
            }
            notes.push(self.new_note(person, &path, Wish::Entry)?);
        }
        Note::save_all(&notes, &moves, &*self.steps)
    }

    fn is_noted(&self, person: &Person, path: &HomePath) -> Result<bool> {
        Ok(!notes::about(&self.moves()?, &person.name, path)?.is_empty())
    }

    /// Remembers which files outside of kept folders come along to the next boot.
    pub fn set_carried(&self, person: &Person, paths: Vec<HomePath>) -> Result<()> {
        if let Some(home) = paths.iter().find(|p| p.is_home()) {
            return Err(Error::refused(format!(
                "{home} is the whole home folder. Keep it instead."
            )));
        }
        // An older profile service knows only its own part of the list.
        self.change_list(person, |list| {
            list.carried = paths;
            list.carried.extend(list.regular.clone());
        })
        .map(|_| ())
    }

    pub fn set_carried_files(
        &self,
        person: &Person,
        mut paths: Vec<HomePath>,
        regular: Vec<HomePath>,
    ) -> Result<()> {
        if paths.iter().chain(&regular).any(HomePath::is_home) {
            return Err(Error::refused("Choose a file inside Home."));
        }
        paths.extend(regular.iter().cloned());
        self.change_list(person, |list| {
            list.carried = paths;
            list.regular = regular;
        })
        .map(|_| ())
    }

    /// Whether the marker is about the boot that is going on. If not, the root wasn't replaced this time.
    pub(crate) fn is_this_boot(&self, marker: &Marker) -> bool {
        marker.boot == self.clock.boot()
    }

    /// Whether something is still to be done with the files of this root.
    pub(crate) fn is_needed(&self, marker: Option<&Marker>, name: &str) -> Result<bool> {
        Ok(notes::all(&self.moves()?)?
            .iter()
            .any(|note| match note.kind {
                Kind::Keep => marker.is_some_and(|m| m.id == note.root),
                Kind::Clear => note.root == name,
            }))
    }
}

/// What to do about programs that have files of a hidden original open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Patience {
    Wait,
    Leave,
}

/// Leaves out repetitions, and keeps the order.
fn each_once(paths: Vec<HomePath>) -> Vec<HomePath> {
    let mut once: Vec<HomePath> = Vec::new();
    for path in paths {
        if !once.contains(&path) {
            once.push(path);
        }
    }
    once
}

/// Where this folder is on its file system, for finding containers that have it mounted.
fn origin(path: &HomePath, folder: &OwnedFd) -> Result<Option<Origin>> {
    Origin::of(folder).or_say(|| format!("It isn't known where {path} is mounted"))
}

fn not_yet(path: &HomePath) -> Error {
    Error::refused(format!(
        "{path} isn't kept yet. Restart the computer to finish it."
    ))
}

fn until_reboot(path: &HomePath) -> Error {
    Error::refused(format!(
        "{path} isn't kept. It stays as it is until the next restart."
    ))
}

fn safe_but_unfinished(e: Error) -> Error {
    Error {
        code: e.code,
        message: format!(
            "{} Every file is safe. Restart the computer, and Doma finishes this.",
            e.message
        ),
    }
}

/// Asks the owner to close programs, and sleeps until something changes.
struct Waiting<'a> {
    path: String,
    job: Job<'a>,
    watch: Option<Watch>,
    said: String,
    said_names: String,
}

impl<'a> Waiting<'a> {
    fn new(path: &HomePath, job: Job<'a>) -> Self {
        Waiting {
            path: path.to_string(),
            job,
            watch: None,
            said: String::new(),
            said_names: String::new(),
        }
    }

    fn look(&self, target: &Target) -> Result<Held> {
        holders::find(target).or_say(|| "Open files can't be looked up".into())
    }

    fn wait(&mut self, held: &Held) -> Result<Woken> {
        let say = || format!("{} can't be watched", self.path);
        let names = held.names();
        if names != self.said_names {
            tracing::info!("{} has to wait for open files of {names}.", self.path);
            self.said_names = names;
        }
        let entries = held.entries();
        if entries != self.said {
            self.job
                .report
                .moving(&self.path, Phase::Waiting, 0, 0, &entries);
            self.said = entries;
        }
        let watch = match &mut self.watch {
            Some(watch) => watch,
            none => none.insert(Watch::new().or_say(say)?),
        };
        watch.wait(held, self.job.cancel).or_say(say)
    }
}
