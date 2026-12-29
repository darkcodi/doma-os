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
