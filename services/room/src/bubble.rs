//! What the app sees: the arguments for bubblewrap.

use crate::etc::System;
use crate::{Bind, Extras, How, Room};
use doma_permissions::{Kind, Level, Source};
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// What a downloaded app brings along beside its programs.
#[derive(Debug, Clone, Default)]
pub struct Tree {
    /// A folder with `usr`, `lib64` and so on, as other Linux systems have them.
    pub root: Option<PathBuf>,
    /// The folder of the download.
    pub app: Option<PathBuf>,
}

impl Tree {
    /// Whether the download has a glibc of its own and the loader for it, as apps from a Debian repository do. That loader is then the
    /// one at `/lib64`. It looks by itself where Debian has libraries, so it needs no `LD_LIBRARY_PATH`. Programs of the usual Linux
    /// would get that variable from the app, and can't start with the glibc of somebody else.
    pub fn has_libc(&self) -> bool {
        let Some(app) = self.app.as_ref().filter(|_| self.root.is_some()) else {
            return false;
        };
        let usr = app.join("files/usr");
        let places = [
            ("x86_64-linux-gnu", "lib64/ld-linux-x86-64.so.2"),
            ("aarch64-linux-gnu", "lib/ld-linux-aarch64.so.1"),
        ];
        // `lib` is mounted by itself, so it has to be a real folder.
        fs::symlink_metadata(usr.join("lib")).is_ok_and(|lib| lib.is_dir())
            && places.iter().any(|(folder, loader)| {
                usr.join("lib").join(folder).join("libc.so.6").is_file()
                    && fs::symlink_metadata(usr.join(loader)).is_ok()
            })
    }

    /// For [`Room::trees`].
    pub fn places(&self, home: &Path, source: Source) -> Vec<(PathBuf, PathBuf)> {
        let mut all = Vec::new();
        if let Some(root) = &self.root {
            all.push((root.join("usr"), "/usr".into()));
        }
        if let Some(app) = &self.app {
            all.push((app.clone(), app.clone()));
            for name in ["usr", "opt"] {
                let own = app.join("files").join(name);
                if own.is_dir() {
                    all.push((own, Path::new("/").join(name)));
                }
            }
        }
        if source == Source::Flathub {
            let flathub = home.join(FLATHUB);
            all.push((flathub.clone(), flathub));
        }
        all
    }
}

/// Where Doma keeps the apps from Flathub, below the home folder.
pub const FLATHUB: &str = ".local/share/doma/flathub";

/// The arguments, one after the other. Later ones cover earlier ones.
#[derive(Debug, Default)]
pub struct Arguments(pub Vec<OsString>);

impl Arguments {
    fn add<const N: usize>(&mut self, words: [&dyn AsRef<OsStr>; N]) {
        self.0.extend(words.map(|word| word.as_ref().to_owned()));
    }

    fn read(&mut self, from: impl AsRef<Path>, to: impl AsRef<Path>) {
        self.add([&"--ro-bind", &from.as_ref(), &to.as_ref()]);
    }

    fn write(&mut self, from: impl AsRef<Path>, to: impl AsRef<Path>) {
        self.add([&"--bind", &from.as_ref(), &to.as_ref()]);
    }

    /// The same as [`Arguments::read`] and [`Arguments::write`], if it is there.
    fn try_same(&mut self, how: &str, path: impl AsRef<Path>) {
        self.add([&how, &path.as_ref(), &path.as_ref()]);
    }

    fn link(&mut self, to: impl AsRef<Path>, at: impl AsRef<Path>) {
        self.add([&"--symlink", &to.as_ref(), &at.as_ref()]);
    }

    fn folder(&mut self, how: &str, at: impl AsRef<Path>) {
        self.add([&how, &at.as_ref()]);
    }
}

/// Everything outside that the room is made of.
pub struct Outside<'a> {
    pub room: &'a Room,
    pub system: &'a System,
    pub tree: &'a Tree,
    pub extras: &'a Extras,
    /// The app's store, put together by the first stage.
    pub store: &'a Path,
    /// Each folder of the owner that the app sees through Doma, and where. Home is the first one.
    pub files: &'a [(PathBuf, PathBuf)],
}

/// Everything but the program.
pub fn arguments(outside: &Outside) -> Vec<OsString> {
    let Outside {
        room,
        system,
        tree,
        extras,
        ..
    } = *outside;
    let mut all = Arguments::default();
    all.add([
        &"--unshare-user",
        &"--unshare-pid",
        &"--unshare-ipc",
        &"--unshare-uts",
    ]);
    all.add([&"--unshare-cgroup-try", &"--hostname", &crate::etc::HOST]);
    // The first program looks after all others, and with it the room ends.
    all.add([&"--as-pid-1", &"--die-with-parent", &"--new-session"]);

    all.read(outside.store, crate::store::STORE);
    all.folder("--proc", "/proc");
    all.folder("--dev", "/dev");
    for device in devices(room) {
        all.try_same("--dev-bind-try", device);
    }
    graphics(&mut all);
    all.read(room.folder.join("etc"), "/etc");
    for (at, to) in &system.links {
        // In `/etc`, which is a folder outside, `etc::write` has made them.
        if !at.starts_with("/etc") {
            all.link(to, at);
        }
    }
    for (from, to) in &system.folders {
        all.read(from, to);
    }
    folders_for_programs(&mut all, room, tree);

    all.add([&"--perms", &"1777", &"--tmpfs", &"/tmp"]);
    all.add([&"--perms", &"1777", &"--tmpfs", &"/var/tmp"]);
    all.link("../run", "/var/run");
    all.write(&room.own_runtime, &room.runtime);

    match outside.files {
        [] => all.write(&room.own_home, &room.home),
        files => {
            for (from, to) in files {
                all.write(from, to);
            }
            // The app's own folders with a dot are what it uses all the time. Nobody is asked about them, so nobody needs to look.
            for folder in dot_folders(&room.own_home) {
                all.write(room.own_home.join(&folder), room.home.join(&folder));
            }
        }
    }
    if room.source == Source::Flathub {
        let flathub = room.home.join(FLATHUB);
        all.add([&"--ro-bind-try", &flathub, &flathub]);
    }
    if let Some(app) = &tree.app {
        all.read(app, app);
    }

    add_binds(&mut all, &extras.binds);
    for (at, to) in &extras.links {
        all.link(to, at);
    }
    // What bubblewrap has made for all of this isn't for the app to fill.
    all.folder("--remount-ro", "/");
    all.0
}

/// A room for a download or an app from Flathub that is allowed everything. It needs one, because its programs expect another system
/// around them, but it has the owner's own folders, network and bus.
pub fn everything(outside: &Outside) -> Vec<OsString> {
    let Outside {
        room, tree, extras, ..
    } = *outside;
    let mut all = Arguments::default();
    all.add([
        &"--unshare-user",
        &"--unshare-pid",
        &"--as-pid-1",
        &"--die-with-parent",
    ]);
    all.folder("--proc", "/proc");
    all.add([&"--dev-bind", &"/dev", &"/dev"]);
    for path in [
        "/nix", "/sys", "/etc", "/tmp", "/var", "/home", "/mnt", "/media", "/srv",
    ] {
        let how = if matches!(path, "/nix" | "/sys" | "/etc") {
            "--ro-bind-try"
        } else {
            "--bind-try"
        };
        all.try_same(how, path);
    }
    // One by one, because `/run` itself belongs to root, and Doma adds a folder of its own.
    for entry in fs::read_dir("/run").into_iter().flatten().flatten() {
        match fs::read_link(entry.path()) {
            Ok(to) => all.link(to, entry.path()),
            Err(_) => all.try_same("--bind-try", entry.path()),
        }
    }
    if !room.home.starts_with("/home") {
        all.write(&room.home, &room.home);
    }
    folders_for_programs(&mut all, room, tree);
    add_binds(&mut all, &extras.binds);
    all.0
}

fn add_binds(all: &mut Arguments, binds: &[Bind]) {
    for Bind { from, to, how } in binds {
        let how = match how {
            How::Read => "--ro-bind",
            How::Write => "--bind",
            How::Device => "--dev-bind-try",
        };
        all.add([&how, from, to]);
    }
}

/// `/usr`, `/bin` and their like. For apps from nixpkgs there are only the two programs in them that everybody expects, if the app has
/// brought them.
fn folders_for_programs(all: &mut Arguments, room: &Room, tree: &Tree) {
    let Some(root) = &tree.root else {
        let program = |path: &str| {
            let mut found = room.closure.own.iter().map(|item| item.join(path));
            found.find(|path| path.exists())
        };
        for (path, at) in [("bin/sh", "/bin/sh"), ("bin/env", "/usr/bin/env")] {
            if let Some(program) = program(path) {
                all.link(program, at);
            }
        }
        return;
    };
    let files = tree.app.as_ref().map(|app| app.join("files"));
    let own = |name: &str| {
        files
            .as_ref()
            .map(|files| files.join(name))
            .filter(|own| own.is_dir())
    };
    match own("usr") {
        Some(own) => {
            all.add([&"--overlay-src", &root.join("usr"), &"--overlay-src", &own]);
            all.folder("--ro-overlay", "/usr");
            if tree.has_libc() {
                // Its loader looks here last. So what the package doesn't bring comes from the usual Linux.
                let usual = root.join("usr/lib64");
                all.add([&"--overlay-src", &usual, &"--overlay-src", &own.join("lib")]);
                all.folder("--ro-overlay", "/usr/lib");
            }
        }
        None => all.read(root.join("usr"), "/usr"),
    }
    if let Some(own) = own("opt") {
        all.read(own, "/opt");
    }
    for name in ["bin", "sbin", "lib", "lib64", "lib32", "libexec"] {
        if root.join("usr").join(name).exists() {
            all.link(Path::new("/usr").join(name), Path::new("/").join(name));
        }
    }
    // Programs from nixpkgs look for the list of libraries in the package of the C library, and not in `/etc`, where it is for all
    // others. So it shows there, too. It comes straight from the tree, because `/etc` doesn't have it for an app with its own glibc, or
    // for one that is allowed everything.
    if let Ok(settings) = fs::read_link(root.join("ld-etc")) {
        all.folder("--tmpfs", &settings);
        for name in LIBRARIES {
            all.link(root.join("etc").join(name), settings.join(name));
        }
        all.folder("--remount-ro", &settings);
    }
}

/// Where a program finds its libraries, in the `etc` of [`Tree::root`].
pub const LIBRARIES: [&str; 2] = ["ld.so.cache", "ld.so.conf"];

/// Folders of the app that go into its home as they are.
fn dot_folders(own_home: &Path) -> BTreeSet<OsString> {
    let entries = fs::read_dir(own_home).into_iter().flatten().flatten();
    let folders = entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
    let names = folders.map(|folder| folder.file_name());
    names
        .filter(|name| name.as_encoded_bytes().starts_with(b"."))
        .collect()
}

/// What draws on graphics cards, and the camera if the owner has said yes. The other half of a graphics card, `/dev/dri/card0`, is for
/// whoever has the screen, and that is the compositor.
fn devices(room: &Room) -> Vec<PathBuf> {
    let camera = room.answers.level(Kind::Camera) == Level::Yes && !room.everywhere.camera_off;
    let wanted = |name: &str| {
        name == "kfd"
            || name.starts_with("nvidia")
            || camera && (name.starts_with("video") || name.starts_with("media"))
    };
    let mut all = files_in("/dev", wanted);
    all.extend(files_in("/dev/dri", |name| name.starts_with("renderD")));
    all
}

fn files_in(folder: &str, wanted: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let names = entries.filter(|entry| entry.file_name().to_str().is_some_and(&wanted));
    let mut all: Vec<_> = names.map(|entry| entry.path()).collect();
    all.sort();
    all
}

/// Of `/sys`, what graphics drivers look at: the cards themselves, and how many processors there are. The rest says too much about
/// the computer.
fn graphics(all: &mut Arguments) {
    all.folder("--dir", "/sys");
    all.try_same("--ro-bind-try", "/sys/devices/system/cpu");
    let mut cards = BTreeSet::new();
    for node in files_in("/dev/dri", |name| name.starts_with("renderD")) {
        let Ok(about) = node.metadata() else { continue };
        let (major, minor) = (libc::major(about.rdev()), libc::minor(about.rdev()));
        let name = format!("/sys/dev/char/{major}:{minor}");
        // `/sys/devices/pci0000:00/0000:00:02.0/drm/card1`
        let Ok(place) = fs::canonicalize(&name) else {
            continue;
        };
        let Some(card) = place.parent().and_then(Path::parent) else {
            continue;
        };
        cards.insert(card.to_owned());
        all.link(&place, &name);
        if let Some(name) = place.file_name() {
            all.link(&place, Path::new("/sys/class/drm").join(name));
        }
    }
    for card in cards {
        all.read(&card, &card);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_binds_openers_and_writable_socket() {
        let mut extras = Extras::default();
        extras.read("/host/doma-outside", "/run/doma-room/programs/doma-outside");
        extras.read("/host/openers", "/run/doma-room/openers");
        extras.write("/host/open.sock", "/run/doma-room/open.sock");
        extras.read("/host/doma-outside", "/usr/bin/xdg-open");

        let mut args = Arguments::default();
        add_binds(&mut args, &extras.binds);
        let pairs: Vec<String> = args
            .0
            .as_chunks::<3>()
            .0
            .iter()
            .map(|chunk| {
                format!(
                    "{} {} {}",
                    chunk[0].to_string_lossy(),
                    chunk[1].to_string_lossy(),
                    chunk[2].to_string_lossy()
                )
            })
            .collect();
        assert_eq!(
            pairs,
            [
                "--ro-bind /host/doma-outside /run/doma-room/programs/doma-outside",
                "--ro-bind /host/openers /run/doma-room/openers",
                "--bind /host/open.sock /run/doma-room/open.sock",
                "--ro-bind /host/doma-outside /usr/bin/xdg-open",
            ]
        );
    }
}
