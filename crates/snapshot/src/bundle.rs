//! A bundle: a folder in a single file. The drive with the installer has its profile in one, and so does the replay of a test.
//!
//! It is a plain tar archive, so that anyone can look into one without Doma:
//!
//! ```text
//! doma-bundle.json    every path in the bundle with its size and SHA-256, always first
//! doma.toml           from here on the same files as in the folder, sorted by path
//! assets/harbor.jpg
//! flake.lock
//! home/test.txt
//! ```
//!
//! - **Deterministic.** The same content gives the same bytes: no times, no owners, one order.
//! - **Streaming.** It is written and read from front to back. No file is ever held in memory, whatever its size.
//! - **Safe to unpack.** The list at the front is checked as a whole before anything is written. After that, only what
//!   the list promised is accepted, in that order and with those hashes. Files are created in a new folder without ever
//!   following a link, and the folder appears complete or not at all.

use rustix::fs::{AtFlags, Mode, OFlags, ResolveFlags, Timespec, Timestamps};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The first entry of every bundle.
pub const MANIFEST: &str = "doma-bundle.json";
/// The format this Doma writes and reads.
pub const FORMAT: u32 = 1;

const BLOCK: u64 = 512;
/// The list at the front is the only part that is read into memory. Several hundred thousand files fit into this. Anyone
/// can send a bundle, and a list takes up to ten times its size while it is read.
const LONGEST_LIST: u64 = 64 * 1024 * 1024;
/// What may stand between two files: headers, long names and padding.
const LONGEST_HEADERS: u64 = 64 * 1024;
pub(crate) const LONGEST_PATH: usize = 4095;
const LONGEST_NAME: usize = 255;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("This isn't a Doma bundle.")]
    NotABundle,
    #[error("This bundle was made with a newer version of Doma. Update Doma to open it.")]
    Newer,
    #[error("This bundle is damaged: {0}. Ask for a new copy.")]
    Damaged(String),
    #[error("Doma doesn't open this bundle, because {0}. No bundle made with Doma does that.")]
    Unsafe(String),
    #[error("{0} already exists and isn't empty. Choose another name.")]
    Taken(PathBuf),
    #[error("{0} can't store links, and {1} is one.")]
    NoLinks(PathBuf, String),
    #[error("{0} can't store a file with the name {1}.")]
    NoSuchName(PathBuf, String),
    /// A file isn't what the list says it is. While writing, that means it changed since the list was made.
    #[error("{0} has changed in the meantime.")]
    Changed(String),
    #[error("Canceled.")]
    Cancelled,
    #[error("{path}: {error}")]
    Io { path: PathBuf, error: io::Error },
}

/// Told how many bytes were read or written since the last call. Returning `false` cancels the work, and nothing is
/// left behind.
pub type Progress<'a> = dyn FnMut(u64) -> bool + 'a;

/// One file, link or folder in a bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Line", into = "Line")]
pub struct Item {
    /// Relative to the folder. Bytes, because a file name on Linux
    /// doesn't have to be text.
    pub path: Vec<u8>,
    pub what: What,
    /// Permission bits. Only 0644 and 0755 occur, as in Git.
    pub mode: u32,
    /// Seconds since 1970, if it says so.
    pub modified: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    File {
        size: u64,
        sha256: [u8; 32],
    },
    /// Only the link. What it points to never comes along.
    Link {
        target: Vec<u8>,
    },
    /// A profile has no empty folders, and `unpack` refuses one.
    Folder,
}

impl Item {
    /// For messages and reviews. Bytes that aren't text are replaced.
    pub fn shown(&self) -> String {
        shown(&self.path)
    }

    pub fn size(&self) -> u64 {
        match self.what {
            What::File { size, .. } => size,
            _ => 0,
        }
    }
}

fn shown(path: &[u8]) -> String {
    String::from_utf8_lossy(path)
        .chars()
        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
        .collect()
}

/// The list at the front of a bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    #[serde(rename = "doma-bundle")]
    pub format: u32,
    #[serde(default)]
    pub files: Vec<Item>,
}

/// An [`Item`] as it stands in the list.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Line {
    path: Text,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    link: Option<Text>,
    /// Octal, and only if it isn't the usual one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    modified: Option<i64>,
}

/// JSON holds only text, and a file name can be something else.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Text {
    Plain(String),
    Bytes { hex: String },
}

impl From<Vec<u8>> for Text {
    fn from(bytes: Vec<u8>) -> Text {
        match String::from_utf8(bytes) {
            Ok(text) => Text::Plain(text),
            Err(e) => Text::Bytes {
                hex: hex::encode(e.into_bytes()),
            },
        }
    }
}

impl TryFrom<Text> for Vec<u8> {
    type Error = String;
    fn try_from(text: Text) -> Result<Vec<u8>, String> {
        match text {
            Text::Plain(text) => Ok(text.into_bytes()),
            Text::Bytes { hex } => hex::decode(hex).map_err(|_| "a name isn't readable".into()),
        }
    }
}

const USUAL_FILE: u32 = 0o644;
const USUAL_FOLDER: u32 = 0o755;
const USUAL_LINK: u32 = 0o777;

impl From<Item> for Line {
    fn from(item: Item) -> Line {
        let (size, sha256, link, usual) = match item.what {
            What::File { size, sha256 } => {
                (Some(size), Some(hex::encode(sha256)), None, USUAL_FILE)
            }
            What::Link { target } => (None, None, Some(target.into()), USUAL_LINK),
            What::Folder => (None, None, None, USUAL_FOLDER),
        };
        Line {
            path: item.path.into(),
            size,
            sha256,
            link,
            mode: (item.mode != usual).then(|| format!("{:o}", item.mode)),
            modified: item.modified,
        }
    }
}

impl TryFrom<Line> for Item {
    type Error = String;
    fn try_from(line: Line) -> Result<Item, String> {
        let (what, usual) = match (line.size, line.sha256, line.link) {
            (Some(size), Some(hash), None) => {
                let mut sha256 = [0; 32];
                hex::decode_to_slice(hash, &mut sha256).map_err(|_| "a hash isn't readable")?;
                (What::File { size, sha256 }, USUAL_FILE)
            }
            (None, None, Some(target)) => (
                What::Link {
                    target: target.try_into()?,
                },
                USUAL_LINK,
            ),
            (None, None, None) => (What::Folder, USUAL_FOLDER),
            _ => return Err("an entry is neither a file nor a link nor a folder".into()),
        };
        let mode = match line.mode {
            None => usual,
            Some(octal) => {
                u32::from_str_radix(&octal, 8).map_err(|_| "a permission isn't readable")?
            }
        };
        Ok(Item {
            path: line.path.try_into()?,
            what,
            mode,
            modified: line.modified,
        })
    }
}

/// Checks a whole list, so that nothing gets written before everything in it is known to be harmless.
fn check(items: &[Item]) -> Result<(), Error> {
    let bad = |what: String| Err(Error::Unsafe(what));
    let mut last: Option<&[u8]> = None;
    // Everything that can't have something inside it.
    let mut ends = HashSet::new();
    for item in items {
        let name = item.shown();
        if let Err(why) = check_path(&item.path) {
            return bad(format!("\"{name}\" {why}"));
        }
        if last.is_some_and(|last| last >= &item.path[..]) {
            return bad(format!("\"{name}\" is listed twice or out of order"));
        }
        last = Some(&item.path);
        if item.mode & !0o777 != 0 {
            return bad(format!("\"{name}\" asks for special rights"));
        }
        if let What::Link { target } = &item.what
            && (target.is_empty() || target.contains(&0) || target.len() > LONGEST_PATH)
        {
            return bad(format!("\"{name}\" is a link that can't exist"));
        }
        if item.path == MANIFEST.as_bytes() || item.path.starts_with(b"other-files.") {
            return bad(format!("\"{name}\" has a name that Doma needs itself"));
        }
        if item.path.split(|b| *b == b'/').any(is_git_folder) {
            return bad(format!("\"{name}\" is part of a Git folder"));
        }
        match item.what {
            What::Link { .. } if !item.path.starts_with(b"home/") => {
                return bad(format!("\"{name}\" is a link outside of the home folder"));
            }
            What::Folder => return bad(format!("\"{name}\" is an empty folder")),
            _ => {}
        }
        if item.what != What::Folder {
            ends.insert(&item.path[..]);
        }
    }
    for item in items {
        let inside = item
            .path
            .iter()
            .enumerate()
            .filter(|(_, b)| **b == b'/')
            .find(|(at, _)| ends.contains(&item.path[..*at]));
        if let Some((at, _)) = inside {
            return bad(format!(
                "\"{}\" is inside of \"{}\", which isn't a folder",
                item.shown(),
                shown(&item.path[..at])
            ));
        }
    }
    Ok(())
}

/// Git runs commands that are written in such a folder. It has no business in a share.
pub(crate) fn is_git_folder(name: &[u8]) -> bool {
    name.eq_ignore_ascii_case(b".git")
}

fn check_path(path: &[u8]) -> Result<(), &'static str> {
    if path.len() > LONGEST_PATH {
        return Err("is longer than any path can be");
    }
    if path.contains(&0) {
        return Err("contains a character that no file name can have");
    }
    if path.starts_with(b"/") {
        return Err("starts at the root of the computer");
    }
    for name in path.split(|b| *b == b'/') {
        match name {
            b"" => return Err("contains an empty name"),
            b"." | b".." => return Err("leaves its folder"),
            _ if name.len() > LONGEST_NAME => return Err("contains a name that is too long"),
            _ => {}
        }
    }
    Ok(())
}

// Writing

/// Opens the content of an item for reading.
pub type Open<'a> = dyn FnMut(&Item) -> Result<Box<dyn Read>, Error> + 'a;

/// Writes a bundle with exactly these items, which have to be sorted by path. What `open` returns is compared with the
/// size and hash of its item on the way, and any difference stops the work with [`Error::Changed`].
pub fn write<W: Write>(
    out: W,
    items: &[Item],
    open: &mut Open,
    progress: &mut Progress,
) -> Result<W, Error> {
    check(items)?;
    let mut archive = start(out, items)?;
    for item in items {
        append(&mut archive, item, open, progress)?;
    }
    archive.into_inner().map_err(while_writing)
}

/// Writes the list and returns the archive for what follows.
fn start<W: Write>(out: W, items: &[Item]) -> Result<tar::Builder<W>, Error> {
    let manifest = Manifest {
        format: FORMAT,
        files: items.to_vec(),
    };
    let mut json = serde_json::to_vec(&manifest).map_err(|e| while_writing(e.into()))?;
    json.push(b'\n');
    if json.len() as u64 > LONGEST_LIST {
        return Err(Error::Io {
            path: MANIFEST.into(),
            error: io::Error::other("These are more files than a bundle can hold."),
        });
    }
    let mut archive = tar::Builder::new(out);
    let mut header = header(tar::EntryType::Regular, json.len() as u64, USUAL_FILE);
    archive
        .append_data(&mut header, MANIFEST, &json[..])
        .map_err(while_writing)?;
    Ok(archive)
}

/// Nothing in here says who made the archive, or when.
fn header(kind: tar::EntryType, size: u64, mode: u32) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(kind);
    header.set_size(size);
    header.set_mode(mode);
    header.set_uid(0);
    header.set_gid(0);
    header.set_mtime(0);
    header
}

/// Writes everything of an item that stands before its content.
fn append_header<W: Write>(archive: &mut tar::Builder<W>, item: &Item) -> io::Result<()> {
    let kind = match item.what {
        What::File { .. } => tar::EntryType::Regular,
        What::Link { .. } => tar::EntryType::Symlink,
        What::Folder => tar::EntryType::Directory,
    };
    let mut header = header(kind, item.size(), item.mode);
    header.set_mtime(item.modified.unwrap_or(0).max(0) as u64);
    if let What::Link { target } = &item.what {
        // `append_link` tidies the target up, and a link has to arrive as it is.
        let short = &target[..target.len().min(100)];
        header.set_link_name_literal(short)?;
        if target.len() > short.len() {
            let mut long = self::header(
                tar::EntryType::GNULongLink,
                target.len() as u64 + 1,
                USUAL_FILE,
            );
            archive.append_data(&mut long, "@LongLink", target.chain(&b"\0"[..]))?;
        }
    }
    archive.append_data(&mut header, OsStr::from_bytes(&item.path), io::empty())
}

fn append<W: Write>(
    archive: &mut tar::Builder<W>,
    item: &Item,
    open: &mut Open,
    progress: &mut Progress,
) -> Result<(), Error> {
    let What::File { size, .. } = item.what else {
        return append_header(archive, item).map_err(while_writing);
    };
    // Open it first: if it is gone, there is nothing to clean up.
    let content = open(item)?;
    append_header(archive, item).map_err(while_writing)?;
    let mut content = Checked::new(content, item, progress, Error::Changed);
    io::copy(&mut content, archive.get_mut()).map_err(while_writing)?;
    pad(archive.get_mut(), size).map_err(while_writing)
}

fn pad(out: &mut impl Write, size: u64) -> io::Result<()> {
    let zeros = [0; BLOCK as usize];
    out.write_all(&zeros[..(size.next_multiple_of(BLOCK) - size) as usize])
}

/// Passes content on, and fails unless it is exactly what its item says.
pub(crate) struct Checked<'a, R> {
    inner: R,
    item: &'a Item,
    left: u64,
    hash: Sha256,
    checked: bool,
    progress: &'a mut Progress<'a>,
    otherwise: fn(String) -> Error,
}

impl<'a, R: Read> Checked<'a, R> {
    pub(crate) fn new(
        inner: R,
        item: &'a Item,
        progress: &'a mut Progress<'a>,
        otherwise: fn(String) -> Error,
    ) -> Self {
        Checked {
            inner,
            item,
            left: item.size(),
            hash: Sha256::new(),
            checked: false,
            progress,
            otherwise,
        }
    }

    fn wrong(&self) -> io::Error {
        io::Error::other((self.otherwise)(self.item.shown()))
    }
}

impl<R: Read> Read for Checked<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.checked {
            return Ok(0);
        }
        if self.left == 0 {
            // Whoever reads this only believes in the end once it is the right one.
            let mut more = [0];
            let expected = match &self.item.what {
                What::File { sha256, .. } => sha256,
                _ => return Err(self.wrong()),
            };
            if self.inner.read(&mut more)? != 0
                || self.hash.finalize_reset().as_slice() != expected.as_slice()
            {
                return Err(self.wrong());
            }
            self.checked = true;
            return Ok(0);
        }
        let most = usize::try_from(self.left).map_or(buf.len(), |left| left.min(buf.len()));
        let n = self.inner.read(&mut buf[..most])?;
        if n == 0 {
            return Err(self.wrong());
        }
        self.hash.update(&buf[..n]);
        self.left -= n as u64;
        if !(self.progress)(n as u64) {
            return Err(io::Error::other(Error::Cancelled));
        }
        Ok(n)
    }
}

/// Errors of this module pass through `io::Error` where a reader or writer of someone else stands in between.
fn unwrap(error: io::Error) -> Result<Error, io::Error> {
    if error.get_ref().is_some_and(|inner| inner.is::<Error>()) {
        // Both can't fail after the check.
        return match error.into_inner().map(|inner| inner.downcast::<Error>()) {
            Some(Ok(inner)) => Ok(*inner),
            _ => Err(io::ErrorKind::Other.into()),
        };
    }
    Err(error)
}

fn while_writing(error: io::Error) -> Error {
    unwrap(error).unwrap_or_else(|error| Error::Io {
        path: "The bundle".into(),
        error,
    })
}

fn while_reading(error: io::Error) -> Error {
    unwrap(error).unwrap_or_else(|error| match error.kind() {
        // What the tar crate says about broken input. Everything else comes from the drive.
        io::ErrorKind::Other
        | io::ErrorKind::InvalidData
        | io::ErrorKind::InvalidInput
        | io::ErrorKind::UnexpectedEof => Error::Damaged(error.to_string()),
        _ => Error::Io {
            path: "The bundle".into(),
            error,
        },
    })
}

// Reading

/// Whether a file that starts like this is a bundle. 512 bytes are enough.
pub fn is_bundle(head: &[u8]) -> bool {
    head.len() >= 262
        && head.starts_with(MANIFEST.as_bytes())
        && head[MANIFEST.len()] == 0
        && &head[257..262] == b"ustar"
}

/// Reads only the list at the front: what is in the bundle, without unpacking it.
pub fn read_manifest(input: impl Read) -> Result<Manifest, Error> {
    let (mut archive, allowance) = archive(input);
    let mut entries = Entries {
        entries: archive.entries().map_err(while_reading)?,
        allowance,
    };
    entries.manifest()
}

/// Unpacks it into a new folder. `into` must not exist or
/// be empty. If anything about the bundle is wrong, nothing is left there.
pub fn unpack(input: impl Read, into: &Path, progress: &mut Progress) -> Result<Manifest, Error> {
    let mut folder = NewFolder::new(into)?;
    let manifest = read_all(input, &mut folder, progress)?;
    folder.finish()?;
    Ok(manifest)
}

/// Reads an archive to its very end into a folder that isn't finished yet.
fn read_all(
    input: impl Read,
    folder: &mut NewFolder,
    progress: &mut Progress,
) -> Result<Manifest, Error> {
    let (mut archive, allowance) = archive(input);
    let mut entries = Entries {
        entries: archive.entries().map_err(while_reading)?,
        allowance: allowance.clone(),
    };
    let manifest = entries.manifest()?;
    for item in &manifest.files {
        let content = entries.item(item)?;
        folder.put(item, content, progress, |name| {
            Error::Damaged(format!("\"{name}\" isn't what it should be"))
        })?;
    }
    entries.end()?;

    // Zeros after the end are what a copy to a drive can leave. Anything else would be hidden content.
    allowance.set(u64::MAX);
    let mut rest = archive.into_inner();
    let mut buf = vec![0; 64 * 1024];
    loop {
        match rest.read(&mut buf) {
            Ok(0) => return Ok(manifest),
            Ok(n) if buf[..n].iter().all(|b| *b == 0) => {}
            Ok(_) => return Err(Error::Unsafe("something is hidden behind its end".into())),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(while_reading(e)),
        }
    }
}

type Allowance = Rc<Cell<u64>>;

fn archive<R: Read>(input: R) -> (tar::Archive<Metered<R>>, Allowance) {
    let allowance = Allowance::default();
    let metered = Metered {
        inner: input,
        allowance: allowance.clone(),
    };
    (tar::Archive::new(metered), allowance)
}

/// Stops an archive that tries to fill the memory. The tar crate reads long names whole, and a hostile archive can say
/// that a name is as long as it likes.
struct Metered<R> {
    inner: R,
    allowance: Allowance,
}

impl<R: Read> Read for Metered<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.allowance.get();
        if left == 0 && !buf.is_empty() {
            return Err(io::Error::other(Error::Unsafe(
                "its headers are longer than any real one".into(),
            )));
        }
        let most = usize::try_from(left).map_or(buf.len(), |left| left.min(buf.len()));
        let n = self.inner.read(&mut buf[..most])?;
        self.allowance.set(left - n as u64);
        Ok(n)
    }
}

struct Entries<'a, R: Read> {
    entries: tar::Entries<'a, Metered<R>>,
    allowance: Allowance,
}

type Entry<'a, R> = tar::Entry<'a, Metered<R>>;

impl<'a, R: Read> Entries<'a, R> {
    fn next(&mut self) -> Result<Option<Entry<'a, R>>, Error> {
        self.allowance.set(LONGEST_HEADERS);
        self.entries.next().transpose().map_err(while_reading)
    }

    fn manifest(&mut self) -> Result<Manifest, Error> {
        // Until the list has been found, this can be any file at all.
        let entry = match self.next() {
            Ok(Some(entry)) => entry,
            Err(Error::Io { path, error }) => return Err(Error::Io { path, error }),
            _ => return Err(Error::NotABundle),
        };
        if &*entry.path_bytes() != MANIFEST.as_bytes()
            || entry.header().entry_type() != tar::EntryType::Regular
        {
            return Err(Error::NotABundle);
        }
        let size = entry.size();
        if size > LONGEST_LIST {
            return Err(Error::Unsafe("its list of files is too long".into()));
        }
        self.allowance.set(size);
        let mut json = Vec::new();
        entry
            .take(size)
            .read_to_end(&mut json)
            .map_err(while_reading)?;
        if json.len() as u64 != size {
            return Err(Error::Damaged("the end is missing".into()));
        }

        /// Read first: a newer format may have changed everything else.
        #[derive(Deserialize)]
        struct Format {
            #[serde(rename = "doma-bundle")]
            format: u32,
        }
        let unreadable =
            |e: serde_json::Error| Error::Damaged(format!("its list of files can't be read ({e})"));
        let Format { format } = serde_json::from_slice(&json).map_err(unreadable)?;
        if format > FORMAT {
            return Err(Error::Newer);
        }
        let manifest: Manifest = serde_json::from_slice(&json).map_err(unreadable)?;
        check(&manifest.files)?;
        Ok(manifest)
    }

    /// The next entry, which has to be this one.
    fn item(&mut self, item: &Item) -> Result<Entry<'a, R>, Error> {
        let wrong = || {
            Error::Damaged(format!(
                "\"{}\" is missing or isn't where it should be",
                item.shown()
            ))
        };
        let entry = self.next()?.ok_or_else(wrong)?;
        let same = *entry.path_bytes() == item.path
            && entry.size() == item.size()
            && match (&item.what, entry.header().entry_type()) {
                (What::File { .. }, tar::EntryType::Regular)
                | (What::Folder, tar::EntryType::Directory) => true,
                (What::Link { target }, tar::EntryType::Symlink) => {
                    entry.link_name_bytes().is_some_and(|name| *name == *target)
                }
                _ => false,
            };
        if !same {
            return Err(wrong());
        }
        self.allowance.set(item.size());
        Ok(entry)
    }

    fn end(&mut self) -> Result<(), Error> {
        match self.next()? {
            None => Ok(()),
            Some(entry) => Err(Error::Unsafe(format!(
                "it holds \"{}\", which its list doesn't mention",
                shown(&entry.path_bytes())
            ))),
        }
    }
}

// Folders

/// A folder that appears complete or not at all.
///
/// Everything is written into a hidden folder first, which gets its real name at the end. Nothing in here follows a
/// link, so a link that came along can't lead a later file out of the folder.
pub(crate) struct NewFolder {
    staging: tempfile::TempDir,
    root: OwnedFd,
    target: PathBuf,
    /// The target was there and empty, as a drive can be. It then keeps its place, and only its content is moved in.
    inside: bool,
    /// The folder that was used last. Items are sorted, so the next one is usually in it, too.
    current: Option<(Vec<u8>, OwnedFd)>,
    /// Permissions and times to set at the very end. A folder without write permission couldn't be filled.
    folders: Vec<Item>,
}

impl NewFolder {
    fn new(target: &Path) -> Result<NewFolder, Error> {
        let io = |path: &Path| {
            let path = path.to_owned();
            move |error| Error::Io { path, error }
        };
        let parent = match target.parent() {
            Some(parent) if parent != Path::new("") => parent,
            _ => Path::new("."),
        };
        let inside = match std::fs::metadata(target) {
            Ok(there) if there.is_dir() => {
                if std::fs::read_dir(target)
                    .map_err(io(target))?
                    .next()
                    .is_some()
                {
                    return Err(Error::Taken(target.to_owned()));
                }
                true
            }
            Ok(_) => return Err(Error::Taken(target.to_owned())),
            // A link that leads nowhere is something, too.
            Err(_) if std::fs::symlink_metadata(target).is_ok() => {
                return Err(Error::Taken(target.to_owned()));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => return Err(io(target)(e)),
        };
        let staging = tempfile::Builder::new()
            .prefix(".doma-")
            .suffix(".part")
            // As readable as any new folder.
            .permissions(PermissionsExt::from_mode(0o777))
            .tempdir_in(if inside { target } else { parent })
            .map_err(io(if inside { target } else { parent }))?;
        let root = rustix::fs::open(
            staging.path(),
            OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| io(staging.path())(e.into()))?;
        Ok(NewFolder {
            staging,
            root,
            target: target.to_owned(),
            inside,
            current: None,
            folders: Vec::new(),
        })
    }

    /// Creates one item, which must have been checked. The content is compared with its size and hash.
    pub(crate) fn put(
        &mut self,
        item: &Item,
        content: impl Read,
        progress: &mut Progress,
        otherwise: fn(String) -> Error,
    ) -> Result<(), Error> {
        let io = |error: io::Error| {
            unwrap(error).unwrap_or_else(|error| Error::Io {
                path: OsStr::from_bytes(&item.path).into(),
                error,
            })
        };
        // USB drives often come with a file system that takes fewer names than Linux does.
        let drive = &self.target.clone();
        let named = |error: Errno| match error {
            Errno::INVAL | Errno::ILSEQ | Errno::NAMETOOLONG => {
                Error::NoSuchName(drive.clone(), item.shown())
            }
            error => io(error.into()),
        };
        let (above, name) = match item.path.iter().rposition(|b| *b == b'/') {
            Some(at) => (&item.path[..at], &item.path[at + 1..]),
            None => (&b""[..], &item.path[..]),
        };
        let folder = self.folder(above).map_err(named)?;
        match &item.what {
            What::Folder => {
                match rustix::fs::mkdirat(folder, name, Mode::RWXU) {
                    // A file in it came first.
                    Ok(()) | Err(Errno::EXIST) => {}
                    Err(e) => return Err(named(e)),
                }
                self.folders.push(item.clone());
            }
            What::Link { target } => {
                rustix::fs::symlinkat(&target[..], folder, name).map_err(|e| match e {
                    Errno::PERM | Errno::OPNOTSUPP => Error::NoLinks(drive.clone(), item.shown()),
                    e => named(e),
                })?;
                if let Some(modified) = item.modified {
                    let folder = self.folder(above).map_err(|e| io(e.into()))?;
                    rustix::fs::utimensat(
                        folder,
                        name,
                        &times(modified),
                        AtFlags::SYMLINK_NOFOLLOW,
                    )
                    .map_err(|e| io(e.into()))?;
                }
            }
            What::File { .. } => {
                // The usual umask turns these into the rights every new file gets.
                let mode = match item.mode & 0o111 != 0 {
                    false => 0o666,
                    true => 0o777,
                };
                let file = rustix::fs::openat(
                    folder,
                    name,
                    OFlags::WRONLY
                        | OFlags::CREATE
                        | OFlags::EXCL
                        | OFlags::NOFOLLOW
                        | OFlags::CLOEXEC,
                    Mode::from_raw_mode(mode),
                )
                .map_err(named)?;
                let mut file = File::from(file);
                let mut content = Checked::new(content, item, progress, otherwise);
                io::copy(&mut content, &mut file).map_err(io)?;
                if let Some(modified) = item.modified {
                    rustix::fs::futimens(&file, &times(modified)).map_err(|e| io(e.into()))?;
                }
            }
        }
        Ok(())
    }

    /// Opens a folder in here and creates it if it is missing.
    fn folder(&mut self, path: &[u8]) -> rustix::io::Result<&OwnedFd> {
        if path.is_empty() {
            return Ok(&self.root);
        }
        if self.current.as_ref().is_none_or(|(open, _)| open != path) {
            let mut last = None;
            for name in path.split(|b| *b == b'/') {
                let above = last.as_ref().unwrap_or(&self.root);
                match rustix::fs::mkdirat(above, name, Mode::from_raw_mode(0o777)) {
                    Ok(()) | Err(Errno::EXIST) => {}
                    Err(e) => return Err(e),
                }
                last = Some(rustix::fs::openat2(
                    above,
                    name,
                    OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                    Mode::empty(),
                    ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
                )?);
            }
            // A path that isn't empty has at least one name.
            self.current = last.map(|fd| (path.to_owned(), fd));
        }
        Ok(self.current.as_ref().map_or(&self.root, |(_, fd)| fd))
    }

    /// Makes the folder appear under its real name.
    pub(crate) fn finish(self) -> Result<(), Error> {
        let target = self.target;
        let io = |error: io::Error| Error::Io {
            path: target.clone(),
            error,
        };
        let open = |path: &Path| {
            rustix::fs::open(
                path,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
            )
        };
        // On a USB drive, "done" has to mean that it can be unplugged.
        open(self.staging.path())
            .and_then(rustix::fs::syncfs)
            .map_err(|e| io(e.into()))?;
        if self.inside {
            let mut names = Vec::new();
            for entry in std::fs::read_dir(self.staging.path()).map_err(io)? {
                names.push(entry.map_err(io)?.file_name());
            }
            // Without its `doma.toml` a folder isn't a profile, so this one goes last.
            names.sort_by_key(|name| name == "doma.toml");
            for (at, name) in names.iter().enumerate() {
                let moved = std::fs::rename(self.staging.path().join(name), target.join(name));
                if let Err(e) = moved {
                    // Back where they get cleaned up.
                    for name in &names[..at] {
                        let _ = std::fs::rename(target.join(name), self.staging.path().join(name));
                    }
                    return Err(io(e));
                }
            }
            drop(self.staging);
        } else {
            // Replaces nothing: a folder with something in it can't be the target of a rename.
            std::fs::rename(self.staging.path(), &target).map_err(|e| match e.kind() {
                io::ErrorKind::DirectoryNotEmpty
                | io::ErrorKind::AlreadyExists
                | io::ErrorKind::NotADirectory => Error::Taken(target.clone()),
                _ => io(e),
            })?;
            let _ = self.staging.keep();
        }
        let root = open(&target).map_err(|e| io(e.into()))?;
        // From the inside out, because setting the time of a folder comes after changing what is in it.
        for item in self.folders.iter().rev() {
            let set = || {
                let folder = rustix::fs::openat2(
                    &root,
                    &item.path[..],
                    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                    Mode::empty(),
                    ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
                )?;
                rustix::fs::fchmod(&folder, Mode::from_raw_mode(item.mode))?;
                match item.modified {
                    Some(modified) => rustix::fs::futimens(&folder, &times(modified)),
                    None => Ok(()),
                }
            };
            set().map_err(|e| Error::Io {
                path: target.join(OsStr::from_bytes(&item.path)),
                error: io::Error::from(e),
            })?;
        }
        rustix::fs::syncfs(&root).map_err(|e| io(e.into()))
    }
}

fn times(modified: i64) -> Timestamps {
    let time = Timespec {
        tv_sec: modified,
        tv_nsec: 0,
    };
    Timestamps {
        last_access: time,
        last_modification: time,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::MetadataExt;

    /// Files by path, as `write` wants them.
    #[derive(Default, Clone)]
    struct Files(BTreeMap<Vec<u8>, (Item, Vec<u8>)>);

    impl Files {
        fn file(mut self, path: impl AsRef<[u8]>, content: impl AsRef<[u8]>) -> Self {
            let (path, content) = (path.as_ref().to_vec(), content.as_ref().to_vec());
            let item = Item {
                path: path.clone(),
                what: What::File {
                    size: content.len() as u64,
                    sha256: Sha256::digest(&content).into(),
                },
                mode: 0o644,
                modified: None,
            };
            self.0.insert(path, (item, content));
            self
        }

        fn add(mut self, path: impl AsRef<[u8]>, what: What) -> Self {
            let path = path.as_ref().to_vec();
            let mode = if what == What::Folder { 0o755 } else { 0o777 };
            let item = Item {
                path: path.clone(),
                what,
                mode,
                modified: None,
            };
            self.0.insert(path, (item, Vec::new()));
            self
        }

        fn link(self, path: impl AsRef<[u8]>, target: impl AsRef<[u8]>) -> Self {
            let target = target.as_ref().to_vec();
            self.add(path, What::Link { target })
        }

        fn with(mut self, path: &str, change: impl FnOnce(&mut Item)) -> Self {
            change(&mut self.0.get_mut(path.as_bytes()).unwrap().0);
            self
        }

        fn items(&self) -> Vec<Item> {
            self.0.values().map(|(item, _)| item.clone()).collect()
        }

        fn open(&self) -> impl FnMut(&Item) -> Result<Box<dyn Read>, Error> + '_ {
            |item| Ok(Box::new(io::Cursor::new(self.0[&item.path].1.clone())))
        }

        fn write(&self) -> Result<Vec<u8>, Error> {
            write(Vec::new(), &self.items(), &mut self.open(), &mut go_on)
        }
    }

    fn go_on(_: u64) -> bool {
        true
    }

    fn sample() -> Files {
        Files::default()
            .file("doma.toml", "schema = 1\n")
            .file("assets/harbor.jpg", vec![7; 100_000])
            .file("home/empty", "")
            .file("home/exactly", vec![1; 512])
            .file("home/film/run.sh", "#!/bin/sh\n")
            .with("home/film/run.sh", |item| item.mode = 0o755)
            .link("home/film/latest", "../../elsewhere//x/")
    }

    /// Everything in a folder: its path, and its content or where it links to.
    fn look(folder: &Path) -> BTreeMap<Vec<u8>, Vec<u8>> {
        walkdir::WalkDir::new(folder)
            .min_depth(1)
            .into_iter()
            .map(|entry| entry.unwrap())
            .filter(|entry| !entry.file_type().is_dir())
            .map(|entry| {
                let path = entry.path().strip_prefix(folder).unwrap();
                let content = if entry.path_is_symlink() {
                    std::fs::read_link(entry.path())
                        .unwrap()
                        .into_os_string()
                        .into_vec()
                } else {
                    std::fs::read(entry.path()).unwrap()
                };
                (path.as_os_str().as_bytes().to_vec(), content)
            })
            .collect()
    }

    fn expected(files: &Files) -> BTreeMap<Vec<u8>, Vec<u8>> {
        files
            .0
            .iter()
            .filter(|(_, (item, _))| item.what != What::Folder)
            .map(|(path, (item, content))| match &item.what {
                What::Link { target } => (path.clone(), target.clone()),
                _ => (path.clone(), content.clone()),
            })
            .collect()
    }

    /// Unpacks next to something else and makes sure that a refusal leaves nothing behind.
    fn refuse(bundle: &[u8]) -> Error {
        let around = tempfile::tempdir().unwrap();
        let into = around.path().join("new");
        let error = unpack(bundle, &into, &mut go_on).unwrap_err();
        assert_eq!(
            std::fs::read_dir(around.path()).unwrap().count(),
            0,
            "{error}"
        );
        std::fs::create_dir(&into).unwrap();
        unpack(bundle, &into, &mut go_on).unwrap_err();
        assert_eq!(std::fs::read_dir(&into).unwrap().count(), 0, "{error}");
        error
    }

    /// A bundle with any list and any entries, which `write` would never produce.
    fn forge(manifest: serde_json::Value, entries: &[(&[u8], tar::EntryType, &[u8])]) -> Vec<u8> {
        let mut archive = tar::Builder::new(Vec::new());
        let json = serde_json::to_vec(&manifest).unwrap();
        let mut first = header(tar::EntryType::Regular, json.len() as u64, 0o644);
        archive
            .append_data(&mut first, MANIFEST, &json[..])
            .unwrap();
        for (path, kind, content) in entries {
            let link = *kind == tar::EntryType::Symlink || *kind == tar::EntryType::Link;
            let mut header = header(*kind, if link { 0 } else { content.len() as u64 }, 0o644);
            // Not through `set_path`, which refuses what is tested here.
            header.as_old_mut().name[..path.len()].copy_from_slice(path);
            if link {
                header.set_link_name_literal(content).unwrap();
            }
            header.set_cksum();
            archive
                .append(&header, if link { &b""[..] } else { content })
                .unwrap();
        }
        archive.into_inner().unwrap()
    }

    fn listed(path: &str, content: &[u8]) -> serde_json::Value {
        serde_json::json!({
            "path": path,
            "size": content.len(),
            "sha256": hex::encode(Sha256::digest(content)),
        })
    }

    fn forged(files: serde_json::Value, entries: &[(&[u8], tar::EntryType, &[u8])]) -> Error {
        refuse(&forge(
            serde_json::json!({ "doma-bundle": 1, "files": files }),
            entries,
        ))
    }

    #[test]
    fn what_goes_in_comes_out() {
        let long = "n".repeat(255);
        let files = sample()
            .file(format!("home/{long}/{long}/{long}/deep"), "deep")
            .link("home/long link", format!("{long}/{long}"))
            .link("home/hundred", "h".repeat(100))
            .link("home/hundred and one", "h".repeat(101))
            .file(b"home/caf\xe9 \n\".txt", "not text")
            .link("home/raw", b"to\xff");
        let bundle = files.write().unwrap();
        assert!(is_bundle(&bundle[..512]));

        let around = tempfile::tempdir().unwrap();
        let into = around.path().join("new");
        let manifest = unpack(&bundle[..], &into, &mut go_on).unwrap();
        assert_eq!(manifest.files, files.items());
        assert_eq!(read_manifest(&bundle[..]).unwrap(), manifest);
        assert_eq!(look(&into), expected(&files));
        // Only the folder itself is there, without a trace of how it was made.
        assert_eq!(std::fs::read_dir(around.path()).unwrap().count(), 1);

        let mode = |path: &str| into.join(path).metadata().unwrap().mode();
        assert_eq!(mode("home/film/run.sh") & 0o100, 0o100);
        assert_eq!(mode("doma.toml") & 0o111, 0);
    }

    #[test]
    fn the_same_content_gives_the_same_bytes() {
        let first = sample().write().unwrap();
        assert_eq!(first, sample().write().unwrap());
        // Pinned, so that a change to the format is noticed. If this fails on purpose, think about `FORMAT`.
        assert_eq!(
            hex::encode(Sha256::digest(&first)),
            "9d50f60aec102a76fb56430c3742a431dd5054760543b6a4e8155d5a7e724eeb"
        );
    }

    #[test]
    fn other_tools_can_read_a_bundle() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.doma");
        std::fs::write(&path, sample().write().unwrap()).unwrap();
        let output = std::process::Command::new("tar")
            .arg("-tf")
            .arg(&path)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "doma-bundle.json\nassets/harbor.jpg\ndoma.toml\nhome/empty\nhome/exactly\nhome/film/latest\nhome/film/run.sh\n"
        );
    }

    #[test]
    fn a_file_that_changed_stops_the_bundle() {
        let item = Files::default().file("doma.toml", "before").items();
        for now in ["behind", "befor", "before!", ""] {
            let mut open = |_: &Item| Ok(Box::new(io::Cursor::new(now)) as Box<dyn Read>);
            let error = write(Vec::new(), &item, &mut open, &mut go_on).unwrap_err();
            assert!(
                matches!(&error, Error::Changed(path) if path == "doma.toml"),
                "{now}: {error}"
            );
        }
    }

    #[test]
    fn it_can_be_cancelled_on_both_ways() {
        let files = sample();
        let error = write(Vec::new(), &files.items(), &mut files.open(), &mut |_| {
            false
        });
        assert!(matches!(error, Err(Error::Cancelled)));
        let around = tempfile::tempdir().unwrap();
        let bundle = files.write().unwrap();
        let error = unpack(&bundle[..], &around.path().join("new"), &mut |_| false);
        assert!(matches!(error, Err(Error::Cancelled)));
        assert_eq!(std::fs::read_dir(around.path()).unwrap().count(), 0);
    }

    #[test]
    fn progress_adds_up_to_the_size() {
        let mut done = 0;
        let files = sample();
        write(Vec::new(), &files.items(), &mut files.open(), &mut |n| {
            done += n;
            true
        })
        .unwrap();
        assert_eq!(done, files.items().iter().map(Item::size).sum::<u64>());
    }

    #[test]
    fn a_folder_with_something_in_it_is_never_touched() {
        let bundle = sample().write().unwrap();
        let there = tempfile::tempdir().unwrap();
        std::fs::write(there.path().join("mine"), "mine").unwrap();
        let error = unpack(&bundle[..], there.path(), &mut go_on).unwrap_err();
        assert!(matches!(error, Error::Taken(_)), "{error}");
        let error = unpack(&bundle[..], &there.path().join("mine"), &mut go_on).unwrap_err();
        assert!(matches!(error, Error::Taken(_)), "{error}");
        std::os::unix::fs::symlink("nowhere", there.path().join("link")).unwrap();
        let error = unpack(&bundle[..], &there.path().join("link"), &mut go_on).unwrap_err();
        assert!(matches!(error, Error::Taken(_)), "{error}");
        assert_eq!(look(there.path()).len(), 2);
        assert_eq!(std::fs::read(there.path().join("mine")).unwrap(), b"mine");
    }

    #[test]
    fn an_empty_folder_is_filled_in_place() {
        let files = sample();
        let there = tempfile::tempdir().unwrap();
        let before = there.path().metadata().unwrap().ino();
        unpack(&files.write().unwrap()[..], there.path(), &mut go_on).unwrap();
        assert_eq!(look(there.path()), expected(&files));
        assert_eq!(there.path().metadata().unwrap().ino(), before);
    }

    #[test]
    fn paths_that_leave_the_folder_are_refused() {
        use tar::EntryType::Regular;
        for path in [
            "../key",
            "home/../../key",
            "/etc/passwd",
            "home//x",
            "home/./x",
            "home/",
            "",
            ".",
            "..",
            "home/a\0b",
        ] {
            let error = forged(
                serde_json::json!([listed(path, b"x")]),
                &[(path.as_bytes(), Regular, b"x")],
            );
            assert!(matches!(error, Error::Unsafe(_)), "{path:?}: {error}");
        }
        let long = "n".repeat(256);
        let error = forged(serde_json::json!([listed(&long, b"x")]), &[]);
        assert!(matches!(error, Error::Unsafe(_)), "{error}");
    }

    #[test]
    fn a_link_is_never_followed() {
        use tar::EntryType::{Regular, Symlink};
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().to_str().unwrap();
        // A link, and then a file through it.
        let error = forged(
            serde_json::json!([
                { "path": "home/out", "link": target },
                listed("home/out/planted", b"x"),
            ]),
            &[
                (b"home/out", Symlink, target.as_bytes()),
                (b"home/out/planted", Regular, b"x"),
            ],
        );
        assert!(matches!(error, Error::Unsafe(_)), "{error}");
        // With something in between, so that the two aren't neighbors.
        let error = forged(
            serde_json::json!([
                { "path": "home/out", "link": target },
                listed("home/out-of-the-way", b"x"),
                listed("home/out/planted", b"x"),
            ]),
            &[],
        );
        assert!(matches!(error, Error::Unsafe(_)), "{error}");
        assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);

        // Where Doma itself reads files, there are no links at all.
        for path in ["doma.toml", "assets/a.jpg", "homework"] {
            let error = forged(
                serde_json::json!([{ "path": path, "link": "/etc/passwd" }]),
                &[(path.as_bytes(), Symlink, b"/etc/passwd")],
            );
            assert!(matches!(error, Error::Unsafe(_)), "{path}: {error}");
        }
    }

    /// The list is what gets checked, so the archive must not be able to say anything else.
    #[test]
    fn the_archive_has_to_match_its_list() {
        use tar::EntryType::{Block, Fifo, Link, Regular, Symlink};
        let list = serde_json::json!([listed("doma.toml", b"abc"), listed("home/a", b"x")]);
        let first = (&b"doma.toml"[..], Regular, &b"abc"[..]);
        let second = (&b"home/a"[..], Regular, &b"x"[..]);
        for entries in [
            vec![],
            vec![first],
            vec![second, first],
            vec![first, (b"home/b", Regular, b"x")],
            vec![first, (b"../b", Regular, b"x")],
            vec![first, (b"home/a", Regular, b"y")],
            vec![first, (b"home/a", Regular, b"xx")],
            vec![first, (b"home/a", Symlink, b"/etc/passwd")],
            vec![first, (b"home/a", Link, b"/etc/passwd")],
            vec![first, (b"home/a", Fifo, b"")],
            vec![first, (b"home/a", Block, b"")],
            vec![first, second, (b"home/c", Regular, b"x")],
            vec![first, second, second],
        ] {
            let error = forged(list.clone(), &entries);
            assert!(
                matches!(error, Error::Damaged(_) | Error::Unsafe(_)),
                "{entries:?}: {error}"
            );
        }
    }

    #[test]
    fn hostile_lists_are_refused_as_a_whole() {
        let file = |path| listed(path, b"x");
        let mut setuid = file("home/a");
        setuid["mode"] = "4755".into();
        for (files, why) in [
            (serde_json::json!([file("b"), file("a")]), "out of order"),
            (serde_json::json!([file("a"), file("a")]), "listed twice"),
            (
                serde_json::json!([file("a"), file("a/b")]),
                "isn't a folder",
            ),
            (serde_json::json!([setuid]), "special rights"),
            (
                serde_json::json!([file("home/x/.git/config")]),
                "Git folder",
            ),
            (
                serde_json::json!([file("home/x/.GIT/hooks/a")]),
                "Git folder",
            ),
            (
                serde_json::json!([{ "path": "home/x/.git", "link": "/x" }]),
                "Git folder",
            ),
            (serde_json::json!([{ "path": "home/x" }]), "empty folder"),
            (
                serde_json::json!([{ "path": "home/x", "link": "" }]),
                "can't exist",
            ),
            (
                serde_json::json!([file("doma-bundle.json")]),
                "needs itself",
            ),
            (serde_json::json!([file("other-files.age")]), "needs itself"),
        ] {
            let error = forged(files, &[]).to_string();
            assert!(error.contains(why), "{why}: {error}");
        }
        for files in [
            serde_json::json!([{ "path": "a", "size": 1 }]),
            serde_json::json!([{ "path": "a", "sha256": "00" }]),
            serde_json::json!([{ "path": "a", "size": 1, "sha256": "zz" }]),
            serde_json::json!([{ "path": { "hex": "0" } }]),
            serde_json::json!([{ "path": "a", "size": -1, "sha256": "00" }]),
            serde_json::json!([{ "path": "a", "run": "rm" }]),
            serde_json::json!("a"),
        ] {
            assert!(matches!(forged(files, &[]), Error::Damaged(_)));
        }
    }

    #[test]
    fn something_else_is_not_a_bundle() {
        let mut tar = tar::Builder::new(Vec::new());
        let mut head = header(tar::EntryType::Regular, 3, 0o644);
        tar.append_data(&mut head, "doma.toml", &b"abc"[..])
            .unwrap();
        for other in [
            Vec::new(),
            b"schema = 1\n".to_vec(),
            vec![0; 4096],
            vec![0xff; 4096],
            tar.into_inner().unwrap(),
        ] {
            assert!(!is_bundle(&other));
            assert!(matches!(refuse(&other), Error::NotABundle));
        }
        let newer = forge(serde_json::json!({ "doma-bundle": 2, "contents": {} }), &[]);
        assert!(matches!(refuse(&newer), Error::Newer));
    }

    #[test]
    fn a_damaged_bundle_leaves_nothing_behind() {
        let bundle = sample().write().unwrap();
        let end = bundle.len();
        // Without the last two blocks, everything that was promised is still there.
        for length in (0..end - 1024 - 512).step_by(1031) {
            refuse(&bundle[..length]);
        }
        for at in (0..end - 1024).step_by(509) {
            let mut changed = bundle.clone();
            changed[at] ^= 0x20;
            let around = tempfile::tempdir().unwrap();
            let into = around.path().join("new");
            // Padding and fields nobody uses can differ. What arrives is then right all the same.
            if unpack(&changed[..], &into, &mut go_on).is_ok() {
                assert_eq!(look(&into), expected(&sample()), "{at}");
            } else {
                assert!(!into.exists());
            }
        }
        let mut hidden = bundle.clone();
        hidden.extend([0; 4096]);
        unpack(
            &hidden[..],
            &tempfile::tempdir().unwrap().path().join("new"),
            &mut go_on,
        )
        .unwrap();
        hidden.extend(b"more");
        assert!(matches!(refuse(&hidden), Error::Unsafe(_)));
    }

    /// Says that it is long, and never ends.
    struct Endless {
        start: io::Cursor<Vec<u8>>,
        read: Rc<Cell<u64>>,
    }

    impl Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.start.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
            buf.fill(b'n');
            self.read.set(self.read.get() + buf.len() as u64);
            assert!(self.read.get() < 10_000_000, "read without an end");
            Ok(buf.len())
        }
    }

    #[test]
    fn a_name_without_an_end_does_not_fill_the_memory() {
        for kind in [
            tar::EntryType::GNULongName,
            tar::EntryType::GNULongLink,
            tar::EntryType::XHeader,
        ] {
            let mut start = forge(
                serde_json::json!({ "doma-bundle": 1, "files": [listed("doma.toml", b"x")] }),
                &[],
            );
            start.truncate(start.len() - 1024);
            let mut long = header(kind, 1 << 40, 0o644);
            long.set_cksum();
            start.extend(long.as_bytes());
            let around = tempfile::tempdir().unwrap();
            let endless = Endless {
                start: io::Cursor::new(start),
                read: Rc::default(),
            };
            let error = unpack(endless, &around.path().join("new"), &mut go_on).unwrap_err();
            assert!(matches!(error, Error::Unsafe(_)), "{error}");
        }
    }

    /// Reading a list takes several times its size, and this happens before anyone has decided to trust the bundle.
    #[test]
    fn a_list_without_an_end_does_not_fill_the_memory() {
        let start = |size| {
            let mut head = header(tar::EntryType::Regular, size, 0o644);
            head.set_path(MANIFEST).unwrap();
            head.set_cksum();
            Endless {
                start: io::Cursor::new(head.as_bytes().to_vec()),
                read: Rc::default(),
            }
        };
        let error = read_manifest(start(100_000_000)).unwrap_err();
        assert!(matches!(error, Error::Unsafe(_)), "{error}");
    }

    #[test]
    fn a_name_cannot_play_tricks_with_a_terminal() {
        assert_eq!(shown(b"a\x1b[2Jb\n\xff"), "a\u{fffd}[2Jb\u{fffd}\u{fffd}");
    }
}
