//! What finished programs are made of.
//!
//! nixpkgs builds Rust programs with [cargo-auditable](https://github.com/rust-secure-code/cargo-auditable). It puts the list of
//! their crates into the program itself, packed and in a section of its own. So a program can be asked without starting it.

use super::asked::Asked;
use super::small;
use crate::Ecosystem;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

const SECTION: &[u8] = b".dep-v0\0";
/// The list, packed and unpacked. That of a program with 1000 crates has 20 KB and 150 KB.
const PACKED: u64 = 4 * 1024 * 1024;
const UNPACKED: u64 = 32 * 1024 * 1024;

#[derive(Deserialize)]
struct List {
    #[serde(default)]
    packages: Vec<Crate>,
}

#[derive(Deserialize)]
struct Crate {
    name: String,
    version: String,
}

/// The packages asked for that are in this program, or nothing if it doesn't say what is in it.
pub(crate) fn look(asked: &[Asked], program: &Path) -> Option<BTreeSet<(usize, String)>> {
    let list = section(program)?;
    let mut text = Vec::new();
    let mut unpacked = flate2::read::ZlibDecoder::new(&*list).take(UNPACKED);
    unpacked.read_to_end(&mut text).ok()?;
    let list: List = serde_json::from_slice(&text).ok()?;
    let mut found = BTreeSet::new();
    for one in &list.packages {
        for (index, asked) in asked.iter().enumerate() {
            if asked.ecosystem == Ecosystem::CratesIo && asked.is(&one.name, &one.version) {
                found.insert((index, one.version.clone()));
            }
        }
    }
    Some(found)
}

/// Reads one section of a program for 64 bits, and nothing else of the file.
fn section(program: &Path) -> Option<Vec<u8>> {
    let file = super::plain(program)?;
    let read = |at: u64, size: usize| {
        let mut bytes = vec![0; size];
        file.read_exact_at(&mut bytes, at).ok().map(|()| bytes)
    };
    let number = |bytes: &[u8], at: usize, size: usize| {
        let bytes = bytes[at..at + size].iter().rev();
        bytes.fold(0u64, |number, byte| (number << 8) | u64::from(*byte))
    };
    let head = read(0, 64)?;
    // For 64 bits, with the small end first, as on every computer that Doma runs on.
    if !head.starts_with(b"\x7fELF\x02\x01") {
        return None;
    }
    let (table, count) = (number(&head, 0x28, 8), number(&head, 0x3c, 2) as usize);
    let names = number(&head, 0x3e, 2) as usize;
    if number(&head, 0x3a, 2) != 64 || names >= count {
        return None;
    }
    let table = read(table, count * 64)?;
    let place = |index: usize| {
        let entry = &table[index * 64..][..64];
        (number(entry, 0x18, 8), number(entry, 0x20, 8))
    };
    let (at, size) = place(names);
    let names = read(
        at,
        usize::try_from(size).ok().filter(|size| *size <= 1 << 20)?,
    )?;
    let is_it = |index: &usize| {
        let name = number(&table[index * 64..], 0, 4) as usize;
        names
            .get(name..)
            .is_some_and(|name| name.starts_with(SECTION))
    };
    let (at, size) = place((0..count).find(is_it)?);
    (size <= PACKED).then(|| read(at, size as usize))?
}

/// The programs that run now, as their files, and whether root runs them. A name is all that anybody else can see of those.
pub(crate) fn running(proc: &Path) -> BTreeMap<PathBuf, bool> {
    let mut found = BTreeMap::new();
    for process in super::crates::entries(proc) {
        let name = super::clean_name(&process);
        if !name.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let program = process.join("exe").read_link().ok().or_else(|| {
            use std::os::unix::ffi::OsStrExt;
            let line = small(&process.join("cmdline"), 1 << 20)?;
            let word = line.split(|b| *b == 0).next().unwrap_or_default();
            let program = Path::new(std::ffi::OsStr::from_bytes(word));
            program.is_absolute().then(|| program.canonicalize().ok())?
        });
        let Some(program) = program else { continue };
        // Of the four numbers after `Uid:`, the second says whose rights it has.
        let status = small(&process.join("status"), 1 << 20).unwrap_or_default();
        let status = String::from_utf8_lossy(&status);
        let user = status.lines().find_map(|line| line.strip_prefix("Uid:"));
        let is_root = user.and_then(|user| user.split_whitespace().nth(1)) == Some("0");
        *found.entry(program).or_default() |= is_root;
    }
    found
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    /// A program with nothing in it but the list of its crates.
    pub(crate) fn program(crates: &[(&str, &str)]) -> Vec<u8> {
        let list: Vec<_> = crates
            .iter()
            .map(|(name, version)| {
                format!(r#"{{"name":"{name}","version":"{version}","source":"crates.io"}}"#)
            })
            .collect();
        let list = format!(r#"{{"packages":[{}]}}"#, list.join(","));
        let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        packed.write_all(list.as_bytes()).unwrap();
        let packed = packed.finish().unwrap();
        let names = b"\0.dep-v0\0";
        let mut file = vec![0; 64];
        file[..6].copy_from_slice(b"\x7fELF\x02\x01");
        let mut table = vec![0; 3 * 64];
        for (index, name, bytes) in [(1, 0u32, &names[..]), (2, 1, &packed)] {
            table[index * 64..][..4].copy_from_slice(&name.to_le_bytes());
            table[index * 64 + 0x18..][..8].copy_from_slice(&(file.len() as u64).to_le_bytes());
            table[index * 64 + 0x20..][..8].copy_from_slice(&(bytes.len() as u64).to_le_bytes());
            file.extend(bytes);
        }
        let at = file.len() as u64;
        file[0x28..0x30].copy_from_slice(&at.to_le_bytes());
        file[0x3a..0x3c].copy_from_slice(&64u16.to_le_bytes());
        file[0x3c..0x3e].copy_from_slice(&3u16.to_le_bytes());
        file[0x3e..0x40].copy_from_slice(&1u16.to_le_bytes());
        file.extend(table);
        file
    }

    #[test]
    fn a_program_says_what_it_is_made_of() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("rg");
        let asked: Vec<Asked> = vec!["arrayref@0.3.10".parse().unwrap(), "other".parse().unwrap()];
        let good = program(&[("arrayref", "0.3.10"), ("serde", "1.0.0")]);
        std::fs::write(&path, &good).unwrap();
        assert_eq!(look(&asked, &path), Some([(0, "0.3.10".to_owned())].into()));
        std::fs::write(&path, program(&[])).unwrap();
        assert_eq!(look(&asked, &path), Some(BTreeSet::new()));

        // Damaged anywhere, it says nothing or less, and nobody waits or falls over.
        for at in 0..good.len() {
            for byte in [0, 0x7f, 0xff] {
                let mut changed = good.clone();
                changed[at] = byte;
                std::fs::write(&path, changed).unwrap();
                let _ = look(&asked, &path);
            }
        }
        for end in 0..good.len() {
            std::fs::write(&path, &good[..end]).unwrap();
            let _ = look(&asked, &path);
        }
        assert_eq!(look(&asked, folder.path()), None);
    }
}
