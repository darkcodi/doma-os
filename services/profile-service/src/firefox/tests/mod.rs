//! A computer in a temporary folder, with a made-up Firefox. **No test ever looks for the Firefox of whoever runs it:** where it is, is a field of
//! [`Places`], and here that is always the temporary folder.

mod crashes;
mod ends;
mod looks;
mod made_up;
mod others;
mod real;

use super::folder::cuts;
use super::lock::LOCK;
use super::look::now;
use super::memory::{FILE, NUMBER, PLACE};
use super::{About, Fetched, Firefox, Looked, Why};
use crate::error::Result;
use crate::places::Places;
use doma_firefox::look::{Answer, Memory, Question, Seen, Which, checksum};
use doma_firefox::{
    BOOKMARKS, Item, Key, Mark, SETTINGS, Settings, Tree, Value, changes, is_blank, read,
    read_bookmarks, write, write_bookmarks,
};
use doma_firefox_files::reader::testing;
use doma_history::Root;
use made_up::Files;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

/// This test program is also the one that reads Firefox's files, started again by the tests.
#[test]
fn itself() {
    testing::reader();
}

const PAGE: &str = "browser.startup.page";

fn page() -> Key {
    Key::preference(PAGE)
}

fn mark(title: &str) -> Item {
    Item::Mark(Mark {
        title: title.into(),
        url: format!("https://{title}.example/"),
        added: 1_700_000_000,
        ..Mark::default()
    })
}

fn toolbar(titles: &[&str]) -> Tree {
    Tree {
        toolbar: titles.iter().map(|title| mark(title)).collect(),
        ..Tree::default()
    }
}

fn titles(tree: &Tree) -> Vec<String> {
    let marks = tree.marks().into_iter();
    marks.map(|(_, mark)| mark.title.clone()).collect()
}

struct Computer {
    root: PathBuf,
    /// Gone with the first one that has it.
    _folder: Arc<tempfile::TempDir>,
    firefox: Arc<Firefox>,
    /// Which of the two files some version has already.
    versions: Which,
    is_visit: bool,
    sign_in: u32,
    fetched: Fetched,
}

impl Computer {
    /// Firefox is installed as a part of the system, and was never open.
    fn new() -> Computer {
        testing::read_here("firefox::tests::itself");
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("computer");
        let computer = Computer::at(Arc::new(folder), root);
        computer.installs("sw");
        fs::create_dir_all(computer.profile_folder()).unwrap();
        computer
    }

    fn at(folder: Arc<tempfile::TempDir>, root: PathBuf) -> Computer {
        let home = root.join("home");
        let at = |name: &str| root.join(name);
        let places = Places {
            profile: home.join(".config/doma"),
            state: home.join(".local/state/doma"),
            firefox: Some(super::Theirs::at(home.clone())),
            home,
            system: at("system"),
            about: at("system.json"),
            greeter: at("greeter"),
            programs: at("bin"),
            apps: at("apps"),
            profiles: at("profiles"),
            firmware: at("efivars"),
        };
        Computer {
            firefox: Arc::new(Firefox::of(&places).unwrap()),
            root,
            _folder: folder,
            versions: Which::default(),
            is_visit: false,
            sign_in: 1,
            fetched: Fetched::default(),
        }
    }

    /// One that somebody has used, and that is closed.
    fn with_firefox() -> Computer {
        let computer = Computer::new();
        Files::make(&computer.place());
        computer
    }

    /// The same, after the first look, and with everything in a version.
    fn settled() -> Computer {
        let mut computer = Computer::with_firefox();
        computer.look();
        computer.commits();
        computer
    }

    /// Puts a Firefox into the system, or into a set of apps.
    fn installs(&self, into: &str) {
        let package = self.root.join("store/firefox");
        fs::create_dir_all(package.join("share/applications")).unwrap();
        fs::create_dir_all(package.join("lib/firefox")).unwrap();
        fs::write(package.join("share/applications/firefox.desktop"), "").unwrap();
        let about = "[App]\nName=Firefox\nVersion=162.0.2\nBuildID=1\n";
        fs::write(package.join("lib/firefox/application.ini"), about).unwrap();
        let place = self.root.join("system").join(into).join("share");
        fs::create_dir_all(&place).unwrap();
        let entries = package.join("share/applications");
        std::os::unix::fs::symlink(entries, place.join("applications")).unwrap();
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// Where Firefox keeps its profiles.
    fn place(&self) -> PathBuf {
        self.home().join(".config/mozilla/firefox")
    }

    fn files(&self) -> Files {
        Files(self.place().join(made_up::NAME))
    }

    /// The folder of this computer in the profile.
    fn profile_folder(&self) -> PathBuf {
        self.home().join(".config/doma/hosts/laptop")
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.profile_folder().join(name)).unwrap_or_default()
    }

    /// Somebody writes into the profile: a program, an editor, or Git.
    fn writes(&self, name: &str, text: &str) {
        fs::write(self.profile_folder().join(name), text).unwrap();
    }

    fn wishes(&self, key: Key, value: Option<Value>) {
        let new = write(&self.text(SETTINGS), &[(key, value)].into()).unwrap();
        self.writes(SETTINGS, &new);
    }

    fn wishes_bookmarks(&self, tree: &Tree) {
        let new = write_bookmarks(&self.text(BOOKMARKS), tree).unwrap();
        self.writes(BOOKMARKS, &new);
    }

    /// The owner has clicked in a window of Doma, and both files come from that.
    fn trusts(&self) {
        let texts = [SETTINGS, BOOKMARKS].map(|name| checksum(self.text(name)));
        let [settings, bookmarks] = texts;
        let learns = |memory: &mut Memory| {
            memory.settings_texts.learn(settings);
            memory.bookmark_texts.learn(bookmarks);
        };
        self.firefox.remember(learns).unwrap();
    }

    /// What `firefox.toml` says.
    fn says(&self) -> Settings {
        read(&self.text(SETTINGS)).unwrap().known.settings
    }

    fn says_bookmarks(&self) -> Tree {
        read_bookmarks(&self.text(BOOKMARKS)).unwrap().tree
    }

    fn commits(&mut self) {
        self.versions = Which {
            settings: !is_blank(&self.text(SETTINGS)),
            bookmarks: !is_blank(&self.text(BOOKMARKS)),
        };
    }

    /// The next service, which knows only what is on the disk.
    fn restarts(&mut self) {
        self.firefox = Arc::new(Firefox::of(&self.firefox.places).unwrap());
    }

    fn about<T>(&self, why: Why, work: impl FnOnce(&About<'_>) -> T) -> T {
        let folder = Root::open(&self.profile_folder()).unwrap();
        let versions = self.versions;
        work(&About {
            why,
            folder: &folder,
            is_in_a_version: &|name| match name == SETTINGS {
                true => versions.settings,
                false => versions.bookmarks,
            },
            is_visit: self.is_visit,
            sign_in: &self.sign_in.to_string(),
            fetched: &self.fetched,
            before_writing: &|| {},
        })
    }

    fn try_look(&self, why: Why) -> Result<Looked> {
        self.about(why, |about| self.firefox.look(about))
    }

    fn look(&self) -> Looked {
        self.try_look(Why::Asked).unwrap()
    }

    fn answers(&self, question: &Question, answer: Answer) -> Looked {
        let answered = |about: &About<'_>| self.firefox.answer(about, question, answer).unwrap();
        self.about(Why::Asked, answered)
    }

    fn memory(&self) -> Memory {
        let file = self.home().join(PLACE).join(FILE);
        serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
    }

    fn seen(&self) -> Seen {
        self.memory().seen[made_up::NAME].clone()
    }

    fn number(&self) -> String {
        let number = self.home().join(".local/state/doma").join(NUMBER);
        fs::read_to_string(number).unwrap_or_default()
    }

    /// Without news, nothing gets to the disk.
    fn is_quiet(&self) {
        let before = all_files(&self.root);
        let looked = self.look();
        assert_eq!(looked.changed, Which::default());
        let after = all_files(&self.root);
        for (name, file) in &after {
            assert_eq!(before.get(name), Some(file), "{name:?} was written");
        }
        assert_eq!(before.len(), after.len());
    }

    /// Both sides say the same.
    fn is_even(&self) {
        let memory = self.memory();
        let is = |what: &str, one: &Settings, other: &Settings| {
            let differs = changes(one, other);
            assert!(differs.is_empty(), "{what}: {differs:?}");
        };
        is("the file", &memory.agreed, &self.says());
        let had = memory.seen[made_up::NAME].settings.clone().unwrap();
        is("Firefox", &memory.agreed, &had);
        assert!(self.seen().step.is_none());
        assert_eq!(leftovers(&self.root), Vec::<PathBuf>::new());
    }

    /// The same disk once more, with all times.
    fn copy(&self, name: &str) -> Computer {
        let to = self._folder.path().join(name);
        let mut copy = Command::new("cp");
        let done = copy.arg("-a").arg(&self.root).arg(&to).status();
        assert!(done.unwrap().success());
        Computer {
            versions: self.versions,
            is_visit: self.is_visit,
            sign_in: self.sign_in,
            fetched: self.fetched.clone(),
            ..Computer::at(Arc::clone(&self._folder), to)
        }
    }
}

type AllFiles = std::collections::BTreeMap<PathBuf, (std::time::SystemTime, u64)>;

/// Every file, when it was written, and which one it is.
fn all_files(root: &Path) -> AllFiles {
    use std::os::unix::fs::MetadataExt;
    let mut all = AllFiles::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap().flatten() {
            let about = entry.path().symlink_metadata().unwrap();
            match about.is_dir() {
                true => folders.push(entry.path()),
                false => {
                    let what = (about.modified().unwrap(), about.ino());
                    all.insert(entry.path(), what);
                }
            }
        }
    }
    all
}

/// New files that never got to their place.
fn leftovers(root: &Path) -> Vec<PathBuf> {
    let is_new = |path: &PathBuf| {
        let name = path.file_name().unwrap_or_default();
        name.as_encoded_bytes().starts_with(b".doma-")
    };
    all_files(root).into_keys().filter(is_new).collect()
}
