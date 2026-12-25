//! Paths as `file://` addresses, which can hold any name. JSON alone can't: a file name doesn't have to be text.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

pub fn of(path: &Path) -> String {
    format!("file://{}", escape(path.as_os_str().as_bytes()))
}

/// The path behind an address, if it is a file on this computer.
pub fn path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = unescape(rest)?;
    (bytes.starts_with(b"/") && !bytes.contains(&0))
        .then(|| PathBuf::from(OsString::from_vec(bytes)))
}

fn escape(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for byte in bytes {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(char::from(*byte))
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn unescape(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let digit = |byte: u8| char::from(byte).to_digit(16);
            let (high, low) = (digit(bytes.next()?)?, digit(bytes.next()?)?);
            out.push(u8::try_from(high * 16 + low).ok()?);
        } else {
            out.push(byte);
        }
    }
    Some(out)
}

pub mod maybe_path {
    use super::*;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(path: &Option<PathBuf>, to: S) -> Result<S::Ok, S::Error> {
        path.as_deref().map(of).serialize(to)
    }
    /// Another kind of address, such as one on a server, is no place to begin and is left out.
    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<PathBuf>, D::Error> {
        Ok(Option::<String>::deserialize(from)?.and_then(|uri| path(&uri)))
    }
}

pub mod paths {
    use super::*;
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(paths: &[PathBuf], to: S) -> Result<S::Ok, S::Error> {
        to.collect_seq(paths.iter().map(|path| of(path)))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<PathBuf>, D::Error> {
        let uris = Vec::<String>::deserialize(from)?;
        let paths: Option<Vec<PathBuf>> = uris.iter().map(|uri| path(uri)).collect();
        paths.ok_or_else(|| D::Error::custom("not a file on this computer"))
    }
}

pub mod names {
    use super::*;
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(names: &[OsString], to: S) -> Result<S::Ok, S::Error> {
        to.collect_seq(names.iter().map(|name| escape(name.as_bytes())))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<OsString>, D::Error> {
        let names = Vec::<String>::deserialize(from)?;
        let names: Option<Vec<OsString>> = names
            .iter()
            .map(|n| unescape(n).map(OsString::from_vec))
            .collect();
        names.ok_or_else(|| D::Error::custom("not a file name"))
    }
}

/// The last part of whatever an app calls a file name: `../../.ssh/config` is `config`. `None` if nothing is left.
pub fn plain_name(name: &OsStr) -> Option<OsString> {
    let bytes = name
        .as_bytes()
        .split(|b| *b == 0)
        .next()
        .unwrap_or_default();
    let last = bytes.split(|b| *b == b'/').rfind(|part| !part.is_empty())?;
    (last != b"." && last != b"..").then(|| OsStr::from_bytes(last).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_survives_the_way_there_and_back() {
        for name in [
            &b"/home/ana/caf\xc3\xa9 100% #1?.txt"[..],
            b"/odd/\xff\xfe\n",
            b"/",
            b"/a;b&c=d",
        ] {
            let there = PathBuf::from(OsStr::from_bytes(name));
            assert_eq!(path(&of(&there)), Some(there));
        }
        assert_eq!(of(Path::new("/a b")), "file:///a%20b");
    }

    #[test]
    fn only_files_on_this_computer_have_a_path() {
        assert_eq!(path("file://localhost/a"), Some("/a".into()));
        for wrong in [
            "",
            "/a",
            "http://x/a",
            "file://server/a",
            "file:///%0",
            "file:///%zz",
            "file:///a%00b",
            "file://",
        ] {
            assert_eq!(path(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_suggested_name_never_leads_out_of_its_folder() {
        let plain = |name: &str| plain_name(OsStr::new(name)).map(|n| n.into_string().unwrap());
        assert_eq!(plain("a.txt").as_deref(), Some("a.txt"));
        assert_eq!(plain("../../.ssh/config").as_deref(), Some("config"));
        assert_eq!(plain("a/b/").as_deref(), Some("b"));
        assert_eq!(plain("a\0b").as_deref(), Some("a"));
        for nothing in ["", "/", "..", "a/..", "."] {
            assert_eq!(plain(nothing), None, "{nothing}");
        }
    }
}
