//! Keys that are a file of their own, and those that the finder has found somewhere in a text.

use super::{At, Beside, Cut, Left, NOTHING, Needs, Odd, Taken, odd};
use crate::outside::{Entry, Sort};
use crate::{Secret, Way, places, words};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use doma_key_finder::{Found, Sure};
use sha2::{Digest, Sha256};
use std::ops::Range;

fn found(at: &At, bytes: &[u8]) -> Vec<Found> {
    // The name alone, because a folder `tests` above it says nothing about a file that is in the list already.
    let found = doma_key_finder::find(at.name(), bytes).into_iter();
    found
        .filter(|found| !found.locked && found.sure >= Sure::Likely)
        .collect()
}

pub(super) fn ssh(at: &At, text: &str) -> Result<Taken, Odd> {
    let all = found(at, text.as_bytes());
    let [one] = &all[..] else {
        return odd(if all.is_empty() {
            NOTHING
        } else {
            "There is more than one key in the file."
        });
    };
    let around = [&text[..one.range.start], &text[one.range.end..]];
    if around.iter().any(|part| !part.trim().is_empty()) {
        return odd("There is more than a key in the file.");
    }
    let beside = at.whole().with_file_name(format!("{}.pub", at.name()));
    let key = &text[one.range.clone()];
    let entry = Entry {
        sort: Sort::Ssh,
        name: at.name().into(),
        purpose: format!("ssh:{}", number_of(&Secret::new(key))),
        user: None,
        values: vec![("key".into(), Secret::new(format!("{key}\n")))],
        public: public(key),
        note: at.note(),
    };
    let left = match at.path.starts_with(".ssh/") {
        true => Left::Gone(Beside::Public(beside)),
        false => Left::Gone(note_beside(at, "This SSH key")),
    };
    Ok(Taken {
        entries: vec![entry],
        left,
        needs: Needs::Vault(Way::Ssh),
    })
}

/// The public half stands in the file of OpenSSH as it is: `ssh-ed25519 AAAA...`.
fn public(key: &str) -> Option<String> {
    let body: String = key
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    let bytes = zeroize::Zeroizing::new(STANDARD.decode(body.trim()).ok()?);
    let mut rest = bytes.strip_prefix(b"openssh-key-v1\0")?;
    let mut part = || {
        let (long, after) = rest.split_at_checked(4)?;
        let long = u32::from_be_bytes(long.try_into().ok()?) as usize;
        let (part, after) = after.split_at_checked(long)?;
        rest = after;
        Some(part)
    };
    // The cipher, and how the passphrase is used.
    for _ in 0..3 {
        part()?;
    }
    let one = rest.strip_prefix(&[0, 0, 0, 1])?;
    let long = u32::from_be_bytes(one.get(..4)?.try_into().ok()?) as usize;
    let public = one.get(4..4 + long)?;
    let long = u32::from_be_bytes(public.get(..4)?.try_into().ok()?) as usize;
    let name = std::str::from_utf8(public.get(4..4 + long)?).ok()?;
    let is_name = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-@.".contains(&b));
    is_name.then(|| format!("{name} {}", STANDARD.encode(public)))
}

fn note_beside(at: &At, what: &str) -> Beside {
    let text = format!(
        "{what} has been in Doma Keys since {}. Open Doma Keys and look for “{}”.\n",
        words::today(),
        words::clean(at.name())
    );
    Beside::Note(
        at.whole()
            .with_file_name(format!("{} is in Doma Keys.txt", at.name())),
        text,
    )
}

/// A service key of Google in a JSON file.
pub(super) fn whole(at: &At, text: &str) -> Result<Taken, Odd> {
    if !is_google_service(text.as_bytes()) {
        return odd(NOTHING);
    }
    let entry = Entry {
        sort: Sort::File,
        name: at.name().into(),
        purpose: format!("file:{}", number_of(&Secret::new(text))),
        user: None,
        values: vec![(at.name().into(), Secret::new(text))],
        public: None,
        note: at.note(),
    };
    let left = Left::Gone(note_beside(at, "This key"));
    Ok(Taken {
        entries: vec![entry],
        left,
        needs: Needs::Nothing,
    })
}

/// `export NAME="value" # why`: the name, and where the value is, with its quotes.
fn value(text: &str, at: usize) -> Option<(&str, Range<usize>)> {
    let start = text[..at].rfind('\n').map_or(0, |at| at + 1);
    let line = &text[start..];
    let (name, _) = line.split_once('=')?;
    let from = start + name.len() + 1;
    let name = name.trim();
    let name = name.strip_prefix("export ").unwrap_or(name).trim();
    let is_name = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b));
    let rest = &text[from..];
    let from = from + rest.len() - rest.trim_start_matches([' ', '\t']).len();
    let rest = &text[from..];
    let long = match rest
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\'' | '`'))
    {
        // A private key stands in quotes over many lines.
        Some(quote) => rest[1..].find(quote)? + 2,
        None => {
            let line = rest.lines().next()?;
            let line = line.split(" #").next().unwrap_or(line);
            line.trim_end().len()
        }
    };
    (is_name && (from..from + long).contains(&at)).then_some((name, from..from + long))
}

/// A `.env`. All keys in it move together, because `doma keys run` brings all of them back together.
pub(super) fn env(at: &At, text: &str) -> Result<Taken, Odd> {
    let mut values: Vec<(String, Secret)> = Vec::new();
    let mut cuts: Vec<Cut> = Vec::new();
    for found in found(at, text.as_bytes()) {
        // Commented out, or in the middle of something that no program reads that way.
        let Some((name, range)) = value(text, found.range.start) else {
            return odd("Doma can't tell what a line in it means. Take the key out by hand.");
        };
        if cuts.iter().any(|cut| cut.range == range) {
            continue;
        }
        let own = &text[range.clone()];
        let quote = own.chars().next().filter(|c| matches!(c, '"' | '\'' | '`'));
        let inside = quote.map_or(own, |_| &own[1..own.len() - 1]);
        let inside = match quote {
            Some('"') => inside.replace("\\n", "\n").replace("\\\"", "\""),
            _ => inside.into(),
        };
        values.retain(|(old, _)| old != name);
        values.push((name.into(), Secret::new(inside)));
        cuts.push(Cut {
            range,
            name: name.into(),
        });
    }
    let entry = Entry {
        sort: Sort::Project,
        // `.env.production` has the same names with other values.
        name: match at.name() {
            ".env" => at.folder().into(),
            other => {
                let own = other.strip_prefix(".env.").unwrap_or(other);
                format!("{}.{}", at.folder(), own.trim_start_matches('.'))
            }
        },
        purpose: format!("project:{}", at.whole().display()),
        user: None,
        values,
        public: None,
        note: at.note(),
    };
    let entries = if cuts.is_empty() {
        Vec::new()
    } else {
        vec![entry]
    };
    Ok(Taken {
        entries,
        left: Left::References(text.into(), cuts),
        needs: Needs::Nothing,
    })
}

/// Takes one kind of key out of a text that nobody needs it in.
pub(super) fn notes(way: Way, at: &At, bytes: &[u8]) -> Result<Taken, Odd> {
    let is_known = places::known(at.path).is_some();
    let of_kind = |found: &Found| words::kind(found.kind) == at.what;
    let mut entries: Vec<Entry> = Vec::new();
    let mut left = Vec::new();
    let mut from = 0;
    for found in found(at, bytes).into_iter().filter(of_kind) {
        // Keys are plain letters, whatever stands around them.
        let Ok(value) = std::str::from_utf8(&bytes[found.range.clone()]).map(Secret::new) else {
            continue;
        };
        let known = entries.iter().position(|entry| entry.values[0].1 == value);
        let number = known.unwrap_or_else(|| {
            let sort = if at.what == "SSH key" {
                Sort::Ssh
            } else {
                Sort::Token
            };
            let number = entries.len() + 1;
            let name = if number == 1 {
                format!("{} from {}", at.what, at.name())
            } else {
                format!("{} {number} from {}", at.what, at.name())
            };
            let public = if sort == Sort::Ssh {
                public(value.reveal())
            } else {
                None
            };
            entries.push(Entry {
                sort,
                purpose: format!("note:{}", number_of(&value)),
                name,
                user: None,
                values: vec![("key".into(), value)],
                public,
                note: at.note(),
            });
            number - 1
        });
        left.extend_from_slice(&bytes[from..found.range.start]);
        let instead: String = match way {
            Way::Note if !is_known => format!("(in Doma Keys: {})", entries[number].name),
            _ => "***".into(),
        };
        left.extend_from_slice(instead.as_bytes());
        from = found.range.end;
    }
    left.extend_from_slice(&bytes[from..]);
    Ok(Taken {
        entries,
        left: Left::Bytes(left),
        needs: Needs::Nothing,
    })
}

/// The same key is the same entry wherever it was, and two keys are never taken for one.
fn number_of(value: &Secret) -> String {
    let sum = Sha256::digest(value.reveal().trim_end().as_bytes());
    sum[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Whether a file is a service key of Google, as its page gives it out.
pub(crate) fn is_google_service(bytes: &[u8]) -> bool {
    let has = |word: &[u8]| bytes.windows(word.len()).any(|part| part == word);
    bytes.len() <= 64 * 1024 && has(b"\"service_account\"") && has(b"\"private_key\"")
}
