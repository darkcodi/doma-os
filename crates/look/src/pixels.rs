use memmap2::Mmap;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// On a disk where /tmp is kept in memory, and there for every user, the greeter's as well.
const FOR_ALL: &str = "/var/tmp";
/// What statfs(2) says of a file system that is kept in memory.
const TMPFS: i64 = 0x0102_1994;

/// The pixels of a picture. They are used like a slice, and made from a vector.
///
/// A picture as large as a display takes 42 MiB at 5120 × 2160, and a program that shows it needs it again whenever something
/// on top of it changes. [`Pixels::on_disk`] puts such a picture where the kernel can take the memory back.
#[derive(Clone)]
pub struct Pixels(Kept);

#[derive(Clone)]
enum Kept {
    Own(Vec<[u8; 4]>),
    File(Arc<Mmap>),
}

impl Pixels {
    /// Moves them into a file without a name, which is gone when nobody uses it any more. If that doesn't work, for example
    /// because the disk is full, they stay where they are.
    pub(crate) fn on_disk(self) -> Pixels {
        // On a virtual screen, only the home folder is on a disk.
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let mut pixels = self;
        for folder in [Some(PathBuf::from(FOR_ALL)), home].into_iter().flatten() {
            pixels = match pixels.in_folder(&folder) {
                Ok(moved) => return moved,
                Err((own, e)) => {
                    let folder = folder.display();
                    tracing::debug!("A large picture can't be kept in {folder}: {e}");
                    own
                }
            };
        }
        pixels
    }

    fn in_folder(self, folder: &Path) -> Result<Pixels, (Pixels, io::Error)> {
        if self.is_empty() {
            return Ok(self);
        }
        match written(folder, self.as_flattened()) {
            Ok(map) => Ok(Pixels(Kept::File(Arc::new(map)))),
            Err(e) => Err((self, e)),
        }
    }
}

fn written(folder: &Path, bytes: &[u8]) -> io::Result<Mmap> {
    let mut file: File = OpenOptions::new()
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::TMPFILE.bits() as i32)
        .open(folder)?;
    if rustix::fs::fstatfs(&file)?.f_type == TMPFS {
        return Err(io::Error::other("it is kept in memory itself"));
    }
    file.write_all(bytes)?;
    // SAFETY: the file has no name and is closed below, so nobody can change it or make it shorter.
    unsafe { Mmap::map(&file) }
}

impl Deref for Pixels {
    type Target = [[u8; 4]];

    fn deref(&self) -> &[[u8; 4]] {
        match &self.0 {
            Kept::Own(own) => own,
            Kept::File(map) => map.as_chunks::<4>().0,
        }
    }
}

/// Whoever changes them gets them in memory again.
impl DerefMut for Pixels {
    fn deref_mut(&mut self) -> &mut [[u8; 4]] {
        if let Kept::File(_) = &self.0 {
            self.0 = Kept::Own(self.to_vec());
        }
        match &mut self.0 {
            Kept::Own(own) => own,
            Kept::File(_) => unreachable!("they were just copied"),
        }
    }
}

impl From<Vec<[u8; 4]>> for Pixels {
    fn from(own: Vec<[u8; 4]>) -> Pixels {
        Pixels(Kept::Own(own))
    }
}

impl FromIterator<[u8; 4]> for Pixels {
    fn from_iter<T: IntoIterator<Item = [u8; 4]>>(pixels: T) -> Pixels {
        Vec::from_iter(pixels).into()
    }
}

impl PartialEq for Pixels {
    fn eq(&self, other: &Pixels) -> bool {
        **self == **other
    }
}

impl Eq for Pixels {}

impl fmt::Debug for Pixels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} pixels", self.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Picture;

    /// Kilobytes of memory that only this program has and that no file holds, in all mappings that belong to `pixels`.
    fn own_kib(pixels: &Pixels) -> u64 {
        let start = pixels.as_ptr() as u64;
        let end = start + size_of_val(&**pixels) as u64;
        let smaps = std::fs::read_to_string("/proc/self/smaps").unwrap();
        let (mut inside, mut total) = (false, 0);
        for line in smaps.lines() {
            let range = line.split(' ').next().and_then(|range| {
                let (from, to) = range.split_once('-')?;
                let number = |text| u64::from_str_radix(text, 16).ok();
                Some((number(from)?, number(to)?))
            });
            if let Some((from, to)) = range {
                inside = from < end && start < to;
            } else if inside && line.starts_with("Anonymous:") {
                let kib = line.split_whitespace().nth(1).unwrap();
                total += kib.parse::<u64>().unwrap();
            }
        }
        total
    }

    #[test]
    fn a_large_picture_on_disk_takes_no_memory_of_its_own() {
        // As large as the display of the PC.
        let (width, height) = (5120, 2160);
        let picture = Picture {
            width,
            height,
            pixels: (0..width * height).map(u32::to_le_bytes).collect(),
        };
        assert!(own_kib(&picture.pixels) >= 43_000);
        // The source is on a disk everywhere. /var/tmp is missing where Nix runs the tests.
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"));
        let moved = picture.pixels.clone().in_folder(folder);
        let kept = Picture {
            pixels: moved.map_err(|(_, error)| error).unwrap(),
            ..picture.clone()
        };
        assert!(kept == picture);
        assert_eq!(own_kib(&kept.pixels), 0);
        // A second one that shows it shares it.
        assert_eq!(kept.clone().pixels.as_ptr(), kept.pixels.as_ptr());
    }

    #[test]
    fn without_a_disk_it_stays_in_memory() {
        let pixels = Pixels::from(vec![[1, 2, 3, 255]]);
        // One can't hold files, the other one is in memory itself.
        for folder in ["/proc", "/dev/shm"] {
            let (same, _) = pixels.clone().in_folder(Path::new(folder)).unwrap_err();
            assert_eq!(same, pixels);
        }
        assert!(Pixels::from(vec![]).on_disk().is_empty());
    }

    #[test]
    fn a_change_leaves_other_copies_alone() {
        let kept = Pixels::from(vec![[1, 2, 3, 255]; 2]).on_disk();
        let mut changed = kept.clone();
        changed[1] = [9, 9, 9, 255];
        assert_eq!(*changed, [[1, 2, 3, 255], [9, 9, 9, 255]]);
        assert_eq!(*kept, [[1, 2, 3, 255]; 2]);
    }
}
