//! Archives of every kind, also ones that no program would make, and a folder to unpack them into.
#![allow(dead_code)]

use doma_archives::{Error, Order, Report, unpack};
use std::fs;
use std::io::{Cursor, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;

/// 24 December 2026, 13:05:06 UTC.
pub const TIME: u64 = 1_798_117_506;

/// In a thread of its own, because it can do nothing else afterwards.
pub fn apart<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| scope.spawn(work).join().unwrap())
}

/// New files are for everybody to read, whatever the computer that tests has set.
pub fn usual_rights() {
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o022));
}

pub struct Stage {
    dir: tempfile::TempDir,
    pub order: Order,
}

impl Stage {
    /// An archive with this name and content, beside an empty folder. Around both is a file that nobody may touch.
    pub fn new(name: &str, content: &[u8]) -> Self {
        usual_rights();
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join(name);
        fs::write(&archive, content).unwrap();
        fs::write(dir.path().join("mine"), "mine").unwrap();
        let into = dir.path().join("new");
        fs::create_dir(&into).unwrap();
        let order = Order {
            archive,
            into,
            ..Order::default()
        };
        Stage { dir, order }
    }

    pub fn unpack(&self) -> Result<Report, Error> {
        let result = apart(|| unpack(&self.order, &mut |_| {}));
        let around: Vec<String> = names(self.dir.path());
        let archive = self.order.archive.file_name().unwrap().to_str().unwrap();
        let mut expected = vec![archive.to_owned(), "mine".into(), "new".into()];
        expected.sort();
        assert_eq!(around, expected, "something is outside of the folder");
        assert_eq!(fs::read(self.dir.path().join("mine")).unwrap(), b"mine");
        result
    }

    pub fn at(&self, path: &str) -> PathBuf {
        self.order.into.join(path)
    }

    pub fn read(&self, path: &str) -> String {
        fs::read_to_string(self.at(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    pub fn mode(&self, path: &str) -> u32 {
        fs::metadata(self.at(path)).unwrap().permissions().mode() & 0o7777
    }

    pub fn time(&self, path: &str) -> i64 {
        fs::metadata(self.at(path)).unwrap().mtime()
    }

    /// Everything that is there, with a slash after folders.
    pub fn all(&self) -> Vec<String> {
        fn walk(folder: &Path, above: &str, all: &mut Vec<String>) {
            for name in names(folder) {
                let path = folder.join(&name);
                let stat = fs::symlink_metadata(&path).unwrap();
                match stat.is_dir() {
                    true => {
                        all.push(format!("{above}{name}/"));
                        walk(&path, &format!("{above}{name}/"), all);
                    }
                    false => all.push(format!("{above}{name}")),
                }
            }
        }
        let mut all = Vec::new();
        walk(&self.order.into, "", &mut all);
        all
    }
}

fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The names of what was left out, and why.
pub fn left(report: &Report) -> Vec<(&str, &str)> {
    let left = report.left.iter();
    left.map(|(name, why)| (name.as_str(), why.as_str()))
        .collect()
}

/// A tar, entry by entry, with whatever name it is.
pub struct Tar(pub Vec<u8>);

impl Tar {
    pub fn new() -> Self {
        Tar(Vec::new())
    }

    pub fn add(mut self, kind: u8, name: &str, link: &str, mode: u32, content: &[u8]) -> Self {
        let long =
            |kind: u8, text: &str| (text.len() > 99).then(|| block(kind, "@", "", 0, text.len()));
        for (kind, text) in [(b'L', name), (b'K', link)] {
            if let Some(header) = long(kind, text) {
                self.0.extend(header);
                self.content(text.as_bytes());
            }
        }
        let short = |text: &str| text.get(..99).unwrap_or(text).to_owned();
        self.0
            .extend(block(kind, &short(name), &short(link), mode, content.len()));
        self.content(content);
        self
    }

    fn content(&mut self, content: &[u8]) {
        self.0.extend(content);
        self.0.resize(self.0.len().next_multiple_of(512), 0);
    }

    pub fn file(self, name: &str, content: &str) -> Self {
        self.add(b'0', name, "", 0o644, content.as_bytes())
    }

    pub fn folder(self, name: &str) -> Self {
        self.add(b'5', name, "", 0o755, b"")
    }

    pub fn link(self, name: &str, to: &str) -> Self {
        self.add(b'2', name, to, 0o777, b"")
    }

    pub fn end(mut self) -> Vec<u8> {
        self.0.resize(self.0.len() + 1024, 0);
        self.0
    }
}

pub fn block(kind: u8, name: &str, link: &str, mode: u32, size: usize) -> Vec<u8> {
    let mut block = vec![0; 512];
    let mut put = |at: usize, text: &[u8]| block[at..at + text.len()].copy_from_slice(text);
    put(0, name.as_bytes());
    put(100, format!("{mode:07o}").as_bytes());
    put(124, format!("{size:011o}").as_bytes());
    put(136, format!("{TIME:011o}").as_bytes());
    put(148, b"        ");
    put(156, &[kind]);
    put(157, link.as_bytes());
    put(257, b"ustar\x0000");
    let sum: u32 = block.iter().map(|byte| u32::from(*byte)).sum();
    block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    block
}

/// A ZIP with these files.
pub fn zip(files: &[(&str, &[u8])], options: SimpleFileOptions) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        match name.ends_with('/') {
            true => zip.add_directory(*name, options).unwrap(),
            false => {
                zip.start_file(*name, options).unwrap();
                zip.write_all(content).unwrap();
            }
        }
    }
    zip.finish().unwrap().into_inner()
}

/// The same bytes with something else in them, wherever that is.
pub fn swapped(mut bytes: Vec<u8>, old: &[u8], new: &[u8]) -> Vec<u8> {
    assert_eq!(old.len(), new.len());
    let mut any = false;
    for at in 0..=bytes.len() - old.len() {
        if &bytes[at..at + old.len()] == old {
            bytes[at..at + new.len()].copy_from_slice(new);
            any = true;
        }
    }
    assert!(any);
    bytes
}
