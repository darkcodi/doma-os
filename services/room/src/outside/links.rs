//! Links and files that an app opens in another app.
//!
//! The other app runs outside of the room with rights of its own, so this is a way out: a link carries what is written in it, and an app
//! can be made to do something by what it opens. So the owner is asked once for each pair of apps, and every time when it could start a
//! program.

use super::kinds::{self, Apps};
use crate::programs::names;
use doma_permissions::{Gate, Request, Verdict};
use rustix::fs::{Mode, OFlags, ResolveFlags};
use std::fs::File;
use std::future::Future;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Longer links don't happen by themselves.
const LONGEST: usize = 16 * 1024;
/// A file that only the room has is copied for the other app. All copies of one run together have no more than this, because they are in
/// memory.
const LARGEST: u64 = 256 * 1024 * 1024;
/// They are no addresses, or would run what is written in them.
const STRANGE: &[&str] = &[
    "javascript",
    "vbscript",
    "data",
    "blob",
    "about",
    "view-source",
    "file",
    "x-scheme-handler",
];

pub type Opening = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;
/// Starts an app outside of the room, or shows it: its ID, what to open, and the token for the compositor.
pub type Opener = Arc<dyn Fn(String, Vec<String>, String) -> Opening + Send + Sync>;

pub struct Links {
    /// The app in this room: its ID, and what people call it.
    pub app: String,
    pub name: String,
    pub gate: Arc<dyn Gate>,
    pub apps: Arc<dyn Apps>,
    pub open: Opener,
    /// Folders in the room, and where they are outside.
    pub places: Vec<(PathBuf, PathBuf)>,
    /// The owner's home, and the app's own, which it sees together at the first path. No other app sees what is in the second one.
    pub home: PathBuf,
    pub own_home: PathBuf,
    /// Where copies go for other apps. They stay until the owner signs out.
    pub copies: PathBuf,
    /// How much was copied until now.
    pub copied: AtomicU64,
    /// The app is allowed everything and sees the owner's own folders instead of an isolated home.
    pub everything: bool,
}

/// What an app wants to open.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Nothing,
    /// The scheme in lower case, and the whole address.
    Link(String, String),
    File(PathBuf),
}

impl Target {
    fn read(target: &str, folder: &str) -> Result<Target, String> {
        if target.is_empty() {
            return Ok(Target::Nothing);
        }
        if target.starts_with('-') {
            return Err("An address can't begin with \"-\".".into());
        }
        if target.len() > LONGEST || target.chars().any(char::is_control) {
            return Err("This isn't an address that can be opened.".into());
        }
        let Some((scheme, rest)) = scheme(target) else {
            return Ok(Target::File(Path::new(folder).join(target)));
        };
        if scheme == "file" {
            let path = match rest.strip_prefix("//") {
                Some(rest) => {
                    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
                    if !host.is_empty() && host != "localhost" {
                        return Err("This file is on another computer.".into());
                    }
                    path
                }
                None => rest,
            };
            let path = path.split(['?', '#']).next().unwrap_or_default();
            let path = decode(path).ok_or("The address of this file is damaged.")?;
            return match path.starts_with('/') && !path.chars().any(char::is_control) {
                true => Ok(Target::File(path.into())),
                false => Err("The address of this file is damaged.".into()),
            };
        }
        if STRANGE.contains(&scheme.as_str()) || target.contains(char::is_whitespace) {
            return Err(format!(
                "Links that begin with \"{scheme}:\" can't be opened."
            ));
        }
        Ok(Target::Link(scheme, target.into()))
    }
}

fn scheme(target: &str) -> Option<(String, &str)> {
    let (scheme, rest) = target.split_once(':')?;
    let is_scheme = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.len() <= 64
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
    is_scheme.then(|| (scheme.to_ascii_lowercase(), rest))
}

fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let mut digit = || (rest.next()? as char).to_digit(16);
        bytes.push((digit()? * 16 + digit()?) as u8);
    }
    String::from_utf8(bytes).ok()
}

/// A file as the room sees it, and as others do.
struct Shown {
    real: PathBuf,
    /// `None`: only the room has it.
    outside: Option<PathBuf>,
    file: File,
    kinds: Vec<String>,
    is_program: bool,
    is_folder: bool,
}

impl Links {
    /// Opens it if the owner agrees. The error is one sentence for people. `with` is the ID of an app, or empty for the usual one.
    /// `root` is what the caller sees as `/`, and `room` what the room itself does. An app can make a view of its own.
    pub async fn open(
        self: Arc<Self>,
        with: &str,
        folder: &str,
        target: &str,
        token: &str,
        root: Option<Arc<OwnedFd>>,
        room: Option<Arc<OwnedFd>>,
    ) -> Result<(), String> {
        let target = Target::read(target, folder)?;
        let mut file = None;
        let (what, kinds, is_program) = match target {
            Target::Nothing if with.is_empty() => return Err("There is nothing to open.".into()),
            Target::Nothing => (String::new(), Vec::new(), false),
            Target::Link(scheme, link) => {
                let mut kinds = vec![format!("x-scheme-handler/{scheme}")];
                if scheme == "http" {
                    kinds.push(doma_bus::handler::WEB.into());
                }
                (link, kinds, false)
            }
            Target::File(path) => {
                let root = root.ok_or("The files of this app can't be seen from outside.")?;
                let links = self.clone();
                // Reading there can be a question of its own, which waits.
                let shown =
                    tokio::task::spawn_blocking(move || links.show(&path, &root, room.as_deref()));
                let shown = shown.await.map_err(|e| e.to_string())??;
                let path = written(&shown.real)?;
                let found = (path, shown.kinds.clone(), shown.is_program);
                file = Some(shown);
                found
            }
        };
        let app = match with {
            "" => kinds.iter().find_map(|kind| self.apps.find(kind)),
            app => Some(app.strip_suffix(".desktop").unwrap_or(app).to_owned()),
        };
        let app = app.filter(|app| is_id(app));
        let Some((app, about)) = app
            .and_then(|app| Some((self.apps.about(&app)?, app)))
            .map(|(about, app)| (app, about))
        else {
            return Err(match kinds.first() {
                Some(kind) => format!("No app opens this kind of link or file ({kind})."),
                None => "There is no such app.".into(),
            });
        };
        if !self.everything {
            // A handler can also be named explicitly with gtk-launch. A grant to
            // open a web link must not let an app address Firefox's internals.
            if crate::keys::BROWSERS.contains(&app.as_str())
                && let Some(scheme) = kinds
                    .first()
                    .and_then(|k| k.strip_prefix("x-scheme-handler/"))
                && !matches!(scheme, "http" | "https")
            {
                return Err(format!(
                    "Links that begin with \"{scheme}:\" can't be opened."
                ));
            }
            // That it opens there says little: a folder does without a question, because most apps never look into it. And an app can put
            // a file of its own over one of the owner's in its view, but the other app gets that of the owner.
            if let Some(shown) = file.as_ref().filter(|shown| self.is_the_owners(shown)) {
                let path = doma_permissions::written(&shown.real, &self.home);
                let request = Request::File {
                    path: path.unwrap_or_else(|| "/".into()),
                    is_folder: shown.is_folder,
                    change: false,
                };
                if self.gate.may(request).await != Verdict::Yes {
                    return Err(format!("{} may not read {what}.", self.name));
                }
            }
            if app == self.app {
                // In a new window or tab. That is nothing new for it, except that whoever opens a file with an app lets it change that file.
                // An app that may only read one would allow itself more this way.
                let real = file.as_ref().and_then(|shown| shown.outside.as_deref());
                if let Some(real) = real.filter(|real| !self.may_change(real)) {
                    let name = real.file_name().unwrap_or(real.as_os_str());
                    return Err(format!(
                        "{} may not change {}, so it can't open it by itself.",
                        self.name,
                        name.display()
                    ));
                }
            } else {
                let could_start = about.is_terminal || is_program;
                let request = Request::Open {
                    // The answer for one command or script says nothing about the next one.
                    with: match could_start {
                        true => format!("{app}:{}", names::clean(&what)),
                        false => app.clone(),
                    },
                    name: names::clean(&about.name),
                    target: names::short(&what, 2000),
                };
                let verdict = self.gate.may(request).await;
                if verdict != Verdict::Yes {
                    return Err(format!("{} may not open {}.", self.name, about.name));
                }
            }
        }
        let what = match file {
            // The app itself finds it where it is. As a path, it would be a file that the owner opens with this app, and that is a right
            // to change it. Nobody takes an address for that.
            Some(shown) if app == self.app => address(&shown.real),
            Some(shown) => {
                let links = self.clone();
                // Only now, so that nobody fills the memory without a yes.
                let place = tokio::task::spawn_blocking(move || links.for_others(shown));
                written(&place.await.map_err(|e| e.to_string())??)?
            }
            _ => what,
        };
        let files = Vec::from_iter(Some(what).filter(|what| !what.is_empty()));
        (self.open)(app, files, token.to_owned()).await
    }

    /// Whether the app has every right already that it gets with a file of the owner that is opened with it. What is in the store belongs
    /// to nobody.
    fn may_change(&self, file: &Path) -> bool {
        let Some(path) = doma_permissions::written(file, &self.home) else {
            return false;
        };
        let request = Request::File {
            path,
            is_folder: false,
            change: true,
        };
        file.starts_with("/nix/store") || self.gate.peek(&request) == Verdict::Yes
    }

    /// Looks at a file with the rights of the app, and finds it outside of the room.
    fn show(&self, path: &Path, root: &OwnedFd, room: Option<&OwnedFd>) -> Result<Shown, String> {
        let missing = |e: io::Error| match e.kind() {
            io::ErrorKind::NotFound => format!("{} isn't there.", path.display()),
            _ => format!("{} may not read {}.", self.name, path.display()),
        };
        let open = |flags| {
            let flags = flags | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY;
            let resolve = ResolveFlags::IN_ROOT | ResolveFlags::NO_MAGICLINKS;
            rustix::fs::openat2(root, path, flags, Mode::empty(), resolve)
        };
        let file = open(OFlags::RDONLY).map_err(|e| missing(e.into()))?;
        let mut file = File::from(file);
        let about = file.metadata().map_err(missing)?;
        if !about.is_file() && !about.is_dir() {
            return Err(format!("{} is no file and no folder.", path.display()));
        }
        // Without links. A file that is gone already has no name.
        let real = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()));
        let real = real.map_err(missing)?;
        let kinds = kinds::of(self.apps.as_ref(), &real, &mut file);
        // In a view of its own, the caller can have something else at this place. Then only it has that.
        let outside = self
            .outside(&real, &about)
            .filter(|_| room.is_none_or(|room| is_at(room, &real, &about)));
        if outside.is_none() && about.is_dir() {
            return Err("This folder is only there for the app itself.".into());
        }
        Ok(Shown {
            is_program: kinds::is_program(&kinds, &real, &about),
            is_folder: about.is_dir(),
            real,
            outside,
            file,
            kinds,
        })
    }

    fn is_the_owners(&self, shown: &Shown) -> bool {
        let places = ["/run/media", "/media", "/mnt"].map(Path::new);
        shown.is_folder
            || shown.outside.is_some()
                && (shown.real.starts_with(&self.home)
                    || places.iter().any(|place| shown.real.starts_with(place)))
    }

    /// Where another app finds this file.
    fn for_others(&self, shown: Shown) -> Result<PathBuf, String> {
        let Shown {
            real,
            outside,
            mut file,
            ..
        } = shown;
        match outside {
            Some(outside) => Ok(outside),
            None => self
                .copy(&real, &mut file)
                .map_err(|e| format!("{} can't be given to another app: {e}.", real.display())),
        }
    }

    /// Where a path of the room is outside, if others can open it there. `None`: only the room has it.
    fn outside(&self, real: &Path, about: &std::fs::Metadata) -> Option<PathBuf> {
        if self.everything {
            use std::os::unix::fs::MetadataExt;
            let there = std::fs::metadata(real).ok()?;
            return ((there.dev(), there.ino()) == (about.dev(), about.ino()))
                .then(|| real.to_owned());
        }
        let place = match real.strip_prefix(&self.home) {
            Ok(rest) => {
                let hidden = matches!(rest.components().next(), Some(Component::Normal(name)) if name.to_string_lossy().starts_with('.'));
                if hidden || self.own_home.join(rest).symlink_metadata().is_ok() {
                    return None;
                }
                real.to_owned()
            }
            Err(_) => {
                let fits = self
                    .places
                    .iter()
                    .filter(|(inside, _)| real.starts_with(inside));
                let (inside, outside) = fits.max_by_key(|(inside, _)| inside.as_os_str().len())?;
                outside.join(real.strip_prefix(inside).ok()?)
            }
        };
        // A link in there would lead another app to something that this one may not read.
        (place.canonicalize().ok()? == place).then_some(place)
    }

    fn copy(&self, real: &Path, file: &mut File) -> io::Result<PathBuf> {
        use std::io::{Read, Seek};
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let size = file.metadata()?.len();
        let before = self.copied.fetch_add(size, Ordering::Relaxed);
        if before.saturating_add(size) > LARGEST {
            self.copied.fetch_sub(size, Ordering::Relaxed);
            return Err(io::Error::other("it is too large"));
        }
        std::fs::create_dir_all(&self.copies)?;
        let mut folder = None;
        for n in 0..10_000 {
            let place = self.copies.join(format!("{}-{n}", std::process::id()));
            match std::fs::DirBuilder::new().mode(0o700).create(&place) {
                Ok(()) => {
                    folder = Some(place);
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        let folder = folder.ok_or_else(|| io::Error::other("there are too many already"))?;
        let copy = folder.join(real.file_name().unwrap_or("file".as_ref()));
        let mut options = File::options();
        let mut to = options
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&copy)?;
        file.rewind()?;
        io::copy(&mut file.take(size), &mut to)?;
        Ok(copy)
    }
}

/// Whether this very file is at this place in there.
fn is_at(root: &OwnedFd, path: &Path, about: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    let flags = OFlags::PATH | OFlags::CLOEXEC;
    let resolve = ResolveFlags::IN_ROOT | ResolveFlags::NO_SYMLINKS;
    let there = rustix::fs::openat2(root, path, flags, Mode::empty(), resolve);
    let there = there
        .map(File::from)
        .ok()
        .and_then(|file| file.metadata().ok());
    there.is_some_and(|there| (there.dev(), there.ino()) == (about.dev(), about.ino()))
}

fn address(path: &Path) -> String {
    let mut address = String::from("file://");
    for byte in path.as_os_str().as_encoded_bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                address.push(char::from(*byte));
            }
            _ => address.push_str(&format!("%{byte:02X}")),
        }
    }
    address
}

fn written(path: &Path) -> Result<String, String> {
    let path = path.to_str().map(str::to_owned);
    path.ok_or_else(|| "The name of this file isn't written in UTF-8.".into())
}

fn is_id(app: &str) -> bool {
    app.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && app.len() < 200
        && app
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strange_addresses_are_refused() {
        let read = |target: &str| Target::read(target, "/home/me");
        let link = |scheme: &str, all: &str| Ok(Target::Link(scheme.into(), all.into()));
        assert_eq!(
            read("https://a.example/x?y"),
            link("https", "https://a.example/x?y")
        );
        assert_eq!(
            read("MAILTO:a@b.example"),
            link("mailto", "MAILTO:a@b.example")
        );
        let file = |path: &str| Ok(Target::File(path.into()));
        assert_eq!(read("a b.png"), file("/home/me/a b.png"));
        assert_eq!(read("/tmp/x"), file("/tmp/x"));
        assert_eq!(read("file:///tmp/a%20b"), file("/tmp/a b"));
        assert_eq!(read("file://localhost/x#y"), file("/x"));
        assert_eq!(read("1:2"), file("/home/me/1:2"));
        for wrong in [
            "--help",
            "-x",
            "javascript:alert(1)",
            "data:text/html,x",
            "DATA:x",
            "file://other/x",
            "file:x",
            "file:///a%0ab",
            "file:///a%zz",
            "file:///a%ff",
            "https://a.example/\nx",
            "https://a.example/ --x",
        ] {
            assert!(read(wrong).is_err(), "{wrong:?}");
        }
        assert!(read(&format!("https://{}", "x".repeat(20_000))).is_err());
        assert!(is_id("org.gimp.GIMP") && !is_id("-x") && !is_id("../x") && !is_id(""));
    }
}
