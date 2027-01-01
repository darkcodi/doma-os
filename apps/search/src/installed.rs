//! Which apps are installed, from their desktop files.
//!
//! The format is the [Desktop Entry Specification](https://specifications.freedesktop.org/desktop-entry-spec/latest/). A
//! thread reads the folders, and again when the kernel says that something in them has changed. On NixOS that is a link: a
//! new system is put in place by pointing `/run/current-system` elsewhere, so the links on the way are watched, too. Only they
//! are, and not the folders they are in: others write into `/run`, `/etc` and the home folder all day long.

use crate::apps::{App, Picture};
use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use rustix::fs::inotify::{self, CreateFlags, Reader, WatchFlags};
use rustix::io::Errno;
use std::collections::{BTreeMap, HashMap};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// Installing an app writes many files. This long without a change is the end of it.
const QUIET: i64 = 300_000_000;
/// No desktop file is longer than this.
const LONGEST: u64 = 1 << 20;

/// Where to look, and for whom.
#[derive(Debug, Clone, Default)]
pub struct Places {
    /// Folders with `applications/` and `icons/` in them, the most important first.
    pub data: Vec<PathBuf>,
    /// Such as `de_DE.UTF-8`.
    pub language: String,
}

impl Places {
    pub fn from_environment(get: impl Fn(&str) -> Option<OsString>) -> Places {
        let list = |name: &str| -> Vec<PathBuf> {
            get(name)
                .map(|value| {
                    std::env::split_paths(&value)
                        .filter(|path| path.is_absolute())
                        .collect()
                })
                .unwrap_or_default()
        };
        let home = get("HOME").map(PathBuf::from);
        let own = list("XDG_DATA_HOME").into_iter().next();
        let mut data: Vec<PathBuf> = own
            .or_else(|| home.map(|home| home.join(".local/share")))
            .into_iter()
            .collect();
        let shared = list("XDG_DATA_DIRS");
        if shared.is_empty() {
            data.extend(["/usr/local/share".into(), "/usr/share".into()]);
        } else {
            data.extend(shared);
        }
        let language = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|name| get(name)?.into_string().ok())
            .find(|value| !value.is_empty());
        Places {
            data,
            language: language.unwrap_or_default(),
        }
    }

    /// Every app, in no order.
    pub fn read(&self) -> Vec<App> {
        let mut found: BTreeMap<String, Option<App>> = BTreeMap::new();
        let names = names(&self.language);
        for folder in &self.data {
            let folder = folder.join("applications");
            let mut files = Vec::new();
            list(&folder, 0, &mut files);
            for path in files {
                let id = path
                    .strip_prefix(&folder)
                    .ok()
                    .and_then(|below| below.to_str()?.strip_suffix(".desktop"));
                if let Some(id) = id {
                    // The first one counts, even if it only says that the app is to be hidden.
                    let id = id.replace('/', "-");
                    found
                        .entry(id.clone())
                        .or_insert_with(|| self.entry(&id, &path, &names));
                }
            }
        }
        found.into_values().flatten().collect()
    }

    fn entry(&self, id: &str, path: &Path, names: &[String]) -> Option<App> {
        if fs::metadata(path).ok()?.len() > LONGEST {
            return None;
        }
        let bytes = fs::read(path).ok()?;
        let text = String::from_utf8_lossy(&bytes);
        let mut values: BTreeMap<&str, &str> = BTreeMap::new();
        let mut inside = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                inside = line == "[Desktop Entry]";
            } else if inside && let Some((key, value)) = line.split_once('=') {
                values.entry(key.trim_end()).or_insert(value.trim_start());
            }
        }
        let plain = |key: &str| values.get(key).copied().unwrap_or_default();
        let local = |key: &str| {
            names
                .iter()
                .find_map(|name| values.get(format!("{key}[{name}]").as_str()).copied())
                .unwrap_or(plain(key))
        };
        let lists = |key: &str| -> Vec<String> {
            local(key)
                .split(';')
                .map(unescape)
                .filter(|word| !word.is_empty())
                .collect()
        };

        let runs = !plain("Exec").is_empty() || plain("DBusActivatable") == "true";
        if plain("Type") != "Application" || !runs || plain("Hidden") == "true" {
            return None;
        }
        let name = one_line(&unescape(local("Name")));
        if name.is_empty() {
            return None;
        }
        let is_for_doma = |key: &str| plain(key).split(';').any(|desktop| desktop == "Doma");
        let elsewhere = (!plain("OnlyShowIn").is_empty() && !is_for_doma("OnlyShowIn"))
            || is_for_doma("NotShowIn");
        let mut words = lists("Keywords");
        words.insert(0, unescape(local("GenericName")));
        // People also look for the English name, and for the name of the program.
        words.push(unescape(plain("Name")));
        let exec = match plain("X-Doma-Exec") {
            "" => plain("Exec"),
            exec => exec,
        };
        words.push(program(exec));
        words.retain(|word| !word.is_empty() && *word != name);
        words.dedup();
        Some(App {
            id: id.into(),
            picture: self.picture(id, &unescape(plain("Icon"))),
            name,
            words,
            class: Some(unescape(plain("StartupWMClass"))).filter(|class| !class.is_empty()),
            hidden: elsewhere || plain("NoDisplay") == "true" || plain("Terminal") == "true",
        })
    }

    /// The app's own picture, or the one for any app.
    fn picture(&self, id: &str, icon: &str) -> Picture {
        const FOLDERS: &[&str] = &[
            "scalable", "128x128", "256x256", "64x64", "48x48", "512x512", "32x32", "24x24",
            "16x16",
        ];
        // The look has drawings for well-known apps, which go with all the others.
        for name in [icon, id] {
            let last = name
                .rsplit(['.', '/'])
                .next()
                .unwrap_or(name)
                .to_lowercase();
            if DRAWN.contains(&last.as_str()) {
                return Picture::Look(last);
            }
        }
        if icon.starts_with('/') {
            let path = PathBuf::from(icon);
            if path.is_file() {
                return Picture::File(path);
            }
        } else if !icon.is_empty() && !icon.contains('/') {
            let stem = icon
                .strip_suffix(".png")
                .or_else(|| icon.strip_suffix(".svg"))
                .unwrap_or(icon);
            for data in &self.data {
                let icons = data.join("icons/hicolor");
                let themed = FOLDERS.iter().flat_map(|size| {
                    ["svg", "png"].map(|kind| icons.join(format!("{size}/apps/{stem}.{kind}")))
                });
                let loose = ["svg", "png"].map(|kind| data.join(format!("pixmaps/{stem}.{kind}")));
                if let Some(path) = themed.chain(loose).find(|path| path.is_file()) {
                    return Picture::File(path);
                }
            }
        }
        Picture::look("app")
    }
}

/// The apps that the look has a drawing for.
const DRAWN: &[&str] = &[
    "audacity",
    "blender",
    "calibre",
    "chromium",
    "firefox",
    "firefox-aurora",
    "firefox-beta",
    "firefox-devedition",
    "firefox-developer-edition",
    "firefox-esr",
    "firefox-nightly",
    "freecad",
    "gimp",
    "godot",
    "inkscape",
    "kdenlive",
    "keepassxc",
    "krita",
    "libreoffice",
    "mpv",
    "obs",
    "signal",
    "steam",
    "telegram",
    "thunderbird",
    "vlc",
    "vscodium",
];

/// The languages to look for in a file, the closest first: `de_DE@euro` gives itself, `de_DE`, `de@euro` and `de`.
fn names(language: &str) -> Vec<String> {
    let (rest, modifier) = match language.split_once('@') {
        Some((rest, modifier)) => (rest, Some(modifier)),
        None => (language, None),
    };
    let place = rest.split('.').next().unwrap_or_default();
    let alone = place.split('_').next().unwrap_or_default();
    let mut names = Vec::new();
    for name in [place, alone] {
        if let Some(modifier) = modifier {
            names.push(format!("{name}@{modifier}"));
        }
        names.push(name.to_string());
    }
    names.retain(|name| !name.is_empty() && name != "C" && name != "POSIX");
    names.dedup();
    names
}

/// The program in an `Exec` line: `/usr/bin/env blender %f` is still Blender.
fn program(exec: &str) -> String {
    exec.split_whitespace()
        .map(|word| word.trim_matches('"'))
        .filter(|word| !word.contains('=') && !word.starts_with('-'))
        .map(|word| word.rsplit('/').next().unwrap_or(word))
        .find(|name| !matches!(*name, "env" | "sh" | "bash" | "flatpak" | "run"))
        .unwrap_or_default()
        .to_string()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn unescape(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    let mut characters = value.trim().chars();
    while let Some(c) = characters.next() {
        match (c, c == '\\') {
            (_, true) => match characters.next() {
                Some('s' | 'n' | 't' | 'r') => text.push(' '),
                Some(other) => text.push(other),
                None => {}
            },
            (c, false) if c.is_control() => {}
            (c, false) => text.push(c),
        }
    }
    text
}

fn list(folder: &Path, depth: u32, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        // Links are followed, because on NixOS every entry is one. The depth ends any circle.
        if path.extension() == Some(OsStr::new("desktop")) {
            files.push(path);
        } else if depth < 4 && path.is_dir() {
            list(&path, depth + 1, files);
        }
    }
}

/// Follows the installed apps for as long as it exists.
#[derive(Debug)]
pub struct Installed {
    end: Arc<OwnedFd>,
}

impl Installed {
    /// Reads all apps, and again after every change. `tell` gets them on a thread of its own.
    pub fn start(
        places: Places,
        tell: impl Fn(Vec<App>) + Send + 'static,
    ) -> io::Result<Installed> {
        let end = Arc::new(eventfd(0, EventfdFlags::CLOEXEC)?);
        let ended = Arc::clone(&end);
        std::thread::Builder::new()
            .name("apps".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut told = None;
                loop {
                    // Watch first and read then, so that nothing falls in between.
                    let watch = Watch::new(&places)
                        .inspect_err(|e| tracing::warn!("changes to apps can't be followed: {e}"));
                    let apps = places.read();
                    if told.as_ref() != Some(&apps) {
                        tell(apps.clone());
                        told = Some(apps);
                    }
                    match watch.and_then(|watch| watch.wait(&ended)) {
                        Ok(true) => {}
                        Ok(false) | Err(_) => return,
                    }
                }
            })?;
        Ok(Installed { end })
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        let _ = rustix::io::write(&self.end, &1u64.to_ne_bytes());
    }
}

struct Watch {
    inotify: OwnedFd,
    /// Folders in which something is missing on the way to the apps, and its names. Whatever else happens there is no news.
    missing: HashMap<i32, Vec<OsString>>,
}

impl Watch {
    fn new(places: &Places) -> io::Result<Watch> {
        let mut watch = Watch {
            inotify: inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?,
            missing: HashMap::new(),
        };
        for data in &places.data {
            watch.follow(&data.join("applications"));
        }
        Ok(watch)
    }

    /// Watches a folder, and every link on the way that could lead to another one.
    fn follow(&mut self, path: &Path) {
        let mut at = PathBuf::new();
        // Links lead to links. After this many it is a circle.
        let mut left = 40;
        let mut ahead: Vec<OsString> = path
            .components()
            .rev()
            .map(|c| c.as_os_str().to_owned())
            .collect();
        while let Some(name) = ahead.pop() {
            let next = match Path::new(&name).components().next() {
                Some(Component::ParentDir) => {
                    at.pop();
                    continue;
                }
                Some(Component::CurDir) | None => continue,
                _ => at.join(&name),
            };
            let found = fs::symlink_metadata(&next).or_else(|_| {
                self.wait_for(&at, name);
                // It may have come just now.
                fs::symlink_metadata(&next)
            });
            match found {
                Ok(meta) if meta.file_type().is_symlink() => {
                    self.link(&next);
                    left -= 1;
                    let Some(target) = fs::read_link(&next).ok().filter(|_| left > 0) else {
                        return;
                    };
                    if target.is_absolute() {
                        at = PathBuf::new();
                    }
                    let steps = target.components().rev();
                    ahead.extend(steps.map(|c| c.as_os_str().to_owned()));
                }
                Ok(_) => at = next,
                // It isn't there yet. Its folder will say when it comes.
                Err(_) => return,
            }
        }
        let files = WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVED_FROM
            | WatchFlags::MOVED_TO
            | WatchFlags::CLOSE_WRITE;
        self.add(&at, files);
    }

    /// Watches the link itself. When another one takes its place, this one is gone.
    fn link(&self, link: &Path) {
        let gone = WatchFlags::ATTRIB | WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF;
        self.add(link, gone | WatchFlags::DONT_FOLLOW);
    }

    /// Watches a folder until something with this name is there.
    fn wait_for(&mut self, folder: &Path, name: OsString) {
        if let Some(watch) = self.add(folder, WatchFlags::CREATE | WatchFlags::MOVED_TO) {
            self.missing.entry(watch).or_default().push(name);
        }
    }

    fn add(&self, path: &Path, what: WatchFlags) -> Option<i32> {
        // The store never changes.
        if path.starts_with("/nix/store") {
            return None;
        }
        inotify::add_watch(&self.inotify, path, what | WatchFlags::MASK_ADD).ok()
    }

    /// Sleeps until something has changed and settled again. `false` at the end.
    fn wait(&self, end: &OwnedFd) -> io::Result<bool> {
        let quiet = Timespec {
            tv_sec: 0,
            tv_nsec: QUIET as _,
        };
        let mut changed = false;
        loop {
            let mut both = [
                PollFd::new(&self.inotify, PollFlags::IN),
                PollFd::new(end, PollFlags::IN),
            ];
            match poll(&mut both, changed.then_some(&quiet)) {
                Ok(0) => return Ok(true),
                Ok(_) | Err(Errno::INTR) => {}
                Err(e) => return Err(e.into()),
            }
            if !both[1].revents().is_empty() {
                return Ok(false);
            }
            changed |= self.has_news();
        }
    }

    /// Whether anything that happened since the last time can have changed the apps.
    fn has_news(&self) -> bool {
        let mut news = false;
        let mut buffer = [MaybeUninit::uninit(); 4096];
        let mut reader = Reader::new(&self.inotify, &mut buffer);
        while let Ok(event) = reader.next() {
            let name = event.file_name().map(|name| name.to_bytes());
            news |= match (self.missing.get(&event.wd()), name) {
                (Some(missing), Some(name)) => missing.iter().any(|one| one.as_bytes() == name),
                _ => true,
            };
        }
        news
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn places(folders: &[&Path], language: &str) -> Places {
        Places {
            data: folders.iter().map(|f| f.to_path_buf()).collect(),
            language: language.into(),
        }
    }

    const FIREFOX: &str = "\
[Desktop Entry]
Type=Application
Name=Firefox
GenericName=Web Browser
GenericName[de]=Webbrowser
Keywords=Internet;WWW;
Exec=/bin/firefox %U
Icon=firefox

[Desktop Action new-window]
Name=New Window
Exec=firefox --new-window
";

    #[test]
    fn a_desktop_file_becomes_an_app() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "applications/firefox.desktop", FIREFOX);
        let apps = places(&[folder.path()], "de_DE.UTF-8").read();
        let [app] = &apps[..] else { panic!("{apps:?}") };
        assert_eq!((app.id.as_str(), app.name.as_str()), ("firefox", "Firefox"));
        assert_eq!(app.words, ["Webbrowser", "Internet", "WWW", "firefox"]);
        assert_eq!(app.picture, Picture::look("firefox"));
        assert!(!app.hidden);

        // Downloads route host launches through `doma-room open` and keep the inner command in `X-Doma-Exec`.
        write(
            folder.path(),
            "applications/download.claude.0123.desktop",
            "[Desktop Entry]\nType=Application\nName=Claude\nExec=doma-room open download.claude.0123 %U\nX-Doma-Exec=\"/usr/bin/env\" \"LD_LIBRARY_PATH=/usr/lib\" \"/usr/bin/claude-desktop\" %U\n",
        );
        let apps = places(&[folder.path()], "").read();
        let claude = apps
            .iter()
            .find(|app| app.id == "download.claude.0123")
            .unwrap();
        assert_eq!(claude.words, ["claude-desktop"]);
    }

    #[test]
    fn what_is_no_app_for_the_owner_stays_out_of_the_list() {
        let own = tempfile::tempdir().unwrap();
        let system = tempfile::tempdir().unwrap();
        let entry =
            |more: &str| format!("[Desktop Entry]\nType=Application\nName=X\nExec=x\n{more}");
        write(
            system.path(),
            "applications/helper.desktop",
            &entry("NoDisplay=true"),
        );
        write(
            system.path(),
            "applications/gnome.desktop",
            &entry("OnlyShowIn=GNOME;"),
        );
        write(
            system.path(),
            "applications/doma.desktop",
            &entry("OnlyShowIn=GNOME;Doma;"),
        );
        write(system.path(), "applications/removed.desktop", &entry(""));
        write(
            own.path(),
            "applications/removed.desktop",
            &entry("Hidden=true"),
        );
        write(
            system.path(),
            "applications/link.desktop",
            "[Desktop Entry]\nType=Link\nName=X\nURL=x",
        );
        write(
            system.path(),
            "applications/broken.desktop",
            "\u{0}\u{1}=[[\n=\n",
        );
        write(system.path(), "applications/kde/deep.desktop", &entry(""));
        let apps = places(&[own.path(), system.path()], "").read();
        let shown = |hidden| -> Vec<&str> {
            let apps = apps.iter().filter(|a| a.hidden == hidden);
            apps.map(|a| a.id.as_str()).collect()
        };
        assert_eq!(shown(false), ["doma", "kde-deep"]);
        assert_eq!(shown(true), ["gnome", "helper"]);
    }

    #[test]
    fn an_app_has_its_own_picture() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "icons/hicolor/48x48/apps/tool.png", "");
        write(folder.path(), "icons/hicolor/scalable/apps/tool.svg", "");
        let places = places(&[folder.path()], "");
        let scalable = folder.path().join("icons/hicolor/scalable/apps/tool.svg");
        assert_eq!(places.picture("x", "tool"), Picture::File(scalable));
        assert_eq!(places.picture("x", "../../secret"), Picture::look("app"));
        assert_eq!(places.picture("x", ""), Picture::look("app"));
        assert_eq!(
            places.picture("org.blender.Blender", ""),
            Picture::look("blender")
        );
    }

    #[test]
    fn a_new_system_is_noticed() {
        // As NixOS does it: the link to the system is replaced by another one.
        let root = tempfile::tempdir().unwrap();
        let at = |path: &str| root.path().join(path);
        write(
            root.path(),
            "one/share/applications/firefox.desktop",
            FIREFOX,
        );
        write(
            root.path(),
            "two/share/applications/firefox.desktop",
            FIREFOX,
        );
        let blender = FIREFOX.replace("Firefox", "Blender");
        write(
            root.path(),
            "two/share/applications/blender.desktop",
            &blender,
        );
        std::os::unix::fs::symlink(at("one"), at("current")).unwrap();

        let (tell, apps) = channel();
        let places = places(&[&at("current/share"), &at("own")], "");
        let installed = Installed::start(places, move |apps| {
            let _ = tell.send(apps);
        })
        .unwrap();
        let next = || apps.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(next().len(), 1);

        std::os::unix::fs::symlink(at("two"), at("next")).unwrap();
        fs::rename(at("next"), at("current")).unwrap();
        assert_eq!(next().len(), 2);

        // A folder that wasn't there before.
        let krita = FIREFOX.replace("Firefox", "Krita");
        write(root.path(), "own/applications/krita.desktop", &krita);
        assert_eq!(next().len(), 3);
        drop(installed);
        assert!(apps.recv_timeout(Duration::from_secs(20)).is_err());
    }

    /// Other programs write beside the links and beside what is missing all the time, as into `/run`.
    #[test]
    fn what_others_write_on_the_way_is_no_news() {
        let root = tempfile::tempdir().unwrap();
        let at = |path: &str| root.path().join(path);
        write(root.path(), "one/share/applications/a.desktop", FIREFOX);
        std::os::unix::fs::symlink(at("one"), at("current")).unwrap();
        let places = places(&[&at("current/share"), &at("own")], "");
        let watch = Watch::new(&places).unwrap();
        write(root.path(), "answer", "");
        fs::rename(at("answer"), at("other")).unwrap();
        fs::remove_file(at("other")).unwrap();
        assert!(!watch.has_news());

        // The kernel says it before the call returns, so nothing here has to wait.
        fs::create_dir(at("own")).unwrap();
        assert!(watch.has_news(), "what was missing");
        let watch = Watch::new(&places).unwrap();
        fs::remove_file(at("current")).unwrap();
        assert!(watch.has_news(), "the link is gone");
        let watch = Watch::new(&places).unwrap();
        std::os::unix::fs::symlink(at("one"), at("current")).unwrap();
        assert!(watch.has_news(), "the link is back");
        let watch = Watch::new(&places).unwrap();
        write(root.path(), "one/share/applications/b.desktop", FIREFOX);
        assert!(watch.has_news(), "another app");
    }

    #[test]
    fn languages_go_from_close_to_far() {
        assert_eq!(names("de_DE.UTF-8"), ["de_DE", "de"]);
        assert_eq!(
            names("de_DE@euro"),
            ["de_DE@euro", "de_DE", "de@euro", "de"]
        );
        assert_eq!(names("C"), [] as [&str; 0]);
        assert_eq!(program("env GDK=1 /usr/bin/blender %f"), "blender");
        assert_eq!(program(""), "");
    }

    #[test]
    fn the_environment_says_where_to_look() {
        let get = |name: &str| match name {
            "HOME" => Some("/home/amber".into()),
            "XDG_DATA_DIRS" => Some("/run/current-system/sw/share:relative".into()),
            "LANG" => Some("pt_PT.UTF-8".into()),
            _ => None,
        };
        let places = Places::from_environment(get);
        assert_eq!(
            places.data,
            ["/home/amber/.local/share", "/run/current-system/sw/share"].map(PathBuf::from)
        );
        assert_eq!(places.language, "pt_PT.UTF-8");
    }
}
