//! Which libraries a program needs, so that it can start where nothing else is.
//!
//! It is read from the program itself, as the dynamic linker does it. Asking the linker would start the program.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

/// The program itself, the linker that starts it, and every library it needs, as paths where they are now.
pub fn with_libraries(program: &Path) -> io::Result<BTreeSet<PathBuf>> {
    let mut found = BTreeSet::from([program.to_owned()]);
    let mut waiting = vec![program.to_owned()];
    while let Some(file) = waiting.pop() {
        let needs = Needs::read(&std::fs::read(&file)?)
            .ok_or_else(|| io::Error::other(format!("{} is no program", file.display())))?;
        let origin = file.parent().unwrap_or(Path::new("/")).to_owned();
        let folders: Vec<PathBuf> = needs
            .folders
            .iter()
            .map(|folder| PathBuf::from(folder.replace("$ORIGIN", &origin.to_string_lossy())))
            // A library of glibc has none, and finds the others beside it.
            .chain([origin.clone()])
            .collect();
        let mut next = Vec::from_iter(needs.linker.map(PathBuf::from));
        for name in &needs.libraries {
            let there = folders
                .iter()
                .map(|folder| folder.join(name))
                .find(|path| path.exists());
            // The linker is a library as well, and is there already.
            let there = there.or_else(|| found.iter().find(|path| path.ends_with(name)).cloned());
            next.push(there.ok_or_else(|| {
                io::Error::other(format!(
                    "{} needs {name}, which isn't there",
                    file.display()
                ))
            })?);
        }
        for path in next {
            if found.insert(path.clone()) {
                waiting.push(path);
            }
        }
    }
    Ok(found)
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Needs {
    linker: Option<String>,
    libraries: Vec<String>,
    folders: Vec<String>,
}

impl Needs {
    /// Only programs with 64 bits and the lowest byte first, which is every computer that Doma runs on.
    fn read(bytes: &[u8]) -> Option<Self> {
        const LOAD: u32 = 1;
        const DYNAMIC: u32 = 2;
        const LINKER: u32 = 3;
        if bytes.get(..6)? != b"\x7fELF\x02\x01" {
            return None;
        }
        let half = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
        let word = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        let long = |at: usize| {
            let value = u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?);
            usize::try_from(value).ok()
        };
        let text = |at: usize| {
            let rest = bytes.get(at..)?;
            let end = rest.iter().position(|byte| *byte == 0)?;
            Some(String::from_utf8_lossy(&rest[..end]).into_owned())
        };
        let (first, size, count) = (long(32)?, half(54)? as usize, half(56)? as usize);
        // Kind, place in the file, address in memory, length in the file.
        let mut parts = Vec::new();
        for number in 0..count {
            let at = first.checked_add(number * size)?;
            parts.push((word(at)?, long(at + 8)?, long(at + 16)?, long(at + 32)?));
        }
        let mut needs = Needs::default();
        if let Some((_, at, ..)) = parts.iter().find(|part| part.0 == LINKER) {
            needs.linker = Some(text(*at)?);
        }
        let Some((_, start, _, length)) = parts.iter().find(|part| part.0 == DYNAMIC) else {
            return Some(needs);
        };
        let mut entries = Vec::new();
        for at in (*start..start.checked_add(*length)?).step_by(16) {
            let entry = (long(at)?, long(at + 8)?);
            if entry.0 == 0 {
                break;
            }
            entries.push(entry);
        }
        let names = entries.iter().find(|entry| entry.0 == 5)?.1;
        // The table has the address in memory, and we need the place in the file.
        let names = parts.iter().find_map(|(kind, file, memory, length)| {
            (*kind == LOAD && (*memory..memory + length).contains(&names))
                .then(|| names - memory + file)
        })?;
        for (kind, value) in entries {
            match kind {
                1 => needs.libraries.push(text(names.checked_add(value)?)?),
                15 | 29 => {
                    let folders = text(names.checked_add(value)?)?;
                    needs.folders.extend(folders.split(':').map(str::to_owned));
                }
                _ => {}
            }
        }
        Some(needs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_test_finds_its_own_libraries() {
        let me = std::env::current_exe().unwrap();
        let found = with_libraries(&me).unwrap();
        assert!(found.contains(&me));
        let named = |part: &str| {
            found
                .iter()
                .any(|path| path.to_string_lossy().contains(part))
        };
        assert!(named("ld-linux"), "{found:?}");
        assert!(named("libc.so"), "{found:?}");
    }

    #[test]
    fn what_is_no_program_is_refused() {
        assert_eq!(Needs::read(b""), None);
        assert_eq!(Needs::read(b"#!/bin/sh\necho"), None);
        let mut cut = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        cut.truncate(200);
        assert_eq!(Needs::read(&cut), None);
    }
}
