//! The sealed guest's trusted child setup passes a seccomp listener to
//! the launcher by pidfd before any code from the package can run.
use super::Startup;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    io::{Errno, Result},
    net::{RecvFlags, SendFlags, recv, send},
    process::{PidfdGetfdFlags, pidfd_getfd},
};
use std::os::fd::{AsFd, OwnedFd};

const fn op(code: u32, k: u32, jt: u8, jf: u8) -> libc::sock_filter {
    libc::sock_filter {
        code: code as u16,
        jt,
        jf,
        k,
    }
}

const LOAD: u32 = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
const IS: u32 = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
const RETURN: u32 = libc::BPF_RET | libc::BPF_K;

// Guest is x86-64. Another independent filter still checks the full
// flags word on clone and unshare. No pointer from seccomp_data is followed.
const FILTER: [libc::sock_filter; 24] = [
    op(LOAD, 4, 0, 0),
    op(IS, 0xc000_003e, 1, 0),
    op(RETURN, libc::SECCOMP_RET_KILL_PROCESS, 0, 0),
    op(LOAD, 0, 0, 0),
    op(IS, libc::SYS_dup as u32, 17, 0),
    op(IS, libc::SYS_dup2 as u32, 16, 0),
    op(IS, libc::SYS_prctl as u32, 15, 0),
    op(IS, libc::SYS_clone as u32, 0, 2),
    op(LOAD, 16, 0, 0),
    op(IS, doma_protected::projects::ZYGOTE_FLAGS as u32, 12, 13),
    op(IS, libc::SYS_exit as u32, 11, 0),
    op(IS, libc::SYS_exit_group as u32, 10, 0),
    op(IS, libc::SYS_execve as u32, 9, 0),
    op(IS, libc::SYS_execveat as u32, 8, 0),
    op(IS, libc::SYS_capget as u32, 7, 0),
    op(IS, libc::SYS_capset as u32, 6, 0),
    op(IS, libc::SYS_unshare as u32, 5, 0),
    op(IS, libc::SYS_openat as u32, 0, 5),
    op(LOAD, 16 + 2 * 8, 0, 0),
    op(IS, libc::O_RDONLY as u32, 2, 0),
    op(
        libc::BPF_ALU | libc::BPF_AND | libc::BPF_K,
        libc::O_ACCMODE as u32,
        0,
        0,
    ),
    op(IS, libc::O_WRONLY as u32, 0, 1),
    op(RETURN, libc::SECCOMP_RET_USER_NOTIF, 0, 0),
    op(RETURN, libc::SECCOMP_RET_ALLOW, 0, 0),
];

/// Between clone and exec. No heap, library locks or app-provided data.
pub(super) fn install() -> bool {
    let mut rules = FILTER;
    let program = libc::sock_fprog {
        len: rules.len() as u16,
        filter: rules.as_mut_ptr(),
    };
    // SAFETY: the program and reply are stack storage, the kernel copies
    // the filter and fd 0 is still the private launcher status channel.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
            return false;
        }
        let fd = libc::syscall(
            libc::SYS_seccomp,
            libc::SECCOMP_SET_MODE_FILTER,
            libc::SECCOMP_FILTER_FLAG_NEW_LISTENER | libc::SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV,
            &raw const program,
        ) as i32;
        let mut ok = 0u8;
        fd >= 3
            && libc::send(0, (&raw const fd).cast(), 4, libc::MSG_NOSIGNAL) == 4
            && libc::recv(0, (&raw mut ok).cast(), 1, 0) == 1
            && ok == 1
            && libc::close(fd) == 0
    }
}

pub(super) fn receive(startup: &Startup, status: &impl AsFd, child: &OwnedFd) -> Result<()> {
    let mut fds = [PollFd::new(status, PollFlags::IN)];
    let mut bytes = [0; 4];
    if poll(
        &mut fds,
        Some(&Timespec {
            tv_sec: 3,
            tv_nsec: 0,
        }),
    )? != 1
        || recv(status, &mut bytes, RecvFlags::DONTWAIT | RecvFlags::TRUNC)?.0 != 4
    {
        return Err(Errno::ACCESS);
    }
    let listener = pidfd_getfd(child, i32::from_ne_bytes(bytes), PidfdGetfdFlags::empty())?;
    startup.listener.set(listener).map_err(|_| Errno::ACCESS)?;
    if send(status, &[1], SendFlags::NOSIGNAL)? != 1 {
        return Err(Errno::ACCESS);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_map_candidate_opens_capset_and_unshare_wait_for_the_broker() {
        let run = |call: libc::c_long, flags: i32| {
            let mut a = 0;
            let mut pc = 0;
            loop {
                let op = FILTER[pc];
                pc += 1;
                match op.code as u32 {
                    LOAD => {
                        a = match op.k {
                            0 => call as u32,
                            4 => 0xc000_003e,
                            16 | 32 => flags as u32,
                            _ => unreachable!(),
                        }
                    }
                    IS => pc += usize::from(if a == op.k { op.jt } else { op.jf }),
                    RETURN => break op.k == libc::SECCOMP_RET_USER_NOTIF,
                    _ => a &= op.k,
                }
            }
        };
        assert!(run(libc::SYS_capset, 0));
        assert!(run(libc::SYS_capget, 0));
        assert!(run(libc::SYS_unshare, 0));
        assert!(run(libc::SYS_clone, 0x70000011));
        assert!(!run(libc::SYS_clone, libc::CLONE_NEWUSER | libc::SIGCHLD));
        assert!(!run(libc::SYS_clone, libc::SIGCHLD));
        for call in [
            libc::SYS_exit,
            libc::SYS_exit_group,
            libc::SYS_execve,
            libc::SYS_execveat,
        ] {
            assert!(run(call, 0));
        }
        assert!(run(libc::SYS_openat, libc::O_WRONLY | libc::O_CLOEXEC));
        assert!(run(libc::SYS_openat, libc::O_RDONLY));
        assert!(run(libc::SYS_dup, 3));
        assert!(run(libc::SYS_dup2, 4));
        assert!(run(libc::SYS_prctl, libc::PR_SET_NO_NEW_PRIVS));
        assert!(!run(libc::SYS_openat, libc::O_RDONLY | libc::O_DIRECTORY));
        assert!(!run(libc::SYS_openat, libc::O_RDWR));
        assert!(!run(libc::SYS_read, libc::O_WRONLY));
    }
}
