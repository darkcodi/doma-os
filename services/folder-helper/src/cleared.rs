//! **Cleared away**: temporary files of earlier boots, until their days are over.

use crate::disk::{self, MAX_DEPTH, Mounts, Skip};
use crate::error::{Error, Result, Say};
use crate::helper::{Helper, deep, lock};
use crate::job::{Cancel, Job, Quiet, Step};
use crate::list::{CLEARED_DAYS, List, topmost};
use crate::notes::{self, Kind};
use crate::path::{self, HomePath, Rel};
use crate::people::Person;
use crate::place::{Spot, place_with_own_name};
use crate::protected::Protected;
use crate::roots::{self, Marker};
use doma_bus::types::Cleared;
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::fs::Mode;
use rustix::io::Errno;
use std::collections::HashSet;

/// The most that fits into one answer on the bus with some room to spare.
const MOST_ENTRIES: usize = 20_000;

/// Something in a previous root, named by an ID that came back from outside.
struct Found {
    /// The root it is in.
    root: OwnedFd,
    /// The home folder in that root.
    home: OwnedFd,
    /// Its path in the home folder.
    relative: Rel,
    /// What was only mounted there.
    kept: Vec<HomePath>,
}

impl Found {
    /// What is kept below this, as paths below it.
    fn skip(&self) -> Skip {
        Skip::new(kept_below(&self.kept, &self.relative))
    }
}

fn kept_below(kept: &[HomePath], relative: &[u8]) -> Vec<Rel> {
    kept.iter()
        .filter_map(|k| {
            let k = k.relative().as_bytes();
            if relative.is_empty() {
                return (!k.is_empty()).then(|| k.to_vec());
            }
            Some(k.strip_prefix(relative)?.strip_prefix(b"/")?.to_vec())
        })
        .collect()
}

/// Whether one of these folders is this path or above it.
fn is_kept(kept: &[HomePath], relative: &[u8]) -> bool {
    kept.iter().any(|k| {
        let k = k.relative().as_bytes();
        k.is_empty()
            || relative == k
            || relative
                .strip_prefix(k)
                .is_some_and(|rest| rest.starts_with(b"/"))
    })
}

impl Helper {
    /// What earlier boots cleared from this folder, the newest first.
    pub fn cleared(&self, person: &Person, folder: &HomePath) -> Result<Vec<Cleared>> {
        deep(|| self.cleared_in(person, folder))
    }

    fn cleared_in(&self, person: &Person, folder: &HomePath) -> Result<Vec<Cleared>> {
        let days = self.list(person)?.cleared_days;
        let Some((all, roots)) = self.previous()? else {
            return Ok(Vec::new());
        };
        let say = || "What was cleared away can't be read".to_string();
        let mut cleared = Vec::new();
        for old in roots {
            let root = roots::open(&all, &old.name).or_say(say)?;
            let kept = self.kept_there(person, &root)?;
            let relative = folder.relative().as_bytes();
            // The folder may not have existed then, or not belong to this person.
            let Ok(home) = person.open_home(&root) else {
                continue;
            };
            let Ok(there) = disk::open_folder(&home, relative, Mounts::Refuse) else {
                continue;
            };
            if is_kept(&kept, relative) || disk::stat_open(&there).or_say(say)?.uid != person.uid {
                continue;
            }
            for name in disk::names(&there).or_say(say)? {
                let relative = path::join(relative, name.to_bytes());
                let Some(stat) = disk::look(&there, &name).or_say(say)? else {
                    continue;
                };
                if is_kept(&kept, &relative) {
                    continue;
                }
                let mut size = stat.size;
                if stat.is_folder() {
                    let skip = Skip::new(kept_below(&kept, &relative));
                    let mut weight = Weight::default();
                    weigh(there.as_fd(), &name, &mut Rel::new(), &skip, &mut weight, 0);
                    // A folder that only led to a kept one had nothing to clear.
                    if weight.files == 0 && skip.is_below(b"") {
                        continue;
                    }
                    size = weight.size;
                }
                if cleared.len() == MOST_ENTRIES {
                    tracing::warn!("{folder} has more cleared files than one answer can hold.");
                    return Ok(cleared);
                }
                cleared.push(Cleared {
                    id: format!("{}/{}", old.name, path::encode(&relative)),
                    path: format!("~/{}", String::from_utf8_lossy(&relative)),
                    folder: stat.is_folder(),
                    size,
                    cleared: old.replaced.to_string(),
                    until: old.until(days).to_string(),
                });
            }
        }
        Ok(cleared)
    }

    /// Folders whose files aren't really in this root: they were mounted there, or a move still needs the original.
    fn kept_there(&self, person: &Person, root: &OwnedFd) -> Result<Vec<HomePath>> {
        let Some(marker) = Marker::read(root)? else {
            return Ok(Vec::new());
        };
        let mut kept = marker.kept(&person.name);
        for note in notes::all(&self.moves()?)? {
            if note.kind == Kind::Keep && note.user == person.name && note.root == marker.id {
                kept.push(note.path()?);
            }
        }
        Ok(topmost(&kept))
    }

    /// Takes an ID apart. It comes from outside, so it can say anything.
    fn find(&self, person: &Person, id: &str) -> Result<Found> {
        let gone = || Error::not_found("This isn't there any more. Its days may be over.");
        let bad = || Error::refused("This isn't something that was cleared away.");
        let (name, relative) = id.split_once('/').ok_or_else(bad)?;
        let relative = path::decode(relative)
            .filter(|r| path::is_plain(r))
            .ok_or_else(bad)?;
        let (all, roots) = self.previous()?.ok_or_else(gone)?;
        // Only what the list of roots has, whatever else the name could mean.
        let old = roots.iter().find(|r| r.name == name).ok_or_else(gone)?;
        let root =
            roots::open(&all, &old.name).or_say(|| "The previous root can't be opened".into())?;
        let kept = self.kept_there(person, &root)?;
        if is_kept(&kept, &relative) {
            return Err(gone());
        }
        let home = person.open_home(&root).map_err(|_| gone())?;
        Ok(Found {
            root,
            home,
            relative,
            kept,
        })
    }

    /// Refuses what is protected, for a program that asks without a click.
    pub fn needs_no_click(&self, person: &Person, id: &str, protected: &Protected) -> Result<()> {
        let found = self.find(person, id)?;
        let home = person.open_home(self.root()?)?;
        if protected.touches(person, &[&home, &found.home], &found.relative) {
            return Err(Error::denied("Only a click can allow that."));
        }
        Ok(())
    }

    /// Puts something back where it was, and returns where it is now. A file that is there already stays: the one that
    /// comes back gets a name of its own.
    pub fn bring_back(&self, person: &Person, id: &str) -> Result<String> {
        deep(|| {
            let _erasing = lock(&self.erasing);
            self.bring_back_now(person, id)
        })
    }

    fn bring_back_now(&self, person: &Person, id: &str) -> Result<String> {
        let found = self.find(person, id)?;
        let shown = format!("~/{}", String::from_utf8_lossy(&found.relative));
        let say = || format!("{shown} can't be brought back");
        let cancel = Cancel::new().or_say(say)?;
        let job = Job {
            report: &Quiet,
            cancel: &cancel,
            steps: &*self.steps,
        };
        let (above, name) = path::split(&found.relative);
        let name = disk::c_name(name).or_say(say)?;
        let not_there = || Error::not_found(format!("{shown} isn't there any more."));
        let from = match disk::open_folder(&found.home, above, Mounts::Refuse) {
            Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => return Err(not_there()),
            other => other.or_say(say)?,
        };
        let stat = disk::look(&from, &name)
            .or_say(say)?
            .ok_or_else(not_there)?;

        // Where it goes. A kept folder is used directly and not through its mount: a file can only get its final name
        // in one step from a place on the same mount.
        let root = self.root()?;
        let list = self.list(person)?;
        let cover = match std::str::from_utf8(&found.relative) {
            Ok(text) => HomePath::parse(&format!("~/{text}"))
                .ok()
                .and_then(|path| list.cover(&path)),
            Err(_) => topmost(&list.stored())
                .into_iter()
                .find(|top| is_kept(std::slice::from_ref(top), &found.relative)),
        };
        let kept = match &cover {
            Some(top) => self.is_shown(person, top)?,
            None => false,
        };
        let id = disk::fresh_id().or_say(say)?;
        let moves = self.moves()?;
        let (top, desk) = if kept {
            let desk = disk::own_folder(&moves, &id, 0o700).or_say(say)?;
            (self.storage(person)?, desk)
        } else {
            (person.open_home(&root)?, self.desk(&root, &id)?)
        };
        let result = self
            .copy_to_desk(&from, &name, &stat, &desk, &found.skip(), &shown, job)
            .and_then(|()| {
                job.steps.at(Step::Returning).or_say(say)?;
                put_back(&top, &desk, &found, &name).or_say(say)
            })
            .and_then(|place| {
                self.sync(&top)?;
                job.steps.at(Step::Returned).or_say(say)?;
                Ok(place)
            });
        if kept {
            notes::remove_copy(&moves, &id);
        } else {
            self.clean_desk(&root, &id);
        }
        let place = result?;
        // It is back and on the disk, so this one has done its duty.
        if let Err(e) = disk::remove_except(&from, &name, &found.skip(), job.steps) {
            tracing::warn!("{shown} is back, but can't be removed from the previous root: {e}");
        }
        Ok(format!("~/{}", String::from_utf8_lossy(&place)))
    }

    /// Removes these for good.
    pub fn erase(&self, person: &Person, ids: &[String]) -> Result<()> {
        // All of them have to make sense before the first one goes.
        for id in ids {
            match self.find(person, id) {
                Err(e) if e.code != crate::error::Code::NotFound => return Err(e),
                _ => {}
            }
        }
        deep(|| {
            let _erasing = lock(&self.erasing);
            for id in ids {
                let Ok(found) = self.find(person, id) else {
                    continue;
                };
                let (above, name) = path::split(&found.relative);
                let say = || {
                    let shown = String::from_utf8_lossy(&found.relative).into_owned();
                    format!("~/{shown} can't be erased")
                };
                let folder = match disk::open_folder(&found.home, above, Mounts::Refuse) {
                    Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => continue,
                    other => other.or_say(say)?,
                };
                let name = disk::c_name(name).or_say(say)?;
                disk::remove_except(&folder, &name, &found.skip(), &*self.steps).or_say(say)?;
                self.sync(&found.root)?;
            }
            Ok(())
        })
    }

    /// Sets how many days cleared files stay, and erases those whose days are over.
    pub fn tidy(&self, person: &Person, days: u32) -> Result<()> {
        self.change_list(person, |list| list.cleared_days = days)?;
        self.tidy_up()
    }

    /// Erases what is due by the number of days that is set. For a timer, because a computer can run for weeks.
    pub fn tidy_up(&self) -> Result<()> {
        deep(|| self.erase_old_roots())
    }

    /// Erases the previous roots whose days are over. If several people have lists, the longest time counts, because a
    /// root holds the files of all of them.
    pub(crate) fn erase_old_roots(&self) -> Result<()> {
        let _erasing = lock(&self.erasing);
        let folders = self.folders()?;
        let mut days = Vec::new();
        for user in List::users(&folders)? {
            days.extend(List::read(&folders, &user)?.map(|list| list.cleared_days));
        }
        let days = days.into_iter().max().unwrap_or(CLEARED_DAYS);
        let Some((all, roots)) = self.previous()? else {
            return Ok(());
        };
        let needed = self.still_to_come(&all, &roots)?;
        let mut problem = None;
        for old in roots.iter().filter(|r| r.is_due(days)) {
            if needed.contains(&old.name) {
                tracing::warn!(
                    "The previous root {} stays, because included files haven't arrived from it yet.",
                    old.name
                );
                continue;
            }
            if let Err(e) = self.erase_root(&all, &old.name) {
                tracing::error!("{e}");
                problem.get_or_insert(e);
            }
        }
        problem.map_or(Ok(()), Err)
    }

    fn erase_root(&self, all: &OwnedFd, name: &str) -> Result<()> {
        let say = || format!("The previous root {name} can't be erased");
        let root = roots::open(all, name).or_say(say)?;
        let marker = Marker::read(&root)?;
        if self.is_needed(marker.as_ref(), name)? {
            tracing::warn!("The previous root {name} stays, because a move still needs it.");
            return Ok(());
        }
        drop(root);
        let c = disk::c_name(name.as_bytes()).or_say(say)?;
        match crate::btrfs::remove_subvolume(all.as_fd(), &c) {
            Ok(()) => {}
            // Not a subvolume, or one with others in it, such as those that systemd makes for containers.
            Err(e) => {
                tracing::debug!(
                    "{name} can't be removed at once ({e}), so its files go one by one"
                );
                disk::remove(all, &c, &*self.steps).or_say(say)?;
            }
        }
        tracing::info!("Erased the previous root {name}");
        Ok(())
    }
}

#[derive(Default)]
struct Weight {
    size: u64,
    /// Everything that isn't a folder, and every folder that doesn't only lead to a kept one.
    files: u64,
    /// Files with several names count once.
    seen: HashSet<(disk::Device, u64)>,
}

/// Adds up a folder. What can't be read doesn't count, because this is only for a list.
fn weigh(
    folder: BorrowedFd<'_>,
    name: &std::ffi::CStr,
    at: &mut Rel,
    skip: &Skip,
    weight: &mut Weight,
    depth: usize,
) {
    let Ok(inner) = disk::open_folder(folder, name.to_bytes(), Mounts::Refuse) else {
        return;
    };
    for name in disk::names(&inner).unwrap_or_default() {
        let mut relative = path::join(at, name.to_bytes());
        if skip.has(&relative) {
            continue;
        }
        let Ok(stat) = disk::stat(&inner, &name) else {
            continue;
        };
        if stat.is_folder() {
            if !skip.is_below(&relative) {
                weight.files += 1;
            }
            if depth < MAX_DEPTH {
                weigh(inner.as_fd(), &name, &mut relative, skip, weight, depth + 1);
            }
            continue;
        }
        weight.files += 1;
        if stat.links == 1 || weight.seen.insert((stat.device, stat.inode)) {
            weight.size += stat.size;
        }
    }
}

/// Gives something on the desk its place below `top`. Folders on the way that are missing come back with it, in the
/// same step. Returns the path below `top`.
fn put_back(
    top: &OwnedFd,
    desk: &OwnedFd,
    found: &Found,
    name: &std::ffi::CStr,
) -> rustix::io::Result<Rel> {
    let parts: Vec<&[u8]> = found.relative.split(|b| *b == b'/').collect();
    // The deepest folder on the way that is there.
    let mut folder = disk::open_folder(top, b"", Mounts::Refuse)?;
    let mut place = Rel::new();
    let mut there = 0;
    for part in &parts[..parts.len() - 1] {
        match disk::open_folder(&folder, part, Mounts::Refuse) {
            Ok(inner) => {
                folder = inner;
                place = path::join(&place, part);
                there += 1;
            }
            // Missing, or something else has the name now: a file, a link, or a drive that is mounted there.
            Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP | Errno::XDEV) => break,
            Err(e) => return Err(e),
        }
    }
    let missing = &parts[there..parts.len() - 1];
    // Build the missing folders on the desk, with the file in the innermost one.
    let mut inner = disk::own_folder(desk, "way", 0o700)?;
    let mut model = place.clone();
    let mut made = Vec::new();
    for part in missing {
        let c = disk::c_name(part)?;
        rustix::fs::mkdirat(&inner, &*c, Mode::from_raw_mode(0o700))?;
        inner = disk::open_folder(&inner, part, Mounts::Refuse)?;
        model = path::join(&model, part);
        made.push((model.clone(), inner.try_clone().map_err(disk::errno)?));
    }
    disk::rename_new(desk, name, &inner, name)?;
    for (model, folder) in made.iter().rev() {
        let model = disk::open_folder(&found.home, model, Mounts::Refuse)?;
        let stat = disk::stat_open(&model)?;
        crate::meta::copy(
            crate::meta::Thing::Open(model.as_fd()),
            crate::meta::Thing::Open(folder.as_fd()),
            &stat,
        )?;
    }
    let way = disk::open_folder(desk, b"way", Mounts::Refuse)?;
    let first = disk::c_name(missing.first().copied().unwrap_or(name.to_bytes()))?;
    let new_name = match disk::rename_new(&way, &first, &folder, &first) {
        Ok(()) => first,
        Err(Errno::EXIST) => place_with_own_name(Spot::new(&way, &first), folder.as_fd(), &first)?,
        Err(e) => return Err(e),
    };
    place = path::join(&place, new_name.to_bytes());
    for part in missing.iter().skip(1) {
        place = path::join(&place, part);
    }
    if !missing.is_empty() {
        place = path::join(&place, name.to_bytes());
    }
    Ok(place)
}
