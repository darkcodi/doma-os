//! Containers that have a folder mounted.
//!
//! A container has mounts of its own. `podman run -v ~/Sample:/data` shows the folder in there, and by default nothing
//! that is mounted over it later. So once the kept copy is in place, the container goes on writing to the original,
//! which nobody else sees any more, even if it had no file open at that moment.
//!
//! `/proc/<pid>/mountinfo` says what a process has mounted. All of this only compares paths in there: nothing is opened
//! in the container, where a file system of its own could keep the helper waiting for ever.

use crate::disk::{self, Device};
use rustix::fd::{AsRawFd, OwnedFd};
use rustix::fs::{AtFlags, StatxFlags};
use rustix::io::{self, Errno};
use std::collections::HashMap;

/// The most that a list of mounts can have.
const MOST: u64 = 64 << 20;

/// Where a folder is on its file system, whatever is mounted where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// The file system, as the kernel names it in lists of mounts.
    device: Vec<u8>,
    /// The folder's path on it.
    path: Vec<u8>,
    /// What the system itself has mounted there, usually the whole root.
    top: Vec<u8>,
    /// Mounts in the same group hear of everything that is mounted here later.
    group: Option<u64>,
}

/// One line of `mountinfo`.
struct Mount<'a> {
    id: u64,
    parent: u64,
    device: &'a [u8],
    /// Which folder of the file system is shown.
    shows: Vec<u8>,
    /// Where it is shown.
    place: Vec<u8>,
    shared: Option<u64>,
    /// The groups whose later mounts appear in this one too: its own and those it follows.
    hears: Vec<u64>,
}

impl<'a> Mount<'a> {
    /// `36 35 98:0 /mnt1 /mnt2 rw,noatime shared:5 master:1 - ext3 /dev/root rw`
    fn read(line: &'a [u8]) -> Option<Self> {
        let mut parts = line.split(|b| *b == b' ');
        let id = number(parts.next()?)?;
        let parent = number(parts.next()?)?;
        let device = parts.next()?;
        let shows = plain(parts.next()?);
        let place = plain(parts.next()?);
        let (mut shared, mut hears) = (None, Vec::new());
        for tag in parts.skip(1).take_while(|p| *p != b"-") {
            let at = tag.iter().position(|b| *b == b':');
            let Some(group) = at.and_then(|at| number(&tag[at + 1..])) else {
                continue;
            };
            if tag.starts_with(b"shared:") {
                shared = Some(group);
            }
            hears.push(group);
        }
        Some(Mount {
            id,
            parent,
            device,
            shows,
            place,
            shared,
            hears,
        })
    }

    fn all(list: &'a [u8]) -> Vec<Self> {
        list.split(|b| *b == b'\n').filter_map(Self::read).collect()
    }
}

fn number(text: &[u8]) -> Option<u64> {
    std::str::from_utf8(text).ok()?.parse().ok()
}

/// The kernel writes a space, a tab, a line break and a backslash as `\040`, `\011`, `\012` and `\134`.
fn plain(text: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some((first, after)) = rest.split_first() {
        let octal = after
            .get(..3)
            .filter(|_| *first == b'\\')
            .and_then(|digits| u8::from_str_radix(std::str::from_utf8(digits).ok()?, 8).ok());
        plain.push(octal.unwrap_or(*first));
        rest = if octal.is_some() { &after[3..] } else { after };
    }
    plain
}

/// What is left of `path` below `folder`, with a `/` in front. Empty for the folder itself.
fn below<'a>(folder: &[u8], path: &'a [u8]) -> Option<&'a [u8]> {
    if folder == b"/" {
        return Some(if path == b"/" { b"" } else { path });
    }
    path.strip_prefix(folder)
        .filter(|rest| rest.is_empty() || rest.starts_with(b"/"))
}

fn join(folder: &[u8], rest: &[u8]) -> Vec<u8> {
    match (folder, rest) {
        (_, b"") => folder.to_vec(),
        (b"/", _) => rest.to_vec(),
        _ => [folder, rest].concat(),
    }
}

impl Origin {
    /// Finds out where an open folder is. `None` if it was opened through a view that is mounted nowhere.
    pub fn of(folder: &OwnedFd) -> io::Result<Option<Origin>> {
        let me = std::process::id();
        let proc = disk::open_own(std::path::Path::new("/proc"))?;
        let id = rustix::fs::statx(folder, c"", AtFlags::EMPTY_PATH, StatxFlags::MNT_ID)?;
        let list = disk::read_whole(&proc, &format!("{me}/mountinfo"), MOST)?;
        let link = format!("{me}/fd/{}", folder.as_raw_fd());
        let place = rustix::fs::readlinkat(&proc, link, Vec::new())?;
        let list = list.ok_or(Errno::NOENT)?;
        Ok(Self::find(&list, id.stx_mnt_id, place.as_bytes()))
    }

    fn find(list: &[u8], id: u64, place: &[u8]) -> Option<Origin> {
        let mount = Mount::all(list).into_iter().find(|m| m.id == id)?;
        let rest = below(&mount.place, place)?;
        Some(Origin {
            device: mount.device.to_vec(),
            path: join(&mount.shows, rest),
            top: mount.shows,
            group: mount.shared,
        })
    }

    /// Whether somebody with these mounts sees the original, and goes on seeing it when something is mounted over it.
    ///
    /// Whoever has the whole root of the system is left out. That is a service or a sandbox with the system's own mounts,
    /// and it hears of new ones.
    fn is_seen_with(&self, list: &[u8]) -> bool {
        let mounts = Mount::all(list);
        mounts.iter().any(|m| {
            if m.device != self.device {
                return false;
            }
            let place = if let Some(rest) = below(&m.shows, &self.path) {
                let hears = self.group.is_some_and(|group| m.hears.contains(&group));
                if hears || below(&m.shows, &self.top).is_some() {
                    return false;
                }
                join(&m.place, rest)
            } else if below(&self.path, &m.shows).is_some() {
                // Only a part of the folder. What is mounted over the whole never gets there.
                m.place.clone()
            } else {
                return false;
            };
            // Another mount on the way hides it.
            !mounts
                .iter()
                .any(|other| other.parent == m.id && below(&other.place, &place).is_some())
        })
    }
}

/// Looks at the mounts of one process after the other, and at those that many of them share only once.
pub struct Views<'a> {
    origin: &'a Origin,
    known: HashMap<(Device, u64), bool>,
}

impl<'a> Views<'a> {
    pub fn new(origin: &'a Origin) -> Self {
        let mut known = HashMap::new();
        let own = disk::open_own(std::path::Path::new("/proc"))
            .and_then(|proc| disk::open_folder(proc, own_folder().as_bytes(), disk::Mounts::Refuse))
            .and_then(|own| disk::stat_held(own, c"ns/mnt"));
        if let Ok(own) = own {
            known.insert((own.device, own.inode), false);
        }
        Views { origin, known }
    }

    /// Whether this process, given by its folder in `/proc`, goes on seeing the original.
    pub fn has(&mut self, process: &OwnedFd) -> bool {
        // Gone, or of no concern to us.
        let Ok(space) = disk::stat_held(process, c"ns/mnt") else {
            return false;
        };
        let space = (space.device, space.inode);
        if let Some(known) = self.known.get(&space) {
            return *known;
        }
        let Ok(Some(list)) = disk::read_whole(process, "mountinfo", MOST) else {
            return false;
        };
        let seen = self.origin.is_seen_with(&list);
        self.known.insert(space, seen);
        seen
    }
}

fn own_folder() -> String {
    std::process::id().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The system's own mounts on a computer with Doma. Amber keeps `~/My Sample`.
    const SYSTEM: &str = "\
22 1 0:28 /root / rw shared:1 - btrfs /dev/mapper/doma rw
23 22 0:28 /nix /nix rw shared:2 - btrfs /dev/mapper/doma rw
24 22 0:28 /persistent /persistent rw shared:3 - btrfs /dev/mapper/doma rw
25 22 0:28 /persistent/home/amber/.config/doma /home/amber/.config/doma rw shared:3 - btrfs /dev/mapper/doma rw
26 22 0:5 / /dev rw shared:4 - devtmpfs dev rw
";

    fn origin() -> Origin {
        Origin::find(SYSTEM.as_bytes(), 22, b"/home/amber/My Sample").unwrap()
    }

    fn is_seen(mounts: &str) -> bool {
        origin().is_seen_with(mounts.as_bytes())
    }

    #[test]
    fn knows_where_a_folder_is() {
        let origin = origin();
        assert_eq!(origin.path, b"/root/home/amber/My Sample");
        assert_eq!((origin.top, origin.group), (b"/root".to_vec(), Some(1)));
        assert_eq!(Origin::find(SYSTEM.as_bytes(), 99, b"/home"), None);
        assert_eq!(plain(b"/a\\040b\\134c\\"), b"/a b\\c\\");
    }

    #[test]
    fn a_container_with_the_folder_or_a_part_of_it_or_one_above() {
        let top = "90 80 0:77 / / rw - overlay overlay rw\n";
        for (shows, place) in [
            ("/root/home/amber/My\\040Sample", "/data"),
            ("/root/home/amber/My\\040Sample/uploads", "/data"),
            ("/root/home/amber", "/home/amber"),
        ] {
            let mount = |tags: &str| {
                format!("{top}91 90 0:28 {shows} {place} rw{tags} - btrfs /dev/mapper/doma rw\n")
            };
            assert!(is_seen(&mount("")), "{shows}");
            assert!(is_seen(&mount(" shared:70 master:9")), "{shows}");
            // It hears of what is mounted later, but a part of the folder isn't the folder.
            let part = shows.ends_with("uploads");
            assert_eq!(is_seen(&mount(" shared:70 master:1")), part, "{shows}");
            // Something is mounted over it.
            let hidden = format!("{}92 91 0:80 / {place} rw - tmpfs t rw\n", mount(""));
            assert!(!is_seen(&hidden), "{shows}");
        }
        for shows in [
            "/root/home/amber/My\\040Sample\\0402",
            "/root/home/noor",
            "/persistent/home/amber/My\\040Sample",
            "/nix/store/x",
        ] {
            let other = format!("{top}91 90 0:28 {shows} /data rw - btrfs /dev/mapper/doma rw\n");
            assert!(!is_seen(&other), "{shows}");
        }
        let other_disk = "91 90 0:29 /root/home/amber /data rw - btrfs /dev/sda rw\n";
        assert!(!is_seen(other_disk));
    }

    #[test]
    fn the_system_and_its_services_dont_count() {
        assert!(!is_seen(SYSTEM));
        assert!(!is_seen(&SYSTEM.replace("shared:", "master:")));
        assert!(!is_seen(&SYSTEM.replace(" shared:1", "")));
    }
}
