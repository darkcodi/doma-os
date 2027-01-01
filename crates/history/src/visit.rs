//! Going to another version and coming back (docs/ARCHITECTURE.md, "Going back and forth").
//!
//! The branch never moves on a visit. Three of Doma's own names say which version it is, where Return leads and which
//! files were put into the folder.

use crate::answers;
use crate::disk::Disk;
use crate::error::{Error, Result};
use crate::firefox::{self, Texts};
use crate::layers::{self, LOCK, Layer, Layers};
use crate::parts::{Address, take};
use crate::protected;
use crate::repository::{Repository, Turn, refs};
use crate::step::Step;
use crate::tree::{Entry, Kind, Name, Store, Tree};
use crate::versions::{UNCOMMITTED, may_be_missing};
use doma_bus::types::{Reach, Visit};
use doma_profile::{Activation, Difference, Scope, Setup, differences, setting_for};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Whether a setting goes along in time.
///
/// The setup does: apps, services, shortcuts, looks. What is about the owner and this computer stays as it is today:
/// folders to keep, entries of included files, Wi-Fi, the account, Git, how long versions stay. An old, shorter time
/// for keeping versions would otherwise delete the newer ones.
pub(crate) fn travels(key: &str) -> bool {
    let of_the_owner = |setting: &str| {
        key.strip_prefix(setting)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    if of_the_owner("keep") || of_the_owner("files") {
        return false;
    }
    setting_for(key).is_none_or(|setting| setting.scope == Scope::System)
}

/// Whether a file goes along. Hardware settings, secrets, files from the home folder, the photo beside the name, what apps may do, which
/// files are protected, bookmarks and everything about other computers don't. The other choices in Firefox do. `own` are
/// [settings files with a name of Firefox](Layers::own).
fn file_travels(name: &Name, computer: Option<&str>, own: &BTreeSet<Name>) -> bool {
    if matches!(name.as_str(), Some("installation" | "hardware.toml")) {
        return false;
    }
    let is_of_owner = is_beside(name) && !own.contains(name);
    if is_of_owner || layers::is_file_of_owner(name) || layers::is_secret(name) {
        return false;
    }
    match layers::computer_of(name) {
        Some(of) => Some(of.as_str()) == computer && *name != Layer::Hardware(of).entry(),
        None => true,
    }
}

/// What Doma itself writes about the owner beside `doma.toml`. An older Doma doesn't know all of these.
fn is_beside(name: &Name) -> bool {
    layers::is_photo(name)
        || layers::is_answers(name)
        || layers::is_protected(name)
        || layers::is_bookmarks(name)
}

/// Where the folder is after a visit began or ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Arrived {
    /// The version in the folder now.
    pub version: String,
    /// What was uncommitted became this version, which stays on this computer.
    pub saved: Option<String>,
    /// What changed on this computer. Settings that need no build have to be applied, and the rest built.
    pub differences: Vec<Difference>,
    /// Something the owner should know.
    pub notes: Vec<String>,
}

impl Turn<'_> {
    /// The profile of a version as it would be in this folder: the setup from `version`, everything else from `now`.
    ///
    /// While somebody is in the middle of editing a file, nobody can say what today's settings are. Then those of
    /// `last` count, the state before that edit. Without them, a folder that is kept today would be cleared away.
    pub(crate) fn place(
        &self,
        store: &Store,
        version: &Tree,
        now: &Tree,
        last: &Tree,
    ) -> Result<Tree> {
        let computer = self.computer();
        let (there, here) = (Layers::of(store, version)?, Layers::of(store, now)?);
        let own: BTreeSet<Name> = there.own.union(&here.own).cloned().collect();
        let travels = |name: &Name| file_travels(name, computer, &own);
        let mut tree: Tree = version
            .iter()
            .filter(|(name, _)| travels(name))
            .chain(now.iter().filter(|(name, _)| !travels(name)))
            .map(|(name, entry)| (name.clone(), entry.clone()))
            .collect();
        for name in version.keys().chain(now.keys()) {
            if layers::is_firefox(name) && travels(name) && !own.contains(name) {
                self.switches_of_today(store, &mut tree, name, now)?;
            }
        }

        let last = if here.unreadable.is_empty() {
            Layers::default()
        } else {
            Layers::of(store, last)?
        };
        let mut own = vec![Layer::All];
        own.extend(computer.map(|name| Layer::Computer(name.into())));
        for layer in own {
            let entry = layer.entry();
            let here = if here.unreadable.contains(&entry) {
                &last
            } else {
                &here
            };
            if there.unreadable.contains(&entry) || here.unreadable.contains(&entry) {
                continue;
            }
            for (name, text) in stay(&there, here, &layer)? {
                if text.trim().is_empty() {
                    tree.remove(&name);
                    continue;
                }
                let kind = tree.get(&name).map_or(Kind::File, |e| e.kind);
                let id = store.write(text.as_bytes())?;
                tree.insert(name, Entry { kind, id });
            }
        }
        self.keep_named(store, &mut tree, &[now])?;
        Ok(tree)
    }

    /// Whether Doma takes something along from Firefox at all is no part of the setup that travels.
    fn switches_of_today(
        &self,
        store: &Store,
        tree: &mut Tree,
        name: &Name,
        now: &Tree,
    ) -> Result<()> {
        let text = |entry: Option<&Entry>| match entry {
            Some(entry) if entry.kind != Kind::Link => store.text(name, entry),
            _ => Ok(String::new()),
        };
        let there = tree.get(name);
        let Some(text) = firefox::with_switches_of(&text(now.get(name))?, &text(there)?) else {
            return Ok(());
        };
        let kind = there.map_or(Kind::File, |entry| entry.kind);
        if text.is_empty() {
            tree.remove(name);
        } else if kind != Kind::Link {
            let id = store.write(text.as_bytes())?;
            tree.insert(name.clone(), Entry { kind, id });
        }
        Ok(())
    }

    /// The files as they are, with all their contents in `store`, and what the folder is compared with.
    pub(crate) fn whole_disk(&self, store: &Store) -> Result<(Tree, Disk)> {
        let base = self.base(store)?;
        let mut disk = self.disk(&base)?;
        let new: Vec<Name> = crate::tree::differing(&base, &disk.tree)
            .map(|(name, _, _)| name.clone())
            .collect();
        disk.store(store, new.iter())?;
        Ok((base, disk))
    }

    /// What going from one state of the folder to another changes on this computer.
    pub(crate) fn on_the_way(
        &self,
        store: &Store,
        from: &Tree,
        to: &Tree,
    ) -> Result<Vec<Difference>> {
        self.changes_on(store, from, to, &|name| {
            firefox::between(store, name, from, to)
        })
    }

    /// The same for a visit, or the way back from one. Firefox keeps more then.
    fn on_the_visit(&self, store: &Store, from: &Tree, to: &Tree) -> Result<Vec<Difference>> {
        self.changes_on(store, from, to, &|name| {
            firefox::on_a_visit(store, name, from, to)
        })
    }

    fn changes_on(
        &self,
        store: &Store,
        from: &Tree,
        to: &Tree,
        in_firefox: &dyn Fn(&Name) -> Vec<Difference>,
    ) -> Result<Vec<Difference>> {
        let (Ok(before), Ok(after)) = (self.load(store, from)?, self.load(store, to)?) else {
            return Ok(Vec::new());
        };
        let mut found = differences(self.setup(&before), self.setup(&after));
        let mut names: Vec<&Name> = from.keys().chain(to.keys()).collect();
        names.sort();
        names.dedup();
        let is_here = |name: &Name| {
            layers::computer_of(name).is_none_or(|of| Some(of.as_str()) == self.computer())
        };
        for name in names.into_iter().filter(|name| is_here(name)) {
            if from.get(name) == to.get(name) {
                continue;
            }
            match () {
                () if layers::is_protected(name) => {
                    found.extend(protected::difference(store, name, from, to));
                }
                () if layers::is_answers(name) => {
                    found.extend(answers::differences(store, name, from, to));
                }
                () if layers::is_firefox(name) => {
                    let (from, to) = (Layers::of(store, from)?, Layers::of(store, to)?);
                    if !from.own.contains(name) && !to.own.contains(name) {
                        found.extend(in_firefox(name));
                    }
                }
                () => {}
            }
        }
        // What could do harm comes first, the build before everything else.
        found.sort_by_key(|one| (one.key != "build", !one.sensitive));
        let lock = Name::from(LOCK);
        if from.get(&lock) != to.get(&lock) {
            found.push(Difference {
                key: "lock".into(),
                text: match direction(store, from, to)? {
                    Direction::Older => "Earlier versions of the system and your apps",
                    _ => "Newer versions of the system and your apps",
                }
                .into(),
                activation: Activation::Rebuild,
                sensitive: false,
                computers: Vec::new(),
            });
        }
        Ok(found)
    }
}

/// Files of `there` in which the settings that stay are those of `here`. Files that need no change aren't in the list.
fn stay(there: &Layers, here: &Layers, layer: &Layer) -> Result<BTreeMap<Name, String>> {
    let (old, new) = (there.parts(layer), here.parts(layer));
    let staying = |(address, _): &(&&Address, &layers::Place)| !travels(&address.key());
    let mut texts: BTreeMap<Name, String> = BTreeMap::new();
    let mut put = |file: &Name, from: &str, address: &Address| -> Result<()> {
        let text = texts
            .get(file)
            .map_or_else(|| there.text(file), String::as_str);
        let text = take(text, from, [address]).ok_or_else(|| Error::NotAlone(file.to_string()))?;
        texts.insert(file.clone(), text);
        Ok(())
    };
    let differs = |address: &&&Address| {
        let value = |parts: &BTreeMap<&Address, layers::Place>| -> Option<Json> {
            parts.get(**address).map(|(_, v)| (*v).clone())
        };
        value(&old) != value(&new)
    };
    for (address, (file, _)) in old.iter().filter(staying).filter(|(a, _)| differs(a)) {
        if !new.contains_key(*address) {
            put(file, "", address)?;
        }
    }
    let entry = layer.entry();
    for (address, (file, _)) in new.iter().filter(staying).filter(|(a, _)| differs(a)) {
        let place = match old.get(*address) {
            Some((place, _)) => *place,
            // The file it is in today, or the first one of the layer if that version has no such file.
            None if there
                .files
                .get(layer)
                .is_some_and(|files| files.contains(file)) =>
            {
                *file
            }
            None => &entry,
        };
        put(place, here.text(file), address)?;
    }
    Ok(texts)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Older,
    Same,
    Newer,
}

/// Whether the locked versions in `to` are older or newer than those in `from`.
fn direction(store: &Store, from: &Tree, to: &Tree) -> Result<Direction> {
    let lock = Name::from(LOCK);
    let read = |tree: &Tree| -> Result<String> {
        match tree.get(&lock) {
            Some(entry) => store.text(&lock, entry),
            None => Ok(String::new()),
        }
    };
    Ok(compare_locks(&read(from)?, &read(to)?))
}

/// Doma decides, then nixpkgs, then whatever else is in there: the newest change of any input.
pub(crate) fn compare_locks(from: &str, to: &str) -> Direction {
    let times = |lock: &str| -> Option<[i64; 3]> {
        let lock: Json = serde_json::from_str(lock).ok()?;
        let nodes = lock.get("nodes")?.as_object()?;
        let time = |node: &Json| node.get("locked")?.get("lastModified")?.as_i64();
        let of = |name: &str| nodes.get(name).and_then(time).unwrap_or(0);
        let newest = nodes.values().filter_map(time).max().unwrap_or(0);
        Some([of("doma"), of("nixpkgs"), newest])
    };
    match times(to).cmp(&times(from)) {
        std::cmp::Ordering::Less => Direction::Older,
        std::cmp::Ordering::Equal => Direction::Same,
        std::cmp::Ordering::Greater => Direction::Newer,
    }
}

/// Apps on both sides, which get other versions with an older lock.
fn older_apps(from: &Setup, to: &Setup) -> Vec<String> {
    let apps = to.software.apps.iter();
    apps.filter(|app| from.software.apps.contains(app))
        .cloned()
        .collect()
}

impl Repository {
    /// What going to a version would change on this computer. Changes nothing.
    ///
    /// `older_apps` holds every app that could become older, because the version has earlier packages. Which of them
    /// really do is known to whoever can look into both systems.
    pub fn compare(&self, version: &str) -> Result<Visit> {
        let turn = self.turn()?;
        let store = turn.passing()?;
        let id = turn.find(version)?;
        let (base, disk) = turn.whole_disk(&store)?;
        let there = store.historical(&id)?;
        turn.load(&store, &there)?.map_err(Error::broken_version)?;
        let placed = turn.place(&store, &there, &disk.tree, &base)?;
        let after = turn.load(&store, &placed)?.map_err(Error::broken_version)?;

        let differences = turn.on_the_visit(&store, &disk.tree, &placed)?;
        let build = differences.iter().any(may_be_missing);
        let older = direction(&store, &disk.tree, &placed)? == Direction::Older;
        let before = turn.load(&store, &disk.tree)?.ok();
        let older_apps = match (&before, older) {
            (Some(before), true) => older_apps(turn.setup(before), turn.setup(&after)),
            _ => Vec::new(),
        };
        let local = turn
            .list(refs::LOCAL)?
            .into_values()
            .any(|local| local == id);
        let reach = if build {
            Reach::Build
        } else {
            Reach::RightAway
        };
        Ok(Visit {
            version: turn.shown(turn.commit_of(&id)?, turn.current()?.as_ref(), local, reach),
            differences,
            older_apps,
            // It knows nothing of systems.
            leaves_doma_keys: false,
            restart: None,
        })
    }

    /// The files about Firefox as [`Repository::visit`] would put them there. `None`: this leads back to where the visit began, and that is the text of
    /// today and not that of a version.
    pub fn firefox_on_a_visit(&self, version: &str) -> Result<Option<Texts>> {
        let turn = self.turn()?;
        let id = turn.find(version)?;
        if turn.commit_at(refs::RETURN)?.as_ref() == Some(&id) {
            return Ok(None);
        }
        let store = turn.passing()?;
        let (base, disk) = turn.whole_disk(&store)?;
        let placed = turn.place(&store, &store.historical(&id)?, &disk.tree, &base)?;
        Ok(Some(Texts::of(&store, &placed, turn.computer())))
    }

    /// Writes the profile as it would be after going to a version into an empty folder, so that its system can be built
    /// before anything changes. Files from the home folder aren't part of a system and stay out.
    pub fn lay_out(&self, version: &str, folder: &Path) -> Result<()> {
        let turn = self.turn()?;
        let store = turn.passing()?;
        let there = store.historical(&turn.find(version)?)?;
        let (base, disk) = turn.whole_disk(&store)?;
        let placed = turn.place(&store, &there, &disk.tree, &base)?;
        turn.load(&store, &placed)?.map_err(Error::broken_version)?;
        crate::setups::write_out(&store, &placed, folder)
    }

    /// Goes to a version: puts its profile into the folder, as far as it concerns this computer.
    ///
    /// Commits, files from the home folder, hardware settings, secrets, the lists of kept folders and included files, and
    /// everything about other computers stay as they are. Uncommitted changes become a version of their own first. On a
    /// visit, this goes on to the next version, and [`Repository::end_visit`] still leads to where it began.
    pub fn visit(&self, version: &str) -> Result<Arrived> {
        let turn = self.turn()?;
        turn.nothing_under_way()?;
        let id = turn.find(version)?;
        let head = turn
            .head()?
            .ok_or_else(|| Error::NoSuchVersion(version.into()))?;
        let visited = turn.commit_at(refs::VISITED)?;
        let start = turn.commit_at(refs::RETURN)?;
        if visited.is_some() && start.as_ref() == Some(&id) {
            return self.go_back(&turn);
        }
        let store = turn.lasting()?;
        let (base, disk) = turn.whole_disk(&store)?;
        if visited.is_none() && id == head && disk.tree == base {
            return Ok(Arrived {
                version: id.to_string(),
                saved: None,
                differences: Vec::new(),
                notes: Vec::new(),
            });
        }
        let there = store.historical(&id)?;
        // Said with the names of the files in that version, before anything is put together.
        turn.load(&store, &there)?.map_err(Error::broken_version)?;
        let placed = turn.place(&store, &there, &disk.tree, &base)?;
        turn.load(&store, &placed)?.map_err(Error::broken_version)?;

        let (saved, step) = if disk.tree == base {
            (None, Step::default())
        } else {
            let parent = visited.as_ref().unwrap_or(&head);
            let (saved, step) = turn.save_local(&store, &disk.tree, Some(parent), UNCOMMITTED)?;
            (Some(saved), step)
        };
        let back = start.clone().or_else(|| saved.clone()).unwrap_or(head);
        let placed_id = store.write_tree(&placed)?;
        let step = step
            .files(&disk.tree, &placed)
            .point(refs::VISITED, visited, Some(id.clone()))
            .point(refs::RETURN, start, Some(back))
            .point(refs::PLACED, turn.resolve(refs::PLACED)?, Some(placed_id));
        let differences = turn.on_the_visit(&store, &disk.tree, &placed)?;
        turn.run(&store, &disk, &step)?;
        Ok(Arrived {
            version: id.to_string(),
            saved: saved.map(|id| id.to_string()),
            differences,
            notes: Vec::new(),
        })
    }

    /// Ends the visit: back to where it began, uncommitted changes included.
    ///
    /// This also works for a Doma that is too old to read the profile it returns to.
    pub fn end_visit(&self) -> Result<Arrived> {
        let turn = self.turn()?;
        turn.nothing_under_way()?;
        self.go_back(&turn)
    }

    fn go_back(&self, turn: &Turn) -> Result<Arrived> {
        let (Some(visited), Some(start)) = (
            turn.commit_at(refs::VISITED)?,
            turn.commit_at(refs::RETURN)?,
        ) else {
            return Err(Error::NotVisiting);
        };
        let store = turn.lasting()?;
        let (base, disk) = turn.whole_disk(&store)?;
        let there = store.historical(&start)?;
        let mut notes = Vec::new();
        let (mut saved, mut step) = (None, Step::default());
        let target = if disk.tree == base {
            // Byte for byte what was here before.
            there.clone()
        } else {
            // Kept folders, secrets and files from the home folder may have changed since. Those changes stay.
            let mut target = turn.place(&store, &there, &disk.tree, &base)?;
            // An older Doma has begun this visit, and it has taken a file along that it doesn't know. Nobody has deleted it.
            for (name, entry) in there.iter().filter(|(name, _)| is_beside(name)) {
                if !base.contains_key(name) && !disk.tree.contains_key(name) {
                    target.insert(name.clone(), entry.clone());
                }
            }
            if turn.place(&store, &base, &disk.tree, &base)? != disk.tree {
                let (id, save) =
                    turn.save_local(&store, &disk.tree, Some(&visited), UNCOMMITTED)?;
                (saved, step) = (Some(id.to_string()), save);
                notes.push(
                    "What you changed during the visit is a version of its own in History.".into(),
                );
            }
            target
        };
        // Those changes are uncommitted again, so they aren't a version any more.
        let local = format!("{}{start}", refs::LOCAL);
        if target == there
            && let Some(id) = turn.resolve(&local)?
        {
            step = step.point(local, Some(id), None);
        }
        let step = step
            .files(&disk.tree, &target)
            .point(refs::VISITED, Some(visited), None)
            .point(refs::RETURN, Some(start.clone()), None)
            .point(refs::PLACED, turn.resolve(refs::PLACED)?, None);
        let differences = turn.on_the_visit(&store, &disk.tree, &target)?;
        turn.run(&store, &disk, &step)?;
        Ok(Arrived {
            version: turn.head()?.unwrap_or(start).to_string(),
            saved,
            differences,
            notes,
        })
    }

    /// Makes the visited version the current one, as a new version on top of all others. Returns it.
    ///
    /// What was uncommitted before the visit stays on the timeline. What changed since is uncommitted.
    pub fn keep_version(&self) -> Result<String> {
        let turn = self.turn()?;
        turn.nothing_under_way()?;
        let visited = turn.commit_at(refs::VISITED)?.ok_or(Error::NotVisiting)?;
        let branch = turn.branch()?;
        let head = turn.head()?.ok_or(Error::NotVisiting)?;
        let store = turn.lasting()?;
        let last = store.historical(&head)?;
        let new = turn.place(&store, &store.historical(&visited)?, &last, &last)?;
        turn.load(&store, &new)?.map_err(Error::broken_version)?;
        let mut step = Step::default()
            .point(refs::VISITED, Some(visited.clone()), None)
            .point(refs::RETURN, turn.commit_at(refs::RETURN)?, None)
            .point(refs::PLACED, turn.resolve(refs::PLACED)?, None);
        let mut kept = head.clone();
        if new != last {
            let message = turn.commit_of(&visited)?.message;
            let first = message.lines().next().unwrap_or_default();
            let tree = store.write_tree(&new)?;
            let message = format!("Back to \"{first}\"");
            kept = turn.write_commit(&store, &tree, [&head].into_iter(), &message)?;
            step = step.advance(&branch, Some(head), kept.clone());
        }
        turn.run(&store, &Disk::default(), &step)?;
        Ok(kept.to_string())
    }

    /// The version on a visit, if there is one.
    pub fn visiting(&self) -> Result<Option<doma_bus::types::Version>> {
        let turn = self.turn()?;
        let Some(id) = turn.commit_at(refs::VISITED)? else {
            return Ok(None);
        };
        let local = turn
            .list(refs::LOCAL)?
            .into_values()
            .any(|local| local == id);
        let commit = turn.commit_of(&id)?;
        Ok(Some(turn.shown(commit, Some(&id), local, Reach::RightAway)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setup_travels_and_the_owners_own_things_stay() {
        for key in [
            "software.apps",
            "software.apps.blender",
            "appearance.wallpaper",
            "services.printing",
            "shortcut.Super+B",
            "system.kernel",
            "build",
            "something.new",
        ] {
            assert!(travels(key), "{key}");
        }
        for key in [
            "keep.folders",
            "keep.folders.~/a",
            "files",
            "files.~/a.txt",
            "wifi.Home",
            "account.name",
            "git.private",
            "system.time-zone",
            "storage.versions-days",
            "storage.cleared-days",
            "changes.automatic",
        ] {
            assert!(!travels(key), "{key}");
        }
    }

    #[test]
    fn files_travel_as_far_as_they_concern_this_computer() {
        let own = BTreeSet::new();
        let travels = |name: &str| file_travels(&Name::from(name), Some("thinkpad"), &own);
        for name in [
            "doma.toml",
            "flake.lock",
            "shortcuts.toml",
            "assets/a.jpg",
            "hosts/thinkpad/doma.toml",
            "hosts/thinkpad/assets/b.jpg",
            "hosts/thinkpad/firefox.toml",
            "firefox.toml",
        ] {
            assert!(travels(name), "{name}");
        }
        for name in [
            "home/a",
            "secrets/wifi.age",
            "secrets/keys.toml",
            "hosts/thinkpad/hardware.toml",
            "hosts/thinkpad/home/a",
            "hosts/thinkpad/permissions.toml",
            "hosts/thinkpad/protected-files.toml",
            "hosts/thinkpad/firefox-bookmarks.toml",
            "firefox-bookmarks.toml",
            "hosts/desktop/firefox.toml",
            "hosts/thinkpad/secrets/b.age",
            "hosts/desktop/doma.toml",
            "hosts/desktop/assets/c.jpg",
        ] {
            assert!(!travels(name), "{name}");
        }
    }

    fn lock(doma: i64, nixpkgs: i64) -> String {
        format!(
            r#"{{"nodes":{{"doma":{{"locked":{{"lastModified":{doma}}}}},"nixpkgs":{{"locked":{{"lastModified":{nixpkgs}}}}}}},"version":7}}"#
        )
    }

    #[test]
    fn doma_decides_which_lock_is_newer() {
        assert_eq!(compare_locks(&lock(1, 5), &lock(2, 1)), Direction::Newer);
        assert_eq!(compare_locks(&lock(2, 5), &lock(2, 1)), Direction::Older);
        assert_eq!(compare_locks(&lock(2, 5), &lock(2, 5)), Direction::Same);
        assert_eq!(compare_locks("", &lock(1, 1)), Direction::Newer);
        assert_eq!(compare_locks("not json", ""), Direction::Same);
    }
}
