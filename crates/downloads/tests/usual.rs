//! Files as their makers mean them.

mod common;

use backhand::v4::compressor::Compressor;
use common::*;
use doma_downloads::{Error, Kind, kind_of};
use std::fs;
use std::os::unix::fs::PermissionsExt;

#[test]
fn an_appimage_of_every_packing_becomes_an_app() {
    for how in [Compressor::Gzip, Compressor::Xz, Compressor::Zstd] {
        let home = Home::new();
        let mut things = portable();
        // More than one block, and more than one of them in a row.
        let large: Vec<u8> = (0..900_000u32)
            .flat_map(|n| (n / 7).to_le_bytes())
            .collect();
        things.push(("usr/lib/large", file(0o644, &large)));
        let bytes = appimage(things, how);
        // The name says nothing, not even that it is a program.
        let download = home.add("free converter (1).txt", &bytes).unwrap();
        assert_eq!(
            (download.kind, &*download.title),
            (Kind::AppImage, "Free Converter")
        );
        let digits = &download.sha256[..32];
        assert_eq!(download.id, format!("download.converter.{digits}"));
        let place = home.place(&download);
        assert_eq!(fs::read(place.join("files/usr/lib/large")).unwrap(), large);
        let run = fs::metadata(place.join("files/AppRun"))
            .unwrap()
            .permissions();
        assert_eq!(run.mode() & 0o777, 0o755);
        assert_eq!(
            fs::read(place.join("original/free converter (1).txt")).unwrap(),
            bytes
        );
        assert_eq!(fs::read(place.join("icon.png")).unwrap(), PNG);

        let (place, downloads) = (place.display(), home.downloads.folder().display());
        assert_eq!(
            home.entry(&download),
            format!(
                "[Desktop Entry]\nType=Application\nName=Free Converter\n\
                 Exec=doma-room open {} %U\n\
                 Comment=Turns one file into another\nIcon={place}/icon.png\nCategories=Utility;AudioVideo;\n\
                 StartupWMClass=converter\nX-Doma-Root={downloads}/.system\nX-Doma-App-Dir={place}\n\
                 X-Doma-Exec=\"/usr/bin/env\" \"APPDIR={place}/files\" \"APPIMAGE={place}/original/free converter (1).txt\" \
                 \"{place}/files/AppRun\" \"--quick\" %U\n",
                download.id
            )
        );
    }
}

#[test]
fn a_package_becomes_an_app_as_if_its_files_were_the_system() {
    type Make = fn(Things, &str) -> Vec<u8>;
    let make: [(Kind, Make); 2] = [(Kind::Deb, deb), (Kind::Rpm, rpm)];
    for (kind, make) in make {
        for how in ["gz", "xz", "zst"] {
            let home = Home::new();
            let download = home.add("x", &make(app("converter --in %F"), how)).unwrap();
            assert_eq!(download.kind, kind);
            assert!(
                download.id.starts_with("download.free-converter."),
                "{}",
                download.id
            );
            assert!(download.version.starts_with("2.1"));
            let place = home.place(&download);
            let entry = home.entry(&download);
            assert!(
                entry.contains(&format!("\nExec=doma-room open {} %U\n", download.id)),
                "{entry}"
            );
            assert!(
                entry.contains("\nX-Doma-Exec=\"/usr/bin/converter\" \"--in\" %F\n"),
                "{entry}"
            );
            // A link that begins with a slash means the system that the package is for.
            let link = fs::read_link(place.join("files/usr/share/converter/plain")).unwrap();
            assert_eq!(link.to_str(), Some("../../../usr/bin/converter"));
            assert!(read(place.join("files/usr/share/converter/plain")).contains("echo converted"));
        }
    }
}

#[test]
fn a_program_is_found_where_a_script_would_have_linked_it() {
    let home = Home::new();
    let mut things = app("free-converter %U");
    things.push((
        "opt/Free Converter/free-converter",
        file(0o755, "#!/bin/sh\n"),
    ));
    let download = home.add("x.deb", &deb(things, "xz")).unwrap();
    let entry = home.entry(&download);
    assert!(
        entry.contains("X-Doma-Exec=\"/opt/Free Converter/free-converter\" %U\n"),
        "{entry}"
    );
    // And a script of the system can start something of the package.
    let mut things = app("java -jar /usr/share/converter/app.jar");
    things.push(("usr/share/converter/app.jar", file(0o644, "PK")));
    let download = home.add("y.deb", &deb(things, "gz")).unwrap();
    assert!(
        home.entry(&download)
            .contains("X-Doma-Exec=\"java\" \"-jar\" \"/usr/share/converter/app.jar\"\n")
    );
}

#[test]
fn files_with_two_names_have_the_content_twice() {
    let home = Home::new();
    let mut things = app("converter");
    things.push(("usr/bin/one", Thing::Twin("content")));
    let download = home.add("x.rpm", &rpm(things, "zst")).unwrap();
    let bin = home.place(&download).join("files/usr/bin");
    assert_eq!(
        (read(bin.join("one")), read(bin.join("one-too"))),
        ("content".into(), "content".into())
    );
}

#[test]
fn the_same_file_is_the_same_app_and_goes_with_all_it_kept() {
    let home = Home::new();
    let bytes = appimage(portable(), Compressor::Gzip);
    let first = home.add("a.AppImage", &bytes).unwrap();
    let entry = home.entry(&first);
    let (place, downloads) = (
        home.place(&first).display().to_string(),
        home.downloads.folder().display().to_string(),
    );
    assert_eq!(
        entry,
        format!(
            "[Desktop Entry]\nType=Application\nName=Free Converter\n\
             Exec=doma-room open {} %U\n\
             Comment=Turns one file into another\nIcon={place}/icon.png\nCategories=Utility;AudioVideo;\n\
             StartupWMClass=converter\nX-Doma-Root={downloads}/.system\nX-Doma-App-Dir={place}\n\
             X-Doma-Exec=\"/usr/bin/env\" \"APPDIR={place}/files\" \"APPIMAGE={place}/original/a.AppImage\" \
             \"{place}/files/AppRun\" \"--quick\" %U\n",
            first.id
        )
    );
    fs::remove_file(
        home.downloads
            .folder()
            .join(format!("applications/{}.desktop", first.id)),
    )
    .unwrap();
    assert_eq!(home.add("b.AppImage", &bytes).unwrap(), first);
    assert_eq!(home.entry(&first), entry);
    assert_eq!(home.downloads.list(), std::slice::from_ref(&first));
    assert_eq!(home.downloads.find(&first.id), Some(first.clone()));

    let room = home
        .folder
        .path()
        .join(".local/share/doma/rooms")
        .join(&first.id);
    fs::create_dir_all(room.join("home/.config")).unwrap();
    home.downloads.remove(&first.id).unwrap();
    assert!(!room.exists());
    assert_eq!(home.left(), ["applications"]);
    assert!(home.downloads.list().is_empty());
    // Somebody else was quicker, and that is fine.
    home.downloads.remove(&first.id).unwrap();
    assert_eq!(home.downloads.remove("firefox"), Err(Error::Gone));
    assert_eq!(home.downloads.remove("download.../../x"), Err(Error::Gone));
}

#[test]
fn a_file_is_known_by_its_bytes() {
    let home = Home::new();
    let is = |name: &str, bytes: &[u8]| kind_of(&home.save(name, bytes));
    assert_eq!(
        is("photo.png", &deb(app("converter"), "gz")),
        Some(Kind::Deb)
    );
    assert_eq!(
        is("song.mp3", &rpm(app("converter"), "gz")),
        Some(Kind::Rpm)
    );
    // Without the sign that newer tools put into the header.
    let plain = [front(HERE, b""), squashfs(portable(), Compressor::Gzip)].concat();
    assert_eq!(is("tool", &plain), Some(Kind::AppImage));
    assert_eq!(is("app.AppImage", b"#!/bin/sh\n"), None);
    assert_eq!(is("app.deb", b""), None);
    assert_eq!(is("program", &front(HERE, b"")), None);
    assert_eq!(kind_of(home.folder.path()), None);
}

#[test]
fn a_package_brings_its_own_libraries() {
    let home = Home::new();
    let mut things = app("converter");
    things.push(("usr/lib/x86_64-linux-gnu/libown.so.1", file(0o644, "")));
    things.push(("usr/lib/converter/libother.so", file(0o644, "")));
    let download = home.add("x.deb", &deb(things, "gz")).unwrap();
    let start = "X-Doma-Exec=\"/usr/bin/env\" \"LD_LIBRARY_PATH=/usr/lib/x86_64-linux-gnu\" \"/usr/bin/converter\"\n";
    assert!(home.entry(&download).contains(start));
}

/// As **Open in VM** does it, where nothing may stay.
#[test]
fn a_file_can_be_unpacked_without_being_kept() {
    let home = Home::new();
    let into = home.folder.path().join("into");
    fs::create_dir(&into).unwrap();
    let path = home.save("x", &rpm(app("converter %U"), "gz"));
    let program = env!("CARGO_BIN_EXE_unpack-for-tests").as_ref();
    let (kind, found) =
        doma_downloads::unpack_into(&path, &into, program, &mut |_| {}, &|| false).unwrap();
    assert_eq!((kind, &*found.title), (Kind::Rpm, "Free Converter"));
    assert_eq!(found.command, ["/usr/bin/converter", "%U"]);
    assert!(into.join("usr/bin/converter").is_file());
    assert!(!home.downloads.folder().exists());
}
