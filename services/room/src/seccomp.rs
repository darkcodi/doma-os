//! What no app in a room may ask of the kernel: the parts of it where most mistakes were found, and that no app needs.
//!
//! It is as strict as Flatpak's, with one difference. Firefox and Electron put their own pages into sandboxes, which need namespaces,
//! so those stay. A program has no more rights in there than the app itself, and what it could reach with them in the kernel, such as
//! the firewall, is closed here as well.

use libc::{BPF_ABS, BPF_JEQ, BPF_JGE, BPF_JMP, BPF_K, BPF_LD, BPF_RET, BPF_W, sock_filter};

/// `AUDIT_ARCH_X86_64`
const ARCHITECTURE: u32 = 0xc000_003e;
/// Programs for x32 have their calls from here on. No kernel of Doma knows them, and they would be a way around all of this.
const X32: u32 = 0x4000_0000;

// Where `struct seccomp_data` has what the filter reads. Of an argument, the lower half.
const CALL: u32 = 0;
const KIND: u32 = 4;
const fn argument(number: u32) -> u32 {
    16 + 8 * number
}

/// These fail as they do for anybody without rights.
const REFUSED: &[libc::c_long] = &[
    // The kernel itself: modules, another kernel, programs in it, and its messages.
    libc::SYS_init_module,
    libc::SYS_finit_module,
    libc::SYS_delete_module,
    libc::SYS_kexec_load,
    libc::SYS_kexec_file_load,
    libc::SYS_bpf,
    libc::SYS_perf_event_open,
    libc::SYS_syslog,
    libc::SYS_lookup_dcookie,
    // The whole computer.
    libc::SYS_reboot,
    libc::SYS_swapon,
    libc::SYS_swapoff,
    libc::SYS_settimeofday,
    libc::SYS_clock_settime,
    libc::SYS_acct,
    libc::SYS_quotactl,
    libc::SYS_quotactl_fd,
    libc::SYS_vhangup,
    libc::SYS_nfsservctl,
    libc::SYS_iopl,
    libc::SYS_ioperm,
    libc::SYS_modify_ldt,
    libc::SYS_uselib,
    // Keys that the whole session shares.
    libc::SYS_add_key,
    libc::SYS_request_key,
    libc::SYS_keyctl,
    // Looking into other programs, and stopping them in the middle of the kernel.
    libc::SYS_ptrace,
    libc::SYS_userfaultfd,
    // Files of others by their number, and watching all of them.
    libc::SYS_open_by_handle_at,
    libc::SYS_fanotify_init,
    libc::SYS_move_pages,
    libc::SYS_migrate_pages,
];

/// `open_tree` and `mount_setattr` in one, since Linux 6.15. The crate doesn't have its number yet.
const OPEN_TREE_ATTR: libc::c_long = 467;

/// These look like a kernel that is too old to have them, so that programs take the older way.
const UNKNOWN: &[libc::c_long] = &[
    libc::SYS_io_uring_setup,
    libc::SYS_io_uring_enter,
    libc::SYS_io_uring_register,
    // The older way to mount is enough for sandboxes in the room.
    libc::SYS_open_tree,
    libc::SYS_move_mount,
    libc::SYS_fsopen,
    libc::SYS_fsconfig,
    libc::SYS_fsmount,
    libc::SYS_fspick,
    libc::SYS_mount_setattr,
    OPEN_TREE_ATTR,
];

/// Families of sockets: those for this computer and the internet. Bluetooth, among others, doesn't care about the room's own network.
const FAMILIES: &[i32] = &[
    libc::AF_UNSPEC,
    libc::AF_UNIX,
    libc::AF_INET,
    libc::AF_INET6,
];
/// What `AF_NETLINK` may be for: its own network cards, and devices that come and go.
const NETLINKS: &[i32] = &[libc::NETLINK_ROUTE, libc::NETLINK_KOBJECT_UEVENT];

const ALLOW: u32 = libc::SECCOMP_RET_ALLOW;
const fn fail(error: i32) -> u32 {
    libc::SECCOMP_RET_ERRNO | error as u32
}

struct Program(Vec<sock_filter>);

impl Program {
    fn add(&mut self, code: u32, value: u32, yes: u8, no: u8) {
        self.0.push(sock_filter {
            code: code as u16,
            jt: yes,
            jf: no,
            k: value,
        });
    }

    fn load(&mut self, at: u32) {
        self.add(BPF_LD | BPF_W | BPF_ABS, at, 0, 0);
    }

    fn end(&mut self, with: u32) {
        self.add(BPF_RET | BPF_K, with, 0, 0);
    }

    /// If it is equal, this is the end.
    fn end_if(&mut self, value: u32, with: u32) {
        self.add(BPF_JMP | BPF_JEQ | BPF_K, value, 0, 1);
        self.end(with);
    }

    /// Only for this call. What is in there has to end in every case.
    fn only_for(&mut self, call: libc::c_long, then: impl FnOnce(&mut Program)) {
        let mut inner = Program(Vec::new());
        then(&mut inner);
        let length = u8::try_from(inner.0.len()).expect("a rule is short");
        self.add(BPF_JMP | BPF_JEQ | BPF_K, call as u32, 0, length);
        self.0.extend(inner.0);
    }
}

/// The filter for an app, in the form that the kernel takes.
pub fn filter() -> Vec<sock_filter> {
    let mut program = Program(Vec::new());
    program.load(KIND);
    // Programs for 32 bits have other numbers for everything.
    program.add(BPF_JMP | BPF_JEQ | BPF_K, ARCHITECTURE, 1, 0);
    program.end(fail(libc::ENOSYS));
    program.load(CALL);
    program.add(BPF_JMP | BPF_JGE | BPF_K, X32, 0, 1);
    program.end(fail(libc::ENOSYS));
    for call in REFUSED {
        program.end_if(*call as u32, fail(libc::EPERM));
    }
    for call in UNKNOWN {
        program.end_if(*call as u32, fail(libc::ENOSYS));
    }
    program.only_for(libc::SYS_ioctl, |rule| {
        rule.load(argument(1));
        // Typing into a terminal in place of the owner. The kernel reads only the lower half, so nothing hides in the other.
        rule.end_if(libc::TIOCSTI as u32, fail(libc::EPERM));
        rule.end_if(libc::TIOCLINUX as u32, fail(libc::EPERM));
        rule.end(ALLOW);
    });
    program.only_for(libc::SYS_personality, |rule| {
        rule.load(argument(0));
        rule.end_if(0, ALLOW);
        // Only asks.
        rule.end_if(0xffff_ffff, ALLOW);
        rule.end(fail(libc::EPERM));
    });
    program.only_for(libc::SYS_socket, |rule| {
        rule.load(argument(0));
        for family in FAMILIES {
            rule.end_if(*family as u32, ALLOW);
        }
        rule.add(BPF_JMP | BPF_JEQ | BPF_K, libc::AF_NETLINK as u32, 1, 0);
        rule.end(fail(libc::EAFNOSUPPORT));
        rule.load(argument(2));
        for kind in NETLINKS {
            rule.end_if(*kind as u32, ALLOW);
        }
        rule.end(fail(libc::EPROTONOSUPPORT));
    });
    // The older firewall, `IPT_SO_SET_REPLACE` and `IPT_SO_SET_ADD_COUNTERS`, for both kinds of addresses.
    program.only_for(libc::SYS_setsockopt, |rule| {
        rule.load(argument(1));
        rule.add(BPF_JMP | BPF_JEQ | BPF_K, libc::SOL_IP as u32, 2, 0);
        rule.add(BPF_JMP | BPF_JEQ | BPF_K, libc::SOL_IPV6 as u32, 1, 0);
        rule.end(ALLOW);
        rule.load(argument(2));
        rule.end_if(64, fail(libc::ENOPROTOOPT));
        rule.end_if(65, fail(libc::ENOPROTOOPT));
        rule.end(ALLOW);
    });
    program.end(ALLOW);
    program.0
}

/// The same as bytes, for `bwrap --seccomp`.
pub fn bytes() -> Vec<u8> {
    let one = |line: &sock_filter| {
        let mut bytes = line.code.to_ne_bytes().to_vec();
        bytes.extend([line.jt, line.jf]);
        bytes.extend(line.k.to_ne_bytes());
        bytes
    };
    filter().iter().flat_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Does what the kernel does with the filter.
    fn ask(kind: u32, call: u32, arguments: &[u64]) -> u32 {
        let mut data = [0; 64];
        data[..4].copy_from_slice(&call.to_ne_bytes());
        data[4..8].copy_from_slice(&kind.to_ne_bytes());
        for (n, argument) in arguments.iter().enumerate() {
            data[16 + 8 * n..][..8].copy_from_slice(&argument.to_ne_bytes());
        }
        let program = filter();
        let (mut at, mut held) = (0, 0);
        loop {
            let line = program[at];
            at += 1;
            let jump = |yes| usize::from(if yes { line.jt } else { line.jf });
            match u32::from(line.code) {
                c if c == BPF_LD | BPF_W | BPF_ABS => {
                    held = u32::from_ne_bytes(data[line.k as usize..][..4].try_into().unwrap());
                }
                c if c == BPF_JMP | BPF_JEQ | BPF_K => at += jump(held == line.k),
                c if c == BPF_JMP | BPF_JGE | BPF_K => at += jump(held >= line.k),
                c if c == BPF_RET | BPF_K => return line.k,
                c => panic!("{c}"),
            }
        }
    }

    #[test]
    fn every_way_around_is_closed() {
        let ask64 =
            |call: libc::c_long, arguments: &[u64]| ask(ARCHITECTURE, call as u32, arguments);
        for call in REFUSED {
            assert_eq!(ask64(*call, &[]), fail(libc::EPERM), "{call}");
        }
        for call in UNKNOWN {
            assert_eq!(ask64(*call, &[]), fail(libc::ENOSYS), "{call}");
        }
        // Newer calls that do the same as those above.
        assert_eq!(ask64(467, &[]), fail(libc::ENOSYS));
        // The same calls with the numbers of x32, and with those of 32 bits.
        assert_eq!(
            ask(ARCHITECTURE, X32 | libc::SYS_bpf as u32, &[]),
            fail(libc::ENOSYS)
        );
        assert_eq!(ask(0x4000_0003, 26, &[]), fail(libc::ENOSYS));
        // The upper half of the argument is nothing that the kernel reads.
        assert_eq!(
            ask64(libc::SYS_ioctl, &[0, libc::TIOCSTI]),
            fail(libc::EPERM)
        );
        assert_eq!(
            ask64(libc::SYS_ioctl, &[0, libc::TIOCSTI | 1 << 40]),
            fail(libc::EPERM)
        );
        assert_eq!(ask64(libc::SYS_ioctl, &[0, libc::TCGETS]), ALLOW);
        assert_eq!(
            ask64(libc::SYS_personality, &[0x0004_0000]),
            fail(libc::EPERM)
        );
        assert_eq!(ask64(libc::SYS_personality, &[0]), ALLOW);
        let socket =
            |family: i32, kind: i32| ask64(libc::SYS_socket, &[family as u64, 3, kind as u64]);
        for family in [libc::AF_UNIX, libc::AF_INET, libc::AF_INET6] {
            assert_eq!(socket(family, 0), ALLOW);
        }
        for family in [
            libc::AF_BLUETOOTH,
            libc::AF_VSOCK,
            libc::AF_PACKET,
            libc::AF_ALG,
        ] {
            assert_eq!(socket(family, 0), fail(libc::EAFNOSUPPORT));
        }
        assert_eq!(socket(libc::AF_NETLINK, libc::NETLINK_ROUTE), ALLOW);
        assert_eq!(
            socket(libc::AF_NETLINK, libc::NETLINK_NETFILTER),
            fail(libc::EPROTONOSUPPORT)
        );
        let option = |level: i32, name: u64| ask64(libc::SYS_setsockopt, &[3, level as u64, name]);
        assert_eq!(option(libc::SOL_IP, 64), fail(libc::ENOPROTOOPT));
        assert_eq!(option(libc::SOL_IPV6, 64), fail(libc::ENOPROTOOPT));
        assert_eq!(option(libc::SOL_SOCKET, 64), ALLOW);
        assert_eq!(option(libc::SOL_IP, libc::IP_TOS as u64), ALLOW);
        // What sandboxes in the room need.
        for call in [
            libc::SYS_clone,
            libc::SYS_unshare,
            libc::SYS_mount,
            libc::SYS_pivot_root,
            libc::SYS_seccomp,
        ] {
            assert_eq!(ask64(call, &[]), ALLOW);
        }
    }
}
