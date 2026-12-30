//! Private keys that are a file of their own, or stand in one from the first line to the last.

use crate::coding::base64;
use crate::place::Place;
use crate::random::is_random;
use crate::{Hit, Kind, Sure, names};

pub const BEGIN: &str = "-----BEGIN ";
/// The same in Base64, as in the settings of Kubernetes.
pub const ENCODED: &str = "LS0tLS1CRUdJTi";
pub const PUTTY: &str = "PuTTY-User-Key-File-";

/// The longest key that anybody uses has about 13,000 letters.
const MOST: usize = 64 * 1024;

fn sure(bytes: &[u8], place: &Place, at: usize) -> Sure {
    if place.is_test_at(at) || names::is_for_test(bytes, at) {
        Sure::Unsure
    } else {
        Sure::Certain
    }
}

pub fn look(bytes: &[u8], at: usize, place: &Place) -> Option<Hit> {
    let rest = &bytes[at..bytes.len().min(at + MOST)];
    let head = rest
        .get(BEGIN.len()..)?
        .iter()
        .take(60)
        .position(|b| *b == b'-')?
        + BEGIN.len();
    let title = std::str::from_utf8(&rest[BEGIN.len()..head]).ok()?;
    if rest[..BEGIN.len()] != *BEGIN.as_bytes() || !title.contains("PRIVATE KEY") {
        return None;
    }
    let mut from = head + rest[head..].iter().take_while(|b| **b == b'-').count();
    let mut locked = title.starts_with("ENCRYPTED");
    let mut body = Vec::new();
    // Lines of the key, and before them some with a name, as in `DEK-Info: AES-128-CBC,...`.
    let is_whole = loop {
        from += around(&rest[from..]);
        let line = line(&rest[from..]);
        if line.is_empty() {
            break rest[from..].starts_with(b"-----END");
        } else if line
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        {
            body.extend_from_slice(line);
        } else if body.is_empty() && line.windows(2).any(|w| w == b": ") {
            locked |= line.windows(9).any(|w| w == b"ENCRYPTED");
        } else {
            break false;
        }
        from += line.len();
    };
    // A key without a body is a program that looks for one.
    if body.len() < 40 || !is_random(&body[body.len() / 2..]) && !is_random(&body) {
        return None;
    }
    if is_whole {
        let dashes = |from: usize| rest[from..].iter().take_while(|b| **b == b'-').count();
        from += dashes(from);
        from += rest[from..]
            .iter()
            .take(60)
            .take_while(|b| b.is_ascii_uppercase() || **b == b' ')
            .count();
        from += dashes(from);
    }
    let kind = if title.starts_with("OPENSSH") {
        locked = open_ssh_is_locked(&body);
        Kind::Ssh
    } else if title.starts_with("PGP") {
        // It doesn't say outside whether it has a passphrase, and nearly all do.
        locked = true;
        Kind::Other("PGP key")
    } else {
        Kind::PrivateKey
    };
    // The end is missing where somebody has copied only a part.
    let sure = if is_whole {
        sure(bytes, place, at)
    } else {
        Sure::Unsure
    };
    Some(Hit {
        kind,
        sure,
        locked,
        range: at..at + from,
        shape: true,
    })
}

/// How long the part is that stands around the lines of a key in a program: quotes, commas, and the two letters `\n`.
fn around(bytes: &[u8]) -> usize {
    let mut long = 0;
    while let Some(byte) = bytes.get(long) {
        long += match byte {
            b'\\'
                if bytes
                    .get(long + 1)
                    .is_some_and(|b| matches!(b, b'n' | b'r')) =>
            {
                2
            }
            b'\\' | b'"' | b'\'' | b',' | b'`' | b'#' | b'*' | b'|' => 1,
            b if b.is_ascii_whitespace() => 1,
            _ => break,
        };
    }
    long
}

/// Up to the end of the line, or to the next dashes, so that nobody can make this look at the same letters again and again.
fn line(bytes: &[u8]) -> &[u8] {
    let is_end = |at: usize| {
        matches!(bytes[at], b'\n' | b'\r' | b'\\' | b'"' | b'\'' | b'`')
            || bytes[at..].starts_with(b"--")
    };
    let long = (0..bytes.len())
        .find(|at| is_end(*at))
        .unwrap_or(bytes.len());
    bytes[..long].trim_ascii_end()
}

/// The name of the cipher is the first thing in the key, and `none` is one of them.
fn open_ssh_is_locked(body: &[u8]) -> bool {
    let start = base64(&body[..body.len().min(64)]).unwrap_or_default();
    let none = b"openssh-key-v1\0\0\0\0\x04none";
    !start.starts_with(none)
}

pub fn encoded(bytes: &[u8], at: usize, place: &Place) -> Option<Hit> {
    if at > 0 && bytes[at - 1].is_ascii_alphanumeric() {
        return None;
    }
    let rest = &bytes[at..bytes.len().min(at + MOST)];
    let long = rest
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        .count();
    let inside = base64(&rest[..long])?;
    let found = look(&inside, 0, place)?;
    Some(Hit {
        sure: found.sure.min(sure(bytes, place, at)),
        range: at..at + long,
        ..found
    })
}

pub fn putty(bytes: &[u8], at: usize, place: &Place) -> Option<Hit> {
    let rest = &bytes[at..bytes.len().min(at + MOST)];
    // Up to the next one, if there is one.
    let next = rest[1..]
        .windows(PUTTY.len())
        .position(|w| w == PUTTY.as_bytes());
    let rest = &rest[..next.map_or(rest.len(), |next| next + 1)];
    let find = |word: &[u8]| rest.windows(word.len()).position(|w| w == word);
    let locked = find(b"\nEncryption: ").is_some_and(|at| !rest[at + 13..].starts_with(b"none"));
    let mac = find(b"\nPrivate-MAC: ")?;
    let end = mac
        + 14
        + rest[mac + 14..]
            .iter()
            .take_while(|b| b.is_ascii_hexdigit())
            .count();
    Some(Hit {
        kind: Kind::Ssh,
        sure: sure(bytes, place, at),
        locked,
        range: at..at + end,
        shape: true,
    })
}
