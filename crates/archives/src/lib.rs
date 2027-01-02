//! Unpacks archives from strangers, and packs ZIP files.
//!
//! An archive can say anything. So these are the rules, whatever is in it:
//!
//! - **Nothing is written outside of the folder** that [`unpack`] gets, which has to be new and empty. The kernel checks every
//!   step of every path, see `place.rs`. Links come last, when nothing is written any more, and those that lead outside go
//!   again.
//! - **Nothing is replaced.** The second file by the same name gets another one.
//! - **Only files, folders and links.** No devices, and no right to run as somebody else.
//! - **It ends before the disk is full,** and before there are more files than anybody wants.
//!
//! What can't be done is left out and named in the [`Report`], and the rest is unpacked.
//!
//! **It belongs into a process of its own.** Reading somebody's archive can take a very long time, a lot of memory, or end the
//! program with a mistake in one of the libraries. Whoever wants to stop it ends that process, and removes the folder.
//!
//! **And that process can do nothing else afterwards.** An archive can also be made to take over the program that reads it. So
//! [`unpack`] and [`pack`] open what they need, and then the thread that called them gives up everything else for good, before
//! the first byte is read. Whoever has taken it over holds the open archive and the new folder: no other files, no internet, no
//! other programs. See [`doma_limits`].

mod limits;
mod names;
mod pack;
pub mod place;
mod seven;
pub mod stream;
mod zipped;

pub use limits::restrict_unpack;
pub use names::shown;
pub use pack::pack;
pub use place::only_one;

use jiff::tz::TimeZone;
use rustix::fd::AsFd;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// More files than this in one archive are no archive for a person.
const MOST_FILES: u64 = 2_000_000;
/// So many of the things that were left out are named.
const MOST_NAMED: usize = 20;

/// What to unpack, and how.
#[derive(Debug, Clone, Default)]
pub struct Order {
    pub archive: PathBuf,
    /// A new folder with nothing in it.
    pub into: PathBuf,
    pub password: Option<String>,
    /// The language of the person, such as `de_AT.UTF-8`. Old names have letters that only this explains.
    pub language: String,
    /// So many bytes and no more. Without it, as many as the disk has room for, and a reserve stays free.
    pub most: Option<u64>,
}

/// Why nothing came out of it. The caller removes what there is.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Error {
    #[error("RAR archives can't be unpacked")]
    Rar,
    #[error("it isn't an archive, or one of a kind that Doma doesn't know")]
    Unknown,
    #[error("it has a password")]
    NeedsPassword,
    #[error("that isn't its password")]
    WrongPassword,
    /// Bytes it needs, as far as anybody can say, and bytes that are free.
    #[error("there isn't enough room on the disk")]
    Full { needs: Option<u64>, free: u64 },
    #[error("it has more files than Doma unpacks")]
    TooMany,
    #[error("it is damaged or not complete")]
    Damaged,
    /// The number of the system's error.
    #[error("the disk reports an error")]
    Disk(i32),
}

impl From<rustix::io::Errno> for Error {
    fn from(e: rustix::io::Errno) -> Self {
        Error::Disk(e.raw_os_error())
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Disk(
            e.raw_os_error()
                .unwrap_or(rustix::io::Errno::IO.raw_os_error()),
        )
    }
}

/// What came out of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub files: u64,
    /// Things that were left out, and why, as the end of a sentence. The first few of them.
    pub left: Vec<(String, String)>,
    /// How many there were altogether.
    pub left_count: u64,
    /// It ended too early. What is there was whole.
    pub damaged: bool,
}

impl Report {
    /// The same, if somebody else wrote it who may have been taken over: no more of it than usual, and nothing that can't be shown.
    pub fn checked(mut self) -> Report {
        self.left.truncate(MOST_NAMED);
        for (name, why) in &mut self.left {
            (*name, *why) = (names::shown(name.as_bytes()), names::shown(why.as_bytes()));
        }
        self
    }

    fn leave(&mut self, name: &[u8], why: &str) {
        self.left_count += 1;
        if self.left.len() < MOST_NAMED {
            self.left.push((names::shown(name), why.to_owned()));
        }
    }
}

/// How far it has got.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    pub counting: bool,
    /// 0 if nobody knows how many there are: a tar doesn't say.
    pub files: u64,
    pub files_done: u64,
    /// Of what is unpacked or packed. For a tar, of the archive itself.
    pub bytes: u64,
    pub bytes_done: u64,
    pub name: String,
}

/// Hears how far it is, for every file and every block of a large one.
pub type Tell<'a> = &'a mut dyn FnMut(&Progress);

/// How an archive begins. Its name says little: what matters is what is in it.
enum Kind {
    Zip,
    Seven,
    Rar,
    Stream(stream::Packing),
}

fn kind_of(head: &[u8]) -> Option<Kind> {
    let begins = |sign: &[u8]| head.starts_with(sign);
    Some(match () {
        _ if begins(b"PK\x03\x04") || begins(b"PK\x05\x06") || begins(b"PK\x07\x08") => Kind::Zip,
        _ if begins(b"7z\xbc\xaf\x27\x1c") => Kind::Seven,
        _ if begins(b"Rar!\x1a\x07") => Kind::Rar,
        _ => Kind::Stream(stream::Packing::of(head)?),
    })
}

/// Unpacks an archive into a new folder. The thread that calls this can do nothing else afterwards.
pub fn unpack(order: &Order, tell: Tell) -> Result<Report, Error> {
    unpack_file(File::open(&order.archive)?, order, tell)
}

/// The same for an archive that is open already. Its name in the order only says how what is in it is called.
pub fn unpack_file(mut file: File, order: &Order, tell: Tell) -> Result<Report, Error> {
    let size = file.metadata()?.len();
    let mut place = place::Place::new(&order.into, order.most, tell)?;
    let zone = TimeZone::system();
    limits::close([], Some(place.root.as_fd()));
    let mut head = Vec::new();
    file.by_ref().take(512).read_to_end(&mut head)?;
    file.seek(SeekFrom::Start(0))?;
    let kind = kind_of(&head).or_else(|| {
        // Programs that unpack themselves begin with the program. A ZIP is found from its end.
        let name = order.archive.extension()?;
        name.eq_ignore_ascii_case("zip").then_some(Kind::Zip)
    });
    let kind = kind.ok_or(Error::Unknown)?;
    match kind {
        Kind::Zip => zipped::unpack(BufReader::new(file), order, &zone, &mut place)?,
        Kind::Seven => seven::unpack(BufReader::new(file), order, &mut place)?,
        Kind::Rar => return Err(Error::Rar),
        Kind::Stream(packing) => {
            let stem = stem(&order.archive);
            stream::unpack(BufReader::new(file), size, packing, &stem, &mut place)?;
        }
    }
    place.finish()
}

/// `notes.txt` for `notes.txt.gz`, and `backup` for `backup.tar.gz` and `backup.tgz`: how the unpacked thing is called.
pub fn stem(archive: &Path) -> String {
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    let known = [
        ".tar.gz",
        ".tar.xz",
        ".tar.zst",
        ".tar.bz2",
        ".tar.bz",
        ".tar.lzma",
        ".tgz",
        ".txz",
        ".tzst",
        ".tbz2",
        ".tbz",
        ".zip",
        ".tar",
        ".gz",
        ".xz",
        ".zst",
        ".bz2",
        ".7z",
        ".rar",
    ];
    let small = name.to_lowercase();
    let ending = known
        .iter()
        .find(|end| small.ends_with(**end) && small.len() > end.len());
    let stem = match ending {
        // Small letters can be longer than large ones, so this is counted from the end.
        Some(end) if name.is_char_boundary(name.len() - end.len()) => {
            &name[..name.len() - end.len()]
        }
        _ => &name,
    };
    let stem = stem.trim();
    match stem {
        "" | "." | ".." => "Archive".into(),
        stem => stem.into(),
    }
}
