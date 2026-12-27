//! The kernel's messages from the journal of systemd. Most kernels show their own log only to root, but the journal has a copy,
//! and whoever may administer the computer may read that.
//!
//! Only as much of the [format](https://systemd.io/JOURNAL_FILE_FORMAT/) as this needs: a table leads from
//! `_TRANSPORT=kernel` to a list of all messages from there. Every number in the file may be wrong, because the computer can
//! have stopped at any moment.

use crate::files::Files;
use std::collections::BTreeMap;
use std::fs::File;
use std::hash::Hasher;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;

/// Far more than a kernel says in a day, and little enough to read at once.
const MOST: usize = 200_000;
/// The longest message that is worth reading. Longer ones are packed anyway.
const LONGEST: u64 = 2048;

const KEYED: u32 = 4;
/// Places in the file are written with 4 bytes and not with 8.
const COMPACT: u32 = 16;

pub(super) fn messages(files: &Files) -> Option<String> {
    let boot = files
        .read("proc/sys/kernel/random/boot_id")?
        .replace('-', "");
    let boot = u128::from_str_radix(&boot, 16).ok()?.to_be_bytes();
    let started = files.read("proc/stat").unwrap_or_default();
    let started = started.lines().find_map(|line| line.strip_prefix("btime "));
    let started: i64 = started.and_then(|time| time.parse().ok()).unwrap_or(0);
    let mut found = BTreeMap::new();
    let mut may_read = false;
    for folder in ["var/log/journal", "run/log/journal"] {
        for machine in files.names(folder) {
            let at = format!("{folder}/{machine}");
            for name in files.names(&at) {
                let path = files.path(format!("{at}/{name}"));
                let is_new = path.metadata().is_ok_and(|about| about.mtime() >= started);
                if !name.starts_with("system") || !name.ends_with(".journal") || !is_new {
                    continue;
                }
                if let Some(journal) = Journal::open(&path) {
                    may_read = true;
                    journal.read(boot, &mut found);
                }
            }
        }
    }
    let lines = found.into_values().map(|line| line + "\n");
    may_read.then(|| lines.collect())
}

struct Journal {
    file: File,
    length: u64,
    is_compact: bool,
    /// For the table.
    key: [u64; 2],
    /// Where the table is, and how many places it has.
    table: (u64, u64),
}

/// Something in the file.
struct Object {
    at: u64,
    size: u64,
}

impl Journal {
    fn open(path: &Path) -> Option<Journal> {
        let file = File::open(path).ok()?;
        let mut head = [0; 136];
        file.read_exact_at(&mut head, 0).ok()?;
        let number =
            |at: usize| u64::from_le_bytes(head[at..at + 8].try_into().unwrap_or_default());
        let flags = u32::from_le_bytes(head[12..16].try_into().unwrap_or_default());
        // Without a key, it was written by a systemd from before 2020.
        (head.starts_with(b"LPKSHHRH") && flags & KEYED != 0).then(|| Journal {
            is_compact: flags & COMPACT != 0,
            key: [number(24), number(32)],
            table: (number(104), number(112) / 16),
            length: file.metadata().map_or(0, |about| about.len()),
            file,
        })
    }

    fn bytes<const N: usize>(&self, at: u64) -> Option<[u8; N]> {
        let mut bytes = [0; N];
        self.file.read_exact_at(&mut bytes, at).ok()?;
        Some(bytes)
    }

    fn number(&self, at: u64) -> Option<u64> {
        self.bytes(at).map(u64::from_le_bytes)
    }

    /// The object at this place, if it is one of this sort.
    fn object(&self, at: u64, sort: u8) -> Option<Object> {
        let head: [u8; 16] = self.bytes(at).filter(|_| at != 0)?;
        let size = u64::from_le_bytes(head[8..].try_into().ok()?);
        // What a number says can't be more than there is.
        let size = size.min(self.length.saturating_sub(at));
        (head[0] == sort && size >= 16).then_some(Object { at, size })
    }

    /// What is in an object with a name and a value. `None` if it is packed or too long.
    fn data(&self, at: u64) -> Option<Vec<u8>> {
        let object = self.object(at, 1)?;
        let start = if self.is_compact { 72 } else { 64 };
        let length = object
            .size
            .checked_sub(start)
            .filter(|length| *length <= LONGEST)?;
        let [_, packed] = self.bytes(at)?;
        let mut bytes = vec![0; length as usize];
        self.file.read_exact_at(&mut bytes, at + start).ok()?;
        (packed == 0).then_some(bytes)
    }

    /// The object with this name and value, by the table.
    fn find(&self, wanted: &[u8]) -> Option<u64> {
        // The kernel of Rust has the same function for its maps, but no name for it that stays.
        #[allow(deprecated)]
        let mut hash = std::hash::SipHasher::new_with_keys(self.key[0], self.key[1]);
        hash.write(wanted);
        let place = hash.finish().checked_rem(self.table.1)?;
        let mut at = self.number(self.table.0.checked_add(place.checked_mul(16)?)?)?;
        for _ in 0..1000 {
            if self.data(at).as_deref() == Some(wanted) {
                return Some(at);
            }
            // The next one with the same place.
            at = self.object(at, 1).and_then(|_| self.number(at + 24))?;
        }
        None
    }

    /// The places in a list, 4 or 8 bytes for each, or 16 with a number behind each.
    fn places(&self, at: u64, end: u64, step: usize) -> Vec<u64> {
        let length = end.saturating_sub(at).min(8 << 20) as usize;
        let mut bytes = vec![0; length];
        if self.file.read_exact_at(&mut bytes, at).is_err() {
            return Vec::new();
        }
        let width = step.min(8);
        let place = |bytes: &[u8]| {
            let mut number = [0; 8];
            number[..width].copy_from_slice(&bytes[..width]);
            u64::from_le_bytes(number)
        };
        bytes.chunks_exact(step).map(place).collect()
    }

    /// Adds what the kernel said since this start of the computer, by the time.
    fn read(&self, boot: [u8; 16], found: &mut BTreeMap<(u64, u64), String>) {
        let Some(kernel) = self.find(b"_TRANSPORT=kernel") else {
            return;
        };
        let mut entries: Vec<u64> = self.number(kernel + 40).into_iter().collect();
        let mut list = self.number(kernel + 48).unwrap_or(0);
        while let Some(object) = self.object(list, 6).filter(|_| entries.len() < MOST) {
            let step = if self.is_compact { 4 } else { 8 };
            entries.extend(self.places(object.at + 24, object.at + object.size, step));
            // Each one is behind the last one, so this comes to an end.
            let next = self.number(object.at + 16).unwrap_or(0);
            list = if next > list { next } else { 0 };
        }
        for at in entries {
            let Some(entry) = self.object(at, 3) else {
                continue;
            };
            if self.bytes(at + 40) != Some(boot) {
                continue;
            }
            let step = if self.is_compact { 4 } else { 16 };
            let items = self.places(at + 64, at + entry.size, step);
            let message = items.into_iter().find_map(|item| {
                let data = self.data(item)?;
                let text = data.strip_prefix(b"MESSAGE=")?;
                Some(String::from_utf8_lossy(text).replace('\n', " "))
            });
            if let (Some(time), Some(message)) = (self.number(at + 32), message) {
                found.insert((time, at), message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::write;

    /// A file with one place in its table, so that everything is found there.
    fn journal(compact: bool, messages: &[(u8, &str, &str)]) -> Vec<u8> {
        let mut file = vec![0; 256 + 16];
        file[..8].copy_from_slice(b"LPKSHHRH");
        file[12] = KEYED as u8 | if compact { COMPACT as u8 } else { 0 };
        file[104..112].copy_from_slice(&256_u64.to_le_bytes());
        file[112..120].copy_from_slice(&16_u64.to_le_bytes());
        let add = |file: &mut Vec<u8>, sort: u8, rest: &[u8]| {
            file.resize(file.len().next_multiple_of(8), 0);
            let at = file.len() as u64;
            file.extend([sort, 0, 0, 0, 0, 0, 0, 0]);
            file.extend((16 + rest.len() as u64).to_le_bytes());
            file.extend(rest);
            at
        };
        let place = |at: u64| match compact {
            true => (at as u32).to_le_bytes().to_vec(),
            false => at.to_le_bytes().to_vec(),
        };
        let data = |text: &str| {
            let mut rest = vec![0; if compact { 56 } else { 48 }];
            rest.extend(text.as_bytes());
            rest
        };
        let mut from: BTreeMap<&str, (u64, Vec<u64>)> = BTreeMap::new();
        for (time, (boot, transport, text)) in messages.iter().enumerate() {
            if !from.contains_key(transport) {
                let at = add(&mut file, 1, &data(&format!("_TRANSPORT={transport}")));
                // In front of the others in the chain.
                let next: [u8; 8] = file[256..264].try_into().unwrap();
                file[at as usize + 24..at as usize + 32].copy_from_slice(&next);
                file[256..264].copy_from_slice(&at.to_le_bytes());
                from.insert(transport, (at, Vec::new()));
            }
            let message = add(&mut file, 1, &data(&format!("MESSAGE={text}")));
            let (transport, entries) = from.get_mut(transport).unwrap();
            let mut rest = vec![0; 16];
            rest.extend((time as u64).to_le_bytes());
            rest.extend([*boot; 16]);
            rest.extend([0; 8]);
            for item in [*transport, message] {
                rest.extend(place(item));
                rest.extend(vec![0; if compact { 0 } else { 8 }]);
            }
            entries.push(add(&mut file, 3, &rest));
        }
        for (at, entries) in from.into_values() {
            let at = at as usize;
            file[at + 40..at + 48].copy_from_slice(&entries[0].to_le_bytes());
            let mut rest = vec![0; 8];
            rest.extend(entries[1..].iter().flat_map(|entry| place(*entry)));
            let list = add(&mut file, 6, &rest);
            file[at + 48..at + 56].copy_from_slice(&list.to_le_bytes());
        }
        file
    }

    #[test]
    fn it_has_what_the_kernel_said_since_the_start() {
        let said = [
            (1, "kernel", "before the last restart"),
            (2, "kernel", "usb 1-9: new device"),
            (2, "syslog", "hello from a program"),
            (2, "kernel", "usb 1-9: it went"),
        ];
        for compact in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let files = Files::new(root.path());
            let id = "02020202-0202-0202-0202-020202020202\n";
            write(root.path(), "proc/sys/kernel/random/boot_id", id).unwrap();
            assert_eq!(
                messages(&files),
                None,
                "nobody may read it, or there is none"
            );
            let whole = journal(compact, &said);
            write(root.path(), "var/log/journal/1/system.journal", &whole).unwrap();
            let expected = "usb 1-9: new device\nusb 1-9: it went\n";
            assert_eq!(messages(&files).as_deref(), Some(expected));
            // The computer stopped while it was written, or something else is in there.
            for end in (0..whole.len()).step_by(7) {
                let mut broken = whole.clone();
                broken[end..].fill(0xff);
                write(root.path(), "var/log/journal/1/system.journal", &broken).unwrap();
                messages(&files);
                write(
                    root.path(),
                    "var/log/journal/1/system.journal",
                    &whole[..end],
                )
                .unwrap();
                messages(&files);
            }
        }
    }
}
