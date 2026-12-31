//! Keys that are a file of their own, and those that the finder has found somewhere in a text.

use super::{At, Beside, Left, NOTHING, Needs, Odd, Taken, odd};
use crate::outside::{Entry, Sort};
use crate::{Secret, Way, places, words};
use doma_key_finder::{Found, Sure};
use sha2::{Digest, Sha256};

fn found(at: &At, bytes: &[u8]) -> Vec<Found> {
    // The name alone, because a folder `tests` above it says nothing about a file that is in the list already.
    let found = doma_key_finder::find(at.name(), bytes).into_iter();
    found
        .filter(|found| !found.locked && found.sure >= Sure::Likely)
        .collect()
}

/// A private key outside of `~/.ssh`, where no program looks for it.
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
    let key = &text[one.range.clone()];
    let entry = Entry {
        sort: Sort::Ssh,
        name: at.name().into(),
        purpose: format!("ssh:{}", number_of(&Secret::new(key))),
        user: None,
        values: vec![("key".into(), Secret::new(format!("{key}\n")))],
        note: at.note(),
        was_in: at.short(),
    };
    let left = Left::Gone(note_beside(at, "This SSH key"));
    Ok(Taken {
        entries: vec![entry],
        left,
        needs: Needs::Nothing,
    })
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
        note: at.note(),
        was_in: at.short(),
    };
    let left = Left::Gone(note_beside(at, "This key"));
    Ok(Taken {
        entries: vec![entry],
        left,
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
            entries.push(Entry {
                sort,
                purpose: format!("note:{}", number_of(&value)),
                name,
                user: None,
                values: vec![("key".into(), value)],
                note: at.note(),
                was_in: String::new(),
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
