//! The sets of apps on the disk: what is in them, what keeps them, and the one link that says which of them counts.
//!
//! A set is a folder of links that Nix has put together from all apps of a profile that aren't a part of the system itself
//! (docs/ARCHITECTURE.md). Each system brings the file that makes sets for it, its *maker*. The same maker and the same apps
//! always lead to the same set.
//!
//! ```text
//! /nix/var/nix/profiles/per-user/<owner>/
//!   profile         leads to the set that counts. Every session looks for programs and apps in there
//!   doma/<key>      leads to one set, and keeps Nix from clearing it away. The set is safely on the disk
//!   doma/.<key>     the same for a set that has just been made. Nobody goes by it yet
//! ~/.local/state/doma/app-sets.json    what is known about them. Without it, all of this still works
//! ```
//!
//! Nothing in here needs more than the rights of the owner, and nothing runs Nix. [`crate::apps`] does that.

use crate::changes::timestamp;
use crate::error::{Failure, Result};
use crate::places::Places;
use doma_profile::NeedsSystem;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// What a system says about its sets, in its folder `doma/`.
const MAKER: &str = "doma/make-apps.nix";
const NEEDS: &str = "doma/needs-system.txt";
/// The set that a system has brought along, if it is one that works by itself.
const INSIDE: &str = "doma/apps";
/// This system has the apps that it was made with, and never others: the live system of an image.
const FIXED: &str = "doma/apps-fixed";

/// The file that makes sets for a system, by its place in the store. `None` for a system from before there were any. That one
/// has all apps in it.
pub fn maker(system: &Path) -> Option<PathBuf> {
    system.join(MAKER).canonicalize().ok()
}

/// Which apps are a part of a system itself.
pub fn needs(system: &Path) -> NeedsSystem {
    match std::fs::read_to_string(system.join(NEEDS)) {
        Ok(list) => NeedsSystem::parse(&list),
        Err(_) => NeedsSystem::own().clone(),
    }
}

pub fn is_fixed(system: &Path) -> bool {
    system.join(FIXED).exists()
}

/// The set that a system has brought along.
pub fn inside(system: &Path) -> Option<Set> {
    Set::at(&system.join(INSIDE))
}

/// The activation helper prepared these apps under the same build restrictions
/// as the system. A missing set, including on an older helper, must stop the
/// update before the ordinary app jobs can try to build it or drop an app.
pub(crate) fn from_folder(places: &Places, system: &Path, apps: &[String]) -> Result<Set> {
    let (maker, set) = checked_folder(system, apps)?;
    if known(places, &maker, apps).as_ref() != Some(&set) {
        keep(places, &key(&maker, apps), &set)?;
    }
    is_made(places, &maker, apps, &set)?;
    Ok(set)
}

/// Inspect the set before a trial, without registering any of its apps yet.
pub(crate) fn checked_folder(system: &Path, apps: &[String]) -> Result<(PathBuf, Set)> {
    let missing = || {
        Failure::new(
            "build-failed",
            "The new system didn't bring all your apps. Check that this computer supports Folder updates with Build server and try again.",
        )
    };
    let maker = maker(system).ok_or_else(missing)?;
    let set = inside(system).ok_or_else(missing)?;
    let needs = needs(system);
    let (in_system, others) = apps.iter().cloned().partition(|app| needs.has(app));
    if set.in_system != in_system || set.apps != others {
        return Err(missing());
    }
    Ok((maker, set))
}

/// `doma/apps.json` in a set: which apps it was made for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Named {
    /// Those in the set.
    apps: BTreeSet<String>,
    /// Those that the system has to have. The set only notes them.
    in_system: BTreeSet<String>,
}

/// A set on the disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Set {
    /// Its place in the store.
    pub path: PathBuf,
    /// The apps in it.
    pub apps: BTreeSet<String>,
    in_system: BTreeSet<String>,
}

impl Set {
    /// The set that a path leads to. `None` if there is none, or something else.
    pub fn at(path: &Path) -> Option<Set> {
        let path = path.canonicalize().ok()?;
        let named = std::fs::read(path.join("doma/apps.json")).ok()?;
        let named: Named = serde_json::from_slice(&named).ok()?;
        Some(Set {
            path,
            apps: named.apps,
            in_system: named.in_system,
        })
    }

    /// Everything that its maker was asked for.
    pub fn asked(&self) -> Vec<String> {
        self.apps.union(&self.in_system).cloned().collect()
    }

    /// Whether this maker leads to it. Different ones can, if they only differ in something that these apps don't need.
    pub fn is_of(&self, places: &Places, maker: &Path) -> bool {
        let same = |set: Option<Set>| set.is_some_and(|set| set.path == self.path);
        same(known(places, maker, &self.asked()))
            || (self::maker(&places.system).as_deref() == Some(maker)
                && same(inside(&places.system)))
    }

    /// Whether somebody who is running already has to hear of it: the message bus and the service manager read their files
    /// once.
    pub fn has_services(&self) -> bool {
        ["share/dbus-1/services", "share/systemd/user"]
            .iter()
            .any(|folder| {
                let folder = std::fs::read_dir(self.path.join(folder));
                folder.is_ok_and(|mut files| files.next().is_some())
            })
    }
}

/// The set that counts now. In a system with fixed apps, that is the one it has.
pub fn present(places: &Places) -> Option<Set> {
    match is_fixed(&places.system) {
        true => {
            let owner = places.apps.file_name()?;
            let profiles = places.system.join("etc/profiles/per-user");
            Set::at(&profiles.join(owner))
        }
        false => Set::at(&link(places)),
    }
}

/// The link that says which set counts.
pub fn link(places: &Places) -> PathBuf {
    places.apps.join("profile")
}

fn roots(places: &Places) -> PathBuf {
    places.apps.join("doma")
}

/// The link that keeps the set with this key. [`keep`] makes it once the set is on the disk.
pub fn root(places: &Places, key: &str) -> PathBuf {
    roots(places).join(key)
}

/// The link that Nix makes to a new set with this key. It keeps the set until [`keep`] is done, and nobody goes by it.
pub fn draft(places: &Places, key: &str) -> PathBuf {
    roots(places).join(format!(".{key}"))
}

/// What a set is called here: by its maker, and by all apps of a profile, those of the system included.
pub fn key(maker: &Path, apps: &[String]) -> String {
    let apps: BTreeSet<&str> = apps.iter().map(String::as_str).collect();
    let apps: Vec<&str> = apps.into_iter().collect();
    let text = format!("{}\n{}", maker.display(), apps.join("\n"));
    let mut key = hex::encode(Sha256::digest(text));
    key.truncate(32);
    key
}

/// The set for these apps, if it is on the disk and stays there.
pub fn known(places: &Places, maker: &Path, apps: &[String]) -> Option<Set> {
    Set::at(&root(places, &key(maker, apps)))
}

// What is remembered.

/// A line of `app-sets.json`, under its key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Line {
    pub maker: PathBuf,
    pub apps: Vec<String>,
    pub set: PathBuf,
    /// When the link last led somewhere else after it had led here, or when the set was made. RFC 3339.
    pub used: String,
    /// What a newer Doma has written.
    #[serde(flatten)]
    more: Map<String, Value>,
}

pub type Lines = BTreeMap<String, Line>;

fn lines_path(places: &Places) -> PathBuf {
    places.state.join("app-sets.json")
}

pub fn lines(places: &Places) -> Lines {
    let text = places.read_own(&lines_path(places)).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

fn remember(places: &Places, how: impl FnOnce(&mut Lines)) -> Result<()> {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let before = lines(places);
    let mut after = before.clone();
    how(&mut after);
    match after == before {
        true => Ok(()),
        false => places.write_own(&lines_path(places), &serde_json::to_vec(&after)?),
    }
}

/// Notes a set that was made. Something keeps it by then, if only its [`draft`].
pub fn is_made(places: &Places, maker: &Path, apps: &[String], set: &Set) -> Result<()> {
    let key = key(maker, apps);
    let mut apps = apps.to_vec();
    apps.sort();
    apps.dedup();
    let line = Line {
        maker: maker.to_owned(),
        apps,
        set: set.path.clone(),
        used: timestamp(),
        more: Map::new(),
    };
    remember(places, |lines| {
        // One that was made earlier keeps its time.
        if lines.get(&key).is_none_or(|known| known.set != line.set) {
            lines.insert(key, line);
        }
    })
}

/// Whether everything of an app is on the disk: another set of this maker has it.
pub fn is_here(lines: &Lines, maker: &Path, app: &str) -> bool {
    lines.values().any(|line| {
        line.maker == maker && line.apps.iter().any(|known| known == app) && line.set.exists()
    })
}

/// The running system may have brought a set along, as after an installation. It keeps that only as long as it stays itself.
pub fn adopt(places: &Places, maker: &Path) -> Result<()> {
    let Some(set) = inside(&places.system) else {
        return Ok(());
    };
    let apps = set.asked();
    let key = key(maker, &apps);
    if root(places, &key).symlink_metadata().is_err() {
        keep(places, &key, &set)?;
    }
    is_made(places, maker, &apps, &set)
}

/// Makes the folder for the roots. Nix makes the drafts in it.
pub fn ready_for_roots(places: &Places) -> Result<()> {
    let folder = roots(places);
    std::fs::create_dir_all(&folder).map_err(Failure::io(&folder))
}

/// Keeps a set under its key. From then on, it is [`known`], and all of it is on the disk.
///
/// Nix doesn't wait for the files of a new path. After a power cut, they can be empty although a link leads to them, and the
/// start of the computer goes by these links before anybody has looked at the files.
pub fn keep(places: &Places, key: &str, set: &Set) -> Result<()> {
    static DISK: Waits = Waits::new();
    let _turn = DISK.wait(DISK.ask(), || {
        let store = File::open(&set.path).map_err(Failure::io(&set.path))?;
        rustix::fs::syncfs(&store).map_err(Failure::os(&set.path))
    })?;
    put_link(&roots(places), key, &set.path)?;
    // Only now, so something keeps the set all the time.
    let _ = std::fs::remove_file(draft(places, key));
    Ok(())
}

/// Waits for the disk, one after the other. Each is for everything that was written before it began. So of many who come while
/// one goes on, only the first has to begin another one, and the others go on together with it.
struct Waits {
    /// How many have begun.
    begun: AtomicU64,
    /// The last one that went well.
    done: Mutex<u64>,
}

impl Waits {
    const fn new() -> Waits {
        Waits {
            begun: AtomicU64::new(0),
            done: Mutex::new(0),
        }
    }

    /// To be asked once everything is written: any wait after this one will do.
    fn ask(&self) -> u64 {
        self.begun.load(Ordering::SeqCst)
    }

    /// Returns when everything from before `asked` is on the disk. Nobody else gets here as long as the answer is held.
    fn wait(&self, asked: u64, disk: impl FnOnce() -> Result<()>) -> Result<MutexGuard<'_, u64>> {
        let mut done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        if *done <= asked {
            let this = self.begun.fetch_add(1, Ordering::SeqCst) + 1;
            disk()?;
            *done = this;
        }
        Ok(done)
    }
}

// The link.

/// Lets the link lead to another set, at once and as a whole. The set has its [`root`] by then, or had it, so it is on the disk.
/// Returns whether the link led somewhere else before.
pub fn move_to(places: &Places, set: &Set) -> Result<bool> {
    let link = link(places);
    if std::fs::read_link(&link).is_ok_and(|now| now == set.path) {
        return Ok(false);
    }
    let before = Set::at(&link);
    // Noted before, so that a set that just counted is never the first to be cleared away.
    if let (Some(before), Some(maker)) = (&before, maker(&places.system))
        && before.is_of(places, &maker)
        && let Err(failure) = is_made(places, &maker, &before.asked(), before)
    {
        tracing::warn!("{failure}");
    }
    let left = before.map(|before| before.path);
    let now = timestamp();
    let noted = remember(places, |lines| {
        for line in lines
            .values_mut()
            .filter(|line| Some(&line.set) == left.as_ref())
        {
            line.used.clone_from(&now);
        }
    });
    if let Err(failure) = noted {
        tracing::warn!("Nobody knows later when these apps were last used: {failure}");
    }
    put_link(&places.apps, "profile", &set.path)?;
    Ok(true)
}

/// Makes a link in one step. Whoever looks finds the one from before, or this one.
fn put_link(folder: &Path, name: &str, to: &Path) -> Result<()> {
    std::fs::create_dir_all(folder).map_err(Failure::io(folder))?;
    let (new, link) = (folder.join(format!(".{name}-new")), folder.join(name));
    // What was interrupted may have left one.
    let _ = std::fs::remove_file(&new);
    symlink(to, &new).map_err(Failure::io(&new))?;
    std::fs::rename(&new, &link).map_err(Failure::io(&link))?;
    let synced = File::open(folder).and_then(|folder| folder.sync_all());
    synced.map_err(Failure::io(folder))
}

// Clearing away.

/// The keys of all sets that have a root here, with the set and the time since when it isn't used.
pub fn rooted(places: &Places) -> Vec<(String, PathBuf, Option<jiff::Timestamp>)> {
    let lines = lines(places);
    let links = std::fs::read_dir(roots(places));
    let found = links.into_iter().flatten().flatten().filter_map(|entry| {
        let key = entry.file_name().into_string().ok()?;
        let set = std::fs::read_link(entry.path()).ok()?;
        let noted = lines.get(&key).and_then(|line| line.used.parse().ok());
        let made = || {
            let time = entry.path().symlink_metadata().ok()?.modified().ok()?;
            jiff::Timestamp::try_from(time).ok()
        };
        // Nobody goes by a draft.
        (!key.starts_with('.')).then(|| (key, set, noted.or_else(made)))
    });
    found.collect()
}

/// Drafts that are this old, by their names beside the keys. Whoever made them was interrupted, because a draft is only there for
/// a moment.
pub fn left_over(places: &Places, age: Duration) -> Vec<String> {
    let links = std::fs::read_dir(roots(places));
    let old = links.into_iter().flatten().flatten().filter_map(|entry| {
        let name = entry.file_name().into_string().ok()?;
        // Of the link, and not of the set.
        let made = entry.metadata().ok()?.modified().ok()?;
        (name.starts_with('.') && made.elapsed().ok()? >= age).then_some(name)
    });
    old.collect()
}

/// Nothing keeps these sets from now on.
pub fn let_go(places: &Places, keys: &[String]) -> Result<()> {
    for key in keys {
        let root = root(places, key);
        match std::fs::remove_file(&root) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(Failure::io(&root)(error));
            }
            _ => {}
        }
    }
    remember(places, |lines| {
        // One that has just been made still waits for the disk.
        lines.retain(|key, _| {
            let links = [draft(places, key), root(places, key)];
            links.iter().any(|link| link.symlink_metadata().is_ok())
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Here {
        folder: tempfile::TempDir,
        places: Places,
    }

    impl Here {
        fn new() -> Here {
            let folder = tempfile::tempdir().unwrap();
            let at = |name: &str| folder.path().join(name);
            let places = Places {
                home: at("home"),
                profile: at("home/.config/doma"),
                state: at("state"),
                system: at("system"),
                about: at("system.json"),
                greeter: at("greeter"),
                firefox: None,
                programs: at("bin"),
                apps: at("apps/amber"),
                profiles: at("profiles"),
                firmware: at("efivars"),
            };
            Here { folder, places }
        }

        /// A set in the store.
        fn set(&self, name: &str, apps: &[&str], in_system: &[&str]) -> Set {
            let path = self.folder.path().join("store").join(name);
            std::fs::create_dir_all(path.join("doma")).unwrap();
            let named = serde_json::json!({"apps": apps, "in-system": in_system, "more": 1});
            std::fs::write(path.join("doma/apps.json"), named.to_string()).unwrap();
            Set::at(&path).unwrap()
        }

        fn keep(&self, maker: &str, apps: &[&str], set: &Set) -> String {
            let apps: Vec<String> = apps.iter().map(|app| (*app).into()).collect();
            let key = key(Path::new(maker), &apps);
            keep(&self.places, &key, set).unwrap();
            is_made(&self.places, Path::new(maker), &apps, set).unwrap();
            key
        }
    }

    #[test]
    fn a_key_is_about_the_maker_and_the_apps_in_any_order() {
        let of = |maker: &str, apps: &[&str]| {
            let apps: Vec<String> = apps.iter().map(|app| (*app).into()).collect();
            key(Path::new(maker), &apps)
        };
        let one = of("/nix/store/a", &["krita", "blender", "krita"]);
        // sha256 of "/nix/store/a\nblender\nkrita", as whoever runs before the greeter works it out as well.
        let whole = hex::encode(Sha256::digest("/nix/store/a\nblender\nkrita"));
        assert_eq!(one, whole[..32]);
        assert_eq!(one, of("/nix/store/a", &["blender", "krita"]));
        assert_ne!(one, of("/nix/store/b", &["blender", "krita"]));
        assert_ne!(one, of("/nix/store/a", &["blender"]));
    }

    #[test]
    fn the_link_leads_to_one_whole_set_after_the_other() {
        let here = Here::new();
        let places = &here.places;
        assert_eq!(present(places), None);
        let one = here.set("one", &["krita"], &["steam"]);
        let key = here.keep("/nix/store/a", &["krita", "steam"], &one);
        assert!(move_to(places, &one).unwrap());
        assert!(!move_to(places, &one).unwrap(), "it is there already");
        assert_eq!(present(places).as_ref(), Some(&one));
        assert_eq!(one.asked(), ["krita", "steam"]);
        assert!(one.is_of(places, Path::new("/nix/store/a")));
        assert!(!one.is_of(places, Path::new("/nix/store/b")));

        // An interrupted move has left its draft, and a newer Doma something that this one doesn't know.
        symlink("/nowhere", places.apps.join(".profile-new")).unwrap();
        let mut known: Value =
            serde_json::from_slice(&places.read_own(&lines_path(places)).unwrap()).unwrap();
        known[&key]["used"] = "2020-01-01T00:00:00Z".into();
        known[&key]["later"] = 7.into();
        std::fs::write(lines_path(places), known.to_string()).unwrap();
        let two = here.set("two", &[], &[]);
        assert!(move_to(places, &two).unwrap());
        assert_eq!(present(places), Some(two));
        let left = &lines(places)[&key];
        assert!(!left.used.starts_with("2020"), "{left:?}");
        assert_eq!(left.more["later"], 7);
        assert!(!places.apps.join(".profile-new").exists());
    }

    #[test]
    fn a_set_is_only_known_once_it_is_kept() {
        let here = Here::new();
        let places = &here.places;
        let (maker, apps) = (Path::new("/nix/store/a"), ["krita".to_owned()]);
        let set = here.set("one", &["krita"], &[]);
        let key = key(maker, &apps);
        ready_for_roots(places).unwrap();
        // As Nix leaves it.
        symlink(&set.path, draft(places, &key)).unwrap();
        assert_eq!(known(places, maker, &apps), None);
        assert!(rooted(places).is_empty());

        // Two can have made the same set.
        for _ in 0..2 {
            keep(places, &key, &set).unwrap();
            assert_eq!(known(places, maker, &apps).as_ref(), Some(&set));
            assert!(left_over(places, Duration::ZERO).is_empty());
        }

        // Clearing away in the meantime takes nothing from a set that still waits for the disk.
        let others = ["blender".to_owned()];
        let waits = super::key(maker, &others);
        symlink(&set.path, draft(places, &waits)).unwrap();
        is_made(places, maker, &others, &set).unwrap();
        let_go(places, &[]).unwrap();
        assert!(lines(places).contains_key(&waits));
        keep(places, &waits, &set).unwrap();
        let_go(places, &[]).unwrap();
        assert!(lines(places).contains_key(&waits));

        // Somebody was interrupted.
        symlink(&set.path, draft(places, "b")).unwrap();
        assert!(left_over(places, Duration::from_secs(3600)).is_empty());
        let old = left_over(places, Duration::ZERO);
        assert_eq!(old, [".b"]);
        let_go(places, &old).unwrap();
        assert!(draft(places, "b").symlink_metadata().is_err());
        assert!(known(places, maker, &apps).is_some());
    }

    #[test]
    fn many_wait_for_the_disk_together() {
        let waits = Waits::new();
        let mut count = 0;
        let mut wait = |asked, goes_well: bool| {
            let done = waits.wait(asked, || {
                count += 1;
                match goes_well {
                    true => Ok(()),
                    false => Err(Failure::failed("The disk is gone.")),
                }
            });
            (done.map(drop).is_ok(), count)
        };
        // All of them have written everything before the first wait begins.
        let asked: Vec<u64> = (0..19).map(|_| waits.ask()).collect();
        // One that fails is none for the others.
        assert_eq!(wait(asked[0], false), (false, 1));
        for asked in &asked[1..] {
            assert_eq!(wait(*asked, true), (true, 2));
        }
        // What comes later isn't in there.
        assert_eq!(wait(waits.ask(), true), (true, 3));
    }

    #[test]
    fn trying_a_guarded_folder_set_cannot_publish_it() {
        let here = Here::new();
        let system = &here.places.system;
        let set = here.set("trial", &["firefox"], &[]);
        std::fs::create_dir_all(system.join("doma")).unwrap();
        std::fs::write(system.join(MAKER), "").unwrap();
        symlink(&set.path, system.join(INSIDE)).unwrap();
        let apps = set.asked();
        assert!(checked_folder(system, &[]).is_err());
        let (maker, checked) = checked_folder(system, &apps).unwrap();
        assert_eq!(checked, set);
        assert!(known(&here.places, &maker, &apps).is_none());
        assert!(lines(&here.places).is_empty());
        assert!(present(&here.places).is_none());
    }

    #[test]
    fn a_server_folder_install_requires_the_whole_prepared_app_set() {
        let here = Here::new();
        let places = &here.places;
        let set = here.set("prepared", &["hello"], &["steam"]);
        let maker = here.folder.path().join("store/make-apps.nix");
        let system = here.folder.path().join("store/next");
        std::fs::create_dir_all(system.join("doma")).unwrap();
        std::fs::write(&maker, "").unwrap();
        symlink(&maker, system.join(MAKER)).unwrap();
        std::fs::write(system.join(NEEDS), "steam\n").unwrap();
        let apps = ["steam".into(), "hello".into()];
        // No set from an older helper, even if another set is already known.
        let wrong = here.set("missing", &[], &["steam"]);
        keep(places, &key(&maker, &apps), &wrong).unwrap();
        assert!(from_folder(places, &system, &apps).is_err());
        symlink(&wrong.path, system.join(INSIDE)).unwrap();
        assert!(from_folder(places, &system, &apps).is_err());
        assert!(lines(places).is_empty());
        std::fs::remove_file(system.join(INSIDE)).unwrap();
        symlink(&set.path, system.join(INSIDE)).unwrap();
        assert_eq!(from_folder(places, &system, &apps).unwrap(), set);
        assert_eq!(known(places, &maker, &apps), Some(set));
        assert!(is_here(&lines(places), &maker, "hello"));
        assert!(present(places).is_none());
    }

    #[test]
    fn the_set_of_an_installation_becomes_one_like_the_others() {
        let here = Here::new();
        let places = &here.places;
        let set = here.set("installed", &["firefox"], &[]);
        std::fs::create_dir_all(places.system.join("doma")).unwrap();
        symlink(&set.path, places.system.join(INSIDE)).unwrap();
        let maker = here.folder.path().join("store/make-apps.nix");
        std::fs::write(&maker, "").unwrap();
        symlink(&maker, places.system.join(MAKER)).unwrap();
        let maker = super::maker(&places.system).unwrap();
        assert!(set.is_of(places, &maker));
        adopt(places, &maker).unwrap();
        // The next system doesn't have it.
        std::fs::remove_file(places.system.join(INSIDE)).unwrap();
        assert!(set.is_of(places, &maker));
        assert_eq!(known(places, &maker, &["firefox".into()]), Some(set));
        assert!(is_here(&lines(places), &maker, "firefox"));
        assert!(!is_here(&lines(places), &maker, "krita"));
        // Without the memory, the roots still say it.
        std::fs::remove_file(lines_path(places)).unwrap();
        let [(key, _, time)] = &rooted(places)[..] else {
            panic!()
        };
        assert!(time.is_some());
        let_go(places, std::slice::from_ref(key)).unwrap();
        assert!(rooted(places).is_empty());
        assert_eq!(known(places, &maker, &["firefox".into()]), None);
    }
}
