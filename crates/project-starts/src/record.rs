//! What the owner has answered for each project. One small file for each, in `~/.local/state/doma/projects`.

use crate::files::{Root, times};
use crate::{Look, block, look, root_of, whose};
use rustix::fs::FlockOperation;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Says that this part of Doma is on. `nix/modules/projects.nix` writes it.
const SETTINGS: &str = "/etc/doma/new-projects.json";
/// Another place for that file, for tests and virtual screens.
const OTHER_SETTINGS: &str = "DOMA_NEW_PROJECTS";

/// Where everything is.
#[derive(Debug, Clone)]
pub struct Places {
    pub home: PathBuf,
    /// The answers.
    pub state: PathBuf,
    /// The owner's profile, whose repository tells who they are on GitHub.
    pub profile: PathBuf,
    /// The day on which Doma began to look.
    pub since: Option<Duration>,
    pub is_on: bool,
}

#[derive(Deserialize)]
struct Settings {
    /// A file that was made on that day.
    since: PathBuf,
}

impl Places {
    pub fn of_owner() -> Option<Places> {
        let home = std::env::home_dir().filter(|home| home.is_absolute())?;
        let folder = |name: &str, usual: &str| {
            let own = std::env::var_os(name).map(PathBuf::from);
            own.filter(|own| own.is_absolute())
                .unwrap_or_else(|| home.join(usual))
        };
        let settings =
            std::env::var_os(OTHER_SETTINGS).map_or_else(|| SETTINGS.into(), PathBuf::from);
        let settings = fs::read(settings).ok();
        let read = settings
            .as_ref()
            .and_then(|text| serde_json::from_slice::<Settings>(text).ok());
        let profile = std::env::var_os("DOMA_PROFILE").map(PathBuf::from);
        Some(Places {
            state: folder("XDG_STATE_HOME", ".local/state").join("doma/projects"),
            profile: profile.unwrap_or_else(|| folder("XDG_CONFIG_HOME", ".config").join("doma")),
            since: read.and_then(|read| whose::since(&read.since)),
            is_on: settings.is_some(),
            // The folders of projects have no links in their names either.
            home: home.canonicalize().unwrap_or(home),
        })
    }

    /// Records of projects that were deleted. If files of one are still in the safe place, it may only be on another disk.
    fn forget_what_is_gone(&self) {
        for entry in fs::read_dir(&self.state).into_iter().flatten().flatten() {
            let file = entry.path();
            let is_gone = |record: Record| record.away.is_empty() && !record.path.exists();
            if file.extension().is_some_and(|end| end == "json") && read(&file).is_some_and(is_gone)
            {
                fs::remove_file(file.with_extension("lock")).ok();
                fs::remove_file(file).ok();
            }
        }
    }

    fn file(&self, key: &Path) -> PathBuf {
        self.state
            .join(format!("{}.json", crate::id_of([&key.to_string_lossy()])))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Answer {
    Allowed,
    Blocked,
}

/// **Only add fields.** An older Doma may read this again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Record {
    pub path: PathBuf,
    /// Another folder in the same place is another project.
    pub folder: String,
    pub is_owners: bool,
    pub came_unpacked: bool,
    pub answer: Option<Answer>,
    /// What needs no question: the owner has allowed it, or it was there before Doma looked.
    pub allowed: Vec<String>,
    /// What stood in a window that was closed without an answer.
    pub seen: Vec<String>,
    /// At the last look, there was nothing to ask about.
    pub is_quiet: bool,
    pub away: Vec<block::Away>,
    pub keys: Vec<block::Key>,
}

/// A project and how things stand with it.
#[derive(Debug, Clone)]
pub struct Project {
    pub root: PathBuf,
    pub record: Record,
    /// All that it starts. Empty for the owner's own projects, where nobody looks.
    pub look: Look,
    file: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Nothing starts, or all of it may.
    Quiet,
    Blocked,
    /// This needs an answer.
    Open(Look),
}

impl Project {
    /// The project around this folder, if there is one. Looks at it, except if it is the owner's.
    pub fn at(places: &Places, folder: &Path) -> io::Result<Option<Project>> {
        let Some(root) = root_of(folder, &places.home) else {
            return Ok(None);
        };
        let repository = whose::repository_of(&root);
        let key = repository.clone().unwrap_or_else(|| root.clone());
        let file = places.file(&key);
        let folder = folder_id(&key);
        let known = read(&file).filter(|record| record.folder == folder && !folder.is_empty());
        let nothing = |root: &Path| Look {
            root: root.to_owned(),
            found: Vec::new(),
            hidden: Vec::new(),
            is_whole: true,
        };
        if let Some(record) = known {
            let look = if record.is_owners {
                nothing(&root)
            } else {
                look(&root, record.came_unpacked)?
            };
            let mut project = Project {
                root,
                record,
                look,
                file,
            };
            let is_quiet = project.state() == State::Quiet;
            if project.record.is_quiet != is_quiet {
                project.record.is_quiet = is_quiet;
                project.save(places)?;
            }
            return Ok(Some(project));
        }
        let is_owners =
            repository.is_some() && whose::is_owners(&root, &whose::accounts(&places.profile));
        let came_unpacked = repository
            .as_deref()
            .map_or(root.join(".git").exists(), |own| {
                whose::made(own) != whose::Made::Here
            });
        let look = if is_owners {
            nothing(&root)
        } else {
            look(&root, came_unpacked)?
        };
        let mut record = Record {
            path: key,
            folder,
            is_owners,
            came_unpacked,
            ..Record::default()
        };
        let opened = Root::open(&root)?;
        let has_none = repository.is_none() && !came_unpacked;
        let files: Vec<&Path> = look
            .found
            .iter()
            .map(|found| found.file.as_path())
            .chain(look.hidden.iter().map(|hidden| hidden.file.as_path()))
            .collect();
        // Without Git, only the files themselves can tell whether they were written here.
        let is_from_here = has_none && whose::were_written_here(&opened, &files);
        for (file, id) in files.iter().zip(look.ids()) {
            if is_from_here || whose::was_there(&opened, file, places.since) {
                record.allowed.push(id);
            }
        }
        let mut project = Project {
            root,
            record,
            look,
            file,
        };
        project.record.is_quiet = project.state() == State::Quiet;
        // A folder without anything to say would only leave files behind.
        if repository.is_some() || !project.look.is_empty() {
            places.forget_what_is_gone();
            project.save(places)?;
        }
        Ok(Some(project))
    }

    /// Whether the project around this folder needs another look when somebody only goes there. What Git changes is looked at right away,
    /// and nobody should wait for that at every `cd`.
    pub fn is_settled(places: &Places, folder: &Path) -> bool {
        root_of(folder, &places.home).is_none_or(|root| {
            let key = whose::repository_of(&root).unwrap_or(root);
            read(&places.file(&key)).is_some_and(|record| {
                record.folder == folder_id(&key)
                    && (record.is_owners
                        || record.is_quiet
                        || record.answer == Some(Answer::Blocked))
            })
        })
    }

    pub fn state(&self) -> State {
        if self.record.is_owners
            || self.look.is_empty() && self.record.answer != Some(Answer::Blocked)
        {
            return State::Quiet;
        }
        if self.record.answer == Some(Answer::Blocked) {
            return State::Blocked;
        }
        let open = self.look.clone().without(&self.record.allowed);
        if open.is_empty() {
            State::Quiet
        } else {
            State::Open(open)
        }
    }

    /// Whether the owner has closed a window with exactly this in it.
    pub fn was_seen(&self, open: &Look) -> bool {
        open.ids().iter().all(|id| self.record.seen.contains(id))
    }

    /// Whether something of this project was answered or there before, so the question is about something new in it.
    pub fn is_known(&self) -> bool {
        !self.record.allowed.is_empty()
    }

    /// `shown`: what stood in the window. What the project has got meanwhile is a new question. Without a window, all of it is meant.
    pub fn allow(&mut self, places: &Places, shown: Option<&Look>) -> io::Result<()> {
        let done = block::give_back(places, &self.root, &mut self.record);
        self.look = look(&self.root, self.record.came_unpacked)?;
        self.record.answer = Some(Answer::Allowed);
        for id in shown.unwrap_or(&self.look).ids() {
            if !self.record.allowed.contains(&id) {
                self.record.allowed.push(id);
            }
        }
        self.record.seen.clear();
        self.save(places)?;
        done
    }

    /// The owner wants to answer once more. Until then, the project is as if nobody had.
    pub fn ask_again(&mut self, places: &Places) -> io::Result<()> {
        block::give_back(places, &self.root, &mut self.record)?;
        self.look = look(&self.root, self.record.came_unpacked)?;
        self.record.answer = None;
        self.record.allowed.clear();
        self.save(places)
    }

    /// Blocks everything that can be blocked. What comes later is blocked, too, without a question.
    pub fn block(&mut self, places: &Places) -> io::Result<()> {
        let before = self.record.clone();
        self.record.answer = Some(Answer::Blocked);
        self.record.allowed.clear();
        self.record.seen.clear();
        // The answer counts even if a file can't be moved.
        let done = block::put_away(places, &self.root, &self.look, &mut self.record);
        if self.record != before {
            self.save(places)?;
        }
        done
    }

    pub fn closed(&mut self, places: &Places, open: &Look) -> io::Result<()> {
        self.record.seen = open.ids();
        self.save(places)
    }

    fn save(&self, places: &Places) -> io::Result<()> {
        make_private(&places.state)?;
        let _turn = turn(&places.state)?;
        let mut file = tempfile::NamedTempFile::new_in(&places.state)?;
        file.write_all(&serde_json::to_vec_pretty(&self.record)?)?;
        file.as_file().sync_all()?;
        file.persist(&self.file).map_err(|error| error.error)?;
        Ok(())
    }

    /// Held by whoever asks about this project.
    pub fn lock_file(&self, places: &Places) -> io::Result<PathBuf> {
        make_private(&places.state)?;
        Ok(self.file.with_extension("lock"))
    }
}

/// Only the owner looks into it.
pub fn make_private(folder: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
}

/// Two programs may write at the same time.
fn turn(state: &Path) -> io::Result<File> {
    let file = File::options()
        .create(true)
        .append(true)
        .open(state.join("lock"))?;
    rustix::fs::flock(&file, FlockOperation::LockExclusive)?;
    Ok(file)
}

fn read(file: &Path) -> Option<Record> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// The device, the number and the birth of a folder. A project that somebody clones into the same place has others.
fn folder_id(folder: &Path) -> String {
    use std::os::unix::fs::MetadataExt;
    let Ok(stat) = fs::metadata(folder) else {
        return String::new();
    };
    let born = times(rustix::fs::CWD, folder).map_or(0, |times| times.born.as_nanos());
    // The number of the device changes with every start for some file systems.
    format!("{}-{born}", stat.ino())
}
