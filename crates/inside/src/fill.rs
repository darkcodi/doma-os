//! A folder with one of everything that a home folder can have in it.

use rustix::fs::{XattrFlags, setxattr};
use sha2::{Digest, Sha256};
use std::fs::{self, File, FileTimes, Permissions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// So that a copy that forgets the time is found out.
const LONG_AGO: u64 = 1_500_000_000;

/// Fills this folder. The same label makes the same files.
pub fn fill(top: &Path, label: &str) -> io::Result<()> {
    let mut chance = Chance::new(label);
    let put = |name: &str, data: &[u8], mode: u32| -> io::Result<PathBuf> {
        let path = top.join(name);
        fs::create_dir_all(path.parent().unwrap_or(top))?;
        let mut file = File::create(&path)?;
        file.write_all(data)?;
        let time =
            |seconds, nanoseconds| SystemTime::UNIX_EPOCH + Duration::new(seconds, nanoseconds);
        let times = FileTimes::new()
            .set_accessed(time(LONG_AGO, 0))
            .set_modified(time(LONG_AGO + data.len() as u64, 123_456_789));
        file.set_times(times)?;
        fs::set_permissions(&path, Permissions::from_mode(mode))?;
        Ok(path)
    };

    fs::create_dir_all(top)?;
    put(
        "notes.txt",
        format!("Notes from {label}\n").as_bytes(),
        0o644,
    )?;
    put("Projects/film/scene 1.raw", &chance.bytes(6_000_000), 0o644)?;
    put(
        "Projects/film/Szene zwei, Köln – «final».raw",
        &chance.bytes(300_000),
        0o644,
    )?;
    put("Projects/empty", b"", 0o644)?;
    put("Projects/run", b"#!/bin/sh\necho hello\n", 0o755)?;
    put(".secret", b"only for me\n", 0o600)?;
    for number in 0..300 {
        let length = chance.number() % 9000;
        put(
            &format!("many/{}/file {number}", number / 50),
            &chance.bytes(length as usize),
            0o644,
        )?;
    }
    fs::create_dir_all(top.join("nothing in it"))?;

    fs::hard_link(
        put("Projects/one file", b"with two names\n", 0o644)?,
        top.join("the same file"),
    )?;
    symlink("film/scene 1.raw", top.join("Projects/a link"))?;
    symlink("/nowhere/at/all", top.join("a link to nothing"))?;

    setxattr(
        put("tagged", b"red\n", 0o644)?,
        "user.color",
        label.as_bytes(),
        XattrFlags::empty(),
    )?;
    // 8 MB to read, and next to nothing on the disk.
    let mut sparse = File::create(top.join("sparse"))?;
    sparse.set_len(8_000_000)?;
    sparse.seek(SeekFrom::Start(5_000_000))?;
    sparse.write_all(label.as_bytes())?;
    put(
        "read only/file",
        b"in a folder without the right to write\n",
        0o444,
    )?;
    fs::set_permissions(top.join("read only"), Permissions::from_mode(0o555))
}

/// Numbers that look like chance, and are the same each time (SplitMix64).
struct Chance(u64);

impl Chance {
    fn new(label: &str) -> Chance {
        let hash: [u8; 32] = Sha256::digest(label).into();
        Chance(
            hash.iter()
                .take(8)
                .fold(0, |all, byte| all << 8 | u64::from(*byte)),
        )
    }

    fn number(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    fn bytes(&mut self, length: usize) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(length + 8);
        while bytes.len() < length {
            bytes.extend(self.number().to_le_bytes());
        }
        bytes.truncate(length);
        bytes
    }
}
