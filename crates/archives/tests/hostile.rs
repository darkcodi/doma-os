//! Archives that lie. After each of them, the folder around the new one is as it was: [`Stage::unpack`] looks.

mod common;

use common::*;
use doma_archives::Error;
use std::fs;
use std::io::{Cursor, Write};
use std::os::unix::fs::FileTypeExt;
use zip::write::SimpleFileOptions;

const OUT: &str = "its name leads out of the folder";
const LINK_OUT: &str = "it is a link that leads out of the folder";

fn plain() -> SimpleFileOptions {
    SimpleFileOptions::default()
}

fn gzip(content: &[u8]) -> Vec<u8> {
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    packed.write_all(content).unwrap();
    packed.finish().unwrap()
}

#[test]
fn names_that_lead_out_are_left_out() {
    let names = ["../evil", "a/../../evil", "/../evil", "a/.."];
    let mut tar = Tar::new().file("good", "good");
    for name in names {
        tar = tar.file(name, "evil");
    }
    let s = Stage::new("x.tar", &tar.end());
    let report = s.unpack().unwrap();
    assert_eq!(s.all(), ["good"]);
    assert_eq!(left(&report), names.map(|name| (name, OUT)));

    let files: Vec<(&str, &[u8])> = names.iter().map(|name| (*name, &b"evil"[..])).collect();
    let s = Stage::new("x.zip", &zip(&files, plain()));
    let report = s.unpack().unwrap();
    assert_eq!((s.all(), report.left_count), (vec![], 4));
    let s = Stage::new("x.zip", &zip(&[("..\\evil", b"evil")], plain()));
    assert_eq!(left(&s.unpack().unwrap()), [("../evil", OUT)]);
}

#[test]
fn an_absolute_path_begins_in_the_new_folder() {
    let s = Stage::new("x.tar", &Tar::new().file("/etc/passwd", "root").end());
    s.unpack().unwrap();
    assert_eq!(s.all(), ["etc/", "etc/passwd"]);
}

#[test]
fn nothing_is_written_through_a_link() {
    let tar = Tar::new()
        .link("a", "..")
        .file("a/evil", "evil")
        .link("b", "/tmp")
        .file("b/evil", "evil")
        .link("mine", "../mine")
        .file("mine", "evil")
        .add(b'1', "twin", "../mine", 0o644, b"")
        .add(b'1', "through", "mine", 0o644, b"");
    let s = Stage::new("x.tar", &tar.end());
    let report = s.unpack().unwrap();
    // The folders and files are there, and the links have come too late for their names.
    assert_eq!(s.all(), ["a/", "a/evil", "b/", "b/evil", "mine", "through"]);
    assert_eq!(s.read("mine"), "evil");
    let mut left = left(&report);
    left.sort();
    assert_eq!(
        left,
        [
            ("a 2", LINK_OUT),
            ("b 2", LINK_OUT),
            ("mine 2", LINK_OUT),
            ("twin", OUT)
        ]
    );
}

#[test]
fn links_that_lead_out_together_go_again() {
    let tar = Tar::new()
        .file("p/q/file", "")
        .link("p/q/r", "../..")
        // By its words alone, this is `p/x`. Through the other link, it is outside.
        .link("s", "p/q/r/../../mine")
        .link("fine", "p/q/file")
        .link("not there yet", "p/later")
        .link("circle", "circle");
    let s = Stage::new("x.tar", &tar.end());
    let report = s.unpack().unwrap();
    let mut left = left(&report);
    left.sort();
    assert_eq!(
        left,
        [
            ("circle", "it is a link that leads in a circle"),
            ("s", LINK_OUT)
        ]
    );
    let links = ["fine", "not there yet", "p/q/r"];
    assert!(links.iter().all(|link| s.at(link).is_symlink()));

    // The folder at the top will be all there is, so what is beside it is outside, too.
    let tar = Tar::new()
        .file("top/a", "")
        .link("top/b", "../c")
        .link("c", "..");
    let s = Stage::new("x.tar", &tar.end());
    s.unpack().unwrap();
    assert_eq!(s.all(), ["top/", "top/a"]);
}

#[test]
fn devices_and_the_rights_of_others_stay_behind() {
    let mut tar = Tar::new().add(b'0', "su", "", 0o6777, b"#!");
    for (kind, name) in [(b'3', "tty"), (b'4', "disk"), (b'6', "pipe")] {
        tar = tar.add(kind, name, "", 0o666, b"");
    }
    let s = Stage::new("x.tar", &tar.folder("d").end());
    let report = s.unpack().unwrap();
    assert_eq!(s.all(), ["d/", "su"]);
    assert_eq!(s.mode("su"), 0o755);
    assert_eq!(report.left_count, 3);
    // The same in a ZIP, where the kind is in the rights.
    let bytes = zip(&[("pipe", b"")], plain().unix_permissions(0o644));
    let mode = |kind: u32| ((kind | 0o644) << 16).to_le_bytes();
    let s = Stage::new("x.zip", &swapped(bytes, &mode(0o100000), &mode(0o010000)));
    assert_eq!(
        left(&s.unpack().unwrap()),
        [("pipe", "it is a device and no file")]
    );
    assert!(!fs::exists(s.at("pipe")).unwrap());
}

#[test]
fn names_that_no_file_can_have_do_no_harm() {
    let long = "a".repeat(4000);
    let tar = Tar::new()
        .file(&long, "long")
        .file(&"d/".repeat(400), "")
        .file("a\nb\u{1b}[2J", "odd")
        .file("photo\u{202e}gpj.exe", "turned")
        .file("fine", "fine");
    let s = Stage::new("x.tar", &tar.end());
    let report = s.unpack().unwrap();
    assert_eq!(s.all(), ["a_b_[2J", "fine", "photo_gpj.exe"]);
    assert_eq!(report.left_count, 2);
    assert!(
        report.left[0].0.len() < 100,
        "nobody wants to read all of it"
    );
}

#[test]
fn a_name_that_is_taken_gets_a_number() {
    let tar = Tar::new()
        .file("a.txt", "1")
        .file("a.txt", "2")
        .file("./a.txt", "3")
        // A file that is a folder a moment later, and the other way around.
        .file("x", "file")
        .file("x/y", "inside")
        .folder("f")
        .file("f", "file")
        .folder("f");
    let s = Stage::new("x.tar", &tar.end());
    let report = s.unpack().unwrap();
    assert_eq!(s.all(), ["a 2.txt", "a 3.txt", "a.txt", "f/", "f 2", "x"]);
    assert_eq!(
        (s.read("a.txt"), s.read("a 3.txt")),
        ("1".into(), "3".into())
    );
    assert_eq!(
        left(&report),
        [("x/y", "a file has the name of its folder")]
    );

    // Thousands of them don't take forever.
    let mut tar = Tar::new();
    for _ in 0..5000 {
        tar = tar.file("same", "");
    }
    let s = Stage::new("x.tar", &tar.end());
    assert_eq!(s.unpack().unwrap().files, 100);
}

#[test]
fn a_bomb_ends_when_the_room_does() {
    // 200 MB of zeros in 200 KB.
    let zeros = vec![0; 200 << 20];
    let tar = Tar::new().add(b'0', "zeros", "", 0o644, &zeros).end();
    let (one, two) = (gzip(&tar), zip(&[("zeros", &zeros)], plain()));
    for (name, bomb) in [("x.tar.gz", one), ("x.zip", two)] {
        let mut s = Stage::new(name, &bomb);
        s.order.most = Some(10 << 20);
        assert!(matches!(s.unpack(), Err(Error::Full { .. })), "{name}");
        assert_eq!(s.all(), Vec::<String>::new());
    }
}

#[test]
fn a_size_that_lies_is_noticed() {
    // It says 5 bytes, and has 3. And the other way around.
    let bytes = zip(&[("a", b"abc"), ("b", b"ok")], plain());
    let sizes = |size: u32| [3u32.to_le_bytes(), size.to_le_bytes()].concat();
    let stored = plain().compression_method(zip::CompressionMethod::Stored);
    assert_ne!(bytes, zip(&[("a", b"abc"), ("b", b"ok")], stored));
    let bytes = zip(&[("a", b"abc"), ("b", b"ok")], stored);
    for lie in [5, 2] {
        let s = Stage::new("x.zip", &swapped(bytes.clone(), &sizes(3), &sizes(lie)));
        let report = s.unpack().unwrap();
        assert_eq!(left(&report), [("a", "it is damaged")], "{lie}");
        assert_eq!(s.all(), ["b"]);
    }
    // More than there is room for, says the list.
    let s = Stage::new("x.zip", &swapped(bytes, &sizes(3), &sizes(4_000_000_000)));
    let mut s = s;
    s.order.most = Some(1 << 30);
    let full = s.unpack().unwrap_err();
    assert!(matches!(full, Error::Full { needs: Some(needs), .. } if needs > 3_900_000_000));

    // A tar that says it goes on for petabytes.
    let mut tar = Tar::new().file("good", "good").0;
    tar.extend(block(b'0', "endless", "", 0o644, 0o7777777777));
    tar.extend(b"a few bytes");
    let s = Stage::new("x.tar", &tar);
    let report = s.unpack().unwrap();
    assert!(report.damaged);
    assert_eq!(s.all(), ["good"]);
}

#[test]
fn a_header_cant_fill_the_memory() {
    let mut tar = block(b'L', "@", "", 0o644, 0o7777777777);
    tar.extend(vec![b'a'; 3 << 20]);
    let s = Stage::new("x.tar", &tar);
    assert_eq!(s.unpack().unwrap_err(), Error::Damaged);
}

#[test]
fn what_was_whole_before_a_broken_end_is_there() {
    let noise: Vec<u8> = (0..300_000u32)
        .map(|n| (n.wrapping_mul(2654435761) >> 13) as u8)
        .collect();
    let tar = Tar::new()
        .file("first", "first")
        .add(b'0', "second", "", 0o644, &noise)
        .end();
    let whole = gzip(&tar);
    for cut in [whole.len() / 2, whole.len() - 4] {
        let s = Stage::new("x.tar.gz", &whole[..cut]);
        let report = s.unpack().unwrap();
        assert!(report.damaged, "{cut}");
        assert_eq!(s.read("first"), "first");
        assert_eq!(
            s.at("second").exists(),
            cut > whole.len() / 2,
            "no half file"
        );
    }
    assert_eq!(
        Stage::new("x.tar.gz", &whole[..20]).unpack().unwrap_err(),
        Error::Damaged
    );

    // A ZIP has its list at the end. Without it, there is nothing to go by.
    let whole = zip(&[("a", b"a"), ("b", &noise)], plain());
    let s = Stage::new("x.zip", &whole[..whole.len() - 30]);
    assert_eq!(s.unpack().unwrap_err(), Error::Damaged);
    // With one broken file, the others are fine.
    let mut broken = whole;
    let middle = broken.len() / 2;
    broken[middle..middle + 100].fill(0);
    let s = Stage::new("x.zip", &broken);
    assert_eq!(left(&s.unpack().unwrap()), [("b", "it is damaged")]);
    assert_eq!(s.all(), ["a"]);
}

/// Every byte of small archives of each kind, changed one after the other: nothing gets out, and nothing panics.
#[test]
fn one_wrong_byte_anywhere_does_no_harm() {
    let tar = Tar::new()
        .folder("d")
        .file("d/a", "aaaa")
        .link("d/b", "a")
        .end();
    let mut seven = sevenz_rust2::ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    let entry = sevenz_rust2::ArchiveEntry::new_file("d/a");
    seven.push_archive_entry(entry, Some(&b"aaaa"[..])).unwrap();
    let archives = [
        ("x.tar", tar.clone()),
        ("x.tar.gz", gzip(&tar)),
        ("x.zip", zip(&[("d/", b""), ("d/a", b"aaaa")], plain())),
        ("x.7z", seven.finish().unwrap().into_inner()),
        (
            "x.tar.zst",
            ruzstd::encoding::compress_to_vec(
                &tar[..],
                ruzstd::encoding::CompressionLevel::Fastest,
            ),
        ),
    ];
    for (name, whole) in archives {
        // Of a tar, only the parts with something in them.
        for at in (0..whole.len()).filter(|at| name != "x.tar" || whole[*at] != 0) {
            for wrong in [0, 0xff, whole[at] ^ 0x01, whole[at] ^ 0x80] {
                let mut broken = whole.clone();
                broken[at] = wrong;
                let mut s = Stage::new(name, &broken);
                s.order.most = Some(1 << 20);
                let _ = s.unpack();
                for path in s.all() {
                    let stat = fs::symlink_metadata(s.at(&path)).unwrap();
                    assert!(!stat.file_type().is_fifo(), "{name} {at} {wrong}");
                }
            }
        }
    }
}
