//! The launcher installs a socket mark before admitting the first member of
//! a private group. Keep the returned link until the group is empty.
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

fn bpf(command: u32, words: &[u64]) -> io::Result<OwnedFd> {
    // SAFETY: The only two commands here return new fds. The instructions
    // and licence in the load request live through this synchronous syscall.
    let fd = unsafe { libc::syscall(libc::SYS_bpf, command, words.as_ptr(), size_of_val(words)) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: bpf just returned this descriptor and its only owner is here.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

pub fn attach(dir: &File, mark: u32) -> io::Result<OwnedFd> {
    if mark == 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // As in doma-protected, Linux's little-endian 8-byte bpf_insn.
    let program = [
        0x02b7_u64 | (u64::from(mark) << 32), // r2 = mark
        0x0010_2163,                          // *(u32 *)(r1 + offsetof(bpf_sock, mark)) = r2
        0x0000_0001_0000_00b7,                // r0 = 1
        0x95,                                 // exit
    ];
    const SOCK_CREATE: u64 = 2; // BPF_CGROUP_INET_SOCK_CREATE
    let mut load = [0_u64; 18];
    load[0] = 9 | ((program.len() as u64) << 32); // BPF_PROG_TYPE_CGROUP_SOCK
    load[1] = program.as_ptr() as u64;
    load[2] = c"GPL".as_ptr() as u64;
    load[8] = SOCK_CREATE << 32;
    let program = bpf(5, &load)?; // BPF_PROG_LOAD
    let fds = program.as_raw_fd() as u64 | ((dir.as_raw_fd() as u64) << 32);
    bpf(28, &[fds, SOCK_CREATE]) // BPF_LINK_CREATE
}
