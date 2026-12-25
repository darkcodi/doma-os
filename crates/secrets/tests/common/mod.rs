//! Computers with a home folder, a key and a repository each, and a Git host between them.

#![allow(dead_code)]

use doma_secrets::{Asking, For, Merged, RecoveryKey, Secrets, merge_keys};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub const KEYS: &str = "secrets/keys.toml";

pub type Files = BTreeMap<String, Vec<u8>>;

/// What everybody has pushed.
#[derive(Default)]
pub struct Host {
    pub files: Files,
}

pub struct Computer {
    dir: tempfile::TempDir,
    pub name: String,
    pub secrets: Secrets,
    /// What this computer has last seen of the host.
    base: Files,
}

impl Computer {
    /// A fresh installation with an empty home folder and a new key.
    pub fn new(name: &str) -> Computer {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["home", "repo"] {
            std::fs::create_dir(dir.path().join(folder)).unwrap();
        }
        let secrets =
            Secrets::open(&dir.path().join("repo"), &dir.path().join("state/doma/key")).unwrap();
        Computer {
            dir,
            name: name.into(),
            secrets,
            base: Files::new(),
        }
    }

    pub fn first(name: &str) -> (Computer, RecoveryKey) {
        let computer = Computer::new(name);
        let recovery = RecoveryKey::generate();
        computer.secrets.set_up(name, &recovery).unwrap();
        (computer, recovery)
    }

    pub fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    pub fn repo(&self) -> PathBuf {
        self.dir.path().join("repo")
    }

    pub fn key(&self) -> PathBuf {
        self.dir.path().join("state/doma/key")
    }

    /// As after a restart.
    pub fn restart(&mut self) {
        self.secrets = Secrets::open(&self.repo(), &self.key()).unwrap();
    }

    pub fn write(&self, path: &str, content: impl AsRef<[u8]>) {
        let file = self.home().join(path.strip_prefix("~/").unwrap());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content).unwrap();
    }

    pub fn read(&self, path: &str) -> Vec<u8> {
        std::fs::read(self.home().join(path.strip_prefix("~/").unwrap())).unwrap()
    }

    pub fn mode(&self, path: &str) -> u32 {
        let file = self.home().join(path.strip_prefix("~/").unwrap());
        std::fs::symlink_metadata(file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    }

    /// Everything in this computer's repository.
    pub fn repository(&self) -> Files {
        files(&self.repo())
    }

    pub fn put(&self, path: &str, bytes: &[u8]) {
        let file = self.repo().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }

    pub fn set_repository(&self, new: &Files) {
        for path in self.repository().keys() {
            std::fs::remove_file(self.repo().join(path)).unwrap();
        }
        for (path, bytes) in new {
            self.put(path, bytes);
        }
    }

    pub fn push(&mut self, host: &mut Host) {
        assert_eq!(self.base, host.files, "get the changes first");
        host.files = self.repository();
        self.base = host.files.clone();
    }

    /// **Get changes**, as the profile service does it. Returns the files that both have changed.
    pub fn get_changes(&mut self, host: &Host) -> Vec<String> {
        let (ours, theirs) = (self.repository(), &host.files);
        let paths: BTreeSet<&String> = ours.keys().chain(theirs.keys()).collect();
        let mut merged = Files::new();
        let mut ask = Vec::new();
        for path in paths {
            let of = |files: &Files| files.get(path).cloned();
            let (base, our, their) = (of(&self.base), of(&ours), of(theirs));
            let result = if path == KEYS {
                let text = |bytes: Option<Vec<u8>>| String::from_utf8(bytes.unwrap_or_default());
                let keys = merge_keys(
                    &text(base).unwrap(),
                    &text(our).unwrap(),
                    &text(their).unwrap(),
                );
                Some(keys.unwrap().into_bytes())
            } else {
                match self
                    .secrets
                    .merge(base.as_deref(), our.as_deref(), their.as_deref())
                {
                    Merged::Ours => our,
                    Merged::Theirs => their,
                    Merged::Ask => {
                        ask.push(path.clone());
                        our
                    }
                }
            };
            if let Some(bytes) = result {
                merged.insert(path.clone(), bytes);
            }
        }
        self.set_repository(&merged);
        self.base = host.files.clone();
        ask
    }

    /// The only computer that asks.
    pub fn request(&self) -> Asking {
        let mut asking = self.secrets.asking().unwrap();
        assert_eq!(asking.len(), 1, "{asking:?}");
        asking.remove(0)
    }

    /// Lets another computer in, through the host.
    pub fn let_in(&mut self, new: &mut Computer, host: &mut Host) {
        new.get_changes(host);
        let code = new.secrets.ask(&new.name).unwrap().code;
        new.push(host);
        self.get_changes(host);
        let request = self.request();
        assert_eq!(request.code, code);
        self.secrets.allow(&request).unwrap();
        self.push(host);
        new.get_changes(host);
    }

    pub fn password(&self, name: &str) -> Option<Vec<u8>> {
        self.secrets.read_password(name).ok().map(|p| p.to_vec())
    }
}

pub fn files(root: &Path) -> Files {
    let mut found = Files::new();
    let mut waiting = vec![root.to_owned()];
    while let Some(folder) = waiting.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() && !path.is_symlink() {
                waiting.push(path);
            } else if path.is_file() {
                let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                found.insert(name.to_owned(), std::fs::read(&path).unwrap());
            }
        }
    }
    found
}

pub fn only(name: &str) -> For {
    For::Computer(name.into())
}

pub fn contains(files: &Files, needle: &[u8]) -> bool {
    files
        .values()
        .any(|bytes| bytes.windows(needle.len()).any(|w| w == needle))
}
