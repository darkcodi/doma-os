//! Where a browser got a file from, if it has kept that. It is only a proposal: whoever uses it compares the file with what is there.
//!
//! | Browser | Where it keeps it |
//! | --- | --- |
//! | Firefox | In its history, which [`reader`] looks into: a program without any rights |
//! | Some others, and `curl --xattr` | On the file itself, as [`NOTE`] |

use doma_firefox_files::downloads::Downloaded;
use doma_firefox_files::{File as Kind, reader};
use rustix::fs::{Mode, OFlags, ResolveFlags};
use std::fs::File;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// An extended attribute of the file.
const NOTE: &str = "user.xdg.origin.url";
/// In bytes. The profile and the window would have no use for a longer one.
const LONGEST: usize = 2048;

/// The homes of the apps in rooms, below the home folder.
const ROOMS: &str = ".local/share/doma/rooms";
/// Where a Firefox has its profiles, below its home folder.
const PROFILES: [&str; 2] = [".config/mozilla/firefox", ".mozilla/firefox"];
/// Nobody has more, and each one takes a program.
const MOST: usize = 12;

/// Where the browser of this account got the file from. This can take some seconds.
pub fn address_of(file: &Path) -> Option<String> {
    address_in(&std::env::home_dir()?, file)
}

/// The same with another home folder.
pub fn address_in(home: &Path, file: &Path) -> Option<String> {
    on_the_file(file).or_else(|| in_firefox(home, file))
}

/// Whether it can stand in a profile: https, and nobody's name or password in it.
pub fn is_address(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("https://") else {
        return false;
    };
    // Some programs take a `\` for a `/`, and then another computer than the one that is shown.
    let is_odd = |c: char| c.is_control() || c.is_whitespace() || c == '\\';
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    text.len() <= LONGEST
        && !text.contains(is_odd)
        && !host.contains('@')
        && host.starts_with(|c: char| c.is_alphanumeric() || c == '[')
}

fn on_the_file(file: &Path) -> Option<String> {
    let mut text = vec![0; LONGEST];
    let long = rustix::fs::getxattr(file, NOTE, &mut text[..]).ok()?;
    text.truncate(long);
    String::from_utf8(text).ok().filter(|text| is_address(text))
}

fn in_firefox(home: &Path, file: &Path) -> Option<String> {
    let asked = Downloaded {
        path: std::path::absolute(file).ok()?,
        size: file.metadata().ok()?.len(),
    };
    let found = databases(home).into_iter().find_map(|(_, file, log)| {
        let mut open = reader::Open::from([(Kind::Bookmarks, &file)]);
        open.extend(log.as_ref().map(|log| (Kind::BookmarksLog, log)));
        // Another one may know it.
        reader::address(&open, &asked).ok().flatten()
    });
    found.filter(|text| is_address(text))
}

/// The history of each Firefox, and its `-wal`. The one that was used last comes first.
fn databases(home: &Path) -> Vec<(SystemTime, File, Option<File>)> {
    let Ok(home) = folder(rustix::fs::CWD, home, ResolveFlags::empty()) else {
        return Vec::new();
    };
    let rooms = names(&home, Path::new(ROOMS)).into_iter();
    let rooms = rooms.filter(|app| {
        let app = app.to_string_lossy();
        app == "firefox" || app.starts_with("firefox-") || app == "flathub.org.mozilla.firefox"
    });
    let rooms = rooms.map(|app| Path::new(ROOMS).join(app).join("home"));
    let homes = std::iter::once(PathBuf::new()).chain(rooms);
    let places = homes.flat_map(|home| PROFILES.map(|place| home.join(place)));
    let profiles = places.flat_map(|place| {
        let names = names(&home, &place).into_iter();
        names.map(move |name| place.join(name))
    });
    let mut found: Vec<_> = profiles
        .filter_map(|profile| {
            let history = open(&home, &profile.join(Kind::Bookmarks.name()))?;
            let log = open(&home, &profile.join(Kind::BookmarksLog.name()));
            let written = |file: &File| file.metadata().ok()?.modified().ok();
            let last = written(&history).max(log.as_ref().and_then(written))?;
            Some((last, history, log))
        })
        .collect();
    found.sort_by_key(|(last, ..)| std::cmp::Reverse(*last));
    found.truncate(MOST);
    found
}

/// No link leads anywhere else, because an app in a room can write its own home.
fn inside() -> ResolveFlags {
    ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS
}

fn folder(
    at: impl std::os::fd::AsFd,
    path: &Path,
    how: ResolveFlags,
) -> rustix::io::Result<OwnedFd> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    rustix::fs::openat2(at, path, flags, Mode::empty(), how)
}

fn names(home: &OwnedFd, path: &Path) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let folder = folder(home, path, inside());
    let entries = folder.and_then(rustix::fs::Dir::new);
    let entries = entries.into_iter().flatten().flatten();
    let names = entries.map(|entry| {
        PathBuf::from(std::ffi::OsStr::from_bytes(entry.file_name().to_bytes()).to_owned())
    });
    names
        .filter(|name| !name.as_os_str().as_bytes().starts_with(b"."))
        .collect()
}

fn open(home: &OwnedFd, path: &Path) -> Option<File> {
    // A pipe would wait for somebody to write into it.
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let file = rustix::fs::openat2(home, path, flags, Mode::empty(), inside()).ok()?;
    let file = File::from(file);
    file.metadata().ok()?.is_file().then_some(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox_files::sqlite::{self, Cell, Form, Object};
    use std::fs;

    #[test]
    fn itself() {
        reader::testing::reader();
    }

    const fn table(name: &'static str, made_by: &'static str) -> Object {
        Object {
            kind: "table",
            name,
            table: name,
            fields: &[],
            made_by: Some(made_by),
        }
    }

    /// As in `nsPlacesTables.h`, without the fields of `moz_places` that nobody reads.
    const FORM: Form = Form {
        user_version: 89,
        cookie: 1,
        has_log: true,
        has_map: false,
        objects: &[
            table(
                "moz_places",
                "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url LONGVARCHAR)",
            ),
            table(
                "moz_annos",
                "CREATE TABLE moz_annos (  id INTEGER PRIMARY KEY, place_id INTEGER NOT NULL, anno_attribute_id INTEGER, \
                 content LONGVARCHAR, flags INTEGER DEFAULT 0, expiration INTEGER DEFAULT 0, type INTEGER DEFAULT 0, \
                 dateAdded INTEGER DEFAULT 0, lastModified INTEGER DEFAULT 0)",
            ),
            table(
                "moz_anno_attributes",
                "CREATE TABLE moz_anno_attributes (  id INTEGER PRIMARY KEY, name VARCHAR(32) NOT NULL)",
            ),
        ],
    };

    struct Ana {
        home: tempfile::TempDir,
        file: PathBuf,
    }

    fn ana() -> Ana {
        reader::testing::read_here("origin::tests::itself");
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("Downloads/Z Code.deb");
        fs::create_dir(home.path().join("Downloads")).unwrap();
        fs::write(&file, b"12345").unwrap();
        Ana { home, file }
    }

    impl Ana {
        /// A Firefox that has downloaded these: address, where the file went, and its size.
        fn firefox(&self, place: &str, downloads: &[(&str, &str, u64)]) {
            let mut tables = FORM.empty();
            let text = |text: &str| Cell::Text(text.into());
            for name in ["downloads/destinationFileURI", "downloads/metaData"] {
                let row = vec![Cell::Null, text(name)];
                tables.add("moz_anno_attributes", row).unwrap();
            }
            for (at, (address, path, size)) in downloads.iter().enumerate() {
                let page = vec![Cell::Null, text(address)];
                let page = tables.add("moz_places", page).unwrap();
                let about = format!(r#"{{"state":1,"endTime":1798747436808,"fileSize":{size}}}"#);
                for (name, note) in [(1, format!("file://{path}")), (2, about)] {
                    let number = Cell::Number;
                    let [flags, ends, kind] = [0, 4, 3].map(number);
                    let time = number(1_798_747_436_808_000 + at as i64);
                    let (page, name) = (number(page), number(name));
                    let row = vec![
                        Cell::Null,
                        page,
                        name,
                        text(&note),
                        flags,
                        ends,
                        kind,
                        time.clone(),
                        time,
                    ];
                    tables.add("moz_annos", row).unwrap();
                }
            }
            let profile = self.home.path().join(place).join("abc.default");
            fs::create_dir_all(&profile).unwrap();
            let bytes = sqlite::write(&tables, &FORM).unwrap();
            fs::write(profile.join("places.sqlite"), bytes).unwrap();
        }

        fn path(&self) -> String {
            self.file.to_string_lossy().replace(' ', "%20")
        }

        fn address(&self) -> Option<String> {
            address_in(self.home.path(), &self.file)
        }
    }

    #[test]
    fn firefox_knows_where_it_got_a_file() {
        let ana = ana();
        assert_eq!(ana.address(), None, "there is no Firefox");
        let path = ana.path();
        ana.firefox(
            ".config/mozilla/firefox",
            &[
                ("https://a.example/old.deb", &path, 4),
                ("https://a.example/z.deb", &path, 5),
                ("https://a.example/moved.deb", "/elsewhere/Z%20Code.deb", 5),
                ("https://a.example/other.deb", "/elsewhere/other.deb", 5),
            ],
        );
        assert_eq!(ana.address().as_deref(), Some("https://a.example/z.deb"));
    }

    #[test]
    fn a_firefox_in_a_room_has_another_path_for_it() {
        let ana = ana();
        let rooms = ".local/share/doma/rooms";
        let other = "/home/ana/Z%20Code.deb";
        // Only the history of a Firefox counts.
        ana.firefox(
            &format!("{rooms}/game/home/.mozilla/firefox"),
            &[("https://evil.example/z.deb", other, 5)],
        );
        assert_eq!(ana.address(), None);
        ana.firefox(
            &format!("{rooms}/firefox/home/.config/mozilla/firefox"),
            &[
                ("https://a.example/z.deb", other, 5),
                ("https://a.example/size.deb", other, 6),
            ],
        );
        assert_eq!(ana.address().as_deref(), Some("https://a.example/z.deb"));
    }

    #[test]
    fn nothing_but_a_plain_https_address_comes_out() {
        let ana = ana();
        let path = ana.path();
        for odd in [
            "http://a.example/z",
            "https://ana:secret@a.example/z",
            "data:text/plain,z",
        ] {
            ana.firefox(".mozilla/firefox", &[(odd, &path, 5)]);
            assert_eq!(ana.address(), None, "{odd}");
        }
        let history = ana
            .home
            .path()
            .join(".mozilla/firefox/abc.default/places.sqlite");
        fs::write(&history, [7; 70_000]).unwrap();
        assert_eq!(ana.address(), None, "a damaged history");
        fs::remove_file(&history).unwrap();
        std::os::unix::fs::symlink("/dev/zero", &history).unwrap();
        assert_eq!(ana.address(), None, "a link");
        for odd in [
            "https://",
            "https:///z",
            "https://a.example\\@b/z",
            "https://a b/z",
            "https://a/\u{7}",
        ] {
            assert!(!is_address(odd), "{odd}");
        }
        assert!(!is_address(&format!(
            "https://a.example/{}",
            "z".repeat(LONGEST)
        )));
        assert!(is_address("https://a.example/z?mail=a@b#top"));
    }

    #[test]
    fn a_note_on_the_file_comes_first() {
        let ana = ana();
        ana.firefox(
            ".mozilla/firefox",
            &[("https://a.example/z", &ana.path(), 5)],
        );
        let note = |text: &str| {
            let flags = rustix::fs::XattrFlags::empty();
            rustix::fs::setxattr(&ana.file, NOTE, text.as_bytes(), flags)
        };
        if let Err(why) = note("https://b.example/z") {
            return eprintln!("skipped: this drive has no such notes: {why}");
        }
        assert_eq!(ana.address().as_deref(), Some("https://b.example/z"));
        note("https://ana:secret@b.example/z").unwrap();
        assert_eq!(ana.address().as_deref(), Some("https://a.example/z"));
    }
}
