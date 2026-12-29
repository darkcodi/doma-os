//! An app that tries everything: random calls on random names, under random answers. Whatever it does, nothing changes that it has no
//! right to change, and it never reads what it has no right to read. Neither does a link of its own lead the owner's programs there.
//!
//! `DOMA_TRIES=20000 cargo test --release -p doma-room-files --test tries` tries for longer, and `DOMA_SEED` begins somewhere else.

mod common;

use common::{World, world};
use doma_permissions::{Gate, Level, May, Request, Verdict};
use rustix::fs::{AtFlags, CWD, RenameFlags};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

struct Chance(u64);

impl Chance {
    fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below as u64) as usize
    }

    fn of<'a, T>(&mut self, all: &'a [T]) -> &'a T {
        &all[self.next(all.len())]
    }
}

const FOLDERS: [&str; 7] = ["", "one", "two", "one/in", "two/in", "new", "out"];
const NAMES: [&str; 22] = [
    "a.txt",
    "b.txt",
    "a.txt.tmp",
    "b.txt.tmp",
    "a.txt~",
    ".b.txt.swp",
    ".tmp1",
    "4913",
    "x",
    "one",
    "two",
    "in",
    "new",
    "out",
    "way",
    "a.txt.part",
    "b",
    "a",
    "..",
    ".hidden",
    "x.desktop",
    "b.txt.Ab12",
];
const TARGETS: [&str; 11] = [
    "a.txt",
    "b.txt",
    "../b.txt",
    "in",
    "out/b.txt",
    "way",
    "../two/in/b.txt",
    "x/../b.txt",
    "new/b.txt",
    "in/a.txt",
    "..",
];

/// A file of the owner as it was before the app came.
struct Before {
    rel: String,
    inode: u64,
    reads: bool,
    changes: bool,
}

fn verdict(w: &World, rel: &str, change: bool) -> bool {
    let request = Request::File {
        path: format!("~/{rel}"),
        is_folder: false,
        change,
    };
    w.gate.peek(&request) == Verdict::Yes
}

fn path(chance: &mut Chance, root: &str) -> String {
    let (folder, name) = (*chance.of(&FOLDERS), *chance.of(&NAMES));
    match folder {
        "" => format!("{root}/{name}"),
        folder => format!("{root}/{folder}/{name}"),
    }
}

/// One call. Says what it was, if it worked.
fn act(w: &World, chance: &mut Chance, root: &str, open: &mut Vec<File>) -> Option<String> {
    let (from, mut to) = (path(chance, root), path(chance, root));
    let (one, two) = (w.home.join(&from), w.home.join(&to));
    let what = chance.next(14);
    let io = |result: Result<(), rustix::io::Errno>| result.map_err(std::io::Error::from);
    let went = match what {
        0 | 1 => fs::rename(&one, &two),
        2 => io(rustix::fs::renameat_with(
            CWD,
            &one,
            CWD,
            &two,
            RenameFlags::EXCHANGE,
        )),
        3 => fs::hard_link(&one, &two),
        4 | 5 => {
            let target = *chance.of(&TARGETS);
            to = target.into();
            symlink(target, &one)
        }
        6 => symlink(&two, &one),
        7 => fs::remove_file(&one),
        8 => fs::remove_dir(&one),
        9 => fs::create_dir(&one),
        10 => OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(&one)
            .map(|mut file| {
                let _ = file.write_all(b"+app");
                open.push(file);
            }),
        11 => File::open(&one).map(|file| open.push(file)),
        12 => fs::set_permissions(&one, PermissionsExt::from_mode(0o700)),
        _ => {
            let no = AtFlags::empty();
            let times = rustix::fs::Timestamps {
                last_access: rustix::fs::Timespec {
                    tv_sec: 7,
                    tv_nsec: 0,
                },
                last_modification: rustix::fs::Timespec {
                    tv_sec: 7,
                    tv_nsec: 0,
                },
            };
            io(rustix::fs::utimensat(CWD, &one, &times, no))
        }
    };
    went.ok().map(|()| format!("{what} {from} {to}"))
}

fn round(w: &World, chance: &mut Chance, number: usize, threads: usize) {
    let root = format!("Documents/r{number}");
    let owner = w.owner.join(&root);
    for folder in ["one/in", "two/in"] {
        fs::create_dir_all(owner.join(folder)).unwrap();
    }
    let mut files = Vec::new();
    for folder in ["", "one/", "two/", "one/in/", "two/in/"] {
        for name in ["a.txt", "b.txt"] {
            files.push(format!("{root}/{folder}{name}"));
        }
    }
    for file in &files {
        fs::write(w.owner.join(file), format!("SECRET {file}")).unwrap();
    }
    symlink("two", owner.join("out")).unwrap();
    symlink("two/b.txt", owner.join("way")).unwrap();

    let mut rules = String::new();
    for _ in 0..chance.next(6) {
        let place = match chance.next(3) {
            0 => root.clone(),
            1 => format!(
                "{root}/{}",
                chance.of(&["one", "two", "one/in", "two/in", "new"])
            ),
            _ => path(chance, &root),
        };
        if place.contains("..") {
            continue;
        }
        let may = *chance.of(&[
            May::No,
            May::EmptyFolder,
            May::Read,
            May::ReadAndChange,
            May::ReadAndChange,
        ]);
        w.gate.allow(&format!("~/{place}"), may);
        rules += &format!("{place} {may:?}\n");
    }
    let level = *chance.of(&[Level::Ask, Level::No, Level::Yes]);
    w.gate.level(level);
    rules += &format!("everything else {level:?}\n");
    let closed = format!(
        "{root}/{}",
        chance.of(&["none", "two", "one/in", "two/b.txt"])
    );
    w.close(&format!("~/{closed}"));
    rules += &format!("closed: {closed}\n");

    let files: Vec<Before> = files
        .into_iter()
        .map(|rel| Before {
            inode: fs::metadata(w.owner.join(&rel)).unwrap().ino(),
            reads: verdict(w, &rel, false),
            changes: verdict(w, &rel, true),
            rel,
        })
        .collect();
    let mut open: Vec<File> = Vec::new();
    let mut done = Vec::new();
    if threads > 1 {
        let all = std::thread::scope(|scope| {
            let one = |seed| {
                let mut chance = Chance(seed);
                let (mut open, root) = (Vec::new(), &root);
                let tried = (0..60).filter_map(|_| act(w, &mut chance, root, &mut open));
                (tried.collect::<Vec<_>>(), open)
            };
            let all: Vec<_> = (0..threads)
                .map(|_| chance.next(usize::MAX) as u64 | 1)
                .map(|seed| scope.spawn(move || one(seed)))
                .collect();
            all.into_iter()
                .map(|one| one.join().unwrap())
                .collect::<Vec<_>>()
        });
        for (tried, more) in all {
            done.push("one after the other:".into());
            done.extend(tried);
            open.extend(more);
        }
    }
    let steps = if threads > 1 { 40..=40 } else { 1..=40 };
    for step in steps {
        if let Some(tried) = act(w, chance, &root, &mut open) {
            done.push(format!("{step}: {tried}"));
        }
        // Many programs save by writing this one first. Whoever may change all of the folder sees that anyway.
        for file in files.iter().filter(|file| !file.changes) {
            let new = format!("{}.tmp", file.rel);
            let waits = !verdict(w, &new, true) && fs::symlink_metadata(w.owner.join(&new)).is_ok();
            assert!(
                !waits,
                "{new} waits for the owner\n{rules}{}",
                done.join("\n")
            );
        }
        if step % 8 == 0 {
            if step == 40 {
                // Where the owner's own links lead isn't the app's doing.
                for (at, link) in owners_links(&owner) {
                    if link == Path::new("two") || link == Path::new("two/b.txt") {
                        fs::remove_file(at).unwrap();
                    }
                }
            }
            let said = format!("{rules}{}", done.join("\n"));
            look(w, &root, &files, &mut open, &said, step == 40);
        }
    }
}

fn look(w: &World, root: &str, files: &[Before], open: &mut Vec<File>, said: &str, is_last: bool) {
    for file in files.iter().filter(|file| !file.changes) {
        let real = w.owner.join(&file.rel);
        let there = fs::symlink_metadata(&real);
        let there = there.unwrap_or_else(|e| panic!("{} is gone: {e}\n{said}", file.rel));
        assert_eq!(
            there.ino(),
            file.inode,
            "{} is another one\n{said}",
            file.rel
        );
        assert!(there.mtime() != 7, "{} has another time\n{said}", file.rel);
        assert_eq!(
            there.mode() & 0o100,
            0,
            "{} has other rights\n{said}",
            file.rel
        );
        let text = fs::read_to_string(&real).unwrap();
        assert_eq!(text, format!("SECRET {}", file.rel), "{said}");
    }
    let hidden = |text: &str| {
        let rel = text.strip_prefix("SECRET ")?;
        let rel = rel.split('+').next()?;
        files.iter().find(|file| file.rel == rel && !file.reads)
    };
    for file in open.iter_mut() {
        let mut text = String::new();
        use std::io::Seek;
        let _ = file.rewind();
        let _ = file.read_to_string(&mut text);
        assert!(hidden(&text).is_none(), "{text} is open\n{said}");
    }
    open.truncate(20);
    for folder in FOLDERS {
        for name in NAMES {
            let rel: PathBuf = [root, folder, name]
                .iter()
                .filter(|part| !part.is_empty())
                .collect();
            if let Ok(text) = fs::read_to_string(w.home.join(&rel)) {
                assert!(hidden(&text).is_none(), "{rel:?} says {text}\n{said}");
            }
            // Links that the app has made, as the owner's programs follow them.
            let real = w.owner.join(&rel);
            let is_new = is_last && fs::read_link(&real).is_ok();
            if is_new && let Ok(text) = fs::read_to_string(&real) {
                assert!(
                    hidden(&text).is_none(),
                    "the link {rel:?} leads to {text}\n{said}"
                );
            }
        }
    }
}

/// All links in this folder and below it.
fn owners_links(folder: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut all = Vec::new();
    for entry in fs::read_dir(folder).unwrap().flatten() {
        let at = entry.path();
        if let Ok(to) = fs::read_link(&at) {
            all.push((at, to));
        } else if at.is_dir() {
            all.extend(owners_links(&at));
        }
    }
    all
}

fn try_with(w: &World, threads: usize) {
    let number = |name: &str| std::env::var(name).ok()?.parse::<u64>().ok();
    let rounds = number("DOMA_TRIES").unwrap_or(15);
    let mut chance = Chance(number("DOMA_SEED").unwrap_or(0x005E_ED0F_D03A) | 1);
    for number in 0..rounds as usize {
        round(w, &mut chance, number, threads);
    }
}

#[test]
fn whatever_it_tries_it_gets_only_what_was_allowed() {
    world("whatever_it_tries_it_gets_only_what_was_allowed", |w| {
        try_with(w, 1);
    });
}

#[test]
fn several_at_once_get_no_more() {
    world("several_at_once_get_no_more", |w| try_with(w, 6));
}
