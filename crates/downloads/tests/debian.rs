//! Signed packages have one lasting identity per repository and package. A loose file never shares it.
mod common;

use common::*;
use doma_downloads::{Deb, Debian, Download, Error};
use rustix::fs::{FlockOperation, flock};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;

const ID: &str = "download.debian.0123456789abcdef0123456789abcdef";

fn package(home: &Home, name: &str, version: &str, things: Vec<(&str, Thing)>) -> Deb {
    let bytes = named_deb(name, version, things, "gz");
    Deb {
        file: home.save(&format!("{name}-{version}.deb"), &bytes),
        sha256: hex::encode(Sha256::digest(bytes)),
        package: name.into(),
        version: version.into(),
    }
}

fn install(home: &Home, packages: &[Deb]) -> Result<Download, Error> {
    let app = Debian {
        id: ID,
        source: "Example",
        packages,
        runtime: home.folder.path(),
    };
    let program = Path::new(env!("CARGO_BIN_EXE_unpack-for-tests"));
    home.downloads
        .install_debian(app, program, &mut |_| {}, &|| false)
}

/// The browser finds the app again with such a link after a sign-in.
#[test]
fn an_app_opens_its_own_links_also_one_from_before() {
    let home = Home::new();
    let with = |name: &str, exec: &str, kinds: &str| {
        let text = format!("[Desktop Entry]\nName={name}\nExec={exec} %U\nMimeType={kinds}\n");
        file(0o644, text)
    };
    let own = "text/plain;x-scheme-handler/converter;x-scheme-handler/https;";
    let mut things = app("converter");
    things.retain(|(path, _)| !path.ends_with(".desktop"));
    things.push((
        "usr/share/applications/converter.desktop",
        with("Free Converter", "converter", own),
    ));
    let main = package(&home, "free-converter", "1", things);
    let other = vec![
        (
            "usr/share/applications/aaa.desktop",
            with("Other", "other", "x-scheme-handler/other;"),
        ),
        ("usr/bin/other", file(0o755, "another program")),
    ];
    let other = package(&home, "other", "3", other);
    let installed = install(&home, &[main, other]).unwrap();
    let new = home.entry(&installed);
    let line = "MimeType=x-scheme-handler/converter;\n";
    assert!(new.contains(line), "{new}");
    assert_eq!(home.downloads.add_links(), Ok(0));

    // As Doma 0.3.1 has left it.
    let about = home.place(&installed).join("found.json");
    let mut found: serde_json::Value = serde_json::from_slice(&fs::read(&about).unwrap()).unwrap();
    found.as_object_mut().unwrap().remove("links").unwrap();
    let old = || fs::write(&about, found.to_string()).unwrap();
    old();
    let applications = home.downloads.folder().join("applications");
    let entry = applications.join(format!("{ID}.desktop"));
    fs::write(&entry, new.replace(line, "")).unwrap();
    assert_eq!(home.downloads.add_links(), Ok(1));
    assert_eq!(home.entry(&installed), new);
    assert_eq!(home.downloads.add_links(), Ok(0));

    // Whoever has deleted the entry doesn't get it back.
    old();
    fs::remove_file(&entry).unwrap();
    assert_eq!(home.downloads.add_links(), Ok(1));
    assert!(!entry.exists());
}

#[test]
fn dependencies_share_the_room_but_never_supply_the_launcher() {
    let home = Home::new();
    let main = package(&home, "free-converter", "1", app("converter %F"));
    let other = package(
        &home,
        "other",
        "3",
        vec![
            (
                "usr/share/applications/aaa.desktop",
                file(0o644, entry("other")),
            ),
            ("usr/bin/other", file(0o755, "another program")),
            (
                "usr/lib/x86_64-linux-gnu/libexample.so",
                file(0o644, "library"),
            ),
            ("usr/share/out", Thing::Link("../../../../../../")),
            ("../../../../../escaped", file(0o644, "outside")),
        ],
    );
    let copy = fs::read(&main.file).unwrap();
    let installed = install(&home, &[main, other]).unwrap();
    let launcher = home.entry(&installed);
    assert!(
        launcher.contains("LD_LIBRARY_PATH=/usr/lib/x86_64-linux-gnu"),
        "{launcher}"
    );
    assert!(launcher.contains("\"/usr/bin/converter\" %F"), "{launcher}");
    let files = home.place(&installed).join("files");
    assert_eq!(
        read(files.join("usr/lib/x86_64-linux-gnu/libexample.so")),
        "library"
    );
    assert!(!files.join("usr/share/out").is_symlink());
    assert!(!home.folder.path().join("escaped").exists());
    assert_eq!(installed.file, "free-converter (Example)");
    let loose = home.add("same.deb", &copy).unwrap();
    assert_ne!(loose.id, installed.id);
    assert_eq!(home.downloads.list().len(), 2);
}

#[test]
fn replacing_a_package_keeps_the_room_and_a_failed_update_keeps_the_app() {
    let home = Home::new();
    let first = package(&home, "free-converter", "1", app("converter --old"));
    let old = install(&home, &[first]).unwrap();
    let room = home.downloads.folder().with_file_name("rooms").join(ID);
    fs::create_dir_all(&room).unwrap();
    fs::write(room.join("settings"), "kept").unwrap();
    let mut next = vec![
        package(&home, "free-converter", "2", app("converter --new")),
        package(
            &home,
            "library",
            "1",
            vec![("usr/lib/test.so", file(0o644, "data"))],
        ),
    ];
    next[1].sha256.push('1');
    assert_eq!(install(&home, &next), Err(Error::Damaged));
    next[1].sha256.pop();
    next[1].version = "4".into();
    assert_eq!(install(&home, &next), Err(Error::Damaged));
    next[1].version = "1".into();
    assert_eq!(home.downloads.find(ID), Some(old.clone()));
    assert!(home.entry(&old).contains("--old"));
    let runtime = home.folder.path().join("doma/rooms");
    fs::create_dir_all(&runtime).unwrap();
    let short = &hex::encode(Sha256::digest(ID))[..12];
    let running = fs::File::create(runtime.join(format!("{short}.lock"))).unwrap();
    flock(&running, FlockOperation::NonBlockingLockExclusive).unwrap();
    assert_eq!(install(&home, &next), Err(Error::Open));
    drop(running);
    let new = install(&home, &next).unwrap();
    assert_eq!(new.id, old.id);
    assert_eq!(new.version, "2");
    assert!(home.entry(&new).contains("--new"));
    assert_eq!(read(room.join("settings")), "kept");
    assert_eq!(home.downloads.list().len(), 1);
    home.downloads.remove(ID).unwrap();
    assert!(!room.exists());
    assert!(!home.place(&new).exists());
}

#[test]
fn hundreds_of_dependencies_can_share_directories_and_link_to_each_other() {
    let home = Home::new();
    let mut main = app("converter");
    main.push(("usr/share/doc/converter", Thing::Link("lib425")));
    main.push((
        "usr/lib/x86_64-linux-gnu/libend.so",
        Thing::Link("lib425.so.1"),
    ));
    let mut packages = vec![package(&home, "free-converter", "1", main)];
    for at in 1..=425 {
        let name = format!("lib{at}");
        let library = format!("usr/lib/x86_64-linux-gnu/{name}.so.1");
        let link = format!("usr/lib/x86_64-linux-gnu/{name}.so");
        let copyright = format!("usr/share/doc/{name}/copyright");
        let files = vec![
            ("usr", Thing::Folder),
            ("usr/lib", Thing::Folder),
            ("usr/lib/x86_64-linux-gnu", Thing::Folder),
            ("usr/share/doc", Thing::Folder),
            (&library, file(0o644, &name)),
            (&link, Thing::Link("libend.so")),
            (&copyright, file(0o644, &name)),
        ];
        packages.push(package(&home, &name, "1", files));
    }
    let installed = install(&home, &packages).unwrap();
    let files = home.place(&installed).join("files");
    assert_eq!(
        read(files.join("usr/share/doc/converter/copyright")),
        "lib425"
    );
    assert_eq!(
        read(files.join("usr/lib/x86_64-linux-gnu/lib1.so")),
        "lib425"
    );
    assert_eq!(
        read(files.join("usr/lib/x86_64-linux-gnu/lib1.so.1")),
        "lib1"
    );
    assert_eq!(home.downloads.list().len(), 1);
}

#[test]
fn a_terminal_program_must_come_from_the_selected_package() {
    let home = Home::new();
    let empty = package(
        &home,
        "tool",
        "1",
        vec![("usr/share/doc/text", file(0o644, "notes"))],
    );
    let other = package(
        &home,
        "other",
        "1",
        vec![("usr/bin/tool", file(0o755, "other"))],
    );
    assert_eq!(install(&home, &[empty, other]), Err(Error::NoApp));
    assert!(home.downloads.list().is_empty());
    let tool = package(
        &home,
        "tool",
        "2",
        vec![("usr/bin/tool", file(0o755, "tool"))],
    );
    let installed = install(&home, &[tool]).unwrap();
    let launcher = home.entry(&installed);
    assert!(
        launcher.contains("Terminal=true") && launcher.contains("\"/usr/bin/tool\""),
        "{launcher}"
    );
}
