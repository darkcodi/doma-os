//! Writing into Firefox while it is closed, so that a crash at any moment leaves all of it or nothing.
//!
//! 1. All new files are made beside the old ones, and are on the disk. If it is full, nothing has happened.
//! 2. The memory says what this is about, with the checksum of each of them.
//! 3. Under Firefox's lock, everything is compared once more. If somebody has clicked since, it begins again.
//! 4. `prefs.js` first, then what Firefox keeps in its cache, then extensions, then the others.
//! 5. Everything is read again, and only what is there now counts as done.
//!
//! After a crash between 2 and 5, [`One::recover`] goes on or takes it back.

use super::files::stamps;
use super::folder::Folder;
use super::lock::{self, Lock};
use super::look::{One, now};
use super::memory::file_of;
use super::who::{Found, Place, Target};
use crate::error::{Failure, Result};
use doma_firefox::Key;
use doma_firefox::look::{
    Chosen, FirefoxNow, Memory, Plan, Resume, begin, checksum, resume, taken_back, written,
};
use doma_firefox::words::Sentence;
use doma_firefox_files::bookmarks_html;
use doma_firefox_files::{File as Kind, Prepared, Trouble, Wish, profiles_ini, reader};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::time::Duration;

const EXTENSIONS: &str = "extensions";
/// What Firefox remembers of its extensions from the last start.
const REMEMBERED: &str = "webext.sc.lz4";

/// Everything that a look reads.
const ALL: usize = Kind::SETTINGS.len();

/// A Firefox that waits for the lock tries it ten times a second.
const ITS_TURN: Duration = Duration::from_millis(150);

fn is_extension(name: &str) -> bool {
    name.split_once('/')
        .is_some_and(|(folder, _)| folder == EXTENSIONS)
}

/// In which order they get to their place.
fn rank(name: &str) -> usize {
    if name == Kind::Prefs.name() {
        return 0;
    }
    if is_extension(name) {
        return 1;
    }
    let at = Kind::SETTINGS.iter().position(|kind| kind.name() == name);
    2 + at.unwrap_or(ALL)
}

fn in_order<'n>(names: impl Iterator<Item = &'n String>) -> Vec<&'n String> {
    let mut names: Vec<&String> = names.collect();
    names.sort_by_key(|name| (rank(name), *name));
    names
}

/// `extensions/a@b.xpi` in the profile: the folder that it is in, and its name there.
fn within<'n>(profile: &Folder, name: &'n str) -> io::Result<(Folder, &'n str)> {
    match name.split_once('/') {
        Some((folder, name)) => Ok((profile.make(folder)?, name)),
        None => Ok((profile.again()?, name)),
    }
}

/// New files beside the old ones, by the name of their place.
struct Ready(BTreeMap<String, String>);

impl Ready {
    fn make(profile: &Folder, files: &BTreeMap<String, Vec<u8>>) -> io::Result<Ready> {
        let make = || -> io::Result<()> {
            for (name, bytes) in files {
                let (folder, name) = within(profile, name)?;
                folder.prepare(name, bytes, 0o600)?;
                folder.sync()?;
            }
            Ok(())
        };
        let names = || files.keys();
        if let Err(error) = make() {
            forget(profile, names());
            return Err(error);
        }
        let sums = files.iter();
        let sums = sums.map(|(name, bytes)| (name.clone(), checksum(bytes)));
        Ok(Ready(sums.collect()))
    }
}

/// They aren't wanted any more.
fn forget<'n>(profile: &Folder, names: impl Iterator<Item = &'n String>) {
    for name in names {
        let gone = within(profile, name).and_then(|(folder, name)| folder.forget(name));
        if let Err(error) = gone {
            tracing::warn!("{name} for Firefox can't be removed: {error}");
        }
    }
}

/// Puts them in their place.
fn put(target: &Target, names: &[&String], forgets_extensions: bool) -> io::Result<()> {
    let mut forgets = forgets_extensions;
    for whole in names {
        if forgets && rank(whole) > 0 {
            forget_extensions(target)?;
            forgets = false;
        }
        let (folder, name) = within(&target.folder, whole)?;
        if !is_extension(whole) {
            folder.put(name)?;
        } else if !folder.put_if_free(name)? {
            // Over a newer one, Firefox would take an older one without a word.
            folder.forget(name)?;
        }
        folder.sync()?;
    }
    if forgets {
        forget_extensions(target)?;
    }
    Ok(())
}

fn forget_extensions(target: &Target) -> io::Result<()> {
    match target.place.cache(&target.chosen.folder) {
        Ok(Some(cache)) => cache.remove(REMEMBERED),
        Ok(None) => Ok(()),
        // Somebody has it elsewhere. Then the new answer counts from the next version of the extension on.
        Err(error) => {
            tracing::warn!("Firefox's cache isn't where it should be: {error}");
            Ok(())
        }
    }
}

/// The checksums of what is in its place now.
fn there<'n>(
    profile: &Folder,
    names: impl Iterator<Item = &'n String>,
) -> io::Result<BTreeMap<String, String>> {
    let mut there = BTreeMap::new();
    for name in names {
        let (folder, file) = within(profile, name)?;
        if let Some(bytes) = folder.read(file, Kind::Download.most())? {
            there.insert(name.clone(), checksum(bytes));
        }
    }
    Ok(there)
}

impl One<'_> {
    fn failed(target: &Target) -> impl Fn(io::Error) -> Failure {
        let name = target.chosen.folder.clone();
        move |error| Failure::io(&name)(error)
    }

    /// Between two things that take a while: lets go of the lock after a second. Everything is compared once more before the first file gets to its
    /// place, so nothing needs the lock until then.
    pub fn may_be_waited_for(&mut self) {
        if self.lock.as_ref().is_some_and(Lock::is_old) {
            self.lock = None;
            // On a slow computer, all of this can take longer. A Firefox that waits goes first then.
            std::thread::sleep(ITS_TURN);
        }
    }

    /// Has Firefox's lock. `false`: Firefox was faster.
    fn hold(&mut self, target: &Target) -> Result<bool> {
        self.may_be_waited_for();
        if self.lock.is_some() {
            return Ok(true);
        }
        self.lock = lock::take(&target.folder).map_err(Self::failed(target))?;
        Ok(self.lock.is_some())
    }

    /// Whether nobody has written since somebody looked at it. Another [start](lock::start) alone says nothing: a Firefox that waits for the lock makes one
    /// with each try.
    fn is_as_before(target: &Target, before: &FirefoxNow) -> io::Result<bool> {
        let kinds = Kind::SETTINGS
            .into_iter()
            .chain([Kind::Bookmarks, Kind::BookmarksLog]);
        let kinds: Vec<Kind> = kinds.collect();
        let there = stamps(&target.folder, &kinds)?.into_iter();
        let there: BTreeMap<_, _> = there
            .map(|(kind, stamp)| (kind.name().to_owned(), stamp))
            .collect();
        Ok(there == before.files)
    }

    /// Which extensions still have to be fetched for this. One whose file is there already needs nothing.
    pub fn to_get(&self, target: &Target, plan: &Plan) -> Result<BTreeSet<String>> {
        let fetched = self.about.fetched;
        let mut to_get = BTreeSet::new();
        for id in plan.get.difference(&fetched.nowhere) {
            let is_kept = fetched.here.contains_key(id) && self.keeper.extension(id)?.is_some();
            if !is_kept && !Self::has_extension(target, id)? {
                to_get.insert(id.clone());
            }
        }
        Ok(to_get)
    }

    fn has_extension(target: &Target, id: &str) -> Result<bool> {
        let has = || match target.folder.folder(EXTENSIONS)? {
            Some(folder) => folder.has(&file_of(id)),
            None => Ok(false),
        };
        has().map_err(Self::failed(target))
    }

    /// Writes what this Firefox doesn't have yet. `false`: somebody has clicked meanwhile, so all of it begins again.
    pub fn step(
        &mut self,
        target: &Target,
        before: &FirefoxNow,
        plan: &Plan,
        says: &mut Vec<Sentence>,
    ) -> Result<bool> {
        let later = self.to_get(target, plan)?;
        // The step waits for none of them.
        let mut plan = plan.without(&later);
        self.looked.get = later;
        let place = self.firefox.place(&target.place, &target.chosen.folder);
        let import = bookmarks_html::name(&place);
        let seen = self.memory.seen.get(&target.chosen.folder);
        let is_ours = seen.is_some_and(|seen| seen.import.is_some());
        if plan.bookmarks.is_some()
            && import != Kind::Import.name()
            && !is_ours
            && target.folder.has(import).map_err(Self::failed(target))?
        {
            // Somebody has a file of their own there.
            plan.bookmarks = None;
            says.push(Sentence::CantCarryBookmarks);
        }
        if plan.is_empty() {
            return Ok(true);
        }

        let fetched = self.about.fetched;
        let nowhere = plan.get.intersection(&fetched.nowhere).cloned().collect();
        let searches = fetched.here.iter().filter(|(_, wants)| **wants);
        let wish = Wish {
            plan: plan.without(&nowhere),
            place,
            now: now(),
            searches: searches.map(|(id, _)| id.clone()).collect(),
        };
        let prepared = match self.prepare(target, before, &wish)? {
            Some(Ok(prepared)) => prepared,
            None => return Ok(false),
            Some(Err(why)) => {
                tracing::warn!("Nothing is written into Firefox: {why}");
                if matches!(why, Trouble::Busy | Trouble::NoReader) {
                    return Ok(true);
                }
                // The same wish would end like that each time.
                Prepared::default()
            }
        };
        let Prepared {
            contents,
            forgets_extensions,
            gone,
            left,
        } = prepared;
        let mut files: BTreeMap<String, Vec<u8>> = contents
            .into_iter()
            .map(|(kind, bytes)| match kind {
                Kind::Import => (import.into(), bytes),
                kind => (kind.name().into(), bytes),
            })
            .collect();
        if files.contains_key(Kind::Extensions.name()) {
            for id in wish.plan.get.iter() {
                if left.contains(&Key::Extension(id.clone())) || Self::has_extension(target, id)? {
                    continue;
                }
                if let Some(mut file) = self.keeper.extension(id)? {
                    let mut bytes = Vec::new();
                    file.read_to_end(&mut bytes).map_err(Failure::io(id))?;
                    files.insert(format!("{EXTENSIONS}/{}", file_of(id)), bytes);
                }
            }
        }
        self.may_be_waited_for();
        if files.is_empty() {
            // Nothing of it can be here. It is remembered, or the next look would try the same again.
            let begun = begin(&self.memory, before, &plan, BTreeMap::new());
            self.save_for(target, written(&begun, before))?;
            return Ok(true);
        }

        let ready = Ready::make(&target.folder, &files).map_err(Self::failed(target))?;
        if wish.plan.bookmarks.is_some()
            && let Some(bookmarks) = &before.bookmarks
            && let Err(failure) = self.keeper.keep_tree(&bookmarks.tree, wish.now)
        {
            forget(&target.folder, files.keys());
            return Err(failure);
        }
        let old = self.memory.clone();
        self.save(begin(&old, before, &plan, ready.0.clone()))?;
        let is_held = self.hold(target)?;
        if !is_held || !Self::is_as_before(target, before).map_err(Self::failed(target))? {
            forget(&target.folder, files.keys());
            self.save(old)?;
            self.lock = None;
            if !is_held {
                says.push(Sentence::Waits);
            }
            return Ok(!is_held);
        }
        // Before all others, or Firefox takes the file for one that another program has put there.
        for id in &gone {
            let name = format!("{EXTENSIONS}/{}", file_of(id));
            let remove = within(&target.folder, &name).and_then(|(folder, name)| {
                folder.remove(name)?;
                folder.sync()
            });
            remove.map_err(Self::failed(target))?;
        }
        let names = in_order(ready.0.keys());
        put(target, &names, forgets_extensions).map_err(Self::failed(target))?;
        if let Some(now) = self.look_again(target)? {
            self.end(target, written(&self.memory, &now))?;
        }
        Ok(true)
    }

    /// New files for the wishes. `None`: they would be made from other files than those that somebody has compared.
    fn prepare(
        &self,
        target: &Target,
        before: &FirefoxNow,
        wish: &Wish,
    ) -> Result<Option<Result<Prepared, Trouble>>> {
        if wish.plan.is_empty() {
            return Ok(Some(Ok(Prepared::default())));
        }
        let made = super::files::steady(&target.folder, &Kind::SETTINGS, |files| {
            reader::prepare(files, wish)
        });
        Ok(match made.map_err(Self::failed(target))? {
            Ok((prepared, files)) => {
                let is_same = Kind::SETTINGS
                    .iter()
                    .all(|kind| before.files.get(kind.name()) == files.get(kind));
                is_same.then_some(Ok(prepared))
            }
            Err(why) => Some(Err(why)),
        })
    }

    /// Saves the memory. If an import is over with it, its file goes: it has all bookmarks in it, and nobody needs it any more.
    pub fn save_for(&mut self, target: &Target, memory: Memory) -> Result<()> {
        let name = &target.chosen.folder;
        let imports = |memory: &Memory| {
            let seen = memory.seen.get(name);
            seen.is_some_and(|seen| seen.import.is_some())
        };
        let is_over = imports(&self.memory) && !imports(&memory);
        self.save(memory)?;
        if is_over {
            let file = bookmarks_html::name(&self.firefox.place(&target.place, name));
            let gone = target.folder.remove(file);
            gone.map_err(Self::failed(target))?;
        }
        Ok(())
    }

    /// The step is over. What is only for it goes.
    fn end(&mut self, target: &Target, memory: Memory) -> Result<()> {
        self.save_for(target, memory)?;
        // Firefox may have it again.
        self.lock = None;
        for id in self.about.fetched.here.keys() {
            if Self::has_extension(target, id)? {
                self.keeper.forget_extension(id)?;
            }
        }
        Ok(())
    }

    /// Goes on with a step that a crash has interrupted, or takes it back. Until then, half of it would look like clicks.
    pub fn recover(&mut self, target: &Target, now: FirefoxNow) -> Result<FirefoxNow> {
        let seen = self.memory.seen.get(&now.folder);
        let Some(step) = seen.and_then(|seen| seen.step.clone()) else {
            // The computer may have stopped before anybody wrote down what this is for.
            let imports = seen.is_some_and(|seen| seen.import.is_some());
            let sweep = || -> io::Result<()> {
                target.folder.sweep()?;
                if !imports {
                    target.folder.remove(Kind::Import.name())?;
                }
                match target.folder.folder(EXTENSIONS)? {
                    Some(folder) => folder.sweep(),
                    None => Ok(()),
                }
            };
            sweep().map_err(Self::failed(target))?;
            return Ok(now);
        };
        if step.ready.is_empty() {
            // The profile for a new Firefox. It is in the list, so all of it is there.
            self.save_for(target, written(&self.memory, &now))?;
            return Ok(now);
        }
        let failed = Self::failed(target);
        let found = there(&target.folder, step.ready.keys()).map_err(&failed)?;
        if let Resume::Finish(left) = resume(&step, now.start, &found)
            && self.is_ready(target, &left, &step.ready).map_err(&failed)?
        {
            if now.is_running || !self.hold(target)? {
                // It has just started, so the next look finds another start.
                return Ok(now);
            }
            tracing::info!("Doma goes on with what it was writing into Firefox");
            let names = in_order(left.iter());
            // Nobody has written down whether it mattered.
            put(target, &names, true).map_err(&failed)?;
            let Some(now) = self.look_again(target)? else {
                return Ok(now);
            };
            self.end(target, written(&self.memory, &now))?;
            return Ok(now);
        }
        tracing::info!("What Doma was writing into Firefox is taken back");
        forget(&target.folder, step.ready.keys());
        self.save_for(target, taken_back(&self.memory, &now))?;
        Ok(now)
    }

    /// Whether the rest of a step is there as it was made.
    fn is_ready(
        &self,
        target: &Target,
        left: &BTreeSet<String>,
        ready: &BTreeMap<String, String>,
    ) -> io::Result<bool> {
        for name in left {
            let (folder, file) = within(&target.folder, name)?;
            let bytes = folder.prepared(file, Kind::Download.most())?;
            if bytes.map(checksum).as_ref() != ready.get(name) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // A Firefox that was never open.

    /// Makes a profile with everything but the extensions, which need a download first. `false`: it is there now, or Firefox was faster, so all of it
    /// begins again.
    pub fn make_new(&mut self, place: &Place, now: &FirefoxNow, plan: &Plan) -> Result<bool> {
        let extensions = plan.whole.keys().filter_map(|key| match key {
            Key::Extension(id) => Some(id.clone()),
            _ => None,
        });
        let plan = plan.without(&extensions.collect());
        let name = &now.folder;
        let wish = Wish {
            plan: plan.clone(),
            place: self.firefox.place(place, name),
            now: super::look::now(),
            searches: BTreeSet::new(),
        };
        let new = match reader::new_profile(&wish) {
            Ok(new) => new,
            Err(why) => {
                tracing::warn!("Nothing is prepared for a new Firefox: {why}");
                return Ok(true);
            }
        };
        // Before the folder is made, or nobody would know whose it is after a crash.
        let mut begun = begin(&self.memory, now, &plan, BTreeMap::new());
        begun.firefox = Some(Chosen {
            folder: name.clone(),
            store: None,
        });
        self.save(begun)?;
        let import = bookmarks_html::name(&wish.place);
        let make = || -> io::Result<bool> {
            let around = place.make()?;
            let folder = around.make(name)?;
            for (kind, bytes) in &new.contents {
                let file = match kind {
                    Kind::Import => import,
                    kind => kind.name(),
                };
                folder.prepare(file, bytes, 0o600)?;
                folder.put(file)?;
            }
            folder.sync()?;
            around.sync()?;
            // Last of all, because Firefox doesn't start if it names a folder that isn't there. And never over that of a Firefox.
            let list = Kind::Profiles.name();
            around.prepare(list, &profiles_ini::write(name), 0o600)?;
            let is_ours = around.put_if_free(list)?;
            if !is_ours {
                around.forget(list)?;
            }
            around.sync()?;
            Ok(is_ours)
        };
        make().map_err(Failure::io(place.name))?;
        // The next round finds what is there now: this one, or that of a Firefox that has just started.
        Ok(false)
    }

    /// Removes the folder of a new Firefox that never got into the list, because the computer has stopped or a Firefox was faster.
    pub fn take_back_new(&mut self, found: &Found) -> Result<()> {
        let (place, own) = match found {
            Found::Nobody => return Ok(()),
            Found::Alone(place) | Found::Never(place) => (place, None),
            Found::Here(target) => (&target.place, Some(&target.chosen.folder)),
        };
        // Only these have nothing ready beside anything.
        let is_new = |(name, seen): &(&String, &doma_firefox::look::Seen)| {
            let is_new = seen.step.as_ref().is_some_and(|step| step.ready.is_empty());
            is_new && Some(*name) != own
        };
        let seen = self.memory.seen.iter().filter(is_new);
        let names: Vec<String> = seen.map(|(name, _)| name.clone()).collect();
        for name in names {
            let remove = || -> io::Result<()> {
                let Some(around) = place.folder()? else {
                    return Ok(());
                };
                around.forget(Kind::Profiles.name())?;
                match around.folder(&name)? {
                    // Somebody has opened it nevertheless.
                    Some(folder) if lock::start(&folder)?.is_some() => Ok(()),
                    Some(_) => around.remove_all(&name),
                    None => Ok(()),
                }
            };
            remove().map_err(Failure::io(&name))?;
            let mut memory = self.memory.clone();
            memory.seen.remove(&name);
            memory.firefox = memory.firefox.filter(|chosen| chosen.folder != name);
            self.save(memory)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first one says that the others count, so it has to be there before them. And Firefox takes an entry away whose file is missing.
    #[test]
    fn the_settings_come_first_and_extensions_before_their_list() {
        let names = [
            "xulstore.json",
            "extensions.json",
            "doma-bookmarks.html",
            "extensions/a@b.xpi",
            "permissions.sqlite",
            "prefs.js",
        ]
        .map(String::from);
        let order = [
            "prefs.js",
            "extensions/a@b.xpi",
            "extensions.json",
            "xulstore.json",
            "permissions.sqlite",
            "doma-bookmarks.html",
        ];
        assert_eq!(in_order(names.iter()), order);
    }
}
