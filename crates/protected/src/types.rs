//! What the kernel says about its own types: where each field of a structure is, and which number a function has. The places
//! differ from kernel to kernel, so they are looked up each time.

use std::collections::HashMap;
use std::path::Path;
use std::{fs, io};

const STRUCTURE: usize = 4;
const UNION: usize = 5;
const FUNCTION: usize = 12;

/// The format is called BTF: a head, then all types, each with a name that is elsewhere, and then all names.
pub struct Types {
    bytes: Vec<u8>,
    names: usize,
    /// Where each one begins. They are counted from 1.
    all: Vec<usize>,
    /// Structures and functions by their names. There are more than a hundred thousand types.
    known: HashMap<(usize, Box<[u8]>), usize>,
}

fn missing(what: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("this kernel has no {what}"),
    )
}

impl Types {
    /// Enough layout information to assemble the programs in a test sandbox without /sys.
    #[cfg(test)]
    pub fn example() -> Self {
        let mut names = vec![0];
        let mut name = |field: &str| {
            let at = names.len() as u32;
            names.extend(field.bytes().chain([0]));
            at
        };
        let mut types = vec![];
        for fields in [
            "file f_inode f_path f_mode f_flags f_cred f_op",
            "inode i_mode i_nlink i_sb",
            "iattr ia_valid",
            "shmem_inode_info seals vfs_inode",
            "vm_area_struct vm_file",
            "path dentry",
            "dentry d_name d_inode d_parent",
            "qstr name len",
            "task_struct cred mm pid tgid group_leader real_parent comm start_boottime ptrace thread_info seccomp",
            "cred uid euid suid user_ns",
            "user_namespace level",
            "mm_struct exe_file",
            "unix_sock path",
            "socket sk type",
            "sock __sk_common",
            "sock_common skc_cookie skc_family",
            "msghdr msg_controllen",
            "linux_binprm file",
            "thread_info status",
            "pt_regs orig_ax di",
            "seccomp mode",
        ] {
            let mut fields = fields.split_whitespace();
            let structure = name(fields.next().unwrap());
            types.extend([structure, (4 << 24) | fields.clone().count() as u32, 128]);
            for (index, field) in fields.enumerate() {
                types.extend([name(field), 0, index as u32 * 64]);
            }
        }
        let size = types.len() as u32 * 4;
        let header = [0x1_eb9f, 24, 0, size, size, names.len() as u32];
        let mut bytes: Vec<u8> = header
            .into_iter()
            .chain(types)
            .flat_map(u32::to_le_bytes)
            .collect();
        bytes.extend(names);
        Self::from_bytes(bytes).unwrap()
    }

    pub fn read(file: &Path) -> io::Result<Types> {
        let bytes = fs::read(file)?;
        Types::from_bytes(bytes).ok_or_else(|| missing("readable list of its types"))
    }

    fn from_bytes(bytes: Vec<u8>) -> Option<Types> {
        let mut types = Types {
            bytes,
            names: 0,
            all: vec![0],
            known: HashMap::new(),
        };
        if types.bytes.get(..2)? != [0x9f, 0xeb] {
            return None;
        }
        let head = types.number(4)?;
        let mut place = head + types.number(8)?;
        let end = place + types.number(12)?;
        types.names = head + types.number(16)?;
        while place < end {
            let info = types.number(place + 4)?;
            let sort = info >> 24 & 31;
            if matches!(sort, STRUCTURE | FUNCTION) {
                let name = types.name(place)?.into();
                types.known.entry((sort, name)).or_insert(types.all.len());
            }
            types.all.push(place);
            let many = info & 0xffff;
            place += 12
                + match sort {
                    1 | 14 | 17 => 4,
                    3 => 12,
                    4 | 5 | 15 | 19 => many * 12,
                    6 | 13 => many * 8,
                    _ => 0,
                };
        }
        Some(types)
    }

    fn number(&self, place: usize) -> Option<usize> {
        let bytes = self.bytes.get(place..place + 4)?.try_into().ok()?;
        Some(u32::from_le_bytes(bytes) as usize)
    }

    fn name(&self, place: usize) -> Option<&[u8]> {
        let from = self.bytes.get(self.names + self.number(place)?..)?;
        from.split(|byte| *byte == 0).next()
    }

    fn sort(&self, number: usize) -> Option<usize> {
        Some(self.number(self.all.get(number)? + 4)? >> 24 & 31)
    }

    fn find(&self, sort: usize, name: &str) -> io::Result<usize> {
        let known = self.known.get(&(sort, name.as_bytes().into()));
        known.copied().ok_or_else(|| missing(name))
    }

    pub fn function(&self, name: &str) -> io::Result<u32> {
        Ok(self.find(FUNCTION, name)? as u32)
    }

    pub fn structure(&self, name: &str) -> io::Result<u32> {
        Ok(self.find(STRUCTURE, name)? as u32)
    }

    /// How many bytes into a structure a field is.
    pub fn field(&self, structure: &str, name: &str) -> io::Result<i16> {
        let number = self.find(STRUCTURE, structure)?;
        self.field_of(number, name)
            .and_then(|place| i16::try_from(place).ok())
            .ok_or_else(|| missing(format!("{name} in {structure}")))
    }

    /// It may be in a part that has no name itself.
    fn field_of(&self, number: usize, name: &str) -> Option<usize> {
        let place = *self.all.get(number)?;
        let info = self.number(place + 4)?;
        // With this bit, a field says not only where it is, but also how many bits it has.
        let short = info >> 31 == 1;
        (0..info & 0xffff).find_map(|field| {
            let field = place + 12 + field * 12;
            let bits = self.number(field + 8)?;
            let bytes = if short { bits & 0xff_ffff } else { bits } / 8;
            let its_name = self.name(field)?;
            if its_name == name.as_bytes() {
                return Some(bytes);
            }
            let sort = self.number(field + 4)?;
            if !its_name.is_empty() || !matches!(self.sort(sort)?, STRUCTURE | UNION) {
                return None;
            }
            Some(bytes + self.field_of(sort, name)?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A structure `file` with a nameless union in it, which has `path` 16 bytes from the beginning, and the function `open`.
    fn made_up() -> Vec<u8> {
        let names = b"\0file\0inode\0path\0open\0";
        let types: Vec<u32> = [
            vec![1, (4 << 24) | 2, 32, 6, 3, 0, 0, 2, 64],
            vec![0, (5 << 24) | 1, 16, 12, 3, 64],
            vec![0, 2 << 24, 1],
            vec![17, 12 << 24, 0],
        ]
        .concat();
        let length = types.len() as u32 * 4;
        let head = [0x1_eb9f, 24, 0, length, length, names.len() as u32];
        let mut bytes: Vec<u8> = head
            .iter()
            .chain(&types)
            .flat_map(|number| number.to_le_bytes())
            .collect();
        bytes.extend(names);
        bytes
    }

    #[test]
    fn fields_and_functions() {
        let types = Types::from_bytes(made_up()).unwrap();
        assert_eq!(types.field("file", "inode").unwrap(), 0);
        assert_eq!(types.field("file", "path").unwrap(), 16);
        assert_eq!(types.function("open").unwrap(), 4);
        assert_eq!(
            types.field("file", "size").unwrap_err().to_string(),
            "this kernel has no size in file"
        );
        assert!(types.function("file").is_err());
    }

    #[test]
    fn nonsense() {
        let bytes = made_up();
        for length in 0..bytes.len() {
            if let Some(types) = Types::from_bytes(bytes[..length].to_vec()) {
                _ = types.field("file", "path");
            }
        }
        assert!(Types::from_bytes(b"something else".to_vec()).is_none());
    }
}
