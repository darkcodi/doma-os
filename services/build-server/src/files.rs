//! File types shared by the source and artifact transfers. Paths from the other
//! computer stay relative. Even between checking and opening a file, an inserted
//! symlink must not take us out of the chosen directory.

use crate::state::{atomic, private};
use anyhow::{Context, Result, bail, ensure};
use flate2::{Compression, bufread::ZlibDecoder, write::ZlibEncoder};
use ring::digest::{Context as Hash, SHA256};
use rustix::fs::{Mode, OFlags, ResolveFlags, mkdirat, openat, openat2};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata, Permissions};
use std::io::{self, BufRead, BufWriter, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use tempfile::NamedTempFile;

pub(crate) type Manifest = BTreeMap<PathBuf, Item>;
pub(crate) const MAX_FILES: usize = 250_000;
const MAX_BYTES: u64 = 16 * 1024 * 1024 * 1024;

#[derive(Debug)]
pub(crate) struct Changed(pub(crate) String);

impl std::fmt::Display for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Changed {}

// An editor can rename or remove a file between enumeration and open, or
// write to it while we hash it. Restart the whole snapshot at most once.
// Never use this around a transfer stream or a command that can run code.
pub(crate) fn retry_changed<T>(mut snapshot: impl FnMut() -> Result<T>) -> Result<T> {
    match snapshot() {
        Err(error)
            if error.is::<Changed>()
                || error.downcast_ref::<rustix::io::Errno>() == Some(&rustix::io::Errno::NOENT)
                || error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
        {
            snapshot()
        }
        result => result,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Item {
    File {
        hash: String,
        size: u64,
        execute: bool,
    },
    Link(PathBuf),
}

pub(crate) fn valid_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.to_str().is_some_and(|s| {
            s.len() <= 4096
                && !s.as_bytes().contains(&0)
                && s.split('/')
                    .all(|part| !matches!(part, "" | "." | ".." | ".git") && part.len() <= 255)
        })
}

fn valid_link(name: &Path, link: &Path) -> bool {
    let mut depth = name.components().count() - 1;
    let mut descending = false;
    for part in link.components() {
        match part {
            Component::Normal(part) if part != ".git" => descending = true,
            Component::CurDir => (),
            Component::ParentDir if !descending && depth > 0 => depth -= 1,
            _ => return false,
        }
    }
    !link.as_os_str().is_empty() && link.as_os_str().len() < 4096
}

pub(crate) fn validate(files: &Manifest, links: bool) -> Result<u64> {
    ensure!(files.len() <= MAX_FILES, "Too many files in this build.");
    let mut total = 0;
    for (path, item) in files {
        ensure!(
            valid_path(path),
            "Invalid file name in the build: {}",
            path.display()
        );
        ensure!(
            !path.ancestors().skip(1).any(|p| files.contains_key(p)),
            "A file cannot also be a folder: {}",
            path.display()
        );
        match item {
            Item::File { hash, size, .. } => {
                ensure!(
                    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
                    "Invalid file checksum."
                );
                ensure!(
                    *size <= MAX_BYTES - total,
                    "This build has more than 16 GB of files."
                );
                total += size;
            }
            Item::Link(link) => ensure!(
                links && valid_link(path, link),
                "Unsafe link at {}",
                path.display()
            ),
        }
    }
    Ok(total)
}

pub(crate) fn open(root: &File, path: &Path) -> Result<File> {
    ensure!(valid_path(path), "Invalid file name in a build.");
    let fd = openat2(
        root,
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
    )
    .with_context(|| format!("Cannot open {} inside the build", path.display()))?;
    let file = File::from(fd);
    ensure!(
        file.metadata()?.is_file(),
        "{} isn't a regular file.",
        path.display()
    );
    Ok(file)
}

pub(crate) fn digest(mut reader: impl Read) -> Result<String> {
    // Folder returns several GiB. Use the same native SHA-256 routines with
    // Cranelift as with LLVM, including for the independent copy check.
    let mut hash = Hash::new(&SHA256);
    let mut buffer = [0; 32 * 1024];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(hex::encode(hash.finish()))
}

/// Size and modification date alone miss a checkout which restores timestamps.
/// An edit, rename or replacement also changes the inode or change time.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct Stamp {
    device: u64,
    inode: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
    length: u64,
    mode: u32,
}

impl From<Metadata> for Stamp {
    fn from(m: Metadata) -> Self {
        Self {
            device: m.dev(),
            inode: m.ino(),
            length: m.len(),
            mode: m.mode(),
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.ctime(), m.ctime_nsec()),
        }
    }
}

#[derive(Default)]
pub(crate) struct Index {
    known: BTreeMap<PathBuf, (Stamp, String)>,
    used: BTreeMap<PathBuf, (Stamp, String)>,
    file: PathBuf,
}

impl Index {
    pub(crate) fn load(cache: &Path, root: &Path) -> Result<Self> {
        private(cache)?;
        let file = cache.join(digest(root.as_os_str().as_encoded_bytes())?);
        let known = fs::read(&file)
            .ok()
            .and_then(|v| serde_json::from_slice(&v).ok())
            .unwrap_or_default();
        Ok(Self {
            known,
            file,
            ..Self::default()
        })
    }

    pub(crate) fn file(&mut self, root: &File, path: &Path) -> Result<Item> {
        let mut file = open(root, path)?;
        let stamp = Stamp::from(file.metadata()?);
        let hash = if let Some((previous, hash)) = self.known.remove(path)
            && previous == stamp
        {
            hash
        } else {
            let hash = digest(&mut file)?;
            ensure!(
                Stamp::from(file.metadata()?) == stamp,
                Changed(format!(
                    "{} changed during the build. Try again.",
                    path.display()
                ))
            );
            hash
        };
        let item = Item::File {
            hash: hash.clone(),
            size: stamp.length,
            execute: stamp.mode & 0o111 != 0,
        };
        self.used.insert(path.into(), (stamp, hash));
        Ok(item)
    }

    pub(crate) fn save(self) -> Result<()> {
        atomic(&self.file, &serde_json::to_vec(&self.used)?)
    }
}

/// Validate the receiver's request against the exact manifest sent earlier.
/// Paths are never taken directly from a request to read any local file.
pub(crate) fn check_wanted(files: &Manifest, wanted: &[PathBuf]) -> Result<()> {
    let mut seen = BTreeSet::new();
    for name in wanted {
        ensure!(
            matches!(files.get(name), Some(Item::File { .. })) && seen.insert(name),
            "The receiver requested an unknown or repeated file."
        );
    }
    Ok(())
}

/// An ordered sequence of files as one compressed stream. Each byte count
/// comes from the frozen manifest, not from an archive under the sender's control.
pub(crate) fn send(
    wire: &mut impl Write,
    root: &Path,
    files: &Manifest,
    wanted: &[PathBuf],
) -> Result<()> {
    check_wanted(files, wanted)?;
    if wanted.is_empty() {
        return Ok(());
    }
    let dir = File::open(root)?;
    compressed(wire, |compressed| {
        for path in wanted {
            let Item::File { size, ref hash, .. } = files[path] else {
                unreachable!()
            };
            // Never reopen the example by name after checking it. An editor may
            // have replaced it with real credentials while the PC was answering.
            if let Some(example) = crate::source::public_example(path) {
                ensure!(
                    size == example.len() as u64 && *hash == digest(example)?,
                    "The example changed during transfer."
                );
                compressed.write_all(example)?;
                continue;
            }
            let mut source = open(&dir, path)?.take(size);
            let written = io::copy(&mut source, compressed)?;
            ensure!(
                written == size,
                "{} changed during transfer. Try again.",
                path.display()
            );
        }
        Ok(())
    })
}

/// The same transfer envelope for files read from disk and a held snapshot.
pub(crate) fn compressed(
    wire: &mut impl Write,
    send: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<()> {
    let mut compressed = ZlibEncoder::new(
        BufWriter::with_capacity(60 * 1024, wire),
        Compression::fast(),
    );
    send(&mut compressed)?;
    // flate2 may ask its BufRead for the next byte while draining buffered
    // decompressed data. Send a terminator before waiting for the next reply.
    let mut output = compressed.finish()?;
    output.write_all(&[0])?;
    output.flush()?;
    Ok(())
}

pub(crate) fn receive(
    wire: &mut impl BufRead,
    files: &Manifest,
    wanted: &[PathBuf],
    mut store: impl FnMut(&Path, &str, bool, &mut dyn Read) -> Result<()>,
) -> Result<()> {
    check_wanted(files, wanted)?;
    if wanted.is_empty() {
        return Ok(());
    }
    let mut stream = ZlibDecoder::new(wire);
    for path in wanted {
        let Item::File {
            ref hash,
            size,
            execute,
        } = files[path]
        else {
            unreachable!()
        };
        let mut input = (&mut stream).take(size);
        store(path, hash, execute, &mut input)?;
        ensure!(
            input.limit() == 0,
            "Transfer stopped inside {}.",
            path.display()
        );
    }
    ensure!(
        stream.read(&mut [0])? == 0,
        "Unexpected data after the last file."
    );
    let mut end = [0];
    stream.into_inner().read_exact(&mut end)?;
    ensure!(end == [0], "Invalid end of file transfer.");
    Ok(())
}

pub(crate) fn checked_copy(input: &mut dyn Read, output: &mut File, hash: &str) -> Result<()> {
    let mut digest = Hash::new(&SHA256);
    let mut buf = vec![0; 64 * 1024];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    ensure!(
        hex::encode(digest.finish()) == hash,
        Changed("A file changed during the transfer. Try the build again.".into())
    );
    Ok(())
}

/// Resolve one component at a time and keep the last directory open until
/// rename. Neither an output symlink nor a symlink in its parents is followed.
fn parent(root: &File, path: &Path, create: bool) -> Result<File> {
    ensure!(valid_path(path), "Invalid output path.");
    let mut folder = root.try_clone()?;
    for part in path.parent().unwrap().components() {
        let name = part.as_os_str();
        if create {
            match mkdirat(&folder, name, Mode::RWXU) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => (),
                Err(err) => return Err(err.into()),
            }
        }
        folder = File::from(openat(
            &folder,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
    }
    Ok(folder)
}

/// Keep the sandbox's writable target private. Export only Cargo's finished
/// artifacts, using a copy-on-write clone where the filesystem supports it.
pub(crate) fn install_local(root: &File, name: &Path, mut source: File) -> Result<()> {
    let folder = parent(root, name, true)?;
    let path = PathBuf::from(format!("/proc/self/fd/{}", folder.as_raw_fd()));
    let mut temp = NamedTempFile::new_in(&path)?;
    if rustix::fs::ioctl_ficlone(temp.as_file(), &source).is_err() {
        io::copy(&mut source, temp.as_file_mut())?;
    }
    let execute = source.metadata()?.mode() & 0o111 != 0;
    temp.as_file()
        .set_permissions(Permissions::from_mode(if execute { 0o755 } else { 0o644 }))?;
    temp.persist(path.join(name.file_name().unwrap()))?;
    Ok(())
}

pub(crate) fn install(
    root: &File,
    name: &Path,
    hash: &str,
    execute: bool,
    contents: &mut dyn Read,
) -> Result<()> {
    let folder = parent(root, name, true)?;
    let path = PathBuf::from(format!("/proc/self/fd/{}", folder.as_raw_fd()));
    let mut temp = NamedTempFile::new_in(&path)?;
    checked_copy(contents, temp.as_file_mut(), hash)?;
    temp.as_file()
        .set_permissions(Permissions::from_mode(if execute { 0o755 } else { 0o644 }))?;
    temp.persist(path.join(name.file_name().unwrap()))?;
    Ok(())
}

/// Only accept a lockfile for a manifest in the request. Do not replace an
/// edit made on the laptop while the PC was busy.
pub(crate) fn install_lock(
    root: &File,
    files: &Manifest,
    path: &Path,
    contents: &[u8],
) -> Result<()> {
    ensure!(
        valid_path(path)
            && path.file_name().is_some_and(|s| s == "Cargo.lock")
            && files.contains_key(&path.with_file_name("Cargo.toml")),
        "Unexpected lockfile path."
    );
    let folder = parent(root, path, false)?;
    let name = PathBuf::from(format!("/proc/self/fd/{}/Cargo.lock", folder.as_raw_fd()));
    let updated = digest(contents)?;
    let mut temp = NamedTempFile::new_in(name.parent().unwrap())?;
    temp.write_all(contents)?;
    match files.get(path) {
        None => {
            if name.try_exists()? && digest(open(root, path)?)? == updated {
                return Ok(());
            }
            temp.persist_noclobber(name)
                .context("A new Cargo.lock already exists on this computer.")?;
        }
        Some(Item::File { hash, .. }) => {
            let before = digest(open(root, path)?)?;
            if before == updated {
                return Ok(());
            }
            ensure!(
                before == *hash,
                "Cargo.lock was edited while the build was running. The edit has been kept."
            );
            temp.persist(name)?;
        }
        _ => bail!("The lockfile is a link."),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn manifest_and_streaming_copy_agree_on_a_million_bytes() -> Result<()> {
        // Published SHA-256 test vector. Both readers cross many buffer boundaries.
        let expected = "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0";
        let data = || io::repeat(b'a').take(1_000_000);
        assert_eq!(digest(data())?, expected);
        let mut out = tempfile::tempfile()?;
        checked_copy(&mut data(), &mut out, expected)?;
        assert_eq!(out.metadata()?.len(), 1_000_000);
        Ok(())
    }

    #[test]
    fn lockfile_updates_preserve_edits_made_during_the_build() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = File::open(dir.path())?;
        let lock = Path::new("Cargo.lock");
        let manifest = Path::new("Cargo.toml");
        fs::write(dir.path().join(manifest), "[workspace]")?;
        let mut index = Index::default();
        let mut files = Manifest::from([(manifest.into(), index.file(&root, manifest)?)]);
        install_lock(&root, &files, lock, b"initial")?;
        files.insert(lock.into(), index.file(&root, lock)?);
        fs::write(dir.path().join(lock), "edited here")?;
        assert!(install_lock(&root, &files, lock, b"from the server").is_err());
        assert!(install_lock(&root, &files, manifest, b"changed").is_err());
        assert!(install_lock(&root, &files, Path::new("other/Cargo.lock"), b"new").is_err());
        assert_eq!(fs::read(dir.path().join(lock))?, b"edited here");
        assert_eq!(fs::read(dir.path().join(manifest))?, b"[workspace]");
        Ok(())
    }

    #[test]
    fn the_other_computer_cannot_choose_files_outside_a_build() -> Result<()> {
        let item = Item::File {
            hash: digest(b"x".as_slice())?,
            size: 1,
            execute: false,
        };
        for bad in [
            "/outside",
            "../x",
            "a/../../x",
            ".git/config",
            "a/./b",
            "a//b",
            "",
        ] {
            assert!(
                validate(&Manifest::from([(bad.into(), item.clone())]), true).is_err(),
                "{bad}"
            );
        }
        assert!(
            validate(
                &Manifest::from([
                    ("a".into(), Item::Link("b".into())),
                    ("a/c".into(), item.clone())
                ]),
                true
            )
            .is_err()
        );
        assert!(
            validate(
                &Manifest::from([("a".into(), Item::Link("../b".into()))]),
                true
            )
            .is_err()
        );
        let folder = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        let root = File::open(folder.path())?;
        fs::write(outside.path().join("victim"), b"keep")?;
        symlink(outside.path(), folder.path().join("drop"))?;
        let path = Path::new("drop/victim");
        assert!(open(&root, path).is_err());
        assert!(install(&root, path, &digest(&b"x"[..])?, false, &mut &b"x"[..]).is_err());
        assert_eq!(fs::read(outside.path().join("victim"))?, b"keep");
        Ok(())
    }

    #[test]
    fn a_transfer_is_deduplicated_checked_and_leaves_the_next_message_intact() -> Result<()> {
        let source = tempfile::tempdir()?;
        let target = tempfile::tempdir()?;
        let file = Path::new("release/test");
        fs::create_dir(source.path().join("release"))?;
        fs::write(source.path().join(file), vec![b'a'; 500_000])?;
        let mut index = Index::default();
        let files = Manifest::from([(file.into(), index.file(&File::open(source.path())?, file)?)]);
        let wanted = vec![file.to_owned()];
        assert!(check_wanted(&files, &["secret".into()]).is_err());
        assert!(check_wanted(&files, &[file.into(), file.into()]).is_err());
        let mut data = Vec::new();
        send(&mut data, source.path(), &files, &wanted)?;
        assert!(data.len() < 10000);
        data.extend_from_slice(b"next");
        let root = File::open(target.path())?;
        let mut input = data.as_slice();
        receive(&mut input, &files, &wanted, |p, h, x, i| {
            install(&root, p, h, x, i)
        })?;
        assert_eq!(input, b"next");
        assert_eq!(fs::read(target.path().join(file))?.len(), 500_000);
        assert!(install(&root, file, "wrong", true, &mut &b"bad"[..]).is_err());
        assert_eq!(fs::read(target.path().join(file))?.len(), 500_000);
        Ok(())
    }
}
