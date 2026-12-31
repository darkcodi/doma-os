//! Archives as people get them: every kind, with folders, times, rights, links, passwords and old names.

mod common;

use common::*;
use doma_archives::{Error, Progress, only_one, pack, stem};
use sevenz_rust2::encoder_options::AesEncoderOptions;
use sevenz_rust2::{ArchiveEntry, ArchiveWriter, EncoderMethod};
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use zip::unstable::write::FileOptionsExt;
use zip::write::SimpleFileOptions;

fn plain() -> SimpleFileOptions {
    SimpleFileOptions::default()
}

fn gzip(content: &[u8]) -> Vec<u8> {
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    packed.write_all(content).unwrap();
    packed.finish().unwrap()
}

fn xz(content: &[u8]) -> Vec<u8> {
    let options = lzma_rust2::XzOptions::with_preset(1);
    let mut packed = lzma_rust2::XzWriter::new(Vec::new(), options).unwrap();
    packed.write_all(content).unwrap();
    packed.finish().unwrap()
}

fn zstd(content: &[u8]) -> Vec<u8> {
    ruzstd::encoding::compress_to_vec(content, ruzstd::encoding::CompressionLevel::Fastest)
}

fn bzip2(content: &[u8]) -> Vec<u8> {
    let mut packed = Vec::new();
    let mut from = bzip2::read::BzEncoder::new(content, bzip2::Compression::fast());
    from.read_to_end(&mut packed).unwrap();
    packed
}

fn seven(files: &[(&str, &[u8])], password: Option<&str>) -> Vec<u8> {
    let mut archive = ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
    if let Some(password) = password {
        archive.set_content_methods(vec![
            AesEncoderOptions::new(password.into()).into(),
            EncoderMethod::LZMA2.into(),
        ]);
    }
    for (name, content) in files {
        let entry = ArchiveEntry::new_file(name);
        archive.push_archive_entry(entry, Some(*content)).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

#[test]
fn a_tar_comes_with_everything_however_it_is_packed() {
    let tar = Tar::new()
        .folder("film/")
        .file("film/notes.txt", "notes")
        .add(b'0', "film/render", "", 0o4755, b"#!/bin/sh")
        .add(b'0', "film/key", "", 0o600, b"secret")
        .link("film/latest", "notes.txt")
        .add(b'1', "film/twin", "film/notes.txt", 0o644, b"")
        .file("film/deep/er/file", "deep")
        .end();
    let packed = [
        ("film.tar", tar.clone()),
        ("film.tar.gz", gzip(&tar)),
        ("film.tar.xz", xz(&tar)),
        ("film.tar.zst", zstd(&tar)),
        ("film.tar.bz2", bzip2(&tar)),
        ("the name says nothing", gzip(&tar)),
    ];
    for (name, packed) in packed {
        let s = Stage::new(name, &packed);
        let report = s.unpack().unwrap();
        assert_eq!((left(&report), report.damaged), (vec![], false), "{name}");
        assert_eq!(
            s.all(),
            [
                "film/",
                "film/deep/",
                "film/deep/er/",
                "film/deep/er/file",
                "film/key",
                "film/latest",
                "film/notes.txt",
                "film/render",
                "film/twin",
            ],
            "{name}"
        );
        assert_eq!(s.read("film/latest"), "notes");
        assert_eq!(s.read("film/twin"), "notes");
        assert_eq!(s.read("film/deep/er/file"), "deep");
        // The right to run stays, and the one to run as somebody else goes.
        assert_eq!(s.mode("film/render"), 0o755);
        assert_eq!(s.mode("film/key"), 0o600);
        assert_eq!(s.time("film/notes.txt"), TIME as i64);
        assert_eq!(
            s.time("film"),
            TIME as i64,
            "the folder was written into since"
        );
    }
}

#[test]
fn a_single_file_gets_its_name_back() {
    type Pack = fn(&[u8]) -> Vec<u8>;
    let packings: [(&str, Pack); 4] = [("gz", gzip), ("xz", xz), ("zst", zstd), ("bz2", bzip2)];
    for (end, packed) in packings {
        // Two parts, one behind the other, are one file.
        let twice = [packed(b"first "), packed(b"second")].concat();
        let s = Stage::new(&format!("log.txt.{end}"), &twice);
        let report = s.unpack().unwrap();
        assert_eq!(report.files, 1);
        assert_eq!(s.all(), ["log.txt"], "{end}");
        assert_eq!(s.read("log.txt"), "first second", "{end}");
    }
}

#[test]
fn a_zip_comes_with_everything() {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let time = zip::DateTime::from_date_and_time(2026, 12, 24, 14, 5, 6).unwrap();
    let options = plain().last_modified_time(time);
    zip.add_directory("a/", options).unwrap();
    zip.start_file("a/run", options.unix_permissions(0o755))
        .unwrap();
    zip.write_all(b"#!").unwrap();
    zip.add_symlink("a/link", "run", options).unwrap();
    zip.start_file("empty", options).unwrap();
    let s = Stage::new("x.zip", &zip.finish().unwrap().into_inner());
    let report = s.unpack().unwrap();
    assert_eq!(left(&report), []);
    assert_eq!(s.all(), ["a/", "a/link", "a/run", "empty"]);
    assert_eq!((s.mode("a/run"), s.mode("empty")), (0o755, 0o644));
    assert_eq!(s.read("a/link"), "#!");
    let there = jiff::civil::date(2026, 12, 24).at(14, 5, 6, 0);
    let there = there
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .unwrap();
    assert_eq!(s.time("a/run"), there.timestamp().as_second());
}

#[test]
fn names_from_old_windows_have_their_letters_and_folders() {
    // `Grüße.txt` in code page 850, and a program that writes paths its own way.
    let zip = zip(&[("Gr__e.txt", b"1"), ("a\\b.txt", b"2")], plain());
    let zip = swapped(zip, b"Gr__e", b"Gr\x81\xe1e");
    let mut s = Stage::new("x.zip", &zip);
    s.order.language = "de_AT.UTF-8".into();
    s.unpack().unwrap();
    assert_eq!(s.all(), ["Grüße.txt", "a/", "a/b.txt"]);
}

#[test]
fn a_seven_zip_comes_with_everything() {
    let s = Stage::new("x.7z", &seven(&[("a/b.txt", b"b"), ("c.txt", b"c")], None));
    let report = s.unpack().unwrap();
    assert_eq!((report.files, left(&report)), (2, vec![]));
    assert_eq!(s.all(), ["a/", "a/b.txt", "c.txt"]);
}

#[test]
fn a_password_is_asked_for_and_a_wrong_one_is_noticed() {
    let aes = plain().with_aes_encryption(zip::AesMode::Aes256, "open");
    let files: [(&str, &[u8]); 2] = [("a", b"secret"), ("b", b"more")];
    let archives = [
        ("aes.zip", zip(&files, aes)),
        (
            "old.zip",
            zip(&files, plain().with_deprecated_encryption(b"open").unwrap()),
        ),
        ("x.7z", seven(&files, Some("open"))),
    ];
    for (name, archive) in archives {
        let mut s = Stage::new(name, &archive);
        assert_eq!(s.unpack().unwrap_err(), Error::NeedsPassword, "{name}");
        // One of 256 looks right to an old ZIP at first.
        for wrong in 0..300 {
            s.order.password = Some(format!("wrong {wrong}"));
            assert_eq!(
                s.unpack().unwrap_err(),
                Error::WrongPassword,
                "{name} {wrong}"
            );
            if name == "aes.zip" && wrong > 3 {
                break;
            }
        }
        if !name.ends_with("7z") {
            assert_eq!(s.all(), Vec::<String>::new(), "{name}");
        }
        s.order.password = Some("open".into());
        let left_over: Vec<_> = s.all();
        for file in left_over {
            fs::remove_file(s.at(&file)).unwrap();
        }
        s.unpack().unwrap();
        assert_eq!(
            (s.read("a"), s.read("b")),
            ("secret".into(), "more".into()),
            "{name}"
        );
    }
}

#[test]
fn a_rar_and_anything_else_are_told_apart() {
    let of = |content: &[u8]| Stage::new("x.rar", content).unpack().unwrap_err();
    assert_eq!(of(b"Rar!\x1a\x07\x01\0rest"), Error::Rar);
    assert_eq!(of(b"a text that somebody has renamed"), Error::Unknown);
    assert_eq!(of(b""), Error::Unknown);
}

#[test]
fn what_is_at_the_top_and_how_the_folder_is_called() {
    let of = |tar: Tar| {
        let s = Stage::new("x.tar", &tar.end());
        s.unpack().unwrap();
        let only = only_one(&s.order.into).unwrap();
        only.map(|only| only.map(|path| path.file_name().unwrap().to_str().unwrap().to_owned()))
    };
    assert_eq!(of(Tar::new().file("a/b", "")), Some(Some("a".into())));
    assert_eq!(of(Tar::new().file("a", "")), Some(Some("a".into())));
    assert_eq!(of(Tar::new().file("a", "").file("b", "")), Some(None));
    // Nobody would see where it went.
    assert_eq!(of(Tar::new().file(".a", "")), Some(None));
    assert_eq!(of(Tar::new()), None);
    for (name, called) in [
        ("backup.tar.gz", "backup"),
        ("Photos 2026.ZIP", "Photos 2026"),
        ("notes.txt.gz", "notes.txt"),
        ("v1.2.tgz", "v1.2"),
        (".zip", ".zip"),
        ("plain", "plain"),
    ] {
        assert_eq!(stem(Path::new(name)), called);
    }
}

#[test]
fn what_is_packed_comes_back_as_it_was() {
    usual_rights();
    let dir = tempfile::tempdir().unwrap();
    let at = |path: &str| dir.path().join(path);
    fs::create_dir_all(at("film/empty")).unwrap();
    fs::write(at("film/Grüße.txt"), "x".repeat(100_000)).unwrap();
    fs::write(at("film/render"), "#!").unwrap();
    fs::set_permissions(at("film/render"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(at("film/.half-done"), "half").unwrap();
    symlink("render", at("film/link")).unwrap();
    fs::write(at("notes.txt"), "one").unwrap();
    fs::create_dir(at("other")).unwrap();
    fs::write(at("other/notes.txt"), "two").unwrap();
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(TIME);
    let file = File::options().append(true).open(at("notes.txt")).unwrap();
    file.set_modified(time).unwrap();

    let out = File::create(at("out")).unwrap();
    let items = ["film", "notes.txt", "other/notes.txt", "gone"].map(at);
    let mut last = Progress::default();
    let report = apart(|| pack(&items, &out, ".half", &mut |now| last = now.clone())).unwrap();
    assert_eq!(left(&report), [("gone", "it isn't there any more")]);
    assert_eq!((last.files, last.bytes), (5, 100_014));
    assert_eq!(last.bytes_done, 100_008, "a link has no content of its own");

    let packed = fs::read(at("out")).unwrap();
    assert!(packed.len() < 5000, "it is smaller: {}", packed.len());
    let s = Stage::new("out.zip", &packed);
    assert_eq!(left(&s.unpack().unwrap()), []);
    assert_eq!(
        s.all(),
        [
            "film/",
            "film/Grüße.txt",
            "film/empty/",
            "film/link",
            "film/render",
            "notes 2.txt",
            "notes.txt",
        ]
    );
    assert_eq!(
        (s.read("notes.txt"), s.read("notes 2.txt")),
        ("one".into(), "two".into())
    );
    assert_eq!(s.mode("film/render"), 0o755);
    assert_eq!(s.time("notes.txt"), TIME as i64);
    assert_eq!(
        fs::read_link(s.at("film/link")).unwrap(),
        Path::new("render")
    );
}

/// While anything on the computer is renamed, the kernel can't say where a `..` leads. That is no reason to leave a link out.
#[test]
fn links_stay_while_others_rename_files() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut tar = Tar::new().file("bin/tool", "tool");
    let names: Vec<String> = (0..500).map(|number| format!("share/{number}")).collect();
    for name in &names {
        tar = tar.link(name, "../share/../bin/tool");
    }
    let stage = Stage::new("links.tar", &tar.end());
    let busy = tempfile::tempdir().unwrap();
    let (one, other) = (busy.path().join("one"), busy.path().join("other"));
    fs::write(&one, "").unwrap();
    let is_over = AtomicBool::new(false);
    let report = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !is_over.load(Ordering::Relaxed) {
                fs::rename(&one, &other).unwrap();
                fs::rename(&other, &one).unwrap();
            }
        });
        let report = stage.unpack();
        is_over.store(true, Ordering::Relaxed);
        report.unwrap()
    });
    assert_eq!(left(&report), []);
    assert_eq!(stage.read("share/499"), "tool");
}
