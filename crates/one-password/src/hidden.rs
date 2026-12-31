//! Starts a program with arguments that no other program can read.
//!
//! `/proc/<pid>/cmdline` shows the arguments of a program to every program of this computer, whoever it belongs to. The kernel shows the place where
//! they were put at the start. The program itself doesn't look there: it gets a list with pointers. So a secret goes along in the environment,
//! which only the same user can read, and **before the program has done its first step, its pointer is turned to that text.** What everybody sees in
//! `/proc` is `…`. Then the entry in the environment is turned to a harmless one, or a daemon that the program starts would keep the secret.
//!
//! That needs `ptrace` for a child of one's own, so a service that uses it can't forbid `ptrace` to itself.

use std::ffi::{OsStr, OsString};
use std::io::{self, Error};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};

/// What stands in the visible arguments instead.
const SHOWN: &str = "…";

/// What stands in the environment instead, once the program has its arguments.
const INSTEAD: (&str, &str) = ("DOMA_HIDDEN", "1");

/// A command, some arguments of which nobody sees.
pub struct Hidden {
    command: Command,
    /// The program is the first one.
    arguments: usize,
    /// Which argument, and the name of its variable.
    hidden: Vec<(usize, String)>,
}

impl Hidden {
    pub fn new(program: impl AsRef<OsStr>) -> Hidden {
        Hidden {
            command: Command::new(program),
            arguments: 1,
            hidden: Vec::new(),
        }
    }

    pub fn arg(&mut self, argument: impl AsRef<OsStr>) -> &mut Hidden {
        self.command.arg(argument);
        self.arguments += 1;
        self
    }

    pub fn args(&mut self, arguments: impl IntoIterator<Item = impl AsRef<OsStr>>) -> &mut Hidden {
        for argument in arguments {
            self.arg(argument);
        }
        self
    }

    /// One that nobody sees. `Err` if it has a zero in it, or more than 128 KB, which is what the kernel takes.
    pub fn hidden(&mut self, argument: impl AsRef<OsStr>) -> io::Result<&mut Hidden> {
        let argument = argument.as_ref();
        if argument.as_bytes().contains(&0) || argument.len() > 120 * 1024 {
            return Err(Error::from(io::ErrorKind::InvalidInput));
        }
        let name = format!("{}_{}", INSTEAD.0, self.hidden.len());
        self.command.env(INSTEAD.0, INSTEAD.1);
        self.command.env(&name, argument);
        self.hidden.push((self.arguments, name));
        Ok(self.arg(SHOWN))
    }

    /// For everything else: the environment, the folder, where it reads from and writes to. No arguments, or the wrong ones would be hidden.
    pub fn command(&mut self) -> &mut Command {
        &mut self.command
    }

    /// Starts it. If the secrets can't be handed over, it never runs.
    pub fn spawn(&mut self) -> io::Result<Child> {
        if self.hidden.is_empty() {
            return self.command.spawn();
        }
        // SAFETY: one call to the kernel between fork and exec, which takes no memory and no lock.
        unsafe {
            self.command.pre_exec(
                || match libc::ptrace(libc::PTRACE_TRACEME, 0, 0usize, 0usize) {
                    -1 => Err(Error::last_os_error()),
                    _ => Ok(()),
                },
            );
        }
        let mut child = self.command.spawn()?;
        match self.hand_over(&child) {
            Ok(()) => Ok(child),
            Err(why) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(why)
            }
        }
    }

    fn hand_over(&self, child: &Child) -> io::Result<()> {
        let program = Stopped::wait(child)?;
        // The list as the kernel has put it on the stack: how many arguments, a pointer for each, a zero, the environment, a zero.
        let start = program.stack()?;
        let there = program.number(start)?;
        if there != self.arguments as u64 {
            return Err(Error::other("the program was started with other arguments"));
        }
        let arguments = start + 8;
        let environment = arguments + 8 * (there + 1);
        let find = |start: &str| {
            let mut at = environment;
            loop {
                match program.number(at)? {
                    0 => return Err(Error::other("a hidden argument didn't come along")),
                    text if program.starts_with(text, start.as_bytes())? => return Ok((at, text)),
                    _ => at += 8,
                }
            }
        };
        let (_, instead) = find(&format!("{}={}", INSTEAD.0, INSTEAD.1))?;
        for (argument, name) in &self.hidden {
            let start = format!("{name}=");
            let (at, text) = find(&start)?;
            program.put(arguments + 8 * *argument as u64, text + start.len() as u64)?;
            // The list has to stay as long as it is, because what the kernel says about itself comes right behind it.
            program.put(at, instead)?;
        }
        program.go()
    }
}

/// A child that the kernel has stopped right after `exec`, before its first step.
struct Stopped(libc::pid_t);

impl Stopped {
    fn wait(child: &Child) -> io::Result<Stopped> {
        let pid = child.id() as libc::pid_t;
        let mut state = 0;
        loop {
            // SAFETY: `state` is there for as long as the call takes, and the child is one of ours that nobody has waited for.
            if unsafe { libc::waitpid(pid, &raw mut state, 0) } == pid {
                break;
            }
            let why = Error::last_os_error();
            if why.kind() != io::ErrorKind::Interrupted {
                return Err(why);
            }
        }
        if libc::WIFSTOPPED(state) && libc::WSTOPSIG(state) == libc::SIGTRAP {
            Ok(Stopped(pid))
        } else {
            Err(Error::other("the program didn't stand still at its start"))
        }
    }

    /// Where the list begins.
    fn stack(&self) -> io::Result<u64> {
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", self.0))?;
        // The name of the program stands in brackets and may have anything in it. The place of the stack is the 28th value, and the state is
        // the third.
        let values = stat.rsplit_once(") ").map(|(_, values)| values);
        let place = values.and_then(|values| values.split(' ').nth(25)?.parse().ok());
        place.ok_or_else(|| Error::other("nobody knows where the arguments are"))
    }

    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<usize> {
        let here = libc::iovec {
            iov_base: into.as_mut_ptr().cast(),
            iov_len: into.len(),
        };
        let there = libc::iovec {
            iov_base: at as *mut libc::c_void,
            iov_len: into.len(),
        };
        // SAFETY: it writes at most `into.len()` bytes into `into`. The other address is only looked up in the child.
        let read =
            unsafe { libc::process_vm_readv(self.0, &raw const here, 1, &raw const there, 1, 0) };
        usize::try_from(read).map_err(|_| Error::last_os_error())
    }

    fn number(&self, at: u64) -> io::Result<u64> {
        let mut bytes = [0; 8];
        match self.read(at, &mut bytes)? {
            8 => Ok(u64::from_ne_bytes(bytes)),
            _ => Err(Error::other("the list of arguments ends too early")),
        }
    }

    fn starts_with(&self, at: u64, with: &[u8]) -> io::Result<bool> {
        let mut bytes = vec![0; with.len()];
        // The last text may be shorter than that, with nothing behind it.
        Ok(self.read(at, &mut bytes).unwrap_or_default() == with.len() && bytes == with)
    }

    fn put(&self, at: u64, number: u64) -> io::Result<()> {
        // SAFETY: the child stands still, and `at` is on its list.
        match unsafe { libc::ptrace(libc::PTRACE_POKEDATA, self.0, at, number) } {
            -1 => Err(Error::last_os_error()),
            _ => Ok(()),
        }
    }

    fn go(self) -> io::Result<()> {
        // SAFETY: the child stands still, and nothing of ours points into it.
        match unsafe { libc::ptrace(libc::PTRACE_DETACH, self.0, 0usize, 0usize) } {
            -1 => Err(Error::last_os_error()),
            _ => Ok(()),
        }
    }
}

/// An argument for `op item edit` that sets a field, such as `password=…`. The number of the field is what 1Password calls it in `id`.
///
/// A point, an equals sign and a backslash in the name would mean something else.
pub fn field(id: &str, value: &str) -> OsString {
    let mut text = Vec::with_capacity(id.len() + value.len() + 1);
    for letter in id.bytes() {
        if matches!(letter, b'.' | b'=' | b'\\') {
            text.push(b'\\');
        }
        text.push(letter);
    }
    text.push(b'=');
    text.extend_from_slice(value.as_bytes());
    OsString::from_vec(text)
}
