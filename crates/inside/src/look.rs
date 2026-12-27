//! Everything about the files in a folder, to compare it with another time or place.

use rustix::fs::{lgetxattr, llistxattr};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// What is in a folder, by the path below it.
pub type Look = BTreeMap<String, Entry>;

/// The fields are in the order of the alphabet, because [`short`] goes by the text of all this and `boots.py` sorts it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Extended attributes, their values in hexadecimal.
    pub attributes: BTreeMap<String, String>,
    /// In nanoseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<i64>,
    /// The checksum of a file, or where a link leads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// As `ls` shows it.
    pub mode: String,
    /// All of its names, for a file with several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names: Option<Vec<String>>,
    pub owner: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

impl Entry {
    pub fn is_folder(&self) -> bool {
        self.mode.starts_with('d')
    }
}

/// `None` if there is no such folder.
pub fn look(top: &Path) -> io::Result<Option<Look>> {
    if !top.is_dir() {
        return Ok(None);
    }
    let mut found = Look::new();
    let mut names: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    let mut folders = vec![top.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            let below = path.strip_prefix(top).unwrap_or(&path);
            let below = below.to_string_lossy().into_owned();
            let info = path.symlink_metadata()?;
            let mut entry = Entry {
                attributes: attributes(&path)?,
                changed: Some(info.mtime() * 1_000_000_000 + info.mtime_nsec()),
                mode: mode(&info),
                owner: format!("{}:{}", info.uid(), info.gid()),
                ..Entry::default()
            };
            if info.is_file() {
                entry.content = Some(checksum(&path)?);
                entry.size = Some(info.size());
                names.entry(info.ino()).or_default().push(below.clone());
            } else if info.is_symlink() {
                let target = fs::read_link(&path)?;
                entry.content = Some(target.to_string_lossy().into_owned());
            } else if info.is_dir() {
                folders.push(path);
            }
            found.insert(below, entry);
        }
    }
    for mut same in names.into_values().filter(|same| same.len() > 1) {
        same.sort();
        for name in &same {
            if let Some(entry) = found.get_mut(name) {
                entry.names = Some(same.clone());
            }
        }
    }
    Ok(Some(found))
}

/// One checksum for everything but the times of folders: a folder that was put together again has the time at which that
/// happened.
pub fn short(found: &Look) -> String {
    let mut found = found.clone();
    for entry in found.values_mut().filter(|entry| entry.is_folder()) {
        entry.changed = None;
    }
    let text = serde_json::to_string(&found).unwrap_or_default();
    hex::encode(Sha256::digest(text))
}

fn attributes(path: &Path) -> io::Result<BTreeMap<String, String>> {
    // The most that Linux has for one file.
    let mut names = vec![0; 64 * 1024];
    let length = match llistxattr(path, &mut names[..]) {
        Err(Errno::NOTSUP) => 0,
        other => other?,
    };
    let mut found = BTreeMap::new();
    for name in names[..length].split_inclusive(|byte| *byte == 0) {
        let name: CString = CStr::from_bytes_with_nul(name)
            .map_err(io::Error::other)?
            .into();
        let mut value = vec![0; 64 * 1024];
        let length = lgetxattr(path, &name, &mut value[..])?;
        found.insert(
            name.to_string_lossy().into_owned(),
            hex::encode(&value[..length]),
        );
    }
    Ok(found)
}

/// Such as `drwxr-xr-x`.
fn mode(info: &Metadata) -> String {
    let mode = info.mode();
    let kind = match mode & 0o170000 {
        0o040000 => 'd',
        0o120000 => 'l',
        0o140000 => 's',
        0o060000 => 'b',
        0o020000 => 'c',
        0o010000 => 'p',
        _ => '-',
    };
    let mut text = String::from(kind);
    // The sticky bit and those for the user and the group take the place of an `x`.
    for (shift, special, letter) in [(6, 0o4000, 's'), (3, 0o2000, 's'), (0, 0o1000, 't')] {
        let bits = mode >> shift;
        text.push(if bits & 4 != 0 { 'r' } else { '-' });
        text.push(if bits & 2 != 0 { 'w' } else { '-' });
        text.push(match (bits & 1 != 0, mode & special != 0) {
            (true, true) => letter,
            (false, true) => letter.to_ascii_uppercase(),
            (true, false) => 'x',
            (false, false) => '-',
        });
    }
    text
}

fn checksum(path: &Path) -> io::Result<String> {
    let (mut file, mut hash) = (File::open(path)?, Sha256::new());
    let mut piece = vec![0; 64 * 1024];
    loop {
        match file.read(&mut piece)? {
            0 => return Ok(hex::encode(hash.finalize())),
            length => hash.update(&piece[..length]),
        }
    }
}
