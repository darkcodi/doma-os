//! Paths in a home folder. They come from a list the owner can edit, so nothing about them is taken for granted.

use crate::error::{Error, Result};
use std::fmt;

/// The longest path the kernel takes in one go.
const LONGEST: usize = 4096;
const LONGEST_NAME: usize = 255;

/// A path inside the caller's home folder, such as `~/Projects/film`. Holds the part after `~/`, which is empty for
/// the home folder itself.
///
/// The text alone says nothing about links on the disk. [`crate::disk::open`] checks those while it opens the path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HomePath(String);

impl HomePath {
    /// Takes `~/…` without `..`, `.`, empty names and control characters. One `/` at the end is dropped.
    pub fn parse(text: &str) -> Result<Self> {
        let shown = || shorten(text);
        let Some(rest) = text.strip_prefix("~/") else {
            return Err(Error::refused(format!(
                "{} isn't in your home folder. Its path has to start with ~/.",
                shown()
            )));
        };
        if text.len() > LONGEST {
            return Err(Error::refused(format!("The path {} is too long.", shown())));
        }
        if rest.is_empty() {
            return Ok(HomePath(String::new()));
        }
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        for name in rest.split('/') {
            let problem = match name {
                "" => "has two slashes in a row",
                "." | ".." => "has a part that is only dots. Write out the whole path",
                n if n.len() > LONGEST_NAME => "has a name that is too long",
                n if n.chars().any(char::is_control) => "has a control character in it",
                _ => continue,
            };
            return Err(Error::refused(format!("{} {problem}.", shown())));
        }
        Ok(HomePath(rest.to_string()))
    }

    /// The part after `~/`. Empty for the home folder itself.
    pub fn relative(&self) -> &str {
        &self.0
    }

    /// Whether this is the home folder itself.
    pub fn is_home(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `other` is this folder or something in it. Whole names match, never beginnings of names.
    pub fn covers(&self, other: &HomePath) -> bool {
        self == other || self.below(other).is_some()
    }

    /// The path from this folder to `other`, if `other` is somewhere below it.
    pub fn below<'a>(&self, other: &'a HomePath) -> Option<&'a str> {
        if self.0.is_empty() {
            return (!other.0.is_empty()).then_some(other.0.as_str());
        }
        other.0.strip_prefix(&self.0)?.strip_prefix('/')
    }

    /// The folder it is in, and its name. `None` for the home folder.
    pub fn split(&self) -> Option<(HomePath, &str)> {
        if self.0.is_empty() {
            return None;
        }
        Some(match self.0.rsplit_once('/') {
            Some((folder, name)) => (HomePath(folder.to_string()), name),
            None => (HomePath(String::new()), &self.0),
        })
    }
}

impl fmt::Display for HomePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "~/{}", self.0)
    }
}

/// Text from outside, cut so that an error stays readable.
fn shorten(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
        .take(80)
        .collect();
    if clean.is_empty() {
        "An empty path".to_string()
    } else if text.chars().count() > 80 {
        format!("{clean}…")
    } else {
        clean
    }
}

/// A path below a folder as bytes, because file names don't have to be text. Used inside a move.
pub type Rel = Vec<u8>;

/// `folder/name`, or `name` at the top.
pub fn join(folder: &[u8], name: &[u8]) -> Rel {
    if folder.is_empty() {
        return name.to_vec();
    }
    let mut path = Vec::with_capacity(folder.len() + 1 + name.len());
    path.extend_from_slice(folder);
    path.push(b'/');
    path.extend_from_slice(name);
    path
}

/// The folder and the name. The folder is empty for something at the top.
pub fn split(path: &[u8]) -> (&[u8], &[u8]) {
    match path.iter().rposition(|b| *b == b'/') {
        Some(at) => (&path[..at], &path[at + 1..]),
        None => (&[], path),
    }
}

/// Writes any bytes as text without line breaks, `/` kept: `%` and two hex digits for what isn't plain.
pub fn encode(path: &[u8]) -> String {
    let mut text = String::with_capacity(path.len());
    for &b in path {
        if b.is_ascii_graphic() && b != b'%' {
            text.push(b as char);
        } else {
            text.push_str(&format!("%{b:02X}"));
        }
    }
    text
}

/// Reads what [`encode`] wrote. `None` if it is something else.
pub fn decode(text: &str) -> Option<Rel> {
    let mut path = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        match b {
            b'%' => {
                let high = (bytes.next()? as char).to_digit(16)?;
                let low = (bytes.next()? as char).to_digit(16)?;
                path.push((high * 16 + low) as u8);
            }
            b if b.is_ascii_graphic() => path.push(b),
            _ => return None,
        }
    }
    Some(path)
}

/// Whether every part of a decoded path is a plain name.
pub fn is_plain(path: &[u8]) -> bool {
    !path.is_empty()
        && path.len() <= LONGEST
        && path.split(|b| *b == b'/').all(|name| {
            !name.is_empty()
                && name != b"."
                && name != b".."
                && name.len() <= LONGEST_NAME
                && !name.contains(&0)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> HomePath {
        HomePath::parse(text).unwrap()
    }

    #[test]
    fn takes_paths_below_home() {
        assert_eq!(path("~/Sample").relative(), "Sample");
        assert_eq!(path("~/Sample/").to_string(), "~/Sample");
        assert_eq!(path("~/.local/share").relative(), ".local/share");
        assert_eq!(path("~/Büro und Garten").relative(), "Büro und Garten");
        assert!(path("~/").is_home());
    }

    #[test]
    fn refuses_everything_else() {
        let long_name = format!("~/{}", "a".repeat(256));
        let long_path = format!("~/{}", "abc/".repeat(2000));
        for text in [
            "",
            "~",
            "/",
            "/etc",
            "/home/amber/Sample",
            "Sample",
            "~root/x",
            "~//",
            "~//etc",
            "~/a//b",
            "~/..",
            "~/.",
            "~/a/../../root",
            "~/a/..",
            "~/./a",
            "~/a\0b",
            "~/a\nb",
            "~/\u{1b}[2J",
            &long_name,
            &long_path,
        ] {
            let e = HomePath::parse(text).unwrap_err();
            assert_eq!(e.code, crate::error::Code::Refused, "{text:?}");
            assert!(!e.message.contains(char::is_control), "{text:?}");
            assert!(e.message.len() < 600, "{text:?}");
        }
    }

    #[test]
    fn whole_names_match() {
        assert!(path("~/Sample").covers(&path("~/Sample")));
        assert!(path("~/Sample").covers(&path("~/Sample/Projects")));
        assert!(!path("~/Samp").covers(&path("~/Sample")));
        assert!(!path("~/Sample/Projects").covers(&path("~/Sample")));
        assert!(path("~/").covers(&path("~/Sample")));
        assert_eq!(
            path("~/Sample").below(&path("~/Sample/Projects/a")),
            Some("Projects/a")
        );
        assert_eq!(path("~/Sample").below(&path("~/Sample")), None);
        assert_eq!(path("~/").below(&path("~/")), None);
    }

    #[test]
    fn splits() {
        let p = path("~/a/b");
        let (folder, name) = p.split().unwrap();
        assert_eq!((folder.to_string().as_str(), name), ("~/a", "b"));
        let p = path("~/a");
        assert!(p.split().unwrap().0.is_home());
        assert!(path("~/").split().is_none());
    }

    #[test]
    fn any_name_survives_encoding() {
        let odd = b"with space/\xff\xfe\n%41/\xc3\xa4".to_vec();
        let text = encode(&odd);
        assert!(text.is_ascii() && !text.contains(' ') && !text.contains('\n'));
        assert_eq!(decode(&text).unwrap(), odd);
        assert!(decode("%4").is_none());
        assert!(decode("%zz").is_none());
        assert!(decode("a b").is_none());
        // `%+4` would be taken by a careless number parser.
        assert!(decode("%+4").is_none());
    }

    #[test]
    fn decoded_paths_are_checked_again() {
        assert!(is_plain(b"a/b"));
        for bad in [
            &b""[..],
            b"/a",
            b"a/",
            b"a//b",
            b"..",
            b"a/../b",
            b"a/.",
            b"a\0",
        ] {
            assert!(!is_plain(bad), "{bad:?}");
        }
    }
}
