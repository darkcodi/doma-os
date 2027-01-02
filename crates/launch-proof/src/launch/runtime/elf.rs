//! Inspect the dynamic segment, never run ldd or any code in the image.
//! Read only bounded metadata, including for large Electron executables.
use super::refused;
use std::{collections::BTreeSet, fs::File, io, os::unix::fs::FileExt};

#[derive(Default)]
pub(super) struct Elf {
    pub interpreter: Option<String>,
    pub needed: Vec<String>,
    pub rpath: Option<String>,
    pub runpath: Option<String>,
    pub requires: Vec<(String, String)>,
    pub provides: BTreeSet<String>,
}

fn half(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn long(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

fn string(bytes: &[u8]) -> io::Result<String> {
    let value = std::ffi::CStr::from_bytes_until_nul(bytes).map_err(|_| refused())?;
    Ok(value.to_str().map_err(|_| refused())?.to_owned())
}

fn read<const N: usize>(file: &File, at: u64) -> io::Result<[u8; N]> {
    let mut data = [0; N];
    file.read_exact_at(&mut data, at)?;
    Ok(data)
}

impl Elf {
    pub fn read(file: &File) -> io::Result<Self> {
        let header = read::<64>(file, 0)?;
        if &header[..7] != b"\x7fELF\x02\x01\x01"
            || half(&header, 16) != 3 // ET_DYN
            || half(&header, 18) != 62 // EM_X86_64
            || half(&header, 54) != 56
            || !(1..=128).contains(&half(&header, 56))
        {
            return Err(refused());
        }
        let mut elf = Self::default();
        let mut loads = Vec::new();
        let mut dynamic = None;
        for i in 0..half(&header, 56) {
            let at = long(&header, 32)
                .checked_add(u64::from(i) * 56)
                .ok_or_else(refused)?;
            let part = read::<56>(file, at)?;
            let (offset, address, size) = (long(&part, 8), long(&part, 16), long(&part, 32));
            match word(&part, 0) {
                1 => loads.push((address, offset, size)), // PT_LOAD
                2 if dynamic.is_none() && size <= 65536 && size % 16 == 0 => {
                    dynamic = Some((offset, size));
                }
                3 if elf.interpreter.is_none() && (2..=256).contains(&size) => {
                    let mut bytes = vec![0; size as usize];
                    file.read_exact_at(&mut bytes, offset)?;
                    let name = string(&bytes)?;
                    if name.len() + 1 != bytes.len() {
                        return Err(refused());
                    }
                    elf.interpreter = Some(name);
                }
                2 | 3 => return Err(refused()),
                _ => {}
            }
        }
        let (offset, size) = dynamic.ok_or_else(refused)?;
        let mut table = vec![0; size as usize];
        file.read_exact_at(&mut table, offset)?;
        let records = table.as_chunks::<16>().0;
        let end = records
            .iter()
            .position(|p| long(p, 0) == 0)
            .ok_or_else(refused)?;
        let entries = records[..end].iter().map(|p| p.as_slice());
        // Reject a second address or count. A different table must not be
        // selected by the dynamic loader after this inspection.
        for tag in [5, 10, 0x6ffffffc, 0x6ffffffd, 0x6ffffffe, 0x6fffffff] {
            if entries.clone().filter(|p| long(p, 0) == tag).count() > 1 {
                return Err(refused());
            }
        }
        let get = |tag| {
            entries
                .clone()
                .find(|p| long(p, 0) == tag)
                .map(|p| long(p, 8))
        };
        let location = |tag, length| {
            let addr = get(tag).ok_or_else(refused)?;
            loads
                .iter()
                .find_map(|&(address, offset, size)| {
                    let delta = addr.checked_sub(address)?;
                    (delta.checked_add(length)? <= size).then(|| offset.checked_add(delta))?
                })
                .ok_or_else(refused)
        };
        let size = get(10).filter(|&n| n <= 8 << 20).ok_or_else(refused)?;
        let mut strings = vec![0; size as usize];
        file.read_exact_at(&mut strings, location(5, size)?)?;
        let name = |offset: u64| {
            let value = strings.get(offset as usize..).ok_or_else(refused)?;
            string(&value[..value.len().min(16384)])
        };
        for entry in entries.clone() {
            let value = long(entry, 8);
            match long(entry, 0) {
                1 if elf.needed.len() < 256 => elf.needed.push(name(value)?),
                15 if elf.rpath.is_none() => elf.rpath = Some(name(value)?),
                29 if elf.runpath.is_none() => elf.runpath = Some(name(value)?),
                // No duplicate paths, auditors, auxiliary objects or filters.
                1 | 15 | 29 | 0x6ffffefb | 0x6ffffefc | 0x7ffffffd | 0x7fffffff => {
                    return Err(refused());
                }
                _ => {}
            }
        }
        // DT_VERNEED and DT_VERDEF are linked lists of offsets. Bound
        // the walks separately even when the producer supplied a count.
        let add = |base: u64, offset: u32| base.checked_add(offset.into()).ok_or_else(refused);
        if get(0x6ffffffe).is_some() != get(0x6fffffff).is_some()
            || get(0x6ffffffc).is_some() != get(0x6ffffffd).is_some()
        {
            return Err(refused());
        }
        if let Some(count) = get(0x6fffffff) {
            let mut at = location(0x6ffffffe, 16)?;
            for _ in 0..count {
                let need = read::<16>(file, at)?;
                let library = name(word(&need, 4).into())?;
                let mut aux = add(at, word(&need, 8))?;
                if half(&need, 0) != 1 || half(&need, 2) == 0 || library.len() > 255 {
                    return Err(refused());
                }
                for _ in 0..half(&need, 2) {
                    if elf.requires.len() >= 1024 {
                        return Err(refused());
                    }
                    let item = read::<16>(file, aux)?;
                    let version = name(word(&item, 8).into())?;
                    if version.len() > 255 {
                        return Err(refused());
                    }
                    elf.requires.push((library.clone(), version));
                    aux = add(aux, word(&item, 12))?;
                }
                at = add(at, word(&need, 12))?;
            }
        }
        if let Some(count) = get(0x6ffffffd) {
            if count > 1024 {
                return Err(refused());
            }
            let mut at = location(0x6ffffffc, 20)?;
            for _ in 0..count {
                let def = read::<20>(file, at)?;
                let aux = read::<8>(file, add(at, word(&def, 12))?)?;
                elf.provides.insert(name(word(&aux, 0).into())?);
                at = add(at, word(&def, 16))?;
            }
        }
        Ok(elf)
    }
}
