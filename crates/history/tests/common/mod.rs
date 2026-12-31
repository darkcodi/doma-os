//! Profiles in temporary folders, one for each computer, and a bare repository that they share.

// Every test file uses another part of this.
#![allow(dead_code)]

use doma_bus::types::{Answer, Uncommitted, Version};
use doma_history::{Cancel, Got, KeyHolder, NoKey, Options, Outcome, Repository, Side};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

pub const PROFILE: &str = r#"# The profile of the tests.
schema = 1
name = "Animation studio"
build = "1.0"

[appearance]
wallpaper = { file = "assets/default.jpg", fit = "fill" }

[software]
apps = [
  "firefox",
]

[services]
printing = true

[keep]
folders = [
  "~/Documents",
  "~/Projects",
]
"#;

/// The profile of `docs/PROFILES.md` after the three clicks.
pub const STUDIO: &str = r#"# The profile of the tests.
schema = 1
name = "Animation studio"
build = "1.0"

[appearance]
wallpaper = { file = "assets/harbor.jpg", fit = "fill" }

[software]
apps = [
  "firefox",
  "blender",
]

[services]
printing = true

[keep]
folders = [
  "~/Documents",
  "~/Projects",
]

[[shortcut]]
keys = "Super+B"
open = "blender"
"#;

/// One computer with a profile folder and a home folder.
pub struct Computer {
    pub name: String,
    pub dir: TempDir,
    pub repository: Repository,
}

impl Computer {
    /// The profile of the tests, as the only version.
    pub fn with_profile(name: &str) -> Computer {
        let computer = Computer::empty(name);
        computer.write("doma.toml", PROFILE);
        computer.write("assets/default.jpg", "a picture");
        computer.write("flake.lock", lock(100, 100));
        computer.commit("Start");
        computer
    }

    pub fn empty(name: &str) -> Computer {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("home")).unwrap();
        let repository = Repository::open(&dir.path().join("doma"), options(name, &dir)).unwrap();
        Computer {
            name: name.into(),
            dir,
            repository,
        }
    }

    /// Another computer that starts from the shared repository.
    pub fn joining(name: &str, shared: &Shared) -> Computer {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("home")).unwrap();
        let folder = dir.path().join("doma");
        let repository = Repository::join(
            &folder,
            &shared.address(),
            options(name, &dir),
            &Cancel::new(),
        )
        .unwrap();
        Computer {
            name: name.into(),
            dir,
            repository,
        }
    }

    /// The same folder, opened again as after a restart of the program.
    pub fn reopened(self) -> Computer {
        let options = options(&self.name, &self.dir);
        let repository = Repository::open(&self.folder(), options).unwrap();
        Computer { repository, ..self }
    }

    pub fn folder(&self) -> PathBuf {
        self.dir.path().join("doma")
    }

    pub fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    pub fn write(&self, file: &str, text: impl AsRef<[u8]>) {
        let path = self.folder().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    pub fn write_home(&self, file: &str, text: &str) {
        let path = self.home().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Replaces text in a file, which has to be there exactly once.
    pub fn edit(&self, file: &str, old: &str, new: &str) {
        let text = self.read(file);
        assert_eq!(text.matches(old).count(), 1, "{old:?} in {file}:\n{text}");
        self.write(file, text.replace(old, new));
    }

    pub fn read(&self, file: &str) -> String {
        let path = self.folder().join(file);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    pub fn has(&self, file: &str) -> bool {
        self.folder().join(file).symlink_metadata().is_ok()
    }

    pub fn remove(&self, file: &str) {
        std::fs::remove_file(self.folder().join(file)).unwrap();
    }

    /// Everything in the profile folder but Git's own files, with contents.
    pub fn files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        files_in(&self.folder())
    }

    pub fn commit(&self, message: &str) -> String {
        self.repository.commit(message, &[]).unwrap()
    }

    pub fn uncommitted(&self) -> Vec<Uncommitted> {
        self.repository.uncommitted().unwrap()
    }

    /// The sentences of Your changes.
    pub fn said(&self) -> Vec<String> {
        let changes = self.uncommitted().into_iter();
        changes.map(|c| c.difference.text).collect()
    }

    /// The ID of the change with these words in its sentence.
    pub fn change(&self, words: &str) -> String {
        let changes = self.uncommitted();
        let mut found = changes.iter().filter(|c| c.difference.text.contains(words));
        let id = found.next().map(|c| c.id.clone());
        assert!(
            found.next().is_none(),
            "{words:?} isn't one change: {changes:#?}"
        );
        id.unwrap_or_else(|| panic!("no change with {words:?} in {changes:#?}"))
    }

    pub fn versions(&self) -> Vec<Version> {
        self.repository.versions(0).unwrap()
    }

    pub fn messages(&self) -> Vec<String> {
        self.versions().into_iter().map(|v| v.message).collect()
    }

    pub fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    /// The owner's own git, in the profile folder.
    pub fn git(&self, args: &[&str]) -> String {
        git(&self.folder(), args)
    }

    pub fn push(&self, shared: &Shared) -> doma_history::Pushed {
        self.repository
            .push(&shared.address(), &Cancel::new())
            .unwrap()
    }

    pub fn look(&self, shared: &Shared) -> Vec<(String, u32)> {
        let found = self
            .repository
            .look(&shared.address(), &Cancel::new())
            .unwrap();
        found
            .into_iter()
            .map(|f| (f.computer, f.versions))
            .collect()
    }

    pub fn get(&self, shared: &Shared) -> Got {
        self.look(shared);
        match self.repository.get_changes(&[], &NoKey).unwrap() {
            Outcome::Got(got) => got,
            other => panic!("{other:#?}"),
        }
    }

    pub fn questions(&self, shared: &Shared) -> Vec<doma_bus::types::Question> {
        self.look(shared);
        match self.repository.get_changes(&[], &NoKey).unwrap() {
            Outcome::Questions(questions) => questions,
            other => panic!("{other:#?}"),
        }
    }

    pub fn answer(&self, answers: &[(&str, &str)]) -> Got {
        self.answer_with(answers, &NoKey)
    }

    pub fn answer_with(&self, answers: &[(&str, &str)], holder: &dyn KeyHolder) -> Got {
        let answers: Vec<Answer> = answers
            .iter()
            .map(|(question, keep)| Answer {
                question: (*question).into(),
                keep: (*keep).into(),
            })
            .collect();
        match self.repository.get_changes(&answers, holder).unwrap() {
            Outcome::Got(got) => got,
            other => panic!("{other:#?}"),
        }
    }
}

fn options(name: &str, dir: &TempDir) -> Options {
    Options {
        computer: Some(name.into()),
        author: "Amber".into(),
        home: Some(dir.path().join("home")),
        known_hosts: Some(dir.path().join("known_hosts")),
        ..Options::default()
    }
}

/// A bare repository, as a Git host has it.
pub struct Shared(pub TempDir);

impl Shared {
    pub fn new() -> Shared {
        let dir = tempfile::tempdir().unwrap();
        git(
            dir.path(),
            &["init", "--quiet", "--bare", "--initial-branch=main", "."],
        );
        Shared(dir)
    }

    pub fn address(&self) -> String {
        self.0.path().to_str().unwrap().into()
    }

    pub fn git(&self, args: &[&str]) -> String {
        git(self.0.path(), args)
    }
}

pub fn git(folder: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Amber by hand")
        .env("GIT_AUTHOR_EMAIL", "amber@example.org")
        .env("GIT_COMMITTER_NAME", "Amber by hand")
        .env("GIT_COMMITTER_EMAIL", "amber@example.org")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim_end().into()
}

pub fn files_in(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(here) = folders.pop() {
        for entry in std::fs::read_dir(here).unwrap() {
            let path = entry.unwrap().path();
            let about = path.symlink_metadata().unwrap();
            if about.is_dir() {
                if path != folder.join(".git") {
                    folders.push(path);
                }
                continue;
            }
            let content = if about.is_symlink() {
                std::fs::read_link(&path)
                    .unwrap()
                    .into_os_string()
                    .into_encoded_bytes()
            } else {
                std::fs::read(&path).unwrap()
            };
            found.insert(path.strip_prefix(folder).unwrap().to_path_buf(), content);
        }
    }
    found
}

/// A `flake.lock` with inputs that changed at these times.
pub fn lock(doma: u64, nixpkgs: u64) -> String {
    format!(
        r#"{{"nodes":{{"doma":{{"locked":{{"lastModified":{doma}}}}},"nixpkgs":{{"locked":{{"lastModified":{nixpkgs}}}}},"root":{{"inputs":{{}}}}}},"root":"root","version":7}}
"#
    )
}

/// `desktop` and `thinkpad` on one repository.
pub fn two_computers() -> (Shared, Computer, Computer) {
    let shared = Shared::new();
    let desktop = Computer::with_profile("desktop");
    for name in ["desktop", "thinkpad"] {
        let hardware = "platform = \"x86_64-linux\"\n";
        desktop.write(&format!("hosts/{name}/hardware.toml"), hardware);
    }
    desktop.commit("Two computers");
    desktop.push(&shared);
    let thinkpad = Computer::joining("thinkpad", &shared);
    (shared, desktop, thinkpad)
}

/// "Encryption" that a test can see through: the content backwards, behind a number that differs every time.
pub struct Backwards;

pub fn encrypt(content: &str, number: u32) -> String {
    format!("age{number}:{}", content.chars().rev().collect::<String>())
}

impl KeyHolder for Backwards {
    fn merge_secret(&self, base: Option<&[u8]>, here: Option<&[u8]>, there: Option<&[u8]>) -> Side {
        let open = |side: Option<&[u8]>| side.map(|bytes| self.open(bytes));
        match (open(base), open(here), open(there)) {
            (_, here, there) if here == there => Side::Here,
            (base, here, _) if here == base => Side::There,
            (base, _, there) if there == base => Side::Here,
            _ => Side::Ask,
        }
    }

    fn merge_keys(&self, _: &str, here: &str, there: &str) -> Option<String> {
        let mut lines: Vec<&str> = here.lines().chain(there.lines()).collect();
        lines.sort();
        lines.dedup();
        Some(lines.join("\n") + "\n")
    }

    fn is_usable(&self, keys: &str) -> bool {
        !keys.contains("junk")
    }

    fn open(&self, encrypted: &[u8]) -> Option<Vec<u8>> {
        let text = std::str::from_utf8(encrypted).ok()?;
        let content = text.split_once(':')?.1;
        Some(content.chars().rev().collect::<String>().into_bytes())
    }
}
