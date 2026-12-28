//! `os.doma.Folders1` without root: it can't mount, so a kept folder stays where it is, and storage below `DOMA_PERSISTENT`
//! gets a link to it. Everybody finds the same folder in both places, as on a real computer, and in the home folder it is a
//! plain one. A link there would look like a link: Explorer would follow it, and the repository would hold it.
//!
//! What it says about a path is what the real helper says, and `doma/folders/<user>.json` below `DOMA_PERSISTENT` looks the
//! same. The two folders under **Cleared away** are real ones, so that bringing them back brings something back.

use crate::calls::Calls;
use crate::moves::move_folder;
use crate::screen::Screen;
use crate::wishes::Wishes;
use doma_bus::{Error, types};
use doma_profile::{FolderState, check_folder, folder_state};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;
use zbus::message::Header;
use zbus::object_server::SignalEmitter;

/// Doma's own profile is kept without a rule.
const ALWAYS: &str = "~/.config/doma";

/// What an earlier boot has cleared: the folder, a file in it, and how many hours ago that was.
const CLEARED: [(&str, &str, usize, i64); 2] = [
    ("~/Builds/robot-2", "robot.stl", 48 * 1024, 26),
    ("~/Renders/night-pass", "frame-0001.png", 160 * 1024, 74),
];

pub struct Folders {
    screen: Screen,
    calls: Calls,
    /// One change at a time.
    turn: tokio::sync::Mutex<()>,
}

/// `/persistent/doma/folders/<user>.json`, with the fields that a test may look at.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct List {
    version: u32,
    user: String,
    #[serde(default)]
    folders: Vec<String>,
    #[serde(default)]
    stopped: Vec<String>,
    #[serde(default)]
    carried: Vec<String>,
    cleared_days: u32,
}

/// Why a folder is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wish {
    /// Somebody chose **Keep after restart**.
    Click,
    /// It is in the list. The folder may not exist yet.
    Entry,
}

impl Folders {
    pub fn new(screen: Screen) -> Result<Folders, String> {
        screen.check_home()?;
        let folders = Folders {
            calls: Calls::new("folders", &screen.state),
            screen,
            turn: tokio::sync::Mutex::default(),
        };
        folders
            .fill_cleared()
            .map_err(|e| format!("{} can't be filled: {e}.", folders.old().display()))?;
        Ok(folders)
    }

    /// The home folder in persistent storage.
    fn storage(&self) -> PathBuf {
        self.screen.persistent.join("home").join(&self.screen.user)
    }

    /// The home folder in what stands for the previous roots.
    fn old(&self) -> PathBuf {
        self.screen
            .persistent
            .join("old-roots/home")
            .join(&self.screen.user)
    }

    fn list_path(&self) -> PathBuf {
        let name = format!("{}.json", self.screen.user);
        self.screen.persistent.join("doma/folders").join(name)
    }

    fn read(&self) -> Result<List, Error> {
        let path = self.list_path();
        match fs::read(&path) {
            Ok(text) => serde_json::from_slice(&text)
                .map_err(|e| Error::Failed(format!("{}: {e}.", path.display()))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(List {
                version: 1,
                user: self.screen.user.clone(),
                folders: Vec::new(),
                stopped: Vec::new(),
                carried: Vec::new(),
                cleared_days: 7,
            }),
            Err(e) => Err(failed(&path)(e)),
        }
    }

    fn write(&self, list: &List) -> Result<(), Error> {
        let path = self.list_path();
        let new = path.with_extension("new");
        let text = serde_json::to_vec(list).map_err(|e| Error::Failed(e.to_string()))?;
        let folder = path.parent().unwrap_or(&path);
        fs::create_dir_all(folder)
            .and_then(|()| fs::write(&new, text))
            .and_then(|()| fs::rename(&new, &path))
            .map_err(failed(&path))
    }

    /// Only the first time. What was erased or brought back stays away.
    fn fill_cleared(&self) -> io::Result<()> {
        let old = self.old();
        if old.exists() {
            return Ok(());
        }
        for (path, file, size, hours) in CLEARED {
            let folder = old.join(relative(path));
            fs::create_dir_all(&folder)?;
            fs::write(folder.join(file), vec![b'.'; size])?;
            let when = self.screen.now() - SignedDuration::from_hours(hours);
            fs::File::open(&folder)?.set_modified(when.try_into().map_err(io::Error::other)?)?;
        }
        Ok(())
    }

    async fn keep(&self, path: &str, wish: Wish, tell: &Tell<'_>) -> Result<(), Error> {
        let path = check(path)?;
        let mut list = self.read()?;
        match folder_state(&list.folders, &path) {
            // Kept with its parent. Only a rule that somebody wrote is a rule.
            FolderState::Inherited { .. } if wish == Wish::Click => return Ok(()),
            FolderState::Persistent if wish == Wish::Click || list.folders.contains(&path) => {
                return Ok(());
            }
            FolderState::Inherited { .. } | FolderState::Persistent => {
                make(&self.place(&path))?;
            }
            // Storage has a folder for the home folder already. A screen never restarts, so nobody can tell.
            FolderState::Temporary if path == "~/" => {}
            FolderState::Temporary => {
                if wish == Wish::Entry {
                    make(&self.place(&path))?;
                }
                self.move_in(&path, tell).await?;
            }
        }
        list.stopped.retain(|stopped| *stopped != path);
        list.folders.push(path);
        self.write(&list)
    }

    fn place(&self, path: &str) -> PathBuf {
        self.screen.home.join(relative(path))
    }

    /// Whether storage has a link to this place in the home folder.
    fn is_stored(&self, relative: &Path) -> bool {
        fs::read_link(self.storage().join(relative))
            .is_ok_and(|target| target == self.screen.home.join(relative))
    }

    async fn move_in(&self, path: &str, tell: &Tell<'_>) -> Result<(), Error> {
        let relative = Path::new(relative(path));
        // Each folder on the way, and then the folder itself.
        let mut at = PathBuf::new();
        for name in relative {
            at.push(name);
            if self.is_stored(&at) {
                // It has lost its rule since then, so the files are in storage already.
                return match self.place(path).is_dir() {
                    true => Ok(()),
                    false => Err(Error::NotFound(format!("{path} doesn't exist."))),
                };
            }
            match fs::symlink_metadata(self.screen.home.join(&at)) {
                Ok(found) if found.is_dir() => {}
                Ok(found) if found.is_symlink() => {
                    return Err(Error::Refused(format!(
                        "{path} goes through a link. Keep the folder it leads to instead."
                    )));
                }
                Ok(_) => {
                    return Err(Error::Refused(format!(
                        "{path} is a file. Only folders can be kept."
                    )));
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    return Err(Error::NotFound(format!("{path} doesn't exist.")));
                }
                Err(e) => return Err(failed(&at)(e)),
            }
        }

        let (from, to) = (
            self.screen.home.join(relative),
            self.storage().join(relative),
        );
        let total = size_of(&from);
        let step = Wishes::read(&self.screen.state)
            .map_err(Error::Failed)?
            .takes()
            / 4;
        for (phase, done) in [("copying", 0), ("copying", total / 2), ("checking", total)] {
            tell.say(path, phase, done, total).await;
            tokio::time::sleep(step).await;
        }
        tell.say(path, "switching", total, total).await;
        tokio::time::sleep(step).await;

        self.make_way(&to).map_err(failed(&to))?;
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(failed(parent))?;
        }
        symlink(&from, &to).map_err(failed(&to))
    }

    /// Folders below this one that are kept already are in storage with it from now on, without links of their own. Anything
    /// else in there is a mistake, and stops what comes next.
    fn make_way(&self, stored: &Path) -> io::Result<()> {
        if !stored.is_dir() {
            return Ok(());
        }
        let storage = self.storage();
        for entry in WalkDir::new(stored).contents_first(true) {
            let entry = entry?;
            let relative = entry.path().strip_prefix(&storage);
            if relative.is_ok_and(|relative| self.is_stored(relative)) {
                fs::remove_file(entry.path())?;
            } else if entry.file_type().is_dir() {
                fs::remove_dir(entry.path())?;
            }
        }
        Ok(())
    }

    fn stop_keeping(&self, path: &str) -> Result<(), Error> {
        let path = check(path)?;
        if path == ALWAYS {
            return Err(Error::Refused(
                "Doma's own profile is in this folder, so it is always kept.".into(),
            ));
        }
        let mut list = self.read()?;
        if !list.folders.contains(&path) {
            return Err(match folder_state(&list.folders, &path) {
                FolderState::Inherited { from } => Error::Refused(format!(
                    "{path} is kept with {from}. Stop keeping {from}, or leave it."
                )),
                _ => Error::NotFound(format!("{path} isn't kept.")),
            });
        }
        list.folders.retain(|kept| *kept != path);
        list.stopped.push(path);
        self.write(&list)
    }

    async fn set_list(&self, paths: &[String], tell: &Tell<'_>) -> Result<(), Error> {
        let mut wanted: Vec<String> = Vec::new();
        for path in paths {
            let path = check(path)?;
            if path != ALWAYS && !wanted.contains(&path) {
                wanted.push(path);
            }
        }
        let present = self.read()?.folders;
        let mut problems = Vec::new();
        let mut new: Vec<&String> = wanted.iter().filter(|p| !present.contains(p)).collect();
        new.sort_by_key(|path| path.matches('/').count());
        for path in new {
            if let Err(e) = self.keep(path, Wish::Entry, tell).await {
                problems.push(e);
            }
        }
        for path in present.iter().filter(|path| !wanted.contains(path)) {
            self.stop_keeping(path)?;
        }
        let mut list = self.read()?;
        list.folders
            .sort_by_key(|path| wanted.iter().position(|w| w == path));
        self.write(&list)?;
        // Every folder had its turn. The first problem says enough.
        problems.into_iter().next().map_or(Ok(()), Err)
    }

    fn set_carried(&self, paths: &[String]) -> Result<(), Error> {
        let paths: Vec<String> = paths
            .iter()
            .map(|path| check(path))
            .collect::<Result<_, _>>()?;
        if paths.iter().any(|path| path == "~/") {
            return Err(Error::Refused(
                "~/ is the whole home folder. Keep it instead.".into(),
            ));
        }
        let mut list = self.read()?;
        list.carried = paths;
        self.write(&list)
    }

    fn cleared(&self, folder: &str) -> Result<Vec<types::Cleared>, Error> {
        let folder = PathBuf::from(relative(&check(folder)?));
        let days = i64::from(self.read()?.cleared_days);
        let mut found = Vec::new();
        for (path, ..) in CLEARED {
            let place = self.old().join(relative(path));
            if !Path::new(relative(path)).starts_with(&folder) || !place.is_dir() {
                continue;
            }
            let cleared = fs::metadata(&place)
                .and_then(|found| found.modified())
                .map_err(failed(&place))?;
            let cleared = Timestamp::try_from(cleared).unwrap_or(Timestamp::UNIX_EPOCH);
            found.push(types::Cleared {
                id: path.replace("~/", "previous/"),
                path: path.into(),
                folder: true,
                size: size_of(&place),
                cleared: cleared.to_string(),
                until: (cleared + SignedDuration::from_hours(24 * days)).to_string(),
            });
        }
        Ok(found)
    }

    /// The path that an ID stands for, if it is one from [`Folders::cleared`].
    fn find(&self, id: &str) -> Result<&'static str, Error> {
        let path = CLEARED
            .iter()
            .map(|(path, ..)| *path)
            .find(|path| Some(relative(path)) == id.strip_prefix("previous/"))
            .ok_or_else(|| Error::Refused("This isn't something that was cleared away.".into()))?;
        if self.old().join(relative(path)).is_dir() {
            Ok(path)
        } else {
            Err(Error::NotFound(
                "This isn't there any more. Its days may be over.".into(),
            ))
        }
    }

    fn bring_back(&self, id: &str) -> Result<String, Error> {
        let path = self.find(id)?;
        let from = self.old().join(relative(path));
        let mut name = path.to_owned();
        let mut number = 2;
        while fs::symlink_metadata(self.place(&name)).is_ok() {
            name = format!("{path} {number}");
            number += 1;
        }
        let to = self.place(&name);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(failed(parent))?;
        }
        move_folder(&from, &to).map_err(failed(&to))?;
        Ok(name)
    }

    fn erase(&self, ids: &[String]) -> Result<(), Error> {
        for id in ids {
            match self.find(id) {
                Ok(path) => {
                    let place = self.old().join(relative(path));
                    fs::remove_dir_all(&place).map_err(failed(&place))?;
                }
                // Gone already, which is what was asked for.
                Err(Error::NotFound(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn tidy(&self, days: u32) -> Result<(), Error> {
        let mut list = self.read()?;
        list.cleared_days = days;
        self.write(&list)?;
        let now = self.screen.now();
        for cleared in self.cleared("~/")? {
            if cleared
                .until
                .parse::<Timestamp>()
                .is_ok_and(|until| until <= now)
            {
                self.erase(&[cleared.id])?;
            }
        }
        Ok(())
    }
}

/// Sends the progress of a move to whoever asked for it, and to nobody else.
struct Tell<'a>(SignalEmitter<'a>);

impl<'a> Tell<'a> {
    fn new(emitter: SignalEmitter<'a>, header: &Header<'a>) -> Tell<'a> {
        Tell(match header.sender() {
            Some(caller) => emitter.set_destination(caller.to_owned().into()),
            None => emitter,
        })
    }

    async fn say(&self, path: &str, phase: &str, done: u64, total: u64) {
        let sent = Folders::moving(
            &self.0,
            path.into(),
            phase.into(),
            done,
            total,
            String::new(),
        );
        if let Err(e) = sent.await {
            eprintln!("The caller can't be told how far it is: {e}");
        }
    }
}

fn check(path: &str) -> Result<String, Error> {
    check_folder(path).map_err(|problem| Error::Refused(problem.message))
}

/// Without `~/` at the beginning.
fn relative(path: &str) -> &str {
    path.strip_prefix("~/").unwrap_or(path)
}

fn make(folder: &Path) -> Result<(), Error> {
    fs::create_dir_all(folder).map_err(failed(folder))
}

fn failed(path: &Path) -> impl FnOnce(io::Error) -> Error {
    let path = path.display().to_string();
    move |e| Error::Failed(format!("{path}: {e}."))
}

fn size_of(folder: &Path) -> u64 {
    WalkDir::new(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.metadata().ok())
        .filter(|found| found.is_file())
        .map(|found| found.len())
        .sum()
}

#[zbus::interface(name = "os.doma.Folders1")]
impl Folders {
    #[zbus(name = "Keep")]
    async fn on_keep(
        &self,
        path: String,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        let done = self
            .keep(&path, Wish::Click, &Tell::new(emitter, &header))
            .await;
        self.calls.note("Keep", json!([path]), done)
    }

    #[zbus(name = "StopKeeping")]
    async fn on_stop_keeping(&self, path: String) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        self.calls
            .note("StopKeeping", json!([path]), self.stop_keeping(&path))
    }

    #[zbus(name = "SetList")]
    async fn on_set_list(
        &self,
        paths: Vec<String>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        let done = self.set_list(&paths, &Tell::new(emitter, &header)).await;
        self.calls.note("SetList", json!([paths]), done)
    }

    #[zbus(name = "List")]
    async fn on_list(&self) -> Result<Vec<String>, Error> {
        let list = self.read().map(|list| list.folders);
        self.calls.note("List", json!([]), list)
    }

    #[zbus(name = "SetCarried")]
    async fn on_set_carried(&self, paths: Vec<String>) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        let done = self.set_carried(&paths);
        self.calls.note("SetCarried", json!([paths]), done)
    }

    #[zbus(name = "SetCarriedFiles")]
    async fn on_set_carried_files(
        &self,
        mut paths: Vec<String>,
        regular: Vec<String>,
    ) -> Result<(), Error> {
        paths.extend(regular);
        self.on_set_carried(paths).await
    }

    #[zbus(name = "Cleared")]
    async fn on_cleared(&self, folder: String) -> Result<String, Error> {
        let found = self
            .calls
            .note("Cleared", json!([folder]), self.cleared(&folder))?;
        serde_json::to_string(&found).map_err(|e| Error::Failed(e.to_string()))
    }

    #[zbus(name = "BringBack")]
    async fn on_bring_back(&self, id: String) -> Result<String, Error> {
        let _turn = self.turn.lock().await;
        self.calls
            .note("BringBack", json!([id]), self.bring_back(&id))
    }

    #[zbus(name = "Erase")]
    async fn on_erase(&self, ids: Vec<String>) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        self.calls.note("Erase", json!([ids]), self.erase(&ids))
    }

    #[zbus(name = "Tidy")]
    async fn on_tidy(&self, days: u32) -> Result<(), Error> {
        let _turn = self.turn.lock().await;
        self.calls.note("Tidy", json!([days]), self.tidy(days))
    }

    #[zbus(signal)]
    async fn moving(
        emitter: &SignalEmitter<'_>,
        path: String,
        phase: String,
        done: u64,
        total: u64,
        detail: String,
    ) -> zbus::Result<()>;
}
