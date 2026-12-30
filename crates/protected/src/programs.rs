//! The programs in the kernel, one for each hook. All of them ask the same two questions: does this belong to something
//! protected, and may this program have it?
//!
//! They keep what they need in their small memory, at these places before its end:
//!
//! | Place | What |
//! | --- | --- |
//! | -8 | The number 0, for the only entry of a list |
//! | -16 | The inode of a file |
//! | -32 | A thing, and whether it includes sockets |
//! | -48 | The inode of a program, and a thing |
//! | -56 | Until when |
//! | -64 | The name that somebody wants to use or change |

use std::io;

use crate::Thing;
use crate::code::Call::{self, *};
use crate::code::{Code, If, Register};
use crate::load::Table;
use crate::refusals::{CHAIN, FILE, FILE_ROOM, PROCESS, PROCESSES, SIZE};
use crate::types::Types;

/// So many folders above a file are looked at, because the kernel wants to see that a program ends. A file further down in
/// something protected is open to all.
pub const DEEP: usize = 64;

#[derive(Debug)]
pub struct Tables {
    /// Which thread is telling something, and what: see [`Told`].
    pub told: Table,
    /// From an inode to its thing, and whether that includes sockets.
    pub protected: Table,
    /// From a program and a thing to the time when that ends. A program is its inode, and a process is the time of its beginning,
    /// with its number beside the thing. A time is never as large as a place in the kernel's memory.
    pub allowed: Table,
    /// Programs that are allowed something, and whether they run only code from known folders.
    pub programs: Table,
    /// The inodes of these folders.
    pub code: Table,
    pub refused: Table,
}

/// So many processes upward are looked at.
const FAMILY: usize = 16;

/// What the next opening of a thread is about.
#[derive(Debug, Clone, Copy)]
pub enum Told {
    Protect {
        thing: Thing,
        sockets: bool,
    },
    Unprotect,
    Allow {
        thing: Thing,
        until: u64,
        alone: bool,
    },
    TakeBack {
        thing: Thing,
    },
    Code,
}

/// The program in the kernel puts its answer in place of this.
const UNHEARD: u64 = 1;

const PROTECT: i32 = 1;
const UNPROTECT: i32 = 2;
const ALLOW: i32 = 3;
const TAKE_BACK: i32 = 4;
const CODE: i32 = 5;

impl Tables {
    /// Nobody tells anything with `None`.
    pub fn tell(&self, told: Option<Told>) -> io::Result<()> {
        let (what, thing, more, alone) = match told {
            None => return self.told.set_first(&[0; 5]),
            Some(Told::Protect { thing, sockets }) => (PROTECT, thing, sockets.into(), 0),
            Some(Told::Unprotect) => (UNPROTECT, 0, 0, 0),
            Some(Told::Allow {
                thing,
                until,
                alone,
            }) => (ALLOW, thing, until, alone.into()),
            Some(Told::TakeBack { thing }) => (TAKE_BACK, thing, 0, 0),
            Some(Told::Code) => (CODE, 0, 0, 0),
        };
        let thread = rustix::thread::gettid().as_raw_nonzero().get() as u64;
        self.told.set_first(&[
            thread | (what as u64) << 32,
            thing.into(),
            more,
            alone,
            UNHEARD,
        ])
    }
}

impl Tables {
    /// Whether the last thing was heard. A kernel without `bpf` in `/sys/kernel/security/lsm` takes these programs and never
    /// asks them.
    pub fn heard(&self) -> io::Result<()> {
        match self.told.first::<5>()?[4] {
            0 => Ok(()),
            UNHEARD => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "this kernel doesn't ask such programs",
            )),
            error => Err(io::Error::from_raw_os_error(-(error as i64) as i32)),
        }
    }
}

/// What somebody wanted when it was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hook {
    Open,
    Link,
    Rename,
    Create,
    CreateFolder,
    CreateLink,
    CreateOther,
    Delete,
    DeleteFolder,
    /// Its length, its rights or its owner.
    Change,
    /// To the program that listens at a socket.
    Connect,
    /// Of somebody else, in a program that runs only its own.
    LoadCode,
    /// As a debugger does it, with a program that is allowed something.
    Control,
    /// Such a program, while something controls it already.
    StartControlled,
}

impl Hook {
    pub const ALL: [Hook; 14] = [
        Hook::Open,
        Hook::Link,
        Hook::Rename,
        Hook::Create,
        Hook::CreateFolder,
        Hook::CreateLink,
        Hook::CreateOther,
        Hook::Delete,
        Hook::DeleteFolder,
        Hook::Change,
        Hook::Connect,
        Hook::LoadCode,
        Hook::Control,
        Hook::StartControlled,
    ];

    /// As the kernel calls it.
    pub fn name(self) -> &'static str {
        match self {
            Hook::Open => "file_open",
            Hook::Link => "inode_link",
            Hook::Rename => "inode_rename",
            Hook::Create => "inode_create",
            Hook::CreateFolder => "inode_mkdir",
            Hook::CreateLink => "inode_symlink",
            Hook::CreateOther => "inode_mknod",
            Hook::Delete => "inode_unlink",
            Hook::DeleteFolder => "inode_rmdir",
            Hook::Change => "inode_setattr",
            Hook::Connect => "unix_stream_connect",
            Hook::LoadCode => "mmap_file",
            Hook::Control => "ptrace_access_check",
            Hook::StartControlled => "bprm_check_security",
        }
    }

    /// Which of its arguments are names in folders. The kernel refuses a program that takes something else for one.
    fn names(self) -> &'static [i16] {
        match self {
            Hook::Link => &[0, 2],
            Hook::Rename => &[1, 3],
            Hook::Create | Hook::CreateFolder | Hook::CreateLink | Hook::CreateOther => &[1],
            Hook::Delete | Hook::DeleteFolder | Hook::Change => &[1],
            _ => &[],
        }
    }
}

/// Mode 2 is to change a process, and to read its memory or take a descriptor from it. Looking at `/proc` is another one.
const ATTACH: i32 = 2;

struct Writer<'a> {
    code: Code,
    types: &'a Types,
    tables: &'a Tables,
}

pub fn code(hook: Hook, types: &Types, tables: &Tables) -> io::Result<Vec<u8>> {
    let mut writer = Writer {
        code: Code::default(),
        types,
        tables,
    };
    writer.all(hook)?;
    writer.code.bytes()
}

impl Writer<'_> {
    /// Follows one field after the other, and goes to `nothing` where one leads nowhere.
    fn follow(
        &mut self,
        to: Register,
        from: Register,
        fields: &[(&str, &str)],
        nothing: &str,
    ) -> io::Result<()> {
        let mut from = from;
        for (structure, name) in fields {
            let field = self.types.field(structure, name)?;
            self.code
                .load(to, from, field)
                .jump_if(to, If::Equal, 0, nothing);
            from = to;
        }
        Ok(())
    }

    /// `call` with a table, and the places of what it gets.
    fn with(&mut self, table: &Table, call: Call, key: i32, value: i32) {
        self.code.table(1, table).copy(2, 10).plus(2, key);
        self.code.copy(3, 10).plus(3, value).set(4, 0).call(call);
    }

    /// Goes to `yes` if the program in this task counts as root. Whoever made a room of their own is root only there.
    fn if_root(&mut self, task: Register, yes: &str) -> io::Result<()> {
        let cred = self.types.field("task_struct", "cred")?;
        self.code.load(1, task, cred);
        for person in ["uid", "euid", "suid"] {
            let field = self.types.field("cred", person)?;
            self.code
                .load_half(2, 1, field)
                .jump_if(2, If::Equal, 0, yes);
        }
        Ok(())
    }

    /// Goes to `yes` if this task made a room of its own, where it can say that it runs another program than it does.
    fn if_in_room(&mut self, task: Register, yes: &str) -> io::Result<()> {
        let cred = self.types.field("task_struct", "cred")?;
        let place = self.types.field("cred", "user_ns")?;
        let level = self.types.field("user_namespace", "level")?;
        self.code.load(1, task, cred).load(1, 1, place);
        self.code.load_half(1, 1, level).jump_if(1, If::Not, 0, yes);
        Ok(())
    }

    /// The inode of the program that a task runs, in register 1.
    fn program(&mut self, task: Register, nothing: &str) -> io::Result<()> {
        let way = [
            ("task_struct", "mm"),
            ("mm_struct", "exe_file"),
            ("file", "f_inode"),
        ];
        self.follow(1, task, &way, nothing)
    }

    fn all(&mut self, hook: Hook) -> io::Result<()> {
        // What the hook gets is where register 1 points to.
        self.code.copy(6, 1);
        match hook {
            Hook::Open => {
                self.code.load(9, 6, 0);
                self.listen()?;
                let place =
                    self.types.field("file", "f_path")? + self.types.field("path", "dentry")?;
                self.code.load(7, 9, place);
                self.look_above(&self.tables.protected, "", "found")?;
            }
            Hook::Connect => {
                self.code
                    .load(1, 6, 8)
                    .call(AsUnixSocket)
                    .jump_if(0, If::Equal, 0, "allow");
                let place =
                    self.types.field("unix_sock", "path")? + self.types.field("path", "dentry")?;
                self.code
                    .load(7, 0, place)
                    .jump_if(7, If::Equal, 0, "allow");
                self.look_above(&self.tables.protected, "", "found")?;
            }
            Hook::LoadCode => {
                self.code
                    .load(9, 6, 0)
                    .load(8, 6, 16)
                    .jump_if(9, If::Equal, 0, "allow");
                self.code
                    .jump_if(8, If::Has, libc::PROT_EXEC, "code")
                    .jump("allow")
                    .here("code");
                self.code.call(ThisTask).copy(7, 0);
                // The parts of a browser are in rooms, where they get nothing anyway.
                self.if_in_room(7, "allow")?;
                self.program(7, "allow")?;
                self.code
                    .store(10, -16, 1)
                    .look_up(&self.tables.programs, -16);
                self.code.jump_if(0, If::Equal, 0, "allow");
                self.code.load(1, 0, 0).jump_if(1, If::Equal, 0, "allow");
                let place =
                    self.types.field("file", "f_path")? + self.types.field("path", "dentry")?;
                self.code.load(7, 9, place);
                self.look_above(&self.tables.code, "", "allow")?;
                self.code.call(ThisTask).copy(7, 0);
                self.code.set(8, 0);
            }
            Hook::Control => {
                self.code.load(9, 6, 0).load(8, 6, 8);
                self.code
                    .jump_if(8, If::Has, ATTACH, "attach")
                    .jump("allow")
                    .here("attach");
                self.program(9, "allow")?;
                self.code
                    .store(10, -16, 1)
                    .look_up(&self.tables.programs, -16);
                self.code.jump_if(0, If::Equal, 0, "allow");
                self.code.call(ThisTask).copy(7, 0);
                self.if_in_room(7, "not root")?;
                self.if_root(7, "allow")?;
                self.code.here("not root");
                let process = self.types.field("task_struct", "tgid")?;
                self.code.load_half(1, 7, process).load_half(2, 9, process);
                self.code.jump_if_both(1, If::Equal, 2, "allow");
                self.code.set(8, 0);
            }
            Hook::StartControlled => {
                self.code.load(9, 6, 0);
                self.follow(
                    1,
                    9,
                    &[("linux_binprm", "file"), ("file", "f_inode")],
                    "allow",
                )?;
                self.code
                    .store(10, -16, 1)
                    .look_up(&self.tables.programs, -16);
                self.code.jump_if(0, If::Equal, 0, "allow");
                self.code.call(ThisTask).copy(7, 0);
                let controlled = self.types.field("task_struct", "ptrace")?;
                self.code
                    .load_half(1, 7, controlled)
                    .jump_if(1, If::Equal, 0, "allow");
                self.if_in_room(7, "not root")?;
                self.if_root(7, "allow")?;
                self.code.here("not root").set(8, 0);
            }
            _ => {
                for name in hook.names() {
                    self.code.load(7, 6, name * 8).store(10, -64, 7);
                    self.look_above(&self.tables.protected, &name.to_string(), "found")?;
                }
            }
        }
        if !matches!(hook, Hook::LoadCode | Hook::Control | Hook::StartControlled) {
            self.code.jump("allow");
            self.decide(hook)?;
        }
        self.refuse(hook)?;
        self.code.here("allow").end(0);
        Ok(())
    }

    /// If this is the thread that tells something, does it and lets it go on.
    fn listen(&mut self) -> io::Result<()> {
        let inode = self.types.field("file", "f_inode")?;
        self.code.call(ThreadAndProcess).only_half(0).copy(8, 0);
        self.code
            .store_number(10, -8, 0)
            .look_up(&self.tables.told, -8);
        self.code.jump_if(0, If::Equal, 0, "allow").copy(7, 0);
        self.code
            .load_half(1, 7, 0)
            .jump_if_both(1, If::Not, 8, "others");

        self.code
            .load(1, 9, inode)
            .store(10, -16, 1)
            .store(10, -48, 1);
        self.code.load(1, 7, 8).store(10, -32, 1).store(10, -40, 1);
        self.code.load(1, 7, 16).store(10, -24, 1).store(10, -56, 1);
        self.code.load_half(8, 7, 4);
        self.code.jump_if(8, If::Not, PROTECT, "not to protect");
        self.with(&self.tables.protected, Put, -16, -32);
        self.code
            .store(7, 32, 0)
            .jump("allow")
            .here("not to protect");
        self.code.jump_if(8, If::Not, UNPROTECT, "a program");
        self.with(&self.tables.protected, Remove, -16, -32);
        self.code.store(7, 32, 0).jump("allow").here("a program");
        self.code.jump_if(8, If::Not, TAKE_BACK, "to allow");
        self.with(&self.tables.allowed, Remove, -48, -56);
        self.code.store(7, 32, 0).jump("allow").here("to allow");
        self.code.jump_if(8, If::Not, CODE, "a program to allow");
        self.with(&self.tables.code, Put, -16, -32);
        self.code
            .store(7, 32, 0)
            .jump("allow")
            .here("a program to allow");
        self.code.jump_if(8, If::Not, ALLOW, "allow");
        self.with(&self.tables.allowed, Put, -48, -56);
        self.code.store(7, 32, 0).load(1, 7, 24).store(10, -56, 1);
        self.with(&self.tables.programs, Put, -16, -56);
        self.code.jump("allow").here("others");
        Ok(())
    }

    /// Goes from the name in register 7 up through its folders, to `found` if one of them is in the table.
    fn look_above(&mut self, table: &Table, which: &str, found: &str) -> io::Result<()> {
        let inode = self.types.field("dentry", "d_inode")?;
        let above = self.types.field("dentry", "d_parent")?;
        let nothing = format!("nothing above {which}");
        for _ in 0..DEEP {
            self.code.load(1, 7, inode).store(10, -16, 1);
            self.code.look_up(table, -16).jump_if(0, If::Not, 0, found);
            self.code
                .load(1, 7, above)
                .jump_if_both(1, If::Equal, 7, &nothing)
                .copy(7, 1);
        }
        self.code.here(&nothing);
        Ok(())
    }

    /// Goes to `allow` if the thing in register 8 is allowed for this process, or for one of those that started it.
    fn if_family(&mut self) -> io::Result<()> {
        let field = |name| self.types.field("task_struct", name);
        let (leader, parent) = (field("group_leader")?, field("real_parent")?);
        let (since, process) = (field("start_boottime")?, field("tgid")?);
        self.code.load(6, 7, leader);
        for step in 0..FAMILY {
            let next = format!("not for process {step}");
            self.code.load(1, 6, since).store(10, -48, 1);
            self.code
                .load_half(1, 6, process)
                .to_upper_half(1)
                .or(1, 8)
                .store(10, -40, 1);
            self.code
                .look_up(&self.tables.allowed, -48)
                .jump_if(0, If::Equal, 0, &next);
            self.code
                .load(1, 0, 0)
                .store(10, -56, 1)
                .call(TimeSinceStart);
            self.code
                .load(1, 10, -56)
                .jump_if_both(1, If::More, 0, "allow")
                .here(&next);
            self.code.load(6, 6, parent).load(6, 6, leader);
        }
        Ok(())
    }

    /// May this program have the thing whose entry is in register 0?
    fn decide(&mut self, hook: Hook) -> io::Result<()> {
        self.code.here("found").load(8, 0, 0);
        if matches!(hook, Hook::Connect) {
            self.code.load(1, 0, 8).jump_if(1, If::Equal, 0, "allow");
        }
        self.code.call(ThisTask).copy(7, 0);
        self.if_in_room(7, "refuse")?;
        self.if_root(7, "allow")?;
        self.program(7, "refuse")?;
        self.code.store(10, -48, 1).store(10, -40, 8);
        self.code
            .look_up(&self.tables.allowed, -48)
            .jump_if(0, If::Equal, 0, "not this program");
        self.code
            .load(6, 0, 0)
            .call(TimeSinceStart)
            .jump_if_both(6, If::More, 0, "allow");
        self.code.here("not this program");
        self.if_family()
    }

    /// Notes who it was, for the thing in register 8 and the task in register 7, and refuses. If there is no room for a note,
    /// it refuses without one.
    fn refuse(&mut self, hook: Hook) -> io::Result<()> {
        let field = |name| self.types.field("task_struct", name);
        let (leader, parent) = (field("group_leader")?, field("real_parent")?);
        let (since, process, name) = (field("start_boottime")?, field("tgid")?, field("comm")?);
        let number = Hook::ALL.iter().position(|one| *one == hook).unwrap_or(0);
        self.code.here("refuse").table(1, &self.tables.refused);
        self.code
            .set(2, SIZE as i32)
            .set(3, 0)
            .call(Reserve)
            .jump_if(0, If::Equal, 0, "no note");
        self.code
            .copy(6, 0)
            .store(6, 0, 8)
            .store_number(6, 8, number as i32);
        self.code.load(1, 7, leader);
        for step in 0..PROCESSES {
            let place = (CHAIN + step * PROCESS) as i16;
            self.code.load(2, 1, since).store(6, place, 2);
            self.code.load_half(2, 1, process).store(6, place + 8, 2);
            self.code.load(2, 1, name).store(6, place + 16, 2);
            self.code.load(2, 1, name + 8).store(6, place + 24, 2);
            self.code.load(1, 1, parent).load(1, 1, leader);
        }
        let file = FILE as i32;
        self.code.store_number(6, FILE as i16, 0);
        match hook {
            Hook::Open | Hook::LoadCode => {
                let place = self.types.field("file", "f_path")?;
                self.code
                    .copy(1, 9)
                    .plus(1, place.into())
                    .copy(2, 6)
                    .plus(2, file);
                self.code.set(3, FILE_ROOM as i32).call(PathOf);
            }
            _ if !hook.names().is_empty() => {
                let name =
                    self.types.field("dentry", "d_name")? + self.types.field("qstr", "name")?;
                self.code
                    .load(1, 10, -64)
                    .load(3, 1, name)
                    .copy(1, 6)
                    .plus(1, file);
                self.code.set(2, FILE_ROOM as i32).call(ReadText);
            }
            _ => {}
        }
        self.code.copy(1, 6).set(2, 0).call(Submit);
        self.code.here("no note").end(-libc::EPERM);
        Ok(())
    }
}
