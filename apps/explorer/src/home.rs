//! The home folder, and what paths are called.

use crate::disk::drives::LOCAL_DISK;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};

/// Knows the short form of paths, which the profile, the bus and the owner use: `~/Projects`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Home(PathBuf);

impl Home {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Home(path.into())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn is_home(&self, path: &Path) -> bool {
        path == self.0
    }

    /// Whether this is the home folder or something in it.
    pub fn has(&self, path: &Path) -> bool {
        path.starts_with(&self.0)
    }

    /// Pictures, and every folder in it.
    pub fn is_picture_folder(&self, folder: &Path) -> bool {
        folder.starts_with(self.0.join("Pictures"))
    }

    /// `~/Projects/film`, or `~/` for the home folder itself. `None` outside of it, and for a name that isn't text: no
    /// profile can hold that.
    pub fn short(&self, path: &Path) -> Option<String> {
        let rest = path.strip_prefix(&self.0).ok()?.to_str()?;
        Some(format!("~/{rest}"))
    }

    /// The way back from [`Home::short`]. Accepts `~`, `~/…` and paths from the root. `None` for anything else, and for a
    /// path with `..` in it.
    pub fn long(&self, short: &str) -> Option<PathBuf> {
        let path = match short.strip_prefix('~') {
            Some("") => self.0.clone(),
            Some(rest) => self.0.join(rest.strip_prefix('/')?.trim_end_matches('/')),
            None if short.starts_with('/') => PathBuf::from(short),
            None => return None,
        };
        let climbs = path.components().any(|c| c == Component::ParentDir);
        // `components` drops double slashes, single dots and a slash at the end.
        (!climbs).then(|| path.components().collect())
    }

    /// Names a window. The same folder has the same key every time, so that its window finds its place again.
    pub fn key(&self, path: &Path) -> String {
        if self.is_home(path) {
            return "~".into();
        }
        match (self.short(path), path.to_str()) {
            (Some(short), _) => short,
            (None, Some(path)) => path.into(),
            // Not text. Two such names must not end up as the same key.
            (None, None) => {
                let mut sum = 0xcbf2_9ce4_8422_2325u64;
                for byte in path.as_os_str().as_bytes() {
                    sum = (sum ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
                }
                format!("{}#{sum:016x}", path.to_string_lossy())
            }
        }
    }

    /// The title of a folder's window.
    pub fn title(&self, path: &Path) -> String {
        if self.is_home(path) {
            return "Home".into();
        }
        match path.file_name() {
            Some(name) => shown(name),
            None => LOCAL_DISK.into(),
        }
    }

    /// The icon of a folder. Those that everybody has show what is in them.
    pub fn icon(&self, path: &Path) -> &'static str {
        if self.is_home(path) {
            return "home";
        }
        let Some(name) = path.file_name() else {
            return "storage";
        };
        match name.to_str() {
            Some(name) if path.parent() == Some(&*self.0) => icon_in_home(name),
            _ => "folder",
        }
    }

    /// Where something is, for a sentence: `Home`, `Projects`, `Projects/film`.
    pub fn whereabouts(&self, folder: &Path) -> String {
        if self.is_home(folder) {
            return "Home".into();
        }
        match folder.strip_prefix(&self.0) {
            Ok(rest) => shown(rest.as_os_str()),
            Err(_) => shown(folder.as_os_str()),
        }
    }
}

/// The icon of a folder with this name right in the home folder.
pub fn icon_in_home(name: &str) -> &'static str {
    match name {
        "Desktop" => "desktop",
        "Documents" => "documents",
        "Downloads" => "downloads",
        "Music" => "music",
        "Pictures" => "pictures",
        "Projects" => "projects",
        "Videos" => "videos",
        _ => "folder",
    }
}

/// A name as it can be shown. What isn't text, and what would break the line, becomes a visible sign.
pub fn shown(name: &OsStr) -> String {
    name.to_string_lossy()
        .chars()
        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
        .collect()
}

/// The last name in a path, for a sentence.
pub fn name_of(path: &Path) -> String {
    shown(path.file_name().unwrap_or(path.as_os_str()))
}

/// Whether `path` is `folder` or in it.
pub fn is_in(path: &Path, folder: &Path) -> bool {
    path.starts_with(folder)
}

/// Where `path` is after `from` became `to`. `None` if it isn't concerned.
pub fn follow(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() {
        to.to_owned()
    } else {
        to.join(rest)
    })
}

/// The path in the address of a file, such as `file:///home/ana/my%20notes.txt`.
pub fn from_address(address: &str) -> PathBuf {
    let text = address.strip_prefix("file://").unwrap_or(address);
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let code = after
            .get(..2)
            .and_then(|code| std::str::from_utf8(code).ok());
        match code
            .and_then(|code| u8::from_str_radix(code, 16).ok())
            .filter(|_| first == b'%')
        {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[2..];
            }
            None => {
                bytes.push(first);
                rest = after;
            }
        }
    }
    PathBuf::from(OsString::from_vec(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    fn home() -> Home {
        Home::new("/home/ana")
    }

    #[test]
    fn paths_in_the_home_folder_are_short() {
        let home = home();
        assert_eq!(
            home.short(Path::new("/home/ana/Projects")).unwrap(),
            "~/Projects"
        );
        assert_eq!(home.short(Path::new("/home/ana")).unwrap(), "~/");
        assert_eq!(home.short(Path::new("/home/anabel/x")), None);
        assert_eq!(home.key(Path::new("/home/ana")), "~");
        assert_eq!(home.key(Path::new("/home/ana/a b")), "~/a b");
        assert_eq!(
            home.key(Path::new("/run/media/ana/STICK")),
            "/run/media/ana/STICK"
        );
    }

    #[test]
    fn the_way_back_never_leaves_by_the_side_door() {
        let home = home();
        assert_eq!(home.long("~").unwrap(), Path::new("/home/ana"));
        assert_eq!(
            home.long("~/Projects/").unwrap(),
            Path::new("/home/ana/Projects")
        );
        assert_eq!(
            home.long("/run//media/./x").unwrap(),
            Path::new("/run/media/x")
        );
        assert_eq!(home.long("~/a/../../root"), None);
        assert_eq!(home.long("~root/x"), None);
        assert_eq!(home.long("Projects"), None);
    }

    #[test]
    fn names_that_arent_text_keep_apart_and_dont_break_a_line() {
        let home = home();
        let odd = |byte| home.path().join(OsString::from_vec(vec![b'a', byte]));
        assert_ne!(home.key(&odd(0xfe)), home.key(&odd(0xff)));
        assert_eq!(home.short(&odd(0xff)), None);
        assert_eq!(shown(OsStr::new("a\nb")), "a\u{fffd}b");
    }

    #[test]
    fn titles_and_places_read_well() {
        let home = home();
        assert_eq!(home.title(Path::new("/home/ana")), "Home");
        assert_eq!(home.title(Path::new("/")), "Local Disk");
        assert_eq!(home.title(Path::new("/home/ana/Projects/film")), "film");
        assert_eq!(
            home.whereabouts(Path::new("/home/ana/Projects/film")),
            "Projects/film"
        );
        assert_eq!(home.whereabouts(Path::new("/etc")), "/etc");
    }

    #[test]
    fn what_is_inside_follows() {
        let to = |path| follow(Path::new(path), Path::new("/h/a"), Path::new("/h/b"));
        assert_eq!(to("/h/a").unwrap(), Path::new("/h/b"));
        assert_eq!(to("/h/a/x/y").unwrap(), Path::new("/h/b/x/y"));
        assert_eq!(to("/h/ab"), None);
    }
}
