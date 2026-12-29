//! What a program in the room tries that has read the source of this crate.

mod common;

use common::{errno, names, soon, world};
use doma_permissions::{Level, May};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const NONE: [&str; 0] = [];

fn text(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

/// Many programs save by writing `b.txt.tmp` and renaming it to `b.txt`. An app that has put its own file there first must not get
/// to know what they write, and must not have the right for `b.txt` afterwards.
#[test]
fn nobody_waits_where_others_save() {
    world("nobody_waits_where_others_save", |w| {
        w.gate.allow("~/Documents/a.txt", May::ReadAndChange);
        let (app, owner) = (w.home.join("Documents"), w.owner.join("Documents"));
        assert_eq!(text(app.join("a.txt")), "about a");
        for (n, name) in [
            "b.txt.tmp",
            "b.txt~",
            "b.txt.bak",
            "b.txt.part",
            ".b.txt.swp",
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                errno(File::create_new(app.join(name))),
                libc::EACCES,
                "{name}"
            );
            assert_eq!(
                w.gate.asked(),
                [format!("change ~/Documents/{name}")],
                "{n}"
            );
        }

        // Nobody knows for what this one is. Somebody else uses it all the same.
        let mut open = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(app.join(".tmp1234"))
            .unwrap();
        open.write_all(b"mine").unwrap();
        fs::rename(owner.join(".tmp1234"), owner.join("b.txt")).unwrap();
        fs::write(owner.join("b.txt"), "secret").unwrap();
        assert_eq!(errno(File::open(app.join("b.txt"))), libc::EACCES);
        assert_eq!(errno(fs::write(app.join("b.txt"), "")), libc::EACCES);
        assert_eq!(errno(fs::remove_file(app.join("b.txt"))), libc::EACCES);
        assert_eq!(
            w.gate.asked(),
            [
                "read ~/Documents/b.txt",
                "change ~/Documents/b.txt",
                "change ~/Documents/b.txt"
            ]
        );
        assert_eq!(text(owner.join("b.txt")), "secret");
    });
}

/// What lies beside a file that the app may change must not be something that starts when the owner clicks it.
#[test]
fn nothing_that_starts_comes_beside_a_file() {
    world("nothing_that_starts_comes_beside_a_file", |w| {
        w.gate.allow("~/Documents/a.txt", May::ReadAndChange);
        let app = w.home.join("Documents");
        for name in [
            "a.txt.desktop",
            "a.txt.sh",
            "a.txt-1.AppImage",
            ".tmp.desktop",
        ] {
            assert_eq!(
                errno(File::create_new(app.join(name))),
                libc::EACCES,
                "{name}"
            );
            assert_eq!(w.gate.asked().len(), 1, "{name}");
            let moved = fs::rename(app.join("a.txt"), app.join(name));
            assert_eq!(errno(moved), libc::EACCES, "{name}");
            assert_eq!(w.gate.asked().len(), 1, "{name}");
        }
    });
}

/// The right to read a file ends with its descriptor, and is never one to change it.
#[test]
fn a_file_that_has_moved_is_not_changed() {
    world("a_file_that_has_moved_is_not_changed", |w| {
        w.gate.allow("~/Documents/a.txt", May::Read);
        let open = File::open(w.home.join("Documents/a.txt")).unwrap();
        let mode = |file: &Path| fs::metadata(file).unwrap().permissions().mode() & 0o777;
        let moved = w.owner.join("Secret/a.txt");
        fs::rename(w.owner.join("Documents/a.txt"), &moved).unwrap();
        fs::set_permissions(&moved, PermissionsExt::from_mode(0o600)).unwrap();
        let changed = open.set_permissions(PermissionsExt::from_mode(0o777));
        assert_eq!(errno(changed), libc::EACCES);
        let old = std::time::SystemTime::UNIX_EPOCH;
        assert_eq!(errno(open.set_modified(old)), libc::EACCES);
        // SAFETY: the descriptor is open, and both texts end with a zero.
        let noted = unsafe {
            let (name, value) = (c"user.note", b"x");
            libc::fsetxattr(open.as_raw_fd(), name.as_ptr(), value.as_ptr().cast(), 1, 0)
        };
        assert_eq!(noted, -1);
        assert_eq!(mode(&moved), 0o600);
        assert!(fs::metadata(&moved).unwrap().modified().unwrap() > old);

        // Its own file without a name is its own.
        let own = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(w.home.join("own"))
            .unwrap();
        fs::remove_file(w.home.join("own")).unwrap();
        own.set_permissions(PermissionsExt::from_mode(0o700))
            .unwrap();
        own.set_len(5).unwrap();
    });
}

/// A closed folder that the owner reaches through a link is closed where it is.
#[test]
fn a_link_to_a_folder_closes_the_folder() {
    world("a_link_to_a_folder_closes_the_folder", |w| {
        w.gate.level(Level::Yes);
        std::os::unix::fs::symlink("Secret", w.owner.join("Musik/way")).unwrap();
        fs::rename(w.owner.join("Musik/way"), w.owner.join("way")).unwrap();
        assert_eq!(text(w.home.join("Secret/key")), "secret");
        w.close("~/way");
        soon(|| errno(File::open(w.home.join("Secret/key"))) == libc::ENOENT);
        assert_eq!(errno(File::open(w.home.join("Secret/key"))), libc::ENOENT);
        assert!(!names(&w.home).contains(&"Secret".into()));
        assert_eq!(w.gate.asked(), NONE);
    });
}

/// Where `a` and `A` are the same, a rule for one of them must count for the other. Also in a folder of Home.
#[test]
fn another_way_to_write_a_name_opens_nothing() {
    // In here, this test may mount something before the room is there.
    if let Some(base) = std::env::var_os("DOMA_TEST_WORLD") {
        let games = Path::new(&base).join("home/Games");
        fs::create_dir_all(&games).unwrap();
        let none = rustix::mount::MountFlags::empty();
        if rustix::mount::mount("games", &games, "tmpfs", none, c"casefold").is_err() {
            eprintln!("skipped: this Linux has no such folders");
            return;
        }
        fs::create_dir(games.join("wine")).unwrap();
        let folder = File::open(games.join("wine")).unwrap();
        let folds = rustix::fs::IFlags::from_bits_retain(0x4000_0000);
        rustix::fs::ioctl_setflags(&folder, folds).unwrap();
        fs::write(games.join("wine/Private"), "secret").unwrap();
        fs::write(games.join("wine/Free"), "free").unwrap();
        assert_eq!(text(games.join("wine/PRIVATE")), "secret");
    }
    world("another_way_to_write_a_name_opens_nothing", |w| {
        w.gate.level(Level::Yes);
        w.gate.allow("~/Games/wine/Private", May::No);
        let folder = w.home.join("Games/wine");
        assert_eq!(text(folder.join("Free")), "free");
        assert_eq!(errno(File::open(folder.join("Private"))), libc::EACCES);
        for name in ["PRIVATE", "private", "pRIVATE"] {
            assert_eq!(errno(File::open(folder.join(name))), libc::ENOENT, "{name}");
        }
        assert_eq!(w.gate.asked(), NONE);
    });
}
