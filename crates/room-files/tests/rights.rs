//! What an app may see and do, with a real mount and the real rules.

mod common;

use common::{errno, names, soon, start, within, world};
use doma_permissions::{Level, May};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;

const NONE: [&str; 0] = [];

fn text(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

#[test]
fn home_is_put_together() {
    world("home_is_put_together", |w| {
        let usual = ["Documents", "Musik", "Pictures"];
        let dots = [".cache", ".config", ".local"];
        assert_eq!(names(&w.home), [&dots[..], &usual[..]].concat());
        assert_eq!(w.gate.asked(), NONE);

        // What the app makes is in its own home.
        fs::write(w.home.join("mine.txt"), "mine").unwrap();
        fs::create_dir(w.home.join(".app")).unwrap();
        fs::write(w.home.join(".app/settings"), "all").unwrap();
        assert_eq!(text(w.own.join("mine.txt")), "mine");
        assert_eq!(text(w.own.join(".app/settings")), "all");
        assert!(!w.owner.join("mine.txt").exists() && !w.owner.join(".app").exists());
        assert!(names(&w.home).contains(&"mine.txt".into()));

        // The dot files of the owner aren't there, and those of the app may have the same name.
        assert!(!w.home.join(".ssh").exists());
        fs::write(w.home.join(".ssh"), "its own").unwrap();
        assert_eq!(text(w.owner.join(".ssh/id")), "secret");
        assert_eq!(w.gate.asked(), NONE);

        // What isn't listed is there for whoever knows its name.
        assert!(w.home.join("Secret").is_dir());
        assert!(File::open(w.home.join("Secret/key")).is_err());
        assert_eq!(w.gate.asked(), ["read ~/Secret/key"]);
        assert!(
            OpenOptions::new()
                .append(true)
                .open(w.home.join("letter.txt"))
                .is_err()
        );
        assert_eq!(w.gate.asked(), ["change ~/letter.txt"]);

        // A line of its own puts it on the list.
        w.gate.allow("~/letter.txt", May::Read);
        w.gate.allow("~/.ssh", May::No);
        assert!(names(&w.home).contains(&"letter.txt".into()));
        assert!(!names(&w.home).contains(&"Secret".into()));
        w.gate.level(Level::Yes);
        assert!(names(&w.home).contains(&"Secret".into()));
        assert_eq!(text(w.home.join(".ssh")), "its own");
    });
}

#[test]
fn a_closed_folder_is_not_there() {
    world("a_closed_folder_is_not_there", |w| {
        w.gate.level(Level::Yes);
        assert_eq!(text(w.home.join("Secret/key")), "secret");
        symlink(w.home.join("Secret/key"), w.owner.join("Documents/link")).unwrap();
        symlink("../Secret", w.owner.join("Documents/other")).unwrap();
        fs::create_dir_all(w.owner.join("Pictures/closed")).unwrap();
        w.close("~/Secret");
        soon(|| !w.home.join("Secret").exists());
        assert!(!w.home.join("Secret").exists());
        assert!(!names(&w.home).contains(&"Secret".into()));
        for name in ["Secret/key", "Documents/link", "Documents/other/key"] {
            let error = File::open(w.home.join(name)).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::NotFound, "{name}");
        }
        let into = fs::rename(w.home.join("Documents/a.txt"), w.home.join("Secret/a.txt"));
        assert_eq!(into.unwrap_err().kind(), ErrorKind::NotFound);
        // One of its own, and nothing says that there is another.
        fs::create_dir(w.home.join("Secret")).unwrap();
        fs::write(w.home.join("Secret/key"), "mine").unwrap();
        assert_eq!(text(w.owner.join("Secret/key")), "secret");

        // And it doesn't come out with the folder around it.
        w.close("~/Pictures/closed");
        assert_eq!(names(&w.home.join("Pictures")), ["sea.png"]);
        let moved = fs::rename(w.home.join("Pictures"), w.home.join("Documents/Pictures"));
        assert_eq!(errno(moved), libc::EBUSY);
        assert_eq!(w.gate.asked(), NONE);
    });
}

#[test]
fn only_the_call_that_asks_waits() {
    world("only_the_call_that_asks_waits", |w| {
        w.gate.allow("~/Pictures", May::Read);
        w.gate.thinks();
        let file = w.home.join("Documents/a.txt");
        let waits = start({
            let file = file.clone();
            move || fs::read_to_string(file)
        });
        w.gate.wait_for(1);
        // Many more, more than there are threads for the files.
        let more: Vec<_> = (0..40)
            .map(|_| {
                let file = w.home.join("Documents/b.txt");
                start(move || errno(File::open(file)))
            })
            .collect();
        w.gate.wait_for(41);
        let (sea, own) = (w.home.join("Pictures/sea.png"), w.home.join("own"));
        within(move || {
            assert_eq!(text(sea), "blue");
            fs::write(&own, "goes on").unwrap();
            assert_eq!(text(own), "goes on");
        });
        assert!(waits.try_recv().is_err());
        w.gate.says(May::Read);
        assert_eq!(
            waits.recv_timeout(common::DEADLINE).unwrap().unwrap(),
            "about a"
        );
        for other in more {
            assert_eq!(other.recv_timeout(common::DEADLINE).unwrap(), 0);
        }
        w.gate.asked();

        w.gate.says(May::No);
        assert_eq!(errno(File::open(&file)), libc::EACCES);
        assert_eq!(w.gate.asked(), ["read ~/Documents/a.txt"]);
        assert_eq!(w.gate.refused(), NONE);
        w.gate.allow("~/Documents/a.txt", May::No);
        assert_eq!(errno(File::open(&file)), libc::EACCES);
        assert_eq!(w.gate.asked(), NONE);
        // The owner hears of an old no only if the app wanted the file itself.
        assert_eq!(w.gate.refused(), ["read ~/Documents/a.txt"]);
        w.gate.allow("~/Documents", May::Read);
        let folder = w.home.join("Documents");
        assert_eq!(names(&folder), ["a.txt", "b.txt", "deep"]);
        assert_eq!(fs::metadata(&file).unwrap().len(), 7);
        assert!(names(&w.home).contains(&"own".into()));
        assert_eq!(w.gate.refused(), NONE);
        // A yes counts from the next time on, too.
        w.gate.allow("~/Documents/a.txt", May::Read);
        assert_eq!(text(&file), "about a");
    });
}

#[test]
fn a_listing_is_a_question_for_the_folder() {
    world("a_listing_is_a_question_for_the_folder", |w| {
        let documents = w.home.join("Documents");
        w.gate.allow("~/Documents/b.txt", May::Read);
        assert_eq!(listing_error(&documents), libc::EACCES);
        assert_eq!(w.gate.asked(), ["read ~/Documents/"]);
        w.gate.says(May::Read);
        assert_eq!(names(&documents), ["a.txt", "b.txt", "deep"]);
        w.gate.asked();
        w.gate.allow("~/Documents", May::Read);
        w.gate.allow("~/Documents/deep", May::No);
        assert_eq!(names(&documents), ["a.txt", "b.txt", "deep"]);
        assert_eq!(listing_error(&documents.join("deep")), libc::EACCES);
        assert_eq!(names(&w.drive), ["film.mkv"]);
        let drive = format!("read {}/", w.real_drive.display());
        assert_eq!(w.gate.asked(), [drive]);
        w.gate.level(Level::No);
        assert_eq!(listing_error(&w.drive), libc::EACCES);
        assert_eq!(w.gate.asked(), NONE);
    });
}

/// The error of the first name that a folder gives.
fn listing_error(folder: &Path) -> i32 {
    let first = fs::read_dir(folder).unwrap().next();
    errno(first.expect("it looks empty"))
}

/// Somebody who makes a copy the same as this folder would delete the whole copy, if a no looked like an empty folder.
#[test]
fn a_no_never_looks_like_an_empty_folder() {
    world("a_no_never_looks_like_an_empty_folder", |w| {
        let documents = w.home.join("Documents");
        fs::create_dir(w.owner.join("Documents/empty")).unwrap();
        // Right after the answer, and with one that is kept. Also if the folder really is empty.
        assert_eq!(listing_error(&documents), libc::EACCES);
        assert_eq!(w.gate.asked(), ["read ~/Documents/"]);
        w.gate.allow("~/Documents", May::No);
        for name in ["", "deep", "empty"] {
            assert_eq!(listing_error(&documents.join(name)), libc::EACCES, "{name}");
        }
        // Something in it is allowed. It opens by its name, and a folder lists as always. The one around it still doesn't, not even in
        // part: what is missing there would be deleted in a copy.
        w.gate.allow("~/Documents/b.txt", May::Read);
        w.gate.allow("~/Documents/deep", May::Read);
        assert_eq!(listing_error(&documents), libc::EACCES);
        assert_eq!(text(documents.join("b.txt")), "about b");
        assert_eq!(text(documents.join("deep/er/c.txt")), "about c");
        assert_eq!(names(&documents.join("deep")), ["er"]);
        assert_eq!(names(&documents.join("deep/er")), ["c.txt"]);

        // Home is no question. What is closed isn't there at all.
        w.gate.level(Level::No);
        assert!(names(&w.home).contains(&"Documents".into()));
        w.close("~/Documents");
        soon(|| errno(fs::read_dir(&documents)) == libc::ENOENT);
        assert_eq!(w.gate.asked(), NONE);
    });
}

#[test]
fn a_name_says_how_large_and_how_old_it_is() {
    world("a_name_says_how_large_and_how_old_it_is", |w| {
        let file = w.home.join("Documents/a.txt");
        let what = |m: fs::Metadata| {
            let times = [(m.mtime(), m.mtime_nsec()), (m.ctime(), m.ctime_nsec())];
            (m.len(), m.blocks(), times, m.mode(), m.ino())
        };
        // Before an answer, and after a no, it is the same as outside.
        for _ in 0..2 {
            for name in ["Documents/a.txt", "Documents/deep", "Secret/key"] {
                let real = fs::symlink_metadata(w.owner.join(name)).unwrap();
                let seen = fs::symlink_metadata(w.home.join(name)).unwrap();
                assert_eq!(what(seen), what(real), "{name}");
            }
            assert_eq!(w.gate.asked(), NONE);
            w.gate.level(Level::No);
        }
        w.gate.level(Level::Ask);
        // The kernel doesn't remember a size that the app has no right to: the next look has the new one.
        fs::write(w.owner.join("Documents/b.txt"), "much longer than before").unwrap();
        assert_eq!(
            fs::metadata(w.home.join("Documents/b.txt")).unwrap().len(),
            23
        );
        assert!(!w.home.join("Documents/none").exists());
        w.close("~/Secret");
        soon(|| errno(fs::symlink_metadata(w.home.join("Secret/key"))) == libc::ENOENT);

        // A program that asks for the size first and reads that much gets all of it.
        let before = fs::symlink_metadata(&file).unwrap();

        // Whoever has it open sees all of it, whatever was known before.
        w.gate.says(May::Read);
        let mut open = File::open(&file).unwrap();
        let after = open.metadata().unwrap();
        assert_eq!((after.len(), after.ino()), (7, before.ino()));
        assert!(after.mtime() > 0);
        let mut all = String::new();
        open.read_to_string(&mut all).unwrap();
        assert_eq!(all, "about a");
        drop(open);
        w.gate.allow("~/Documents/a.txt", May::Read);
        assert_eq!(fs::metadata(&file).unwrap().len(), 7);
    });
}

#[test]
fn every_change_is_a_question() {
    world("every_change_is_a_question", |w| {
        w.gate.allow("~/Documents", May::Read);
        fs::write(w.owner.join("Documents/gone.txt"), "gone").unwrap();
        fs::create_dir(w.owner.join("Documents/empty")).unwrap();
        let d = |name: &str| w.home.join("Documents").join(name);
        let mode = |name: &str| fs::set_permissions(d(name), PermissionsExt::from_mode(0o600));
        let truncate = |name: &str| {
            // SAFETY: the path is a whole C string.
            match unsafe { libc::truncate(common::c(&d(name)).as_ptr(), 1) } {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        };
        let times = |name: &str| {
            let now = rustix::fs::Timespec {
                tv_sec: 5,
                tv_nsec: 0,
            };
            let times = rustix::fs::Timestamps {
                last_access: now,
                last_modification: now,
            };
            let flags = rustix::fs::AtFlags::empty();
            Ok(rustix::fs::utimensat(
                rustix::fs::CWD,
                d(name),
                &times,
                flags,
            )?)
        };
        let note = |name: &str| {
            let flags = rustix::fs::XattrFlags::empty();
            Ok(rustix::fs::setxattr(d(name), "user.note", b"x", flags)?)
        };
        type Try<'a> = (&'a str, &'a dyn Fn() -> std::io::Result<()>);
        let write = || OpenOptions::new().write(true).open(d("a.txt")).map(drop);
        let mknod = || {
            let (kind, mode) = (rustix::fs::FileType::RegularFile, 0o600.into());
            Ok(rustix::fs::mknodat(
                rustix::fs::CWD,
                d("node"),
                kind,
                mode,
                0,
            )?)
        };
        let all: [Try; 14] = [
            ("a.txt", &write),
            ("a.txt", &|| fs::write(d("a.txt"), "")),
            ("a.txt", &|| truncate("a.txt")),
            ("a.txt", &|| mode("a.txt")),
            ("a.txt", &|| times("a.txt")),
            ("a.txt", &|| note("a.txt")),
            ("new.txt", &|| fs::write(d("new.txt"), "new")),
            ("node", &mknod),
            ("folder/", &|| fs::create_dir(d("folder"))),
            ("gone.txt", &|| fs::remove_file(d("gone.txt"))),
            ("empty/", &|| fs::remove_dir(d("empty"))),
            ("b.txt", &|| fs::rename(d("b.txt"), d("c.txt"))),
            ("c.txt", &|| symlink("a.txt", d("c.txt"))),
            ("a.txt", &|| fs::hard_link(d("a.txt"), d("hard.txt"))),
        ];
        let before = names(&w.owner.join("Documents"));
        for (n, (name, go)) in all.iter().enumerate() {
            assert_eq!(errno(go()), libc::EACCES, "{n}: {name}");
            assert_eq!(
                w.gate.asked(),
                [format!("change ~/Documents/{name}")],
                "{n}"
            );
        }
        assert_eq!(names(&w.owner.join("Documents")), before);
        assert_eq!(text(w.owner.join("Documents/a.txt")), "about a");

        // With a no that is kept, nobody is asked. Reading still works.
        w.gate.level(Level::No);
        for (n, (_, go)) in all.iter().enumerate() {
            assert_eq!(errno(go()), libc::EACCES, "{n}");
        }
        assert_eq!(text(d("a.txt")), "about a");
        assert_eq!(w.gate.asked(), NONE);

        // With a yes, all of it works. A second name for a file only where the folder around both is open.
        w.gate.level(Level::Ask);
        w.gate.says(May::ReadAndChange);
        for (n, (_, go)) in all[..13].iter().enumerate() {
            assert_eq!(errno(go()), if n == 12 { libc::EEXIST } else { 0 }, "{n}");
        }
        assert_eq!(errno(all[13].1()), libc::EPERM);
        w.gate.asked();
        w.gate.allow("~/Documents", May::ReadAndChange);
        fs::remove_file(d("c.txt")).unwrap();
        fs::rename(d("deep/er"), d("er")).unwrap();
        assert_eq!(text(d("er/c.txt")), "about c");
        fs::hard_link(d("a.txt"), d("er/hard.txt")).unwrap();
        assert_eq!(w.gate.asked(), NONE);
        // No file starts with the owner's rights.
        fs::set_permissions(d("a.txt"), PermissionsExt::from_mode(0o6755)).unwrap();
        let mode = fs::metadata(w.owner.join("Documents/a.txt"))
            .unwrap()
            .mode();
        assert_eq!(mode & 0o7777, 0o755);
    });
}

#[test]
fn saving_beside_a_file_is_no_question() {
    world("saving_beside_a_file_is_no_question", |w| {
        w.gate.allow("~/Documents/a.txt", May::ReadAndChange);
        // It isn't there yet: the owner has chosen it in a dialog.
        w.gate.allow("~/Documents/new.odt", May::ReadAndChange);
        let d = |name: &str| w.home.join("Documents").join(name);
        let owner = |name: &str| w.owner.join("Documents").join(name);

        for (temporary, name) in [
            ("a.txt.Xy12Zw", "a.txt"),
            (".goutputstream-AB12CD", "a.txt"),
            ("new.odt.part", "new.odt"),
        ] {
            let _ = File::open(d(name));
            let mut file = File::create_new(d(temporary)).unwrap();
            file.write_all(temporary.as_bytes()).unwrap();
            file.sync_all().unwrap();
            fs::set_permissions(d(temporary), PermissionsExt::from_mode(0o640)).unwrap();
            drop(file);
            assert_eq!(text(d(temporary)), temporary);
            fs::rename(d(temporary), d(name)).unwrap();
            assert_eq!(text(owner(name)), temporary);
            assert!(!owner(temporary).exists());
        }
        // vim: a file for trying, a swap file, the old one as a backup.
        for name in ["4913", ".a.txt.swp"] {
            fs::write(d(name), "x").unwrap();
            fs::remove_file(d(name)).unwrap();
        }
        fs::rename(d("a.txt"), d("a.txt~")).unwrap();
        fs::write(d("a.txt"), "by vim").unwrap();
        fs::remove_file(d("a.txt~")).unwrap();
        assert_eq!(text(owner("a.txt")), "by vim");
        assert_eq!(w.gate.asked(), NONE);

        // This isn't saving any more.
        fs::write(d("a.txt.tmp"), "mine").unwrap();
        assert_eq!(errno(fs::rename(d("a.txt.tmp"), d("b.txt"))), libc::EACCES);
        assert_eq!(
            errno(fs::rename(d("a.txt.tmp"), d("evil.desktop"))),
            libc::EACCES
        );
        assert_eq!(errno(fs::write(d(".envrc"), "")), libc::EACCES);
        assert_eq!(
            w.gate.asked(),
            [
                "change ~/Documents/b.txt",
                "change ~/Documents/evil.desktop",
                "change ~/Documents/.envrc"
            ]
        );
        // Without the right for the file, the one beside it is lost, too.
        w.gate.allow("~/Documents/a.txt", May::Read);
        assert_eq!(errno(fs::write(d("a.txt.tmp"), "")), libc::EACCES);
        // A file of the owner with such a name was there before.
        fs::write(owner("a.txt.bak"), "old").unwrap();
        w.gate.allow("~/Documents/a.txt", May::ReadAndChange);
        assert_eq!(errno(fs::write(d("a.txt.bak"), "")), libc::EACCES);
        assert_eq!(text(owner("b.txt")), "about b");
    });
}

#[test]
fn an_empty_folder_in_place_of_the_owners() {
    world("an_empty_folder_in_place_of_the_owners", |w| {
        w.gate.allow("~/Pictures", May::EmptyFolder);
        w.gate.allow("~/Documents/deep", May::EmptyFolder);
        w.gate.allow("~/Documents", May::Read);
        let pictures = w.home.join("Pictures");
        assert!(names(&w.home).contains(&"Pictures".into()));
        assert_eq!(names(&pictures), NONE);
        assert!(!pictures.join("sea.png").exists());
        fs::write(pictures.join("sea.png"), "its own").unwrap();
        fs::create_dir(pictures.join("more")).unwrap();
        fs::rename(pictures.join("sea.png"), pictures.join("more/sea.png")).unwrap();
        assert_eq!(text(pictures.join("more/sea.png")), "its own");
        assert_eq!(names(&w.owner.join("Pictures")), ["sea.png"]);
        assert_eq!(names(&w.home.join("Documents/deep")), NONE);
        assert_eq!(names(&w.own.join("../empty/0")), ["Documents", "Pictures"]);

        // Another answer counts. The kernel believes names for a second.
        w.gate.allow("~/Pictures", May::Read);
        soon(|| names(&pictures) == ["sea.png"]);
        assert_eq!(text(pictures.join("sea.png")), "blue");
        w.gate.allow("~/Pictures", May::EmptyFolder);
        soon(|| names(&pictures) == ["more"]);
        assert_eq!(w.gate.asked(), NONE);
    });
}

#[test]
fn links_lead_nobody_out() {
    world("links_lead_nobody_out", |w| {
        w.gate.allow("~/Documents", May::ReadAndChange);
        let d = |name: &str| w.home.join("Documents").join(name);
        // A link of the owner counts as what it leads to.
        symlink(
            w.home.join("Pictures/sea.png"),
            w.owner.join("Documents/sea"),
        )
        .unwrap();
        symlink("../Pictures", w.owner.join("Documents/pictures")).unwrap();
        for name in ["sea", "pictures/sea.png"] {
            assert_eq!(errno(File::open(d(name))), libc::EACCES);
            assert_eq!(w.gate.asked(), ["read ~/Pictures/sea.png"]);
        }
        symlink(w.home.join(".ssh/id"), w.owner.join("Documents/key")).unwrap();
        assert!(File::open(d("key")).is_err());

        // Those of the app stay where it may read.
        let home = w.home.to_str().unwrap();
        for target in [
            "../.ssh/id",
            "../Pictures/sea.png",
            "../Secret",
            "/etc/passwd",
            "deep/../../.ssh",
            "..",
            "pictures/sea.png",
            "sea",
            "pictures",
            &format!("{home}/.ssh/id"),
            &format!("{home}/Documents/../.ssh/id"),
        ] {
            assert_eq!(errno(symlink(target, d("link"))), libc::EPERM, "{target}");
        }
        for target in [
            "a.txt",
            "deep/er",
            "user@host.123",
            "/nix/store/x",
            "deep/none",
        ] {
            symlink(target, d("link")).unwrap();
            fs::remove_file(d("link")).unwrap();
        }
        // Not with a move either.
        symlink("../../.ssh", d("deep/er/link")).unwrap();
        assert_eq!(errno(fs::rename(d("deep/er"), d("er"))), libc::EPERM);
        assert_eq!(errno(fs::rename(d("deep/er/link"), d("link"))), libc::EPERM);
        fs::remove_file(d("deep/er/link")).unwrap();
        fs::rename(d("deep/er"), d("er")).unwrap();

        // In its own home it can lead anywhere, and meets the same rules there.
        symlink(w.home.join("Pictures/sea.png"), w.home.join("mine")).unwrap();
        symlink(w.owner.join("Secret/key"), w.home.join("out")).unwrap();
        w.gate.asked();
        assert_eq!(errno(File::open(w.home.join("mine"))), libc::EACCES);
        assert_eq!(w.gate.asked(), ["read ~/Pictures/sea.png"]);

        // A second name would outlive the first one's rule.
        w.gate.allow("~/Musik/song.ogg", May::ReadAndChange);
        let hard = fs::hard_link(w.home.join("Musik/song.ogg"), d("song.ogg"));
        assert_eq!(errno(hard), libc::EPERM);
        let hard = fs::hard_link(d("a.txt"), w.home.join("a.txt"));
        assert_eq!(errno(hard), libc::EXDEV);
        let pipe = rustix::fs::mknodat(
            rustix::fs::CWD,
            d("pipe"),
            rustix::fs::FileType::Fifo,
            0o600.into(),
            0,
        );
        assert_eq!(pipe, Err(rustix::io::Errno::PERM));
        assert_eq!(w.gate.asked(), NONE);
    });
}

/// Somebody swaps a folder for a link as quickly as he can, while the app opens the file in it. It never gets the other one.
#[test]
fn nobody_wins_a_race_with_a_link() {
    world("nobody_wins_a_race_with_a_link", |w| {
        w.gate.allow("~/Documents", May::ReadAndChange);
        let (real, link) = (
            w.owner.join("Documents/deep"),
            w.owner.join("Documents/link"),
        );
        fs::write(w.owner.join("Secret/c.txt"), "secret").unwrap();
        fs::write(w.owner.join("Documents/deep/c.txt"), "fine").unwrap();
        symlink("../Secret", &link).unwrap();
        let ends = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let swaps = std::thread::spawn({
            let ends = ends.clone();
            move || {
                let mut count = 0;
                while !ends.load(std::sync::atomic::Ordering::Relaxed) {
                    let flags = rustix::fs::RenameFlags::EXCHANGE;
                    let here = rustix::fs::CWD;
                    rustix::fs::renameat_with(here, &real, here, &link, flags).unwrap();
                    count += 1;
                }
                count
            }
        });
        let apps: Vec<_> = (0..4)
            .map(|n| {
                let deep = w.home.join("Documents/deep");
                start(move || {
                    let mut read = 0;
                    for _ in 0..4000 {
                        if let Ok(text) = fs::read_to_string(deep.join("c.txt")) {
                            assert_eq!(text, "fine");
                            read += 1;
                        }
                        // Neither does it get anything into the other folder.
                        let _ = fs::write(deep.join(format!("new{n}")), "x");
                    }
                    read
                })
            })
            .collect();
        for app in apps {
            let read = app.recv_timeout(common::DEADLINE * 3).unwrap();
            assert!(read > 0, "it could never read the right one");
        }
        ends.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(swaps.join().unwrap() > 100);
        assert_eq!(names(&w.owner.join("Secret")), ["c.txt", "key"]);
    });
}

#[test]
fn an_answer_ends_with_the_file_that_it_was_for() {
    world("an_answer_ends_with_the_file_that_it_was_for", |w| {
        w.gate.allow("~/Documents/a.txt", May::ReadAndChange);
        let (app, owner) = (w.home.join("Documents"), w.owner.join("Documents"));
        // It has made this one. Then the owner puts his own there.
        fs::write(app.join("a.txt.tmp"), "mine").unwrap();
        fs::remove_file(owner.join("a.txt.tmp")).unwrap();
        fs::write(owner.join("a.txt.tmp"), "the owner's").unwrap();
        assert_eq!(errno(File::open(app.join("a.txt.tmp"))), libc::EACCES);
        assert_eq!(w.gate.asked(), ["read ~/Documents/a.txt.tmp"]);

        // The same for one that is open: the old one stays, and the new one is a question.
        let mut open = File::open(app.join("a.txt")).unwrap();
        fs::rename(owner.join("b.txt"), owner.join("a.txt")).unwrap();
        w.gate.allow("~/Documents/a.txt", May::No);
        let mut text = String::new();
        open.seek(std::io::SeekFrom::Start(0)).unwrap();
        open.read_to_string(&mut text).unwrap();
        assert_eq!(text, "about a");
        assert_eq!(errno(File::open(app.join("a.txt"))), libc::EACCES);
    });
}
