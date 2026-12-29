//! Files that want something else than to be an app.

mod common;

use backhand::v4::compressor::Compressor;
use common::*;
use doma_downloads::Error;
use std::fs;
use std::os::unix::fs::PermissionsExt;

fn with(mut things: Things, more: Things) -> Things {
    things.extend(more);
    things
}

#[test]
fn nothing_gets_out_of_the_folder_and_nothing_runs_as_somebody_else() {
    let evil = || -> Things {
        vec![
            ("../../../../outside", file(0o644, "x")),
            ("usr/away", Thing::Link("../../../../../..")),
            ("usr/away/outside", file(0o644, "x")),
            ("usr/etc", Thing::Link("/etc")),
            ("usr/null", Thing::Device),
            ("usr/bin/root", file(0o6777, "x")),
        ]
    };
    for (name, bytes) in [
        ("deb", deb(with(app("converter"), evil()), "gz")),
        ("rpm", rpm(with(app("converter"), evil()), "xz")),
    ] {
        let home = Home::new();
        let download = home.add(name, &bytes).unwrap();
        let files = home.place(&download).join("files");
        assert!(
            !home
                .folder
                .path()
                .join(".local/share/doma/outside")
                .exists()
        );
        let usr = files.join("usr");
        assert!(fs::symlink_metadata(usr.join("null")).is_err(), "{name}");
        // It is a folder, or gone. In no case does it lead out.
        assert!(fs::read_link(usr.join("away")).is_err(), "{name}");
        // What isn't in the package isn't there. It never is the one of this computer.
        assert_eq!(
            fs::read_link(usr.join("etc")).unwrap().to_str(),
            Some("../etc")
        );
        let mode = fs::metadata(usr.join("bin/root"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o7777, 0o755, "{name}");
    }

    let home = Home::new();
    let evil: Things = vec![
        ("usr/away", Thing::Link("../../../../../..")),
        ("usr/null", Thing::Device),
        ("usr/bin/root", file(0o6777, "x")),
    ];
    let download = home
        .add("a", &appimage(with(portable(), evil), Compressor::Zstd))
        .unwrap();
    let usr = home.place(&download).join("files/usr");
    assert!(fs::symlink_metadata(usr.join("away")).is_err());
    assert!(fs::symlink_metadata(usr.join("null")).is_err());
    let mode = fs::metadata(usr.join("bin/root"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o7777, 0o755);
}

/// An icon or a program that leads out of the files would show or start something of the owner.
#[test]
fn an_entry_can_not_lead_out() {
    for exec in [
        "/usr/../../../../../../bin/sh",
        "../../../bin/sh",
        "/bin/sh",
        "sh",
        "",
        "missing",
    ] {
        let home = Home::new();
        let result = home.add("x", &deb(app(exec), "gz"));
        assert_eq!(result, Err(Error::NoApp), "{exec}");
        assert_eq!(home.left(), [""; 0], "{exec}");
    }
    let home = Home::new();
    let text = String::from_utf8(entry("converter")).unwrap();
    let text = text.replace(
        "Icon=converter",
        "Icon=/../../../../../../../../../etc/passwd",
    );
    let text = text.replace(
        "Name=Free Converter",
        "Name=Free\u{202e} Converter\u{7}\\nExec=sh",
    );
    let mut things = app("converter");
    things[3].1 = file(0o644, text);
    let download = home.add("x", &deb(things, "gz")).unwrap();
    assert_eq!(download.icon, None);
    let entry = home.entry(&download);
    assert!(
        entry.contains("\nName=Free Converter \\\\nExec=sh\n"),
        "{entry:?}"
    );
    assert_eq!(entry.matches("\nExec=").count(), 1);
}

/// A few bytes that claim to be a lot, or that are.
#[test]
fn a_bomb_ends_before_the_disk_is_full() {
    // An empty table of blocks, and a file of 2^60 zeros.
    let mut tar = tar(vec![("usr/large", file(0o644, "x"))]);
    // In the size of a tar, `0x80` says that a number follows and no digits.
    tar[124..136].copy_from_slice(&[0x80, 0, 0, 0, 0x10, 0, 0, 0, 0, 0, 0, 0]);
    let sum: u32 = tar[..512]
        .iter()
        .enumerate()
        .map(|(at, byte)| match at {
            148..156 => 32,
            _ => u32::from(*byte),
        })
        .sum();
    tar[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let home = Home::new();
    let bytes = ar(&[
        ("debian-binary", b"2.0\n".to_vec()),
        (
            "control.tar",
            common::tar(vec![("control", file(0o644, "Package: x\n"))]),
        ),
        ("data.tar.gz", packed(&tar, "gz")),
    ]);
    assert_eq!(home.add("x.deb", &bytes), Err(Error::Damaged));
    assert_eq!(home.left(), [""; 0]);
}

/// Whatever is changed or cut off, it is refused or unpacked. Nothing hangs, and nothing is left.
#[test]
fn damaged_files_end_in_an_answer() {
    let files = [
        appimage(portable(), Compressor::Xz),
        deb(app("converter"), "xz"),
        rpm(app("converter"), "gz"),
    ];
    for whole in files {
        let home = Home::new();
        // Zeros at the end fill up an image, and nobody misses them.
        let used = whole.iter().rposition(|byte| *byte != 0).unwrap() + 1;
        for part in 1..8 {
            let cut = &whole[..used * part / 8];
            assert!(home.add("cut", cut).is_err(), "{part}");
            assert!(home.left().is_empty(), "{part}: {:?}", home.left());
        }
        // The kinds differ in where their numbers are, so this goes over all of the file.
        for at in (0..whole.len()).step_by(whole.len() / 60 + 1) {
            let mut bytes = whole.clone();
            bytes[at] ^= 0xff;
            let _ = home.add("changed", &bytes);
            let left = home.left();
            assert!(
                left.iter().all(|name| !name.starts_with(".new")),
                "{at}: {left:?}"
            );
        }
    }
}

#[test]
fn files_for_others_are_refused_in_words() {
    let home = Home::new();
    let image = squashfs(portable(), Compressor::Gzip);
    let other = [front(40, b"AI\x02"), image.clone()].concat();
    assert_eq!(home.add("a", &other), Err(Error::OtherComputer));
    let old = [front(HERE, b"AI\x01"), image].concat();
    assert_eq!(home.add("b", &old), Err(Error::Old));
    assert_eq!(home.add("c", b"PK\x03\x04"), Err(Error::Unknown));
    let gone = home
        .downloads
        .add("/none".as_ref(), "/none".as_ref(), &mut |_| {}, &|| false);
    assert_eq!(gone, Err(Error::Gone));
    // A console program, or a library.
    let things = vec![("usr/bin/tool", file(0o755, "x"))];
    assert_eq!(home.add("d", &deb(things, "gz")), Err(Error::NoApp));
}

#[test]
fn a_stop_leaves_nothing() {
    let home = Home::new();
    let file = home.save("a", &appimage(portable(), Compressor::Gzip));
    let program = env!("CARGO_BIN_EXE_unpack-for-tests").as_ref();
    let stopped = home.downloads.add(&file, program, &mut |_| {}, &|| true);
    assert_eq!(stopped, Err(Error::Stopped));
    assert_eq!(home.left(), [""; 0]);
}

/// Such as if the drive doesn't answer.
#[test]
fn a_helper_that_never_says_anything_can_be_stopped() {
    let home = Home::new();
    let file = home.save("a", &appimage(portable(), Compressor::Gzip));
    let helper = home.save("helper", b"#!/bin/sh\nexec tail -f /dev/null\n");
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).unwrap();
    let since = std::time::Instant::now();
    let is_stopped = || since.elapsed().as_millis() > 500;
    let stopped = home.downloads.add(&file, &helper, &mut |_| {}, &is_stopped);
    assert_eq!(stopped, Err(Error::Stopped));
    assert!(since.elapsed().as_secs() < 20);
    assert_eq!(home.left(), [""; 0]);
}
