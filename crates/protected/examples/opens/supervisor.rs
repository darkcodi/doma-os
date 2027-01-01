//! A room supervisor and its child, both running a protected program when the child
//! tries to start a helper. Only used by the kernel test in the small machine.

use super::listener::{self, Listener};
use std::io::{self, BufRead, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

pub fn run(helper: &Path) -> io::Result<Vec<u8>> {
    rustix::thread::set_no_new_privs(true)?;
    let listener = Listener::new(listener::install()?);
    let me = std::process::id();
    // SAFETY: a single thread. Put a deadline on both sides even if no request arrives.
    let child = unsafe {
        libc::alarm(15);
        libc::fork()
    };
    if child < 0 {
        return Err(io::Error::last_os_error());
    }
    if child == 0 {
        drop(listener);
        super::room()?;
        rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::KILL))?;
        if std::os::unix::process::parent_id() != me {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let error = Command::new(helper).args(["plain", "/dev/null"]).exec();
        if error.raw_os_error() == Some(libc::EACCES) {
            std::process::exit(42);
        }
        return Err(error);
    }
    let held = listener.next()?.ok_or(io::ErrorKind::BrokenPipe)?;
    assert_eq!(held.pid, child as u32);
    assert!(!held.at && !held.short);
    for line in io::stdin().lock().lines() {
        let line = line?;
        assert!(listener.waits(held.id));
        if matches!(line.as_str(), "allow" | "deny") {
            listener.answer(held.id, (line == "deny").then_some(libc::EACCES));
            let mut status = 0;
            // SAFETY: waits only for the child just made and writes one status.
            assert_eq!(unsafe { libc::waitpid(child, &raw mut status, 0) }, child);
            assert!(libc::WIFEXITED(status));
            return Ok(format!("{}\n", libc::WEXITSTATUS(status)).into_bytes());
        }
        let mut byte = b'/';
        let here = libc::iovec {
            iov_base: (&raw mut byte).cast(),
            iov_len: 1,
        };
        let there = libc::iovec {
            iov_base: held.args[0] as *mut _,
            iov_len: 1,
        };
        // SAFETY: the local buffer holds one byte. The remote address is the first byte
        // of our own child's absolute helper path, checked by the kernel.
        let done = unsafe {
            match line.as_str() {
                "read" => {
                    byte = 0;
                    libc::process_vm_readv(child, &here, 1, &there, 1, 0)
                }
                "write" => libc::process_vm_writev(child, &here, 1, &there, 1, 0),
                "trace" => libc::ptrace(libc::PTRACE_SEIZE, child, 0, 0) as isize,
                _ => unreachable!(),
            }
        };
        if done < 0 {
            assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));
            println!("refused");
        } else {
            assert_eq!((line.as_str(), done, byte), ("read", 1, b'/'));
            println!("read");
        }
        io::stdout().flush()?;
    }
    Err(io::ErrorKind::BrokenPipe.into())
}
