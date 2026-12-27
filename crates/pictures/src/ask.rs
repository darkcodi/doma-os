//! Starts a reader for each picture, and believes nothing that it says.

use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::OnceLock,
    time::Duration,
};

use memmap2::Mmap;
use rustix::{
    event::{PollFd, PollFlags, Timespec},
    fs::{FileType, MemfdFlags, Mode, OFlags, SealFlags},
    process::{Pid, PidfdFlags},
};

use crate::{
    Problem,
    answer::{HEAD, Head, Outcome, Want, number_at},
};

/// The program that reads, and the words before what is asked for. Only tests say something here.
pub(crate) static READER: OnceLock<(PathBuf, Vec<String>)> = OnceLock::new();
const NAME: &str = "doma-picture-reader";

/// The largest file that anybody looks into.
const LARGEST: u64 = 512 << 20;
/// For a small picture nobody asked for by name, so it shouldn't take long.
const LARGEST_SMALL: u64 = 128 << 20;
/// The same on a drive that is somewhere in the network.
const LARGEST_REMOTE: u64 = 8 << 20;
/// A slow laptop needs three seconds for 200 million pixels.
const PATIENCE: Duration = Duration::from_secs(60);
const PATIENCE_SMALL: Duration = Duration::from_secs(15);

/// A small picture: a thumbnail, or the preview in a pane.
#[derive(Clone, PartialEq, Eq)]
pub struct Small {
    pub width: u32,
    pub height: u32,
    /// Row by row: red, green, blue, opacity. The first three are multiplied with the last.
    pub pixels: Vec<[u8; 4]>,
}

impl std::fmt::Debug for Small {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Small({} x {})", self.width, self.height)
    }
}

/// A picture as a whole, with smaller copies of it.
pub struct Shown {
    /// Its own size, the right way up.
    pub width: u32,
    pub height: u32,
    /// How large the file is.
    pub bytes: u64,
    /// It has more than one frame. This is the first, and [`moving`](crate::moving) has them all.
    pub moves: bool,
    /// Something shows through somewhere.
    pub is_clear: bool,
    /// The largest first, and each half as large as the one before. The first is smaller than the picture if that has too
    /// many pixels.
    pub levels: Vec<Level>,
    map: Mmap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    pub width: u32,
    pub height: u32,
    from: usize,
}

impl Shown {
    /// The pixels of a level, row by row, as those of [`Small`].
    pub fn pixels(&self, level: &Level) -> &[[u8; 4]] {
        let long = level.width as usize * level.height as usize * 4;
        self.map[level.from..level.from + long].as_chunks().0
    }

    /// How much memory it takes.
    pub fn memory(&self) -> usize {
        self.map.len()
    }
}

impl std::fmt::Debug for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Shown({} x {})", self.width, self.height)
    }
}

/// A picture with no side longer than this, and no larger than it is.
pub fn small(file: &Path, side: u32) -> Result<Small, Problem> {
    let (open, bytes) = open(file)?;
    let most = match is_remote(&open) {
        true => LARGEST_REMOTE,
        false => LARGEST_SMALL,
    };
    if bytes > most {
        return Err(Problem::TooLarge);
    }
    let (head, map) = ask(file, open, Want::Small(side), PATIENCE_SMALL)?;
    let levels = levels(&head, &map).ok_or(Problem::Damaged)?;
    let level = levels[0];
    if level.width > side || level.height > side {
        return Err(Problem::Damaged);
    }
    let long = level.width as usize * level.height as usize * 4;
    let pixels = map[level.from..level.from + long].as_chunks::<4>().0;
    Ok(Small {
        width: level.width,
        height: level.height,
        pixels: pixels.to_vec(),
    })
}

/// A picture as a whole. If it has more than `most` pixels, its half has to do, or a quarter.
pub fn whole(file: &Path, most: u64) -> Result<Shown, Problem> {
    let (open, bytes) = open(file)?;
    let (head, map) = ask(file, open, Want::Whole(most), PATIENCE)?;
    let levels = levels(&head, &map).ok_or(Problem::Damaged)?;
    Ok(Shown {
        width: head.width,
        height: head.height,
        bytes,
        moves: head.moves,
        is_clear: head.is_clear,
        levels,
        map,
    })
}

/// Opens it without waiting for whoever is behind a pipe with this name. Returns its size, too.
pub(crate) fn open(file: &Path) -> Result<(File, u64), Problem> {
    // Many cameras write something like a TIFF, and its first picture is a tiny one.
    if crate::is_picture(file) && !crate::can_show(file) {
        return Err(Problem::Unknown);
    }
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let closed = |e: rustix::io::Errno| Problem::Closed(e.into());
    let open = rustix::fs::open(file, flags, Mode::empty()).map_err(closed)?;
    let stat = rustix::fs::fstat(&open).map_err(closed)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(Problem::Closed(io::Error::other("it isn't a file")));
    }
    let bytes = u64::try_from(stat.st_size).unwrap_or(0);
    if bytes > LARGEST {
        return Err(Problem::TooLarge);
    }
    Ok((File::from(open), bytes))
}

/// Whether it is on another computer: NFS, SMB, or something that a program pretends to be.
fn is_remote(file: &File) -> bool {
    const REMOTE: [i64; 6] = [
        0x6969,      // NFS
        0xff53_4d42, // CIFS
        0xfe53_4d42, // SMB 2
        0x6573_5546, // FUSE, as sshfs and rclone are
        0x0102_1997, // 9P
        0x00c3_6400, // Ceph
    ];
    rustix::fs::fstatfs(file).is_ok_and(|stat| REMOTE.contains(&(stat.f_type & 0xffff_ffff)))
}

pub(crate) fn reader(file: &Path, open: File, want: Want) -> Result<Command, Problem> {
    let mut command = match READER.get() {
        Some((program, words)) => {
            let mut command = Command::new(program);
            command.args(words);
            command
        }
        None => {
            let own = doma_beside::program().map_err(Problem::NoReader)?;
            Command::new(own.with_file_name(NAME))
        }
    };
    command.args(want.words());
    // The letters of a drawing come from fonts, and those are out of reach by the time somebody looks into the file.
    let is_drawing = file.extension().is_some_and(|ending| {
        ending.eq_ignore_ascii_case("svg") || ending.eq_ignore_ascii_case("svgz")
    });
    command.arg(if is_drawing { "drawing" } else { "photo" });
    command.env_clear();
    // Where the fonts of a build that is tried out are.
    command.envs(std::env::var_os("DOMA_LOOK").map(|look| ("DOMA_LOOK", look)));
    command.stdin(open).stderr(Stdio::null());
    Ok(command)
}

/// Has it read, and maps what comes back.
fn ask(file: &Path, open: File, want: Want, patience: Duration) -> Result<(Head, Mmap), Problem> {
    let flags = MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING;
    let memory = rustix::fs::memfd_create("picture", flags);
    let memory = File::from(memory.map_err(|e| Problem::NoReader(e.into()))?);
    let mut command = reader(file, open, want)?;
    let same = memory.try_clone().map_err(Problem::NoReader)?;
    let mut child = command.stdout(same).spawn().map_err(Problem::NoReader)?;
    // It holds the file and the memory open.
    drop(command);
    if !wait(&mut child, patience).map_err(Problem::NoReader)? {
        tracing::info!("It took too long to read {}", file.display());
        return Err(Problem::Damaged);
    }
    let seals = SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL;
    rustix::fs::fcntl_add_seals(&memory, seals).map_err(|e| Problem::NoReader(e.into()))?;
    // SAFETY: nobody can write to it or make it shorter any more.
    let map = unsafe { Mmap::map(&memory) }.map_err(|_| Problem::Damaged)?;
    let head = Head::read(&map).ok_or(Problem::Damaged)?;
    match head.outcome {
        Outcome::Fine => Ok((head, map)),
        Outcome::Unknown => Err(Problem::Unknown),
        Outcome::Damaged => Err(Problem::Damaged),
        Outcome::TooLarge => Err(Problem::TooLarge),
    }
}

/// Whether it ended well and in time. Afterwards it is gone in any case.
fn wait(child: &mut Child, patience: Duration) -> io::Result<bool> {
    let ended = || -> io::Result<bool> {
        let pid = Pid::from_child(child);
        let process = rustix::process::pidfd_open(pid, PidfdFlags::empty())?;
        let time = Timespec {
            tv_sec: patience.as_secs() as i64,
            tv_nsec: i64::from(patience.subsec_nanos()),
        };
        let mut fds = [PollFd::new(&process, PollFlags::IN)];
        loop {
            match rustix::event::poll(&mut fds, Some(&time)) {
                Err(rustix::io::Errno::INTR) => {}
                other => return Ok(other? > 0),
            }
        }
    };
    let ended = ended();
    if !matches!(ended, Ok(true)) {
        child.kill()?;
    }
    let status = child.wait()?;
    Ok(ended? && status.success())
}

/// The levels, if every one of them is really there.
fn levels(head: &Head, answer: &[u8]) -> Option<Vec<Level>> {
    let count = head.levels as usize;
    let mut from = (HEAD + count * 2) * 4;
    let mut levels = Vec::with_capacity(count);
    for level in 0..count {
        let width = number_at(answer, HEAD + level * 2)?;
        let height = number_at(answer, HEAD + level * 2 + 1)?;
        // Both are below 2^32, so four times their product may be too much for 64 bits.
        let long = u128::from(width) * u128::from(height) * 4;
        if width == 0 || height == 0 || from as u128 + long > answer.len() as u128 {
            return None;
        }
        let level = Level {
            width,
            height,
            from,
        };
        levels.push(level);
        from += long as usize;
    }
    Some(levels)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(levels: &[(u32, u32)], bytes: usize) -> Vec<u8> {
        let head = Head {
            outcome: Outcome::Fine,
            width: 8,
            height: 8,
            is_clear: false,
            moves: false,
            delay: 0,
            levels: levels.len() as u32,
        };
        let mut answer = Vec::new();
        head.write(&mut answer).unwrap();
        for side in levels.iter().flat_map(|(width, height)| [width, height]) {
            answer.extend(side.to_le_bytes());
        }
        answer.resize(answer.len() + bytes, 7);
        answer
    }

    fn read(answer: &[u8]) -> Option<Vec<Level>> {
        levels(&Head::read(answer)?, answer)
    }

    #[test]
    fn an_answer_that_lies_is_refused() {
        assert_eq!(read(&answer(&[(8, 8), (4, 4)], 320)).unwrap().len(), 2);
        assert!(read(&answer(&[(8, 8), (4, 4)], 319)).is_none(), "too short");
        assert!(read(&answer(&[(0, 8)], 240)).is_none(), "nothing");
        assert!(read(&answer(&[(u32::MAX, u32::MAX)], 240)).is_none());
        assert!(read(&answer(&[(1, 1); 17], 240)).is_none(), "too many");
        assert!(read(&answer(&[], 240)).is_none());
        assert!(read(b"DOMA").is_none());
        assert!(read(&[0; 200]).is_none());
    }

    #[test]
    fn only_a_plain_file_is_opened() {
        let folder = tempfile::tempdir().unwrap();
        let pipe = folder.path().join("pipe.png");
        rustix::fs::mknodat(rustix::fs::CWD, &pipe, FileType::Fifo, Mode::RUSR, 0).unwrap();
        for file in [&pipe, folder.path(), Path::new("/dev/zero")] {
            assert!(
                matches!(small(file, 10), Err(Problem::Closed(_))),
                "{file:?}"
            );
        }
        let gone = small(&folder.path().join("gone.png"), 10).unwrap_err();
        assert_eq!(gone.to_string(), "This picture isn't there any more.");
    }
}
