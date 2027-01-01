//! The programs in the kernel, one for each hook. Most of them ask the same two questions: does this belong to something
//! protected, and may this program have it?
//!
//! They keep what they need in their small memory, at these places before its end:
//!
//! | Place | What |
//! | --- | --- |
//! | -8 | The number 0, for the only entry of a list |
//! | -16 | The inode of a file |
//! | -32 | What a table gets: a thing, and whether it includes sockets |
//! | -48 | Who may open something, and a thing: the key of [`Tables::allowed`] |
//! | -56 | Until when, or another number for a moment |
//! | -64 | The name that somebody wants to use or change |
//! | -72 | The name one step below the protected folder, or 0 |
//! | -80 | Why it isn't clear who this is: [`Doubt`] as a number |
//! | -96 | A process: when it began, and its number |
//! | -152 | A name with its thing: the key of [`Tables::open`] |
//! | -160 | What the hook got |
//! | -168, -192 | For each of up to two names, the reason it was allowed, the thing and the doubt (three words) |

use std::io;

use crate::Thing;
use crate::code::Call::{self, *};
use crate::code::{Code, If, Register};
use crate::load::Table;
use crate::refusals::{
    ACCESS_SIZE, AllowedBy, Audit, CHAIN, DOUBT, FILE, FILE_ROOM, PROCESS, PROCESSES, PROGRAM, SIZE,
};
use crate::types::Types;

#[cfg(test)]
mod tests;

/// So many folders above a file are looked at, because the kernel wants to see that a program ends. A file further down in
/// something protected is open to all.
pub const DEEP: usize = 64;

/// The longest name that can stay open, with the 0 at its end.
pub const NAME: usize = 48;
/// The thing before the name.
const THING: usize = 4;
/// Set in the thing for the last letters of a name in place of the first ones.
pub const AT_THE_END: Thing = 1 << 31;
/// So many letters at the end of a name are looked at.
pub const LAST: usize = 4;

#[derive(Debug)]
pub struct Tables {
    /// Which thread is telling something, and what: see [`Told`].
    pub told: Table,
    /// From an inode to its thing, and whether that includes sockets.
    pub protected: Table,
    /// Names right in a protected folder that stay open to everybody: a thing, and how the name begins or ends.
    pub open: Table,
    /// Folders that something protected is in, and which thing that is. They keep their names. With a second number that isn't 0,
    /// nobody but root can give them another one.
    pub above: Table,
    /// From a program and a thing to the time when that ends. A program is its number in `programs`, and a process is the time
    /// of its beginning, with its number beside the thing. The last two bits of the time are a [`Reach`].
    pub allowed: Table,
    /// From an inode to the number of the program, and whether it runs only code from known folders.
    pub programs: Table,
    /// The inodes of these folders.
    pub code: Table,
    /// Processes that have lost the right of their program, and why.
    pub lost: Table,
    /// From a room supervisor's start time and process number to its registered program number.
    pub supervisors: Table,
    pub refused: Table,
    pub audit: io::Result<crate::refusals::Audit>,
}

/// So many processes upward are looked at.
const FAMILY: usize = 16;

/// Whom something that is allowed for a process is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Reach {
    /// The process and all that it starts, also over others.
    Family = 0,
    /// Only the process, in all of its threads.
    Itself = 1,
    /// The process, and what it starts itself if that is the same program.
    Copies = 2,
}

/// What is protected, all at once. For [`Reach::Family`], this counts only one step up.
pub const EVERYTHING: Thing = Thing::MAX >> 1;

/// Why a program that could be the right one was refused all the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Doubt {
    /// It isn't allowed, and there is no more to it.
    None = 0,
    /// It has a room of its own, where it could be anything.
    Room = 1,
    /// It has loaded code of somebody else.
    Code = 2,
    /// It was started by something that controls it.
    Controlled = 3,
}

impl Doubt {
    pub(crate) fn of(number: u64) -> Doubt {
        let all = [Doubt::Room, Doubt::Code, Doubt::Controlled];
        let mut all = all.into_iter();
        all.find(|doubt| *doubt as u64 == number)
            .unwrap_or(Doubt::None)
    }
}

/// Where something is written down that only the kernel can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Into {
    Protected = 1,
    Above = 2,
    Programs = 3,
    Code = 4,
}

impl Into {
    const ALL: [Into; 4] = [Into::Protected, Into::Above, Into::Programs, Into::Code];

    fn of(self, tables: &Tables) -> &Table {
        match self {
            Into::Protected => &tables.protected,
            Into::Above => &tables.above,
            Into::Programs => &tables.programs,
            Into::Code => &tables.code,
        }
    }
}

/// What the next opening of a thread is about.
#[derive(Debug, Clone, Copy)]
pub struct Told {
    pub into: Into,
    /// `None` takes it out.
    pub what: Option<[u64; 2]>,
}

/// The program in the kernel puts its answer in place of this.
const UNHEARD: u64 = 1;
/// Beside the number of a table: take it out.
const OUT: i32 = 16;

impl Tables {
    /// Nobody tells anything with `None`.
    pub fn tell(&self, told: Option<Told>) -> io::Result<()> {
        let Some(told) = told else {
            return self.told.set_first(&[0; 4]);
        };
        let what = told.into as u64 | if told.what.is_none() { OUT as u64 } else { 0 };
        let [first, second] = told.what.unwrap_or_default();
        let thread = rustix::thread::gettid().as_raw_nonzero().get() as u64;
        self.told
            .set_first(&[thread | what << 32, first, second, UNHEARD])
    }

    /// Whether the last thing was heard. A kernel without `bpf` in `/sys/kernel/security/lsm` takes these programs and never
    /// asks them.
    pub fn heard(&self) -> io::Result<()> {
        match self.told.first::<4>()?[3] {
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
    /// Of somebody else, in a program that runs only its own. It goes on, but as an ordinary program.
    LoadCode,
    /// As a debugger does it, with a program that is allowed something.
    Control,
    /// Such a program, while something controls it already. It goes on as an ordinary one, too.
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

    /// Whether this kernel should let it ask for the path of the program. If it doesn't, a note has only the name.
    pub fn may_say_program(self) -> bool {
        self.is_about_a_file() && !matches!(self, Hook::Link | Hook::CreateFolder | Hook::Connect)
    }

    /// Whether it is about a file, and not about the code of a program.
    pub fn is_about_a_file(self) -> bool {
        !matches!(self, Hook::LoadCode | Hook::Control | Hook::StartControlled)
    }
}

/// These refuse nothing. They only forget what is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Silent {
    /// The place of an inode in memory goes to another one, so it has to leave all tables. Otherwise an ordinary folder that comes
    /// after a protected one would count as that.
    Inode,
    /// The number of a process goes to another one.
    Process,
    /// A program starts, and nothing of what was in the process before is left.
    Start,
}

impl Silent {
    pub const ALL: [Silent; 3] = [Silent::Inode, Silent::Process, Silent::Start];

    pub fn name(self) -> &'static str {
        match self {
            Silent::Inode => "inode_free_security",
            Silent::Process => "task_free",
            Silent::Start => "bprm_committing_creds",
        }
    }
}

/// `/proc` counts the beginning of a process in hundredths of a second, and so do all of these. No number of a process comes again within one.
const TICK: i32 = 10_000_000;

/// Mode 2 is to change a process, and to read its memory or take a descriptor from it. Looking at `/proc` is another one.
const ATTACH: i32 = 2;
/// Check real credentials, as for process_vm_readv, process_vm_writev and pidfd_getfd.
const REAL_CREDS: i32 = 0x10;
/// Of the mode of an inode.
const SORT: i32 = libc::S_IFMT as i32;

struct Writer<'a> {
    code: Code,
    says_program: bool,
    types: &'a Types,
    tables: &'a Tables,
}

/// Linux asks the same question about debugging, reading and writing. Check both saved
/// system calls on x86-64, where the room listener also recognises i386 and x32 programs.
/// The room validates the actual seccomp notification around each read.
struct Inspection {
    status: i16,
    syscall: i16,
    seccomp: i16,
}

impl Inspection {
    fn fields(types: &Types) -> io::Result<Self> {
        let within = |part, field| -> io::Result<i16> {
            Ok(types.field("task_struct", part)? + types.field(part, field)?)
        };
        Ok(Self {
            status: within("thread_info", "status")?,
            syscall: types.field("pt_regs", "orig_ax")?,
            seccomp: within("seccomp", "mode")?,
        })
    }

    fn check(&self, code: &mut Code, no: &str) {
        const COMPAT: i32 = 2; // TS_COMPAT, a 32-bit call, irrespective of the program.
        const X32: i32 = 0x4000_0000;
        code.load_half(1, 7, self.status)
            .jump_if(1, If::Has, COMPAT, no)
            .copy(1, 7)
            .call(TaskRegisters)
            .load_half(1, 0, self.syscall)
            .jump_if(1, If::Not, libc::SYS_process_vm_readv as i32, no)
            .load_half(1, 9, self.seccomp)
            .jump_if(1, If::Not, libc::SECCOMP_MODE_FILTER as i32, no)
            .copy(1, 9)
            .call(TaskRegisters)
            .load_half(1, 0, self.syscall)
            .load_half(2, 9, self.status)
            .jump_if(2, If::Has, COMPAT, "i386")
            .jump_if(1, If::Equal, libc::SYS_execve as i32, "starting")
            .jump_if(1, If::Equal, libc::SYS_execveat as i32, "starting")
            .jump_if(1, If::Equal, X32 | 520, "starting")
            .jump_if(1, If::Equal, X32 | 545, "starting")
            .jump(no)
            .here("i386")
            .jump_if(1, If::Equal, 11, "starting")
            .jump_if(1, If::Not, 358, no)
            .here("starting");
    }
}

/// With `says_program`, a note has the whole path of the program. The kernel lets only some hooks ask for that.
pub fn code(
    hook: Hook,
    says_program: bool,
    supervise: bool,
    types: &Types,
    tables: &Tables,
) -> io::Result<Vec<u8>> {
    write(types, tables, |writer| {
        writer.says_program = says_program;
        writer.all(hook, supervise)
    })
}

pub fn silent(hook: Silent, types: &Types, tables: &Tables) -> io::Result<Vec<u8>> {
    write(types, tables, |writer| writer.forget(hook))
}

fn write(
    types: &Types,
    tables: &Tables,
    with: impl FnOnce(&mut Writer) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let mut writer = Writer {
        code: Code::default(),
        says_program: false,
        types,
        tables,
    };
    with(&mut writer)?;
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

    /// The task as one that nobody vouches for, in register 1. From there, a program can go up from one process to the next. The
    /// kernel would look through all of its types at each step otherwise, to find out how far it trusts what comes next, and that takes two
    /// milliseconds each time. A task that is gone meanwhile reads as zeros.
    fn start_here(&mut self, task: Register) -> io::Result<()> {
        self.code.copy(1, task);
        if let Ok(function) = self.types.function("bpf_rdonly_cast") {
            let task = self.types.structure("task_struct")?;
            self.code
                .set(2, task as i32)
                .call_function(function)
                .copy(1, 0);
        }
        Ok(())
    }

    /// The place of a file's name, for `look_above`.
    fn name_of_file(&self) -> io::Result<i16> {
        Ok(self.types.field("file", "f_path")? + self.types.field("path", "dentry")?)
    }

    fn all(&mut self, hook: Hook, supervise: bool) -> io::Result<()> {
        // What the hook gets is where register 1 points to.
        self.code.copy(6, 1).store(10, -160, 1);
        match hook {
            Hook::Open => {
                self.code.load(9, 6, 0);
                self.listen()?;
                // What is in a folder can be seen by everybody. Each of the files in it is asked about by itself.
                let (inode, mode) = (
                    self.types.field("file", "f_inode")?,
                    self.types.field("inode", "i_mode")?,
                );
                self.code.load(1, 9, inode).load_quarter(1, 1, mode);
                self.code.and(1, SORT);
                self.code
                    .jump_if(1, If::Equal, libc::S_IFDIR as i32, "allow");
                let place = self.name_of_file()?;
                self.code.load(7, 9, place);
                self.look_above(&self.tables.protected, "", "found")?;
                self.code.jump("allow");
                self.decide(hook, "", "allow", None)?;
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
                if self.tables.audit.is_ok() {
                    self.code.store(10, -64, 7);
                }
                self.look_above(&self.tables.protected, "", "found")?;
                self.code.jump("allow");
                self.decide(hook, "", "allow", None)?;
            }
            Hook::LoadCode => self.load_code()?,
            Hook::Control => self.control(supervise)?,
            Hook::StartControlled => self.start_controlled()?,
            _ => {
                // A link or a rename may cross two protected places. Report neither until both checks have passed.
                let both = hook.names().len() > 1 && self.tables.audit.is_ok();
                let names = || {
                    hook.names()
                        .iter()
                        .enumerate()
                        .map(|(at, &name)| (name, -168 - 24 * at as i16))
                };
                for (name, slot) in names() {
                    let (which, next) = (name.to_string(), format!("next to {name}"));
                    if both {
                        self.code
                            .store_number(10, slot, 0)
                            .store_number(10, slot - 8, 0)
                            .store_number(10, slot - 16, 0);
                    }
                    self.code
                        .load(6, 10, -160)
                        .load(7, 6, name * 8)
                        .store(10, -64, 7);
                    if matches!(hook, Hook::Rename) {
                        self.keep_above(&which)?;
                    }
                    self.look_above(&self.tables.protected, &which, &format!("found{which}"))?;
                    self.code.jump(&next);
                    // A program that may have the one may still not put it in the place of the other.
                    self.decide(hook, &which, &next, both.then_some(slot))?;
                    self.code.here(&next);
                }
                if both && let Ok(audit) = &self.tables.audit {
                    for (name, slot) in names() {
                        let skip = format!("no access for {name}");
                        self.code
                            .load(1, 10, slot)
                            .jump_if(1, If::Equal, 0, &skip)
                            .load(8, 10, slot - 8)
                            .load(2, 10, slot - 16)
                            .store(10, -80, 2)
                            .load(6, 10, -160)
                            .load(7, 6, name * 8)
                            .store(10, -64, 7)
                            .call(ThisTask)
                            .copy(7, 0);
                        self.note(hook, Some((audit, slot)))?;
                        self.code.here(&skip);
                    }
                }
                self.code.jump("allow");
            }
        }
        self.code.here("refuse");
        self.note(hook, None)?;
        self.code.end(-libc::EPERM);
        if matches!(hook, Hook::LoadCode | Hook::StartControlled) {
            self.code.here("lost");
            self.note(hook, None)?;
        }
        self.code.here("allow").end(0);
        Ok(())
    }

    /// A program that runs only its own code is about to have some of somebody else. From then on it is an ordinary program.
    fn load_code(&mut self) -> io::Result<()> {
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
        self.code.load(1, 0, 8).jump_if(1, If::Equal, 0, "allow");
        self.code.load(1, 0, 0).store(10, -48, 1);
        let place = self.name_of_file()?;
        self.code.load(7, 9, place);
        self.look_above(&self.tables.code, "code", "allow")?;
        // Firefox keeps some of its code beside its profiles. Whoever could put it there could do everything else, too.
        self.code.load(7, 9, place);
        self.look_above(&self.tables.protected, "", "found")?;
        self.code.jump("somebody else's").here("found");
        self.code.load(8, 0, 0);
        self.unless_open("", "somebody else's")?;
        self.code
            .store(10, -40, 8)
            .look_up(&self.tables.allowed, -48)
            .jump_if(0, If::Not, 0, "allow");
        self.code.here("somebody else's").call(ThisTask).copy(7, 0);
        self.lose(Doubt::Code)
    }

    /// The process in register 7 is an ordinary one from now on. Goes to `lost`, or to `refuse` if there is no room to write it down.
    fn lose(&mut self, why: Doubt) -> io::Result<()> {
        self.process(7)?;
        self.code
            .store_number(10, -56, why as i32)
            .store_number(10, -80, why as i32);
        self.with(&self.tables.lost, Put, -96, -56);
        self.code
            .set(8, 0)
            .jump_if(0, If::Not, 0, "refuse")
            .jump("lost");
        Ok(())
    }

    fn control(&mut self, supervise: bool) -> io::Result<()> {
        // The hook gets an unsigned int for the mode in an eight-byte argument slot.
        self.code.load(9, 6, 0).load(8, 6, 8).only_half(8);
        self.code
            .store_number(10, -80, 0)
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
        // One that has nothing any more is an ordinary program.
        self.process(9)?;
        self.code
            .look_up(&self.tables.lost, -96)
            .jump_if(0, If::Not, 0, "allow");
        let process = self.types.field("task_struct", "tgid")?;
        self.code.load_half(1, 7, process).load_half(2, 9, process);
        self.code.jump_if_both(1, If::Equal, 2, "allow");
        if supervise {
            self.inspection()?;
        }
        self.code.set(8, 0);
        Ok(())
    }

    /// Only the original, still trusted supervisor on the host. Register 7 is the caller, 9 the
    /// target thread, still running the old program while the room decides about the new one.
    fn inspection(&mut self) -> io::Result<()> {
        let no = "no inspection";
        let field = |name| self.types.field("task_struct", name);
        let leader = field("group_leader")?;
        let parent = field("real_parent")?;
        let tgid = field("tgid")?;
        let traced = field("ptrace")?;
        self.code.jump_if(8, If::Not, ATTACH | REAL_CREDS, no);
        self.process(7)?;
        self.code
            .look_up(&self.tables.supervisors, -96)
            .jump_if(0, If::Equal, 0, no)
            .load(6, 0, 0)
            .look_up(&self.tables.lost, -96)
            .jump_if(0, If::Not, 0, no)
            .load_half(1, 7, traced)
            .jump_if(1, If::Not, 0, no);
        self.if_in_room(7, no)?;
        self.program(7, no)?;
        self.code
            .store(10, -16, 1)
            .look_up(&self.tables.programs, -16)
            .jump_if(0, If::Equal, 0, no)
            .load(1, 0, 0)
            .jump_if_both(1, If::Not, 6, no);
        self.if_in_room(9, "inside")?;
        self.code.jump(no).here("inside");
        let calls = Inspection::fields(self.types)?;
        calls.check(&mut self.code, no);
        // The threads doing the reads may differ. They must belong to the very process
        // above the app, and the app cannot pass this right on to its children.
        self.start_here(9)?;
        self.code.load_half(2, 7, tgid).load(1, 1, leader);
        for _ in 0..FAMILY {
            self.code
                .load(1, 1, parent)
                .load(1, 1, leader)
                .load_half(3, 1, tgid)
                .jump_if_both(3, If::Equal, 2, "allow");
        }
        self.code.here(no);
        Ok(())
    }

    fn start_controlled(&mut self) -> io::Result<()> {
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
        self.lose(Doubt::Controlled)
    }

    /// Takes what is over out of the tables.
    fn forget(&mut self, hook: Silent) -> io::Result<()> {
        self.code.copy(6, 1).load(9, 6, 0);
        match hook {
            Silent::Inode => {
                self.code.store(10, -16, 9);
                for into in Into::ALL {
                    let next = format!("not in {}", into as i32);
                    let table = into.of(self.tables);
                    self.code
                        .look_up(table, -16)
                        .jump_if(0, If::Equal, 0, &next);
                    self.with(table, Remove, -16, -32);
                    self.code.here(&next);
                }
            }
            Silent::Process => {
                let (thread, process) = (
                    self.types.field("task_struct", "pid")?,
                    self.types.field("task_struct", "tgid")?,
                );
                // Only the first thread stands for the process.
                self.code.load_half(1, 9, thread).load_half(2, 9, process);
                self.code.jump_if_both(1, If::Not, 2, "allow");
                let since = self.types.field("task_struct", "start_boottime")?;
                self.code.store(10, -88, 2).load(1, 9, since);
                self.code.divide(1, TICK).store(10, -96, 1);
                self.with(&self.tables.lost, Remove, -96, -32);
                self.with(&self.tables.supervisors, Remove, -96, -32);
            }
            Silent::Start => {
                self.code.call(ThisTask).copy(7, 0);
                self.process(7)?;
                self.with(&self.tables.supervisors, Remove, -96, -32);
                let controlled = self.types.field("task_struct", "ptrace")?;
                self.code
                    .load_half(1, 7, controlled)
                    .jump_if(1, If::Not, 0, "allow");
                self.with(&self.tables.lost, Remove, -96, -32);
            }
        }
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

        self.code.load(1, 9, inode).store(10, -16, 1);
        self.code.load(1, 7, 8).store(10, -32, 1);
        self.code.load(1, 7, 16).store(10, -24, 1);
        self.code.load_half(8, 7, 4);
        for into in Into::ALL {
            for (what, call) in [(into as i32, Put), (into as i32 | OUT, Remove)] {
                let next = format!("not {what}");
                self.code.jump_if(8, If::Not, what, &next);
                self.with(into.of(self.tables), call, -16, -32);
                self.code.store(7, 24, 0).jump("allow").here(&next);
            }
        }
        self.code.jump("allow").here("others");
        Ok(())
    }

    /// Goes from the name in register 7 up through its folders, to `found` if one of them is in the table. The name one step below
    /// that one is at -72 then.
    fn look_above(&mut self, table: &Table, which: &str, found: &str) -> io::Result<()> {
        let inode = self.types.field("dentry", "d_inode")?;
        let above = self.types.field("dentry", "d_parent")?;
        let nothing = format!("nothing above {which}");
        self.code.store_number(10, -72, 0);
        for _ in 0..DEEP {
            self.code.load(1, 7, inode).store(10, -16, 1);
            self.code.look_up(table, -16).jump_if(0, If::Not, 0, found);
            self.code
                .load(1, 7, above)
                .jump_if_both(1, If::Equal, 7, &nothing)
                .store(10, -72, 7)
                .copy(7, 1);
        }
        self.code.here(&nothing);
        Ok(())
    }

    /// Goes to `open` if the name one step below the protected folder is one that everybody may have. The thing is in register 8.
    fn unless_open(&mut self, which: &str, open: &str) -> io::Result<()> {
        let name = self.types.field("dentry", "d_name")?;
        let (text, length) = (
            name + self.types.field("qstr", "name")?,
            name + self.types.field("qstr", "len")?,
        );
        let closed = format!("closed {which}");
        self.code.load(7, 10, -72).jump_if(7, If::Equal, 0, &closed);
        let key = -152_i16;
        let start = key + 8;
        let whole = (THING + NAME) as i32 * 8;
        let names = |code: &mut Code, bits: i32, end: Thing| {
            code.copy(2, 8);
            if end != 0 {
                code.or_number(2, end as i32);
            }
            code.upper_half(2).or_number(2, bits).store(10, key, 2);
            for place in 0..NAME as i16 / 8 {
                code.store_number(10, start + place * 8, 0);
            }
        };
        names(&mut self.code, whole, 0);
        self.code.load(3, 7, text).copy(1, 10).plus(1, start.into());
        self.code.set(2, NAME as i32).call(ReadText);
        self.code
            .look_up(&self.tables.open, key)
            .jump_if(0, If::Not, 0, open);
        self.code
            .load_half(2, 7, length)
            .jump_if(2, If::Less, LAST as i32, &closed);
        self.code.load(3, 7, text).add_register(3, 2);
        self.code.plus(3, -(LAST as i32)).store(10, -56, 3);
        names(&mut self.code, (THING + LAST) as i32 * 8, AT_THE_END);
        self.code
            .load(3, 10, -56)
            .copy(1, 10)
            .plus(1, start.into())
            .set(2, LAST as i32)
            .call(ReadMemory);
        self.code
            .look_up(&self.tables.open, key)
            .jump_if(0, If::Not, 0, open);
        self.code.here(&closed);
        Ok(())
    }

    /// A folder that something protected is in keeps its name, or nobody would find that again. The name is at -64.
    fn keep_above(&mut self, which: &str) -> io::Result<()> {
        let inode = self.types.field("dentry", "d_inode")?;
        let over = format!("not above {which}");
        self.code.load(1, 7, inode).store(10, -16, 1);
        self.code
            .look_up(&self.tables.above, -16)
            .jump_if(0, If::Equal, 0, &over);
        self.code.load(8, 0, 0).load(9, 0, 8);
        self.code.call(ThisTask).copy(7, 0).store_number(10, -80, 0);
        self.if_in_room(7, "refuse")?;
        self.if_root(7, &over)?;
        self.code.jump_if(9, If::Not, 0, "refuse");
        self.may(&format!("above{which}"), &over, &over, &over)?;
        self.code.here(&over).load(7, 10, -64);
        Ok(())
    }

    /// The process that a task belongs to, at -96.
    fn process(&mut self, task: Register) -> io::Result<()> {
        let field = |name| self.types.field("task_struct", name);
        let (leader, since, process) = (
            field("group_leader")?,
            field("start_boottime")?,
            field("tgid")?,
        );
        self.code
            .load(1, task, leader)
            .load(2, 1, since)
            .divide(2, TICK)
            .store(10, -96, 2)
            .load_half(2, 1, process)
            .store(10, -88, 2);
        Ok(())
    }

    /// Goes to `yes` if the thing in register 8 is allowed for this process, or for one of those that started it, and to `refuse` if
    /// not.
    fn if_family(&mut self, which: &str, yes: &str) -> io::Result<()> {
        let field = |name| self.types.field("task_struct", name);
        let (leader, parent) = (field("group_leader")?, field("real_parent")?);
        let (since, process) = (field("start_boottime")?, field("tgid")?);
        self.start_here(7)?;
        self.code.load(6, 1, leader);
        for step in 0..FAMILY {
            let next = format!("{which} not for process {step}");
            for everything in [false, true] {
                // Nobody gets everything together with all that they start.
                if everything && step > 1 {
                    continue;
                }
                let other = format!("{next} {everything}");
                self.code
                    .load(1, 6, since)
                    .divide(1, TICK)
                    .store(10, -48, 1);
                self.code.load_half(1, 6, process).upper_half(1);
                if everything {
                    self.code.or_number(1, EVERYTHING as i32);
                } else {
                    self.code.or(1, 8);
                }
                self.code.store(10, -40, 1);
                self.code
                    .look_up(&self.tables.allowed, -48)
                    .jump_if(0, If::Equal, 0, &other);
                self.code
                    .load(1, 0, 0)
                    .store(10, -56, 1)
                    .call(TimeSinceStart);
                self.code
                    .load(1, 10, -56)
                    .jump_if_both(1, If::NotMore, 0, &other)
                    .and(1, 3)
                    .jump_if(1, If::Equal, Reach::Family as i32, yes);
                // The others are for one program, and count only while it is nothing but that.
                self.code
                    .load(2, 10, -80)
                    .jump_if(2, If::More, Doubt::Room as i32, &other);
                match step {
                    0 => _ = self.code.jump(yes),
                    1 => {
                        self.code.jump_if(1, If::Not, Reach::Copies as i32, &other);
                        // In a room, it could say that it is a copy.
                        self.code.jump_if(2, If::Not, 0, &other);
                        self.program(7, &other)?;
                        self.code.store(10, -56, 1);
                        self.program(6, &other)?;
                        self.code
                            .load(2, 10, -56)
                            .jump_if_both(1, If::Equal, 2, yes);
                    }
                    _ => {}
                }
                self.code.here(&other);
            }
            self.code.load(6, 6, parent).load(6, 6, leader);
        }
        self.code.jump("refuse");
        Ok(())
    }

    /// May this program have the thing whose entry is in register 0? Goes to `yes` or to `refuse`.
    fn decide(&mut self, hook: Hook, which: &str, yes: &str, later: Option<i16>) -> io::Result<()> {
        self.code.here(&format!("found{which}")).load(8, 0, 0);
        if matches!(hook, Hook::Connect) {
            self.code.load(1, 0, 8).jump_if(1, If::Equal, 0, yes);
        }
        self.unless_open(which, yes)?;
        self.code.call(ThisTask).copy(7, 0).store_number(10, -80, 0);
        let Ok(audit) = &self.tables.audit else {
            return self.may(which, yes, yes, yes);
        };
        let program = format!("allowed program {which}");
        let process = format!("allowed process {which}");
        let record = format!("allowed access {which}");
        self.may(which, yes, &program, &process)?;
        let slot = later.unwrap_or(-168);
        self.code
            .here(&program)
            .set(1, AllowedBy::Program as i32)
            .jump(&record)
            .here(&process)
            .set(1, AllowedBy::Process as i32)
            .here(&record)
            .store(10, slot, 1);
        if later.is_some() {
            self.code
                .store(10, slot - 8, 8)
                .load(1, 10, -80)
                .store(10, slot - 16, 1);
        } else {
            self.note(hook, Some((audit, slot)))?;
        }
        self.code.jump(yes);
        Ok(())
    }

    /// The same for the task in register 7 and the thing in register 8.
    fn may(&mut self, which: &str, root: &str, program: &str, process: &str) -> io::Result<()> {
        let (room, others) = (
            format!("{which} in a room"),
            format!("{which} not this program"),
        );
        self.if_in_room(7, &room)?;
        self.if_root(7, root)?;
        self.process(7)?;
        let ordinary = format!("{which} has lost nothing");
        self.code
            .look_up(&self.tables.lost, -96)
            .jump_if(0, If::Equal, 0, &ordinary)
            .load(1, 0, 0)
            .store(10, -80, 1)
            .jump(&others)
            .here(&ordinary);
        self.program(7, &others)?;
        self.code
            .store(10, -16, 1)
            .look_up(&self.tables.programs, -16)
            .jump_if(0, If::Equal, 0, &others);
        self.code
            .load(1, 0, 0)
            .store(10, -48, 1)
            .store(10, -40, 8)
            .look_up(&self.tables.allowed, -48)
            .jump_if(0, If::Equal, 0, &others);
        self.code
            .load(6, 0, 0)
            .call(TimeSinceStart)
            .jump_if_both(6, If::More, 0, program)
            .jump(&others);
        self.code
            .here(&room)
            .store_number(10, -80, Doubt::Room as i32);
        self.code.here(&others);
        self.if_family(which, process)
    }

    /// Notes who it was, for the thing in register 8 and the task in register 7. If there is no room for a note, it goes on without
    /// one.
    fn note(&mut self, hook: Hook, access: Option<(&Audit, i16)>) -> io::Result<()> {
        let field = |name| self.types.field("task_struct", name);
        let (leader, parent) = (field("group_leader")?, field("real_parent")?);
        let (since, process, name) = (field("start_boottime")?, field("tgid")?, field("comm")?);
        let number = Hook::ALL.iter().position(|one| *one == hook).unwrap_or(0);
        // It is written twice for some hooks.
        let full = format!("no room for a note {}", self.code.length());
        let (ring, size) = match access {
            Some((audit, _)) => (&audit.ring, ACCESS_SIZE),
            None => (&self.tables.refused, SIZE),
        };
        self.code
            .table(1, ring)
            .set(2, size as i32)
            .set(3, 0)
            .call(Reserve);
        if let Some((audit, slot)) = access {
            let reserved = format!("reserved {full}");
            // A full ring changes no decision. Count the missing records separately from refusals.
            self.code
                .jump_if(0, If::Not, 0, &reserved)
                .store_number(10, -8, 0)
                .look_up(&audit.missed, -8)
                .jump_if(0, If::Equal, 0, &full)
                .set(1, 1)
                .add_at(0, 1)
                .jump(&full)
                .here(&reserved)
                .load(1, 10, slot)
                .store(0, SIZE as i16, 1);
        } else {
            self.code.jump_if(0, If::Equal, 0, &full);
        }
        self.code
            .copy(6, 0)
            .store(6, 0, 8)
            .store_number(6, 8, number as i32)
            .load(1, 10, -80)
            .store(6, DOUBT as i16, 1);
        self.start_here(7)?;
        self.code.load(1, 1, leader);
        for step in 0..PROCESSES {
            let place = (CHAIN + step * PROCESS) as i16;
            self.code
                .load(2, 1, since)
                .divide(2, TICK)
                .store(6, place, 2);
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
            _ if !hook.names().is_empty() || (hook == Hook::Connect && access.is_some()) => {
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
        self.code.store_number(6, PROGRAM as i16, 0);
        if self.says_program {
            let unknown = format!("no program {full}");
            let way = [("task_struct", "mm"), ("mm_struct", "exe_file")];
            self.follow(1, 7, &way, &unknown)?;
            let place = self.types.field("file", "f_path")?;
            self.code
                .plus(1, place.into())
                .copy(2, 6)
                .plus(2, PROGRAM as i32);
            self.code
                .set(3, FILE_ROOM as i32)
                .call(PathOf)
                .here(&unknown);
        }
        // The reader of allowed accesses yields after one batch. Wake it also for notes that arrived as it was reading.
        const FORCE_WAKEUP: i32 = 2;
        let wake = if access.is_some() { FORCE_WAKEUP } else { 0 };
        self.code.copy(1, 6).set(2, wake).call(Submit).here(&full);
        Ok(())
    }
}
