//! Extracting and compressing, with real archives and the real helper.

mod common;

use common::*;
use doma_archives::pack;
use doma_explorer::disk::archive::{self, Refused};
use doma_explorer::disk::is_unfinished;
use doma_explorer::disk::transfer::{Answer, Progress, Question, Talk};
use doma_explorer::model::{Ask, Item, News, NotOpened, Show};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const PLACE: &str = "~/Downloads";
const HELPER: &str = env!("CARGO_BIN_EXE_doma-explorer");

/// `photos.zip` has two pictures in a folder, and `loose.zip` two files beside each other.
fn home() -> Stage {
    let s = Stage::with(&["Downloads/", "Documents/", "made/trip/"], |service| {
        service.keeps(&["~/Documents"]);
    });
    for (path, text) in [
        ("trip/a.jpg", "a"),
        ("trip/b.jpg", "b"),
        ("one.txt", "1"),
        ("two.txt", "2"),
    ] {
        s.write(&format!("~/made/{path}"), text);
    }
    zip(&s, "photos.zip", &["trip"]);
    zip(&s, "loose.zip", &["one.txt", "two.txt"]);
    s
}

fn zip(s: &Stage, name: &str, items: &[&str]) {
    let items: Vec<PathBuf> = items
        .iter()
        .map(|item| s.path("~/made").join(item))
        .collect();
    let out = File::create(s.path(PLACE).join(name)).unwrap();
    // A thread that packs can do nothing else afterwards.
    let packed = std::thread::spawn(move || pack(&items, &out, ".", &mut |_| {}));
    packed.join().unwrap().unwrap();
}

fn in_menu(s: &mut Stage, name: &str, id: &str) -> Option<Item> {
    s.item(PLACE, name, id)
}

#[test]
fn an_archive_gets_a_folder_beside_it_and_undo_takes_that_back() {
    let mut s = home();
    s.open(PLACE);
    s.choose(PLACE, "loose.zip", "explorer.extract-here");
    assert_eq!(s.names(PLACE), ["loose", "loose.zip", "photos.zip"]);
    assert_eq!(s.text("~/Downloads/loose/two.txt"), "2");
    let folder = s.folder(PLACE);
    assert!(
        folder.selected.contains(std::ffi::OsStr::new("loose")),
        "it is selected where it appears"
    );

    // With one folder in it, there is no second one around that. And nothing is replaced.
    s.choose(PLACE, "photos.zip", "explorer.extract-here");
    s.choose(PLACE, "photos.zip", "explorer.extract-here");
    assert_eq!(
        s.names(PLACE),
        ["loose", "trip", "trip 2", "loose.zip", "photos.zip"]
    );
    assert_eq!(s.text("~/Downloads/trip/a.jpg"), "a");
    for left in [4, 3, 2] {
        assert_eq!(s.files.undo_words(), ("Undo extract", true));
        s.click(PLACE, "explorer.undo-last");
        assert_eq!(s.names(PLACE).len(), left);
        assert_eq!(s.message(), None);
    }
    assert_eq!(s.files.undo_words(), ("Undo", false));

    // Only archives have it, and only if there is nothing else among them.
    s.write("~/Downloads/a.txt", "");
    s.click(PLACE, "explorer.try-again");
    assert_eq!(in_menu(&mut s, "a.txt", "explorer.extract-here"), None);
    s.select(PLACE, &["a.txt", "loose.zip"]);
    assert_eq!(s.command(PLACE, "explorer.extract-here"), None);
    s.select(PLACE, &["loose.zip", "photos.zip"]);
    s.click(PLACE, "explorer.extract-here");
    assert_eq!(s.names(PLACE)[..2], ["loose", "trip"]);
}

#[test]
fn it_can_go_to_another_folder() {
    let mut s = home();
    s.open(PLACE);
    s.choose(PLACE, "loose.zip", "explorer.extract-to");
    let key = s.last().key.clone();
    assert_eq!(s.files.title(s.last()), "Extract to");
    let to = doma_explorer::model::Place::Folder(s.path("~/Documents"));
    s.files
        .choose_node(&key, &doma_explorer::model::Node::Place(to));
    s.click(&key, "choose.go");
    assert_eq!(s.text("~/Documents/loose/one.txt"), "1");
    assert_eq!(s.names(PLACE).len(), 2);
}

#[test]
fn compress_makes_a_zip_whose_name_can_be_typed() {
    let mut s = home();
    fs::create_dir(s.path("~/Downloads/trip 1.5")).unwrap();
    s.write("~/Downloads/trip 1.5/a.txt", "a");
    s.write("~/Downloads/notes.txt", "notes");
    s.open(PLACE);
    s.choose(PLACE, "trip 1.5", "explorer.compress");
    assert!(s.names(PLACE).contains(&"trip 1.5.zip".into()));
    let renaming = s.files.renaming(PLACE).unwrap();
    assert_eq!(renaming.name, "trip 1.5.zip");
    s.files.end_rename(PLACE, false);
    s.choose(PLACE, "notes.txt", "explorer.compress");
    s.files.end_rename(PLACE, false);
    s.select(PLACE, &["trip 1.5", "notes.txt"]);
    s.click(PLACE, "explorer.compress");
    s.files.end_rename(PLACE, false);
    assert_eq!(
        s.names(PLACE),
        [
            "trip 1.5",
            "Downloads.zip",
            "loose.zip",
            "notes.txt",
            "notes.zip",
            "photos.zip",
            "trip 1.5.zip",
        ]
    );
    s.choose(PLACE, "Downloads.zip", "explorer.extract-here");
    assert_eq!(s.text("~/Downloads/Downloads/trip 1.5/a.txt"), "a");
    s.click(PLACE, "explorer.undo-last");
    assert_eq!(s.files.undo_words(), ("Undo compress", true));
    s.click(PLACE, "explorer.undo-last");
    assert!(!s.names(PLACE).contains(&"Downloads.zip".into()));
}

#[test]
fn a_double_click_asks_the_first_time_only() {
    let mut s = home();
    s.open(PLACE);
    let open = |s: &mut Stage, name: &str| {
        s.open_in(PLACE, name);
        let path = s.path(PLACE).join(name);
        assert_eq!(s.sent.pop(), Some(Ask::Open(path.clone())));
        let result = Err(NotOpened::NoApp);
        s.hears(News::Opened { path, result });
    };
    open(&mut s, "loose.zip");
    assert_eq!(s.message().unwrap().0, "Extract loose.zip here?");
    let key = s.last().key.clone();
    s.click(&key, "alert.cancel");
    assert_eq!(s.names(PLACE).len(), 2);
    open(&mut s, "loose.zip");
    let key = s.last().key.clone();
    s.click(&key, "alert.extract");
    assert_eq!(s.names(PLACE)[0], "loose");
    open(&mut s, "photos.zip");
    assert_eq!(s.message(), None);
    assert_eq!(s.names(PLACE)[1], "trip");
}

#[test]
fn a_password_is_a_question() {
    let mut s = home();
    let locked = include_bytes!("data/locked.zip");
    fs::write(s.path("~/Downloads/locked.zip"), locked).unwrap();
    s.open(PLACE);
    s.choose(PLACE, "locked.zip", "explorer.extract-here");
    let problem = |s: &Stage| match &s.last().what {
        Show::Unlock(unlock) => unlock.problem.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(s.files.title(s.last()), "Extract locked.zip");
    assert_eq!(problem(&s), None);
    let answer = |s: &mut Stage, password: &str| {
        let key = s.last().key.clone();
        s.files.typed(&key, "unlock.password", password);
        s.click(&key, "unlock.open");
    };
    answer(&mut s, "wrong");
    assert_eq!(problem(&s).unwrap(), "That isn't its password.");
    assert_eq!(s.names(PLACE).len(), 3, "nothing is left of it");
    answer(&mut s, "harbor");
    assert_eq!(s.files.windows().len(), 1);
    assert_eq!(s.text("~/Downloads/plan.txt"), "The boat leaves at nine.\n");
}

#[test]
fn what_cant_be_extracted_is_said_in_words() {
    let mut s = home();
    let whole = fs::read(s.path("~/Downloads/loose.zip")).unwrap();
    fs::write(s.path("~/Downloads/half.zip"), &whole[..whole.len() / 2]).unwrap();
    fs::write(s.path("~/Downloads/film.rar"), b"Rar!\x1a\x07\x01\0rest").unwrap();
    fs::write(s.path("~/Downloads/empty.tar"), [0; 1024]).unwrap();
    s.open(PLACE);
    let mut says = |name: &str| {
        s.choose(PLACE, name, "explorer.extract-here");
        let message = s.message().unwrap();
        let key = s.last().key.clone();
        s.files.close(&key);
        (message.0, message.1)
    };
    assert_eq!(
        says("half.zip"),
        (
            "half.zip wasn't extracted.".into(),
            "It is damaged or not complete.".into()
        )
    );
    assert_eq!(says("film.rar").0, "Doma can't extract film.rar.");
    assert_eq!(says("empty.tar").1, "It is empty.");
    assert_eq!(s.names(PLACE).len(), 5);
}

#[test]
fn what_was_left_out_is_named() {
    let mut s = home();
    let mut tar = b"../evil".to_vec();
    tar.resize(512, 0);
    let fields: [(usize, &[u8]); 5] = [
        (100, b"0000644"),
        (124, b"00000000000"),
        (148, b"        "),
        (156, b"0"),
        (257, b"ustar\x0000"),
    ];
    for (at, text) in fields {
        tar[at..at + text.len()].copy_from_slice(text);
    }
    let sum: u32 = tar.iter().map(|byte| u32::from(*byte)).sum();
    tar[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let mut good = tar.clone();
    good[..7].copy_from_slice(b"good.md");
    let more = u32::from(b'g')
        + u32::from(b'o') * 2
        + u32::from(b'd') * 2
        + u32::from(b'.')
        + u32::from(b'm');
    let less: u32 = b"../evil".iter().map(|byte| u32::from(*byte)).sum();
    good[148..156].copy_from_slice(format!("{:06o}\0 ", sum + more - less).as_bytes());
    tar.extend(good);
    tar.extend([0; 1024]);
    fs::write(s.path("~/Downloads/x.tar"), tar).unwrap();
    s.open(PLACE);
    s.choose(PLACE, "x.tar", "explorer.extract-here");
    let (text, more) = s.message().unwrap();
    assert_eq!(text, "Not everything went as planned.");
    assert_eq!(
        more,
        "evil: its name leads out of the folder, so it was left out."
    );
    assert!(s.path("~/Downloads/good.md").exists() && !s.path("~/evil").exists());
}

/// Somebody who stops as soon as something has happened.
struct Impatient {
    after: u64,
    seen: u64,
}

impl Talk for Impatient {
    fn progress(&mut self, progress: &Progress) {
        assert!(progress.unfinished.is_some());
        self.seen = progress.bytes_done;
    }
    fn ask(&mut self, _: Question) -> (Answer, bool) {
        panic!("there is nothing to ask");
    }
    fn stopped(&self) -> bool {
        self.seen >= self.after
    }
}

fn hidden(folder: &Path) -> usize {
    let entries = fs::read_dir(folder).unwrap().flatten();
    entries
        .filter(|entry| is_unfinished(&entry.file_name()))
        .count()
}

#[test]
fn a_stop_ends_it_at_once_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("big");
    let mut file = File::create(&big).unwrap();
    // Noise takes a while to compress.
    let mut state = 1u64;
    for _ in 0..200 {
        let block: Vec<u8> = (0..1 << 20)
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (state >> 40) as u8
            })
            .collect();
        file.write_all(&block).unwrap();
    }
    let mut talk = Impatient { after: 1, seen: 0 };
    let since = Instant::now();
    let name = "big.zip".as_ref();
    let made = archive::pack(&[big], dir.path(), name, Path::new(HELPER), &mut talk);
    assert_eq!(made, Err(Refused::Stopped));
    assert!(since.elapsed() < Duration::from_secs(10));
    assert_eq!(
        (hidden(dir.path()), dir.path().join("big.zip").exists()),
        (0, false)
    );
}

/// How often it was told something.
struct Counting(u32);

impl Talk for Counting {
    fn progress(&mut self, progress: &Progress) {
        assert!(progress.name.chars().count() <= 80, "{}", progress.name);
        self.0 += 1;
    }
    fn ask(&mut self, _: Question) -> (Answer, bool) {
        panic!("there is nothing to ask");
    }
    fn stopped(&self) -> bool {
        false
    }
}

/// Whoever takes over the helper can have it say anything. Explorer goes on, and shows no more than usual.
#[test]
fn a_helper_that_lies_does_no_harm() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("a.zip");
    fs::write(&archive, "").unwrap();
    let helper = dir.path().join("helper");
    let says = |script: &str| {
        // Written by another process, because a file that is still open for writing can't be started.
        let write = r#"printf '%s\n' '#!/bin/sh' "$1" > "$2" && chmod +x "$2""#;
        let mut sh = std::process::Command::new("sh");
        let done = sh.args(["-c", write, "sh", script]).arg(&helper).status();
        assert!(done.unwrap().success());
        let mut talk = Counting(0);
        let made = archive::unpack(&archive, dir.path(), None, &|_| Ok(()), &helper, &mut talk);
        assert_eq!(hidden(dir.path()), 0);
        let Err(Refused::Because(why)) = made else {
            panic!("{made:?}");
        };
        (why, talk.0)
    };
    // An error with a number that no system has.
    for number in [0, -1, 70_000] {
        says(&format!(
            "echo '{{\"Done\":{{\"Err\":{{\"disk\":{number}}}}}}}'"
        ));
    }
    // A line that never ends.
    let (why, _) = says("exec cat /dev/zero");
    assert!(why.contains("damaged"), "{why}");
    // Names that are long and turn the writing around, and more of them than there ever are. The new folder is empty, so the first
    // one is the reason.
    let name = format!("\u{202e}{}", "x".repeat(500));
    let left = vec![(name.clone(), "too long".to_owned()); 50];
    let report = doma_archives::Report {
        left,
        left_count: 50,
        ..Default::default()
    };
    let line = serde_json::json!({ "Done": { "Ok": report } });
    let (why, _) = says(&format!("echo '{line}'"));
    assert!(
        why.chars().count() < 120 && !why.contains('\u{202e}'),
        "{why}"
    );
    // Far more news than a window can show.
    let progress = doma_archives::Progress {
        name,
        ..Default::default()
    };
    let line = serde_json::json!({ "Progress": progress });
    let (_, seen) = says(&format!("yes '{line}' | head -n 2000"));
    assert!(seen < 1000, "{seen}");
}

#[test]
fn a_helper_that_ends_early_is_a_sentence() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("a.zip");
    fs::write(&archive, "").unwrap();
    let mut talk = Impatient { after: 1, seen: 0 };
    let helper = Path::new("true");
    let made = archive::unpack(&archive, dir.path(), None, &|_| Ok(()), helper, &mut talk);
    assert!(matches!(made, Err(Refused::Because(why)) if why.contains("damaged")));
    assert_eq!(hidden(dir.path()), 0);
}
