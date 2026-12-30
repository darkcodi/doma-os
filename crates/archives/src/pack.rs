//! Makes a ZIP file, which every computer can unpack.

use crate::{Error, Progress, Report, Tell, limits, names};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use rustix::fs::{CWD, Mode, OFlags};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::io::{self, BufWriter, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use zip::write::{ExtendedFileOptions, FileOptions};
use zip::{CompressionMethod, ZipWriter};

/// These are packed already, and trying again only takes time.
const PACKED: [&str; 34] = [
    "7z", "aac", "apk", "avif", "avi", "bz2", "docx", "epub", "flac", "gif", "gz", "heic", "jar",
    "jpeg", "jpg", "jxl", "m4a", "m4v", "mkv", "mov", "mp3", "mp4", "odt", "ogg", "opus", "png",
    "pptx", "rar", "tgz", "webm", "webp", "xlsx", "xz", "zip",
];
/// A file from this size on needs longer numbers. It is less than 4 GB, because it can grow while it is read.
const LARGE: u64 = 4_000_000_000;
/// The exact time in UTC, beside the one without a time zone that ZIP has had from its beginning.
const TIME: u16 = 0x5455;

type Zip<'a> = ZipWriter<BufWriter<&'a File>>;

/// Packs these files and folders, each with everything in it. `hidden` is how the names of half-finished files begin, which
/// are nobody's business. The thread that calls this can do nothing else afterwards.
pub fn pack(items: &[PathBuf], out: &File, hidden: &str, tell: Tell) -> Result<Report, Error> {
    let zone = TimeZone::system();
    // A link is packed as one, so where it leads is nothing to read.
    let real = |item: &&PathBuf| fs::symlink_metadata(item).is_ok_and(|stat| !stat.is_symlink());
    limits::close(items.iter().filter(real).cloned(), None);
    let mut work = Work {
        zip: ZipWriter::new(BufWriter::with_capacity(1 << 20, out)),
        report: Report::default(),
        progress: Progress {
            counting: true,
            ..Progress::default()
        },
        tell,
        hidden: hidden.as_bytes().to_owned(),
        taken: HashSet::new(),
        zone,
    };
    for item in items {
        work.count(item);
    }
    work.progress.counting = false;
    for item in items {
        let name = item.file_name().unwrap_or(OsStr::new("_"));
        work.add(item, "", name)?;
    }
    let Work { zip, report, .. } = work;
    let mut out = zip.finish().map_err(io::Error::from)?;
    out.flush()?;
    Ok(report)
}

struct Work<'a> {
    zip: Zip<'a>,
    report: Report,
    progress: Progress,
    tell: Tell<'a>,
    hidden: Vec<u8>,
    /// Names that something in the archive has.
    taken: HashSet<String>,
    /// Of this computer. It is in a file, which is out of reach by now.
    zone: TimeZone,
}

impl Work<'_> {
    fn is_hidden(&self, name: &OsStr) -> bool {
        name.as_bytes().starts_with(&self.hidden)
    }

    fn count(&mut self, path: &Path) {
        let Ok(stat) = fs::symlink_metadata(path) else {
            return;
        };
        if stat.is_dir() {
            for entry in fs::read_dir(path).into_iter().flatten().flatten() {
                if !self.is_hidden(&entry.file_name()) {
                    self.count(&entry.path());
                }
            }
        } else {
            self.progress.files += 1;
            self.progress.bytes += stat.len();
            (self.tell)(&self.progress);
        }
    }

    fn add(&mut self, path: &Path, above: &str, name: &OsStr) -> Result<(), Error> {
        if self.is_hidden(name) {
            return Ok(());
        }
        let shown = names::shown(name.as_bytes());
        self.progress.name.clone_from(&shown);
        let mut name = format!("{above}{}", name.to_string_lossy());
        // Two files from different folders can have the same name.
        let first = name.clone();
        let mut number = 1;
        while !self.taken.insert(name.to_lowercase()) {
            number += 1;
            name = match first.rsplit_once('.') {
                Some((stem, end)) if stem.len() > above.len() && !end.contains('/') => {
                    format!("{stem} {number}.{end}")
                }
                _ => format!("{first} {number}"),
            };
        }
        let result = match fs::symlink_metadata(path) {
            Ok(stat) if stat.is_dir() => return self.folder(path, &name, &stat),
            Ok(stat) if stat.is_symlink() => fs::read_link(path).and_then(|to| {
                let options = options(&stat, CompressionMethod::Stored, &self.zone);
                let to = to.to_string_lossy().into_owned();
                Ok(self.zip.add_symlink(name, to, options)?)
            }),
            Ok(stat) if stat.is_file() => return self.file(path, name, &shown),
            Ok(_) => Err(io::Error::other("it is no ordinary file")),
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            self.leave(&shown, &e);
        }
        self.progress.files_done += 1;
        (self.tell)(&self.progress);
        Ok(())
    }

    fn leave(&mut self, name: &str, why: &io::Error) {
        let why = match why.kind() {
            io::ErrorKind::PermissionDenied => {
                "it belongs to the system or to somebody else".into()
            }
            io::ErrorKind::NotFound => "it isn't there any more".into(),
            _ => why.to_string(),
        };
        self.report.leave(name.as_bytes(), &why);
    }

    fn folder(&mut self, path: &Path, name: &str, stat: &Metadata) -> Result<(), Error> {
        let options = options(stat, CompressionMethod::Stored, &self.zone);
        self.zip
            .add_directory(format!("{name}/"), options)
            .map_err(io::Error::from)?;
        let entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            Err(e) => {
                self.leave(&names::shown(name.as_bytes()), &e);
                return Ok(());
            }
        };
        let mut names: Vec<_> = entries.flatten().map(|entry| entry.file_name()).collect();
        names.sort();
        for child in names {
            self.add(&path.join(&child), &format!("{name}/"), &child)?;
        }
        Ok(())
    }

    fn file(&mut self, path: &Path, name: String, shown: &str) -> Result<(), Error> {
        // A pipe that has taken the place of the file since would wait forever.
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let opened = rustix::fs::openat(CWD, path, flags, Mode::empty()).map_err(io::Error::from);
        let opened = opened.and_then(|file| {
            let file = File::from(file);
            let stat = file.metadata()?;
            Ok((file, stat))
        });
        let (mut file, stat) = match opened {
            Ok(opened) if opened.1.is_file() => opened,
            Ok(_) => {
                self.leave(shown, &io::Error::other("it is no ordinary file"));
                return Ok(());
            }
            Err(e) => {
                self.leave(shown, &e);
                return Ok(());
            }
        };
        let ending = path.extension().and_then(OsStr::to_str).unwrap_or_default();
        let method = match PACKED.contains(&&*ending.to_ascii_lowercase()) || stat.len() == 0 {
            true => CompressionMethod::Stored,
            false => CompressionMethod::Deflated,
        };
        let large = stat.len() >= LARGE;
        let options = options(&stat, method, &self.zone).large_file(large);
        self.zip
            .start_file(name, options)
            .map_err(io::Error::from)?;
        let mut block = vec![0; 256 << 10];
        let mut length = 0;
        loop {
            let read = match file.read(&mut block) {
                Ok(0) => break,
                Ok(read) => read,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    // The half of it isn't worth anything.
                    self.zip.abort_file().map_err(io::Error::from)?;
                    self.leave(shown, &e);
                    return Ok(());
                }
            };
            length += read as u64;
            if length > u64::from(u32::MAX) && !large {
                self.zip.abort_file().map_err(io::Error::from)?;
                self.leave(shown, &io::Error::other("it grew while it was read"));
                return Ok(());
            }
            self.zip.write_all(&block[..read])?;
            self.progress.bytes_done += read as u64;
            (self.tell)(&self.progress);
        }
        self.report.files += 1;
        self.progress.files_done += 1;
        (self.tell)(&self.progress);
        Ok(())
    }
}

fn options(
    stat: &Metadata,
    method: CompressionMethod,
    zone: &TimeZone,
) -> FileOptions<'static, 'static, ExtendedFileOptions> {
    let options = FileOptions::<ExtendedFileOptions>::default()
        .compression_method(method)
        .unix_permissions(stat.permissions().mode() & 0o777);
    let options = match dos_time(stat.mtime(), zone) {
        Some(time) => options.last_modified_time(time),
        None => options,
    };
    let Ok(changed) = u32::try_from(stat.mtime()) else {
        return options;
    };
    let mut exact = vec![1];
    exact.extend(changed.to_le_bytes());
    let mut with = options.clone();
    // Without it, the time is only right in the same time zone.
    match with.add_extra_field(TIME, exact, false) {
        Ok(()) => with,
        Err(_) => options,
    }
}

fn dos_time(seconds: i64, zone: &TimeZone) -> Option<zip::DateTime> {
    let time = Timestamp::from_second(seconds).ok()?;
    let time = time.to_zoned_datetime(zone.clone()).datetime();
    let part = |part: i8| u8::try_from(part).ok();
    zip::DateTime::from_date_and_time(
        u16::try_from(time.year()).ok()?,
        part(time.month())?,
        part(time.day())?,
        part(time.hour())?,
        part(time.minute())?,
        part(time.second())?,
    )
    .ok()
}
