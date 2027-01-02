//! An app from a file that another file takes the place of, or that the profile names.
mod common;

use common::*;
use doma_downloads::{Download, Error, Install, Spot};
use rustix::fs::{FlockOperation, flock};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::fs;
use std::path::Path;

const NAMED: &str = "download.free-converter.0123456789abcdef0123456789abcdef";
const ADDRESS: &str = "https://example.org/converter.deb";

fn version(name: &str, version: &str) -> Vec<u8> {
    named_deb(name, version, app(&format!("converter --v{version}")), "gz")
}

fn sum(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn install(
    home: &Home,
    bytes: &[u8],
    spot: Spot<'_>,
    address: Option<&str>,
    is_stopped: &dyn Fn() -> bool,
) -> Result<Download, Error> {
    let file = home.save("converter.deb", bytes);
    let wish = Install {
        file: &file,
        spot,
        sha256: None,
        address,
        instead_of: None,
        runtime: home.folder.path(),
    };
    let program = Path::new(env!("CARGO_BIN_EXE_unpack-for-tests"));
    home.downloads
        .install(wish, program, &mut |_| {}, is_stopped)
}

/// The app is the one before or the one after, and never anything between.
fn is_whole(home: &Home, app: &Download) {
    assert_eq!(home.downloads.find(&app.id).as_ref(), Some(app));
    let files = home.place(app);
    assert!(files.join("files/usr/bin/converter").is_file());
    let original = fs::read(files.join("original").join(&app.file)).unwrap();
    assert_eq!(sum(&original), app.sha256);
    let entry = home.entry(app);
    assert!(entry.contains(&format!("--v{}\"", app.version)), "{entry}");
}

#[test]
fn another_version_takes_the_place_and_a_stop_anywhere_leaves_the_old_one() {
    let home = Home::new();
    let old = home.add("a.deb", &version("free-converter", "1")).unwrap();
    let room = home.downloads.folder().with_file_name("rooms");
    let settings = room.join(&old.id).join("settings");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(&settings, "kept").unwrap();

    let next = version("free-converter", "2");
    let mut stops = 0;
    let new = loop {
        let asked = Cell::new(0);
        let is_stopped = || {
            asked.set(asked.get() + 1);
            asked.get() > stops
        };
        match install(&home, &next, Spot::Replace(&old.id), None, &is_stopped) {
            Ok(new) => break new,
            Err(error) => assert_eq!(error, Error::Stopped),
        }
        is_whole(&home, &old);
        stops += 1;
    };
    assert!(stops > 2, "{stops}");
    assert_eq!((&new.id, &*new.version), (&old.id, "2"));
    is_whole(&home, &new);
    assert_eq!(read(settings), "kept");
    assert_eq!(home.left().len(), 2, "{:?}", home.left());

    // The power failed between the files and the entry.
    let entry = home
        .downloads
        .folder()
        .join(format!("applications/{}.desktop", new.id));
    let text = fs::read_to_string(&entry).unwrap();
    fs::write(&entry, text.replace("--v2", "--v1")).unwrap();
    assert_eq!(home.downloads.add_links(), Ok(1));
    is_whole(&home, &new);

    // The digits are those of the first file, and it isn't a second app.
    let again = install(
        &home,
        &version("free-converter", "1"),
        Spot::New,
        None,
        &|| false,
    );
    assert_eq!(again, Err(Error::AnotherVersion));
    is_whole(&home, &new);
}

#[test]
fn an_open_app_and_another_one_stay_as_they_are() {
    let home = Home::new();
    let old = home.add("a.deb", &version("free-converter", "1")).unwrap();
    let other = version("something-else", "2");
    let replace = Spot::Replace(&old.id);
    let refused = install(&home, &other, replace, None, &|| false);
    assert_eq!(refused, Err(Error::AnotherApp));
    let nobody = Spot::Replace("download.free-converter.0000");
    let refused = install(&home, &other, nobody, None, &|| false);
    assert_eq!(refused, Err(Error::Gone));
    for bad in ["download.../../a", "free-converter.1", "download..a.b"] {
        let refused = install(&home, &other, Spot::Named(bad), None, &|| false);
        assert_eq!(refused, Err(Error::AnotherApp), "{bad}");
    }

    let rooms = home.folder.path().join("doma/rooms");
    fs::create_dir_all(&rooms).unwrap();
    let short = &sum(old.id.as_bytes())[..12];
    let running = fs::File::create(rooms.join(format!("{short}.lock"))).unwrap();
    flock(&running, FlockOperation::NonBlockingLockExclusive).unwrap();
    let next = version("free-converter", "2");
    let refused = install(&home, &next, replace, None, &|| false);
    assert_eq!(refused, Err(Error::Open));
    is_whole(&home, &old);
    drop(running);
    install(&home, &next, replace, None, &|| false).unwrap();
}

#[test]
fn the_profile_gives_an_app_its_id_and_takes_out_only_its_own() {
    let home = Home::new();
    let bytes = version("free-converter", "1");
    let mine = home.add("a.deb", &bytes).unwrap();
    let named = Spot::Named(NAMED);
    let theirs = install(&home, &bytes, named, Some(ADDRESS), &|| false).unwrap();
    assert_eq!(theirs.id, NAMED);
    assert_eq!(theirs.address.as_deref(), Some(ADDRESS));
    is_whole(&home, &theirs);
    let next = version("free-converter", "2");
    let theirs = install(&home, &next, named, Some(ADDRESS), &|| false).unwrap();
    assert_eq!((&*theirs.id, &*theirs.version), (NAMED, "2"));

    let kept = home.downloads.folder().with_file_name("rooms").join(NAMED);
    fs::create_dir_all(&kept).unwrap();
    let runtime = home.folder.path();
    home.downloads.take_out(&mine.id, runtime).unwrap();
    home.downloads.take_out(NAMED, runtime).unwrap();
    assert_eq!(home.downloads.list(), [mine]);
    // The next version of the profile can bring it back.
    assert!(kept.exists());
}

#[test]
fn a_look_says_what_is_here_already_and_keeps_nothing() {
    let home = Home::new();
    let scratch = tempfile::tempdir().unwrap();
    let program = Path::new(env!("CARGO_BIN_EXE_unpack-for-tests"));
    let look = |bytes: &[u8]| {
        let file = home.save("look", bytes);
        let look = home
            .downloads
            .look(&file, scratch.path(), program, &mut |_| {}, &|| false);
        assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
        look
    };
    let (first, next) = (
        version("free-converter", "1"),
        version("free-converter", "2"),
    );
    let seen = look(&first).unwrap();
    assert_eq!(
        (&*seen.found.title, &*seen.found.version),
        ("Free Converter", "1")
    );
    assert_eq!((seen.size, seen.sha256), (first.len() as u64, sum(&first)));
    assert_eq!(seen.installed, None);
    let here = home.add("a.deb", &first).unwrap();
    assert_eq!(look(&next).unwrap().installed, Some(here));
    assert_eq!(look(&version("other", "1")).unwrap().installed, None);
    assert_eq!(look(b"Dear all,"), Err(Error::Unknown));
}
