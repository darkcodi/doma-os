//! The other way: a small program in the kernel itself, which decides at every opening and asks nobody (BPF LSM).
//!
//! This is a trial and nothing that Doma uses. The program is put together here, instruction by instruction, because the
//! places of the fields differ from kernel to kernel and the kernel tells them itself. So it needs neither a compiler for the
//! kernel nor a file that somebody has compiled before.
//!
//! It knows a file by the address of its inode, which stays the same for as long as somebody has the file open. An opening is
//! refused if the file or one of the folders above it is protected and the program isn't one of the allowed ones.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};

use crate::common::{AMBER, Home, SECRET, drives, opens, sort};

/// What the kernel says about its own types, in `/sys/kernel/btf/vmlinux`.
struct Types {
    bytes: Vec<u8>,
    names: usize,
    /// Where each one begins. The first one is number 1.
    all: Vec<usize>,
}

const STRUCT: u32 = 4;
const UNION: u32 = 5;
const FUNCTION: u32 = 12;

impl Types {
    fn read() -> Types {
        let bytes = fs::read("/sys/kernel/btf/vmlinux").expect("no types");
        let at =
            |place: usize| u32::from_le_bytes(bytes[place..place + 4].try_into().unwrap()) as usize;
        assert_eq!(bytes[..2], [0x9f, 0xeb]);
        let (head, types, length, names) = (at(4), at(8), at(12), at(16));
        let mut all = vec![0];
        let mut place = head + types;
        while place < head + types + length {
            all.push(place);
            let info = at(place + 4);
            let many = info & 0xffff;
            place += 12
                + match info >> 24 & 31 {
                    1 | 14 | 17 => 4,
                    3 => 12,
                    4 | 5 | 15 | 19 => many * 12,
                    6 | 13 => many * 8,
                    _ => 0,
                };
        }
        let names = head + names;
        Types { bytes, names, all }
    }

    fn at(&self, place: usize) -> usize {
        u32::from_le_bytes(self.bytes[place..place + 4].try_into().unwrap()) as usize
    }

    fn name(&self, place: usize) -> &[u8] {
        let from = &self.bytes[self.names + self.at(place)..];
        &from[..from.iter().position(|byte| *byte == 0).unwrap()]
    }

    fn find(&self, sort: u32, name: &str) -> usize {
        (1..self.all.len())
            .find(|number| {
                let place = self.all[*number];
                self.at(place + 4) >> 24 & 31 == sort as usize
                    && self.name(place) == name.as_bytes()
            })
            .unwrap_or_else(|| panic!("the kernel has no {name}"))
    }

    /// How many bytes into a structure a field is. It may be in a part without a name.
    fn field(&self, inside: &str, name: &str) -> i16 {
        self.field_of(self.find(STRUCT, inside), name)
            .unwrap_or_else(|| panic!("{inside} has no {name}")) as i16
    }

    fn field_of(&self, number: usize, name: &str) -> Option<usize> {
        let place = self.all[number];
        let info = self.at(place + 4);
        let (many, bits) = (info & 0xffff, info >> 31 == 1);
        (0..many).find_map(|member| {
            let member = place + 12 + member * 12;
            let from = self.at(member + 8);
            let from = if bits { from & 0xff_ffff } else { from } / 8;
            if self.name(member) == name.as_bytes() {
                return Some(from);
            }
            let sort = self.at(self.all[self.at(member + 4)] + 4) >> 24 & 31;
            let without_name = self.name(member).is_empty();
            let inside = without_name && [STRUCT as usize, UNION as usize].contains(&sort);
            inside
                .then(|| self.field_of(self.at(member + 4), name))
                .flatten()
                .map(|more| from + more)
        })
    }
}

/// `bpf(2)`, with its numbers at their places.
fn bpf(command: u32, numbers: &[(usize, usize, u64)]) -> io::Result<OwnedFd> {
    let mut bytes = [0_u64; 18];
    for (place, length, number) in numbers {
        let shift = place % 8 * 8;
        assert!(shift == 0 || (shift == 32 && *length == 4));
        bytes[place / 8] |= number << shift;
    }
    // SAFETY: The kernel reads these bytes and what they point to, all of which the callers keep.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_bpf,
            command,
            bytes.as_mut_ptr(),
            size_of_val(&bytes),
        )
    };
    match fd {
        ..0 => Err(io::Error::last_os_error()),
        // Some commands give no descriptor, and then this is a copy of the first one.
        // SAFETY: Whatever comes back belongs to nobody else.
        0 => Ok(unsafe { OwnedFd::from_raw_fd(libc::fcntl(0, libc::F_DUPFD_CLOEXEC, 3)) }),
        fd => Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) }),
    }
}

const HASH: u64 = 1;
const ARRAY: u64 = 2;

fn table(sort: u64, key: u64, value: u64, most: u64) -> OwnedFd {
    bpf(
        0,
        &[(0, 4, sort), (4, 4, key), (8, 4, value), (12, 4, most)],
    )
    .expect("no table")
}

/// The instructions, with places to jump to that get their distance at the end.
#[derive(Default)]
struct Code {
    all: Vec<(u8, u8, u8, i16, i32)>,
    jumps: Vec<(usize, &'static str)>,
    places: HashMap<&'static str, usize>,
}

/// Calls that the kernel has for such programs.
const LOOK_UP: i32 = 1;
const PUT: i32 = 2;
const WHICH_PROCESS: i32 = 14;
const THIS_TASK: i32 = 158;

impl Code {
    fn add(&mut self, code: u8, to: u8, from: u8, place: i16, number: i32) -> &mut Code {
        self.all.push((code, to, from, place, number));
        self
    }
    /// Loads eight bytes from a field.
    fn load(&mut self, to: u8, from: u8, field: i16) -> &mut Code {
        self.add(0x79, to, from, field, 0)
    }
    fn store(&mut self, place: i16, from: u8) -> &mut Code {
        self.add(0x7b, 10, from, place, 0)
    }
    fn copy(&mut self, to: u8, from: u8) -> &mut Code {
        self.add(0xbf, to, from, 0, 0)
    }
    fn set(&mut self, to: u8, number: i32) -> &mut Code {
        self.add(0xb7, to, 0, 0, number)
    }
    fn stack(&mut self, to: u8, place: i32) -> &mut Code {
        self.copy(to, 10).add(0x07, to, 0, 0, place)
    }
    fn table(&mut self, to: u8, table: &OwnedFd) -> &mut Code {
        self.add(0x18, to, 1, 0, table.as_raw_fd())
            .add(0, 0, 0, 0, 0)
    }
    fn call(&mut self, what: i32) -> &mut Code {
        self.add(0x85, 0, 0, 0, what)
    }
    /// Looks for the eight bytes at a place of the stack.
    fn look_up(&mut self, its: &OwnedFd, place: i32) -> &mut Code {
        self.table(1, its).stack(2, place).call(LOOK_UP)
    }
    fn jump(&mut self, code: u8, one: u8, other: u8, number: i32, to: &'static str) -> &mut Code {
        self.jumps.push((self.all.len(), to));
        self.add(code, one, other, 0, number)
    }
    fn here(&mut self, name: &'static str) -> &mut Code {
        self.places.insert(name, self.all.len());
        self
    }
    fn end(&mut self, answer: i32) -> &mut Code {
        self.set(0, answer).add(0x95, 0, 0, 0, 0)
    }
    fn bytes(mut self) -> Vec<u8> {
        for (from, to) in &self.jumps {
            self.all[*from].3 = (self.places[to] - from - 1) as i16;
        }
        self.all
            .iter()
            .flat_map(|(code, to, from, place, number)| {
                let mut bytes = vec![*code, from << 4 | to];
                bytes.extend(place.to_le_bytes());
                bytes.extend(number.to_le_bytes());
                bytes
            })
            .collect()
    }
}

struct Kernel {
    types: Types,
    /// The process that may tell what is protected, and what its next opening is about: 1 for a protected file or folder, and
    /// 2 for an allowed program.
    told: OwnedFd,
    protected: OwnedFd,
    allowed: OwnedFd,
    /// The programs, and what has to stay open.
    kept: Vec<OwnedFd>,
}

/// How many folders above a file are looked at. The kernel wants to see an end.
const DEEP: usize = 40;

impl Kernel {
    fn start() -> io::Result<Kernel> {
        let mut kernel = Kernel {
            types: Types::read(),
            told: table(ARRAY, 4, 8, 1),
            protected: table(HASH, 8, 8, 1024),
            allowed: table(HASH, 8, 8, 1024),
            kept: Vec::new(),
        };
        // Where each of them finds the name of the file.
        for (place, argument) in [("file_open", 0), ("inode_link", 0), ("inode_rename", 1)] {
            let code = kernel.code(place == "file_open", argument);
            let program = kernel.load(place, &code)?;
            let link = bpf(17, &[(8, 4, program.as_raw_fd() as u64)])?;
            println!("  {place}: {} instructions", code.len() / 8);
            kernel.kept.extend([program, link]);
        }
        Ok(kernel)
    }

    fn code(&self, opening: bool, argument: i16) -> Vec<u8> {
        let field = |inside, name| self.types.field(inside, name);
        let mut code = Code::default();
        code.load(9, 1, argument * 8).copy(7, 9);
        if opening {
            code.load(7, 9, field("file", "f_path") + field("path", "dentry"));
            // The service itself?
            code.call(WHICH_PROCESS).add(0x77, 0, 0, 0, 32).copy(8, 0);
            code.set(1, 0)
                .store(-8, 1)
                .look_up(&self.told, -8)
                .jump(0x15, 0, 0, 0, "allow");
            code.add(0x61, 1, 0, 0, 0)
                .add(0x61, 2, 0, 4, 0)
                .jump(0x5d, 1, 8, 0, "others");
            code.load(3, 9, field("file", "f_inode"))
                .store(-16, 3)
                .set(3, 1)
                .store(-24, 3);
            code.jump(0x15, 2, 0, 0, "allow").table(1, &self.protected);
            code.jump(0x15, 2, 0, 1, "put").table(1, &self.allowed);
            code.here("put")
                .stack(2, -16)
                .stack(3, -24)
                .set(4, 0)
                .call(PUT);
            code.jump(0x05, 0, 0, 0, "allow").here("others");
        }
        for _ in 0..DEEP {
            code.load(1, 7, field("dentry", "d_inode")).store(-16, 1);
            code.look_up(&self.protected, -16)
                .jump(0x55, 0, 0, 0, "found");
            code.load(1, 7, field("dentry", "d_parent"))
                .jump(0x1d, 1, 7, 0, "allow")
                .copy(7, 1);
        }
        code.jump(0x05, 0, 0, 0, "allow")
            .here("found")
            .call(THIS_TASK);
        for (inside, name) in [
            ("task_struct", "mm"),
            ("mm_struct", "exe_file"),
            ("file", "f_inode"),
        ] {
            code.load(1, 0, field(inside, name))
                .jump(0x15, 1, 0, 0, "refuse")
                .copy(0, 1);
        }
        code.store(-16, 0)
            .look_up(&self.allowed, -16)
            .jump(0x55, 0, 0, 0, "allow");
        code.here("refuse").end(-libc::EPERM).here("allow").end(0);
        code.bytes()
    }

    fn load(&self, place: &str, code: &[u8]) -> io::Result<OwnedFd> {
        let function = self.types.find(FUNCTION, &format!("bpf_lsm_{place}")) as u64;
        let mut words = vec![0_u8; 1 << 20];
        let (sort, attached) = (29, 27);
        let done = bpf(
            5,
            &[
                (0, 4, sort),
                (4, 4, code.len() as u64 / 8),
                (8, 8, code.as_ptr() as u64),
                (16, 8, c"GPL".as_ptr() as u64),
                (24, 4, 1),
                (28, 4, words.len() as u64),
                (32, 8, words.as_mut_ptr() as u64),
                (68, 4, attached),
                (108, 4, function),
            ],
        );
        done.inspect_err(|e| {
            let words = String::from_utf8_lossy(&words);
            let words = words.trim_end_matches('\0');
            println!(
                "  {place}: {e}\n{}",
                &words[words.len().saturating_sub(1500)..]
            );
        })
    }

    fn tell(&self, what: u32) {
        let own = u64::from(std::process::id()) | u64::from(what) << 32;
        let key = 0_u32;
        bpf(
            2,
            &[
                (0, 4, self.told.as_raw_fd() as u64),
                (8, 8, &raw const key as u64),
                (16, 8, &raw const own as u64),
            ],
        )
        .expect("nobody listens");
    }

    fn learn(&mut self, what: u32, file: &Path) {
        self.tell(what);
        self.kept.push(File::open(file).unwrap().into());
        self.tell(0);
    }
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_program_in_the_kernel() {
    let programs = PathBuf::from(std::env::var_os("DOMA_TEST_PROGRAMS").unwrap());
    for drive in drives() {
        let home = Home::new(&drive, "lsm");
        println!("\n{}", sort(&drive));
        fs::hard_link(home.kept.join("id"), home.beside.join("old-link")).unwrap();
        fs::write(home.beside.join("other"), SECRET).unwrap();
        let often = |file: &Path| opens(AMBER, "often", file, &[Path::new("200000")]).unwrap();
        println!(
            "  another file, before: {}",
            often(&home.beside.join("other"))
        );
        let mut kernel = match Kernel::start() {
            Ok(kernel) => kernel,
            Err(e) => panic!("the kernel doesn't take it: {e}"),
        };
        kernel.learn(1, &home.ssh);
        // Its other name is somewhere else, so the file is needed itself.
        kernel.learn(1, &home.ssh.join("id"));
        for (name, way, file) in [
            ("by its name", "plain", home.ssh.join("id")),
            ("in a folder below", "plain", home.kept.join("below/id")),
            ("a link from before", "plain", home.beside.join("old-link")),
            ("a new link", "link-made-now", home.kept.join("below/id")),
            ("moved away first", "moved", home.kept.join("below/id")),
            ("O_PATH, then /proc/self/fd", "o-path", home.ssh.join("id")),
            ("io_uring", "ring", home.ssh.join("id")),
            ("covered in a room", "covered-in-room", home.ssh.join("id")),
            (
                "overlayfs in a room",
                "overlay-in-room",
                home.ssh.join("id"),
            ),
            (
                "overlayfs that copies up",
                "overlay-copies-up",
                home.ssh.join("id"),
            ),
        ] {
            let said = opens(AMBER, way, &file, &[&home.beside]);
            println!("  {name:30} {said:?}");
            assert!(said.is_err());
        }
        println!(
            "  another file, with it:  {}",
            often(&home.beside.join("other"))
        );
        println!("  protected file, refused: {}", often(&home.ssh.join("id")));
        kernel.learn(2, &programs.join("opens"));
        println!("  protected file, allowed: {}", often(&home.ssh.join("id")));
        drop(kernel);
        assert_eq!(
            opens(AMBER, "plain", &home.ssh.join("id"), &[]).unwrap(),
            SECRET
        );
    }
}
