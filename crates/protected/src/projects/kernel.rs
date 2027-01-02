//! One set of programs per verified group in the proof. Every grant names a held inode.
//! The nearest grant wins. A missing grant, an unreadable field or a walk that runs
//! out of steps refuses the operation. Another LSM's refusal always wins as well.

use super::{ASK, CHANGE, EXECUTE, EXECUTE_ONCE, Maps, READ, STORE};
use crate::code::{Call, Code, If};
use crate::load::Table;
use crate::types::Types;
use std::io;

mod media;

#[derive(Clone, Copy, PartialEq)]
enum Check {
    Inspect,
    InspectPeer,
    Ioctl,
    Execute,
    ForgetInode,
    ForgetFile,
    ForgetPeer,
    Open,
    After,
    Use,
    Map,
    Protect,
    Receive,
    Channel(Channel),
    ChangeFile,
    Attributes,
    ChangeNames(&'static [i16]),
    Refuse,
}

use Check::*;

// The file-description table stores a positive 32-bit TID for an answered
// open, zero for a sealed keyboard map and -1 for a per-client keyboard map.
const CLIENT_KEYMAP: i32 = -1;

#[derive(Clone, Copy, PartialEq)]
enum Channel {
    Create,
    Bind,
    Connect,
    Send,
    Receive,
    #[cfg(feature = "nested-proof")]
    Pair,
    #[cfg(feature = "nested-proof")]
    Free,
}

#[cfg(feature = "nested-proof")]
pub(super) const PRIVATE_MESSAGES: i32 = 2;

// The argument after the last one is the return from earlier BPF programs.
// As in the guard, the verifier also checks the types of the arguments we follow.
const HOOKS: &[(&str, i16, Check)] = &[
    ("inode_free_security", 1, ForgetInode),
    ("file_free_security", 1, ForgetFile),
    ("cred_free", 1, ForgetPeer),
    ("inode_getattr", 1, Inspect),
    ("task_getpgid", 1, InspectPeer),
    ("bprm_check_security", 1, Execute),
    ("file_open", 1, Open),
    ("file_post_open", 2, After),
    ("file_permission", 2, Use),
    ("file_receive", 1, Receive),
    ("socket_create", 4, Channel(Channel::Create)),
    ("socket_bind", 3, Channel(Channel::Bind)),
    ("unix_stream_connect", 3, Channel(Channel::Connect)),
    ("socket_sendmsg", 3, Channel(Channel::Send)),
    ("socket_recvmsg", 4, Channel(Channel::Receive)),
    #[cfg(feature = "nested-proof")]
    ("socket_socketpair", 2, Channel(Channel::Pair)),
    #[cfg(feature = "nested-proof")]
    ("sk_free_security", 1, Channel(Channel::Free)),
    ("mmap_file", 4, Map),
    ("file_mprotect", 3, Protect),
    ("file_truncate", 1, ChangeFile),
    ("inode_create", 3, ChangeNames(&[1])),
    ("inode_mkdir", 3, ChangeNames(&[1])),
    ("inode_setattr", 3, Attributes),
    ("inode_unlink", 2, ChangeNames(&[1])),
    ("inode_rmdir", 2, ChangeNames(&[1])),
    ("inode_rename", 4, ChangeNames(&[1, 3])),
    // In this experiment there is no way to authorise an alias, device,
    // ACL change or filesystem-specific command.
    ("inode_link", 3, Refuse),
    ("inode_symlink", 3, Refuse),
    ("inode_mknod", 4, Refuse),
    ("inode_setxattr", 6, Refuse),
    ("inode_removexattr", 3, Refuse),
    ("inode_set_acl", 4, Refuse),
    ("inode_remove_acl", 3, Refuse),
    ("file_ioctl", 3, Ioctl),
    ("file_ioctl_compat", 3, Refuse),
];

pub(super) fn programs<'a>(
    types: &'a Types,
    maps: &'a Maps,
) -> impl Iterator<Item = (&'static str, io::Result<Vec<u8>>)> + 'a {
    HOOKS
        .iter()
        .map(move |&(name, args, check)| (name, program(types, maps, args, check)))
}

fn update(c: &mut Code, map: &Table, key: i32, value: i32) {
    c.table(1, map)
        .copy(2, 10)
        .plus(2, key)
        .copy(3, 10)
        .plus(3, value)
        .set(4, 0)
        .call(Call::Put)
        .jump_if(0, If::Not, 0, "deny");
}

fn forget(c: &mut Code, map: &Table, key: i32) {
    c.table(1, map).copy(2, 10).plus(2, key).call(Call::Remove);
}

/// capget(target, effective, inheritable, permitted, previous_result).
/// Inspect the actual target after Linux has resolved the supplied PID.
#[cfg(feature = "nested-proof")]
pub(super) fn own_capabilities(groups: &Table) -> io::Result<Vec<u8>> {
    let mut c = Code::default();
    c.load(2, 1, 32)
        .jump_if(2, If::Not, 0, "deny")
        .load(6, 1, 0)
        .call(Call::CurrentCgroup)
        .store(10, -8, 0)
        .look_up(groups, -8)
        .jump_if(0, If::Equal, 0, "allow")
        .call(Call::ThisTask)
        .jump_if_both(0, If::Not, 6, "deny")
        .here("allow")
        .end(0)
        .here("deny")
        .end(-libc::EACCES);
    c.bytes()
}

/// userns_create(cred, previous_result). An atomic deletion lets at most
/// one caller succeed, even if two threads reach the hook together.
#[cfg(feature = "nested-proof")]
pub(super) fn user_namespace(
    groups: &Table,
    permit: &Table,
    next: Option<&Table>,
    types: &Types,
) -> io::Result<Vec<u8>> {
    let mut c = Code::default();
    c.load(2, 1, 8)
        .jump_if(2, If::Not, 0, "deny")
        .call(Call::CurrentCgroup)
        .store(10, -8, 0)
        .look_up(groups, -8)
        .jump_if(0, If::Equal, 0, "allow");
    if let Some(next) = next {
        // A task-specific token can never stand in for a different call.
        // x86-64 has the first syscall argument in di.
        c.call(Call::ThisTask)
            .copy(1, 0)
            .call(Call::TaskRegisters)
            .load_half(6, 0, types.field("pt_regs", "orig_ax")?)
            .load(1, 0, types.field("pt_regs", "di")?)
            .jump_if(6, If::Equal, libc::SYS_unshare as i32, "unshare")
            .jump_if(6, If::Not, libc::SYS_clone as i32, "deny")
            .jump_if(1, If::Equal, libc::CLONE_NEWUSER | libc::SIGCHLD, "first")
            .jump_if(1, If::Not, super::ZYGOTE_FLAGS, "deny")
            .jump("token")
            .here("unshare")
            .jump_if(1, If::Not, libc::CLONE_NEWUSER, "deny")
            .here("token")
            .call(Call::ThreadAndProcess)
            .store(10, -16, 0)
            .look_up(next, -16)
            .jump_if(0, If::Equal, 0, "deny")
            .load(1, 0, 0)
            .jump_if_both(1, If::Not, 6, "deny");
        forget(&mut c, next, -16);
        c.jump_if(0, If::Equal, 0, "allow")
            .jump("deny")
            .here("first");
    }
    forget(&mut c, permit, -8);
    c.jump_if(0, If::Not, 0, "deny")
        .here("allow")
        .end(0)
        .here("deny")
        .end(-libc::EACCES);
    c.bytes()
}

// R6 holds the context, R7 the current dentry, R8 the required bit. Stack:
// -8 target inode, -16 group, -24 tid, -32 file, -40 timestamp, -48 inode of open.
fn program(t: &Types, m: &Maps, args: i16, check: Check) -> io::Result<Vec<u8>> {
    let mut c = Code::default();
    #[cfg(feature = "nested-proof")]
    if check == Channel(Channel::Free) {
        c.load(1, 1, 0).store(10, -8, 1);
        forget(&mut c, &m.pairs, -8);
        c.end(0);
        return c.bytes();
    }
    let inode = t.field("dentry", "d_inode")?;
    let parent = t.field("dentry", "d_parent")?;
    let dentry = t.field("path", "dentry")?;
    let file_name = t.field("file", "f_path")? + dentry;
    if matches!(check, ForgetInode | ForgetFile | ForgetPeer) {
        c.load(1, 1, 0).store(10, -8, 1);
        let map = match check {
            ForgetInode => &m.rules,
            ForgetFile => &m.once,
            _ => &m.compositor,
        };
        forget(&mut c, map, -8);
        if check == ForgetPeer {
            forget(&mut c, &m.daemon, -8);
        }
        if check == ForgetInode {
            forget(&mut c, &m.keymap_dir, -8);
        }
        c.end(0);
        return c.bytes();
    }
    c.copy(6, 1)
        .load(2, 6, args * 8)
        .jump_if(2, If::Not, 0, "deny");
    if check == Ioctl {
        // Learn the eventfd operations only on the launcher's armed thread.
        // The caller still cannot use an ioctl from the protected group.
        c.call(Call::ThreadAndProcess)
            .store(10, -24, 0)
            .look_up(&m.inspect, -24)
            .jump_if(0, If::Equal, 0, "ordinary-ioctl")
            .load(2, 0, 0)
            .jump_if(2, If::Not, 2, "ordinary-ioctl")
            .load(1, 6, 0)
            .load(1, 1, t.field("file", "f_op")?)
            .store(0, 0, 1)
            .here("ordinary-ioctl");
    }
    if matches!(check, Inspect | InspectPeer) {
        c.call(Call::ThreadAndProcess)
            .store(10, -24, 0)
            .look_up(&m.inspect, -24)
            .jump_if(0, If::Equal, 0, "allow")
            .load(2, 0, 0)
            .load(1, 6, 0);
        if check == Inspect {
            // fstat of a held object, without another name lookup.
            c.jump_if(2, If::Not, 0, "allow")
                .load(1, 1, dentry)
                .load(1, 1, inode)
                .store(0, 0, 1)
                .load(2, 1, t.field("inode", "i_sb")?)
                .store(0, 8, 2);
        } else {
            // getpgid of the verified server. Record the actual credential
            // object while it is live, never a PID or UID. cred_free removes it.
            c.jump_if(2, If::Equal, 3, "peer")
                .jump_if(2, If::Not, 1, "allow")
                .here("peer")
                .store(10, -48, 2)
                .load(1, 1, t.field("task_struct", "cred")?)
                .jump_if(1, If::Equal, 0, "deny")
                .store(0, 0, 1)
                .store(10, -8, 1)
                .load(2, 0, 8)
                .store(10, -16, 2);
            // The second word for a compositor names its shmem superblock.
            // A daemon registration instead stores the verified group.
            c.load(2, 10, -48).jump_if(2, If::Equal, 3, "daemon");
            update(&mut c, &m.compositor, -8, -16);
            c.jump("allow").here("daemon");
            update(&mut c, &m.daemon, -8, -16);
        }
    } else if let Channel(what) = check {
        channel(&mut c, t, m, what)?;
    } else {
        c.call(Call::CurrentCgroup)
            .store(10, -16, 0)
            .look_up(&m.groups, -16)
            .jump_if(0, If::Equal, 0, "allow");
        match check {
            Receive => receive(&mut c, t, m)?,
            Protect => {
                // An imported keymap cannot acquire write or execute after mmap.
                c.load(1, 6, 0)
                    .load(1, 1, t.field("vm_area_struct", "vm_file")?)
                    .jump_if(1, If::Equal, 0, "allow")
                    .copy(9, 1)
                    .store(10, -32, 1)
                    .look_up(&m.once, -32)
                    .jump_if(0, If::Equal, 0, "not-keymap")
                    .load(1, 0, 0)
                    .jump_if(1, If::Equal, CLIENT_KEYMAP, "protect-keymap")
                    .jump_if(1, If::Not, 0, "allow")
                    .here("protect-keymap")
                    .load(1, 6, 16)
                    .jump_if(1, If::Has, libc::PROT_WRITE | libc::PROT_EXEC, "deny")
                    .jump("allow")
                    .here("not-keymap");
                media::access(&mut c, t, m, check)?;
                media::pixels(&mut c, t, m, check)?;
            }
            Execute => {
                // Never walk parents here. Project access and loading a
                // library are independent of executing an installed tool.
                c.load(1, 6, 0)
                    .load(1, 1, t.field("linux_binprm", "file")?)
                    .load(1, 1, t.field("file", "f_inode")?)
                    .store(10, -8, 1)
                    .look_up(&m.rules, -8)
                    .jump_if(0, If::Equal, 0, "deny")
                    .load(1, 0, 0)
                    .jump_if(1, If::Has, EXECUTE, "allow")
                    .jump_if(1, If::Not, EXECUTE_ONCE | READ | STORE, "deny");
                // One concurrent caller can consume this permission. The
                // runtime still lets the ELF loader read the store file.
                forget(&mut c, &m.rules, -8);
                c.jump_if(0, If::Equal, 0, "allow").jump("deny");
            }
            Refuse | Ioctl => {
                c.jump("deny");
            }
            Attributes => {
                c.set(8, CHANGE).load(7, 6, 8);
                media::resize(&mut c, t, m)?;
                media::pixels(&mut c, t, m, check)?;
                safe_kind(&mut c, t, "deny")?;
                above(&mut c, t, m, 1)?;
                c.jump_if_both(9, If::Has, 8, "allow").jump("deny");
            }
            ChangeNames(names) => {
                c.set(8, CHANGE);
                for &arg in names {
                    c.load(7, 6, arg * 8);
                    safe_kind(&mut c, t, &format!("parent{arg}"))?;
                    // Even the root of a grant may not be taken out of its parent
                    // or replaced with something that would inherit its rights.
                    c.look_up(&m.rules, -8)
                        .jump_if(0, If::Not, 0, "deny")
                        .here(&format!("parent{arg}"))
                        .load(7, 7, parent);
                    above(&mut c, t, m, arg)?;
                    c.jump_if_both(9, If::Has, 8, &format!("next{arg}"))
                        .jump("deny")
                        .here(&format!("next{arg}"));
                }
            }
            Open | After | Use | Map | ChangeFile => {
                c.load(9, 6, 0);
                if check == ChangeFile {
                    c.store(10, -32, 9)
                        .look_up(&m.once, -32)
                        .jump_if(0, If::Equal, 0, "ordinary-truncate")
                        .load(1, 0, 0)
                        .jump_if(1, If::Equal, 0, "deny")
                        .jump_if(1, If::Equal, CLIENT_KEYMAP, "deny")
                        .here("ordinary-truncate");
                }
                if matches!(check, Use | Map) {
                    use_file(&mut c, t, m, check)?;
                }
                // Never add an open-by-name exception for shared memory,
                // including a path through another process's /proc/.../fd.
                if matches!(check, Use | Map | ChangeFile) {
                    media::access(&mut c, t, m, check)?;
                }
                if matches!(check, Map | ChangeFile) {
                    media::pixels(&mut c, t, m, check)?;
                }
                #[cfg(any(feature = "push-proof", feature = "nested-proof"))]
                if matches!(check, Open | After | Use) {
                    // Only the exact pinned sink. No directory walk, mapping,
                    // ioctl, truncation, execution or change to the device.
                    c.load(1, 9, t.field("file", "f_inode")?)
                        .store(10, -8, 1)
                        .look_up(&m.rules, -8)
                        .jump_if(0, If::Equal, 0, "not-null")
                        .load(1, 0, 0);
                    #[cfg(feature = "push-proof")]
                    c.jump_if(1, If::Equal, super::NULL, "allow");
                    #[cfg(feature = "nested-proof")]
                    {
                        // The isolated child gets its own tagged grant for
                        // stdin. No other thread can use that description.
                        c.jump_if(1, If::Has, super::mapping::INPUT, "stdin")
                            .jump("not-null")
                            .here("stdin")
                            .copy(7, 1)
                            .load_half(1, 9, t.field("file", "f_mode")?)
                            .and(1, 3)
                            .jump_if(1, If::Not, 1, "deny")
                            .load_half(1, 9, t.field("file", "f_flags")?)
                            .jump_if(
                                1,
                                If::Has,
                                libc::O_TRUNC | libc::O_APPEND | libc::O_ACCMODE,
                                "deny",
                            );
                        if check == Use {
                            c.load(1, 6, 8).jump_if(1, If::Not, libc::R_OK, "deny");
                        }
                        c.call(Call::ThreadAndProcess)
                            .only_half(0)
                            .upper_half(0)
                            .plus(0, super::mapping::INPUT)
                            .jump_if_both(0, If::Equal, 7, "allow")
                            .jump("deny");
                    }
                    c.here("not-null");
                }
                c.set(8, CHANGE);
                if check != ChangeFile {
                    c.load_half(1, 9, t.field("file", "f_mode")?)
                        .jump_if(1, If::Has, 2, "write")
                        .load_half(1, 9, t.field("file", "f_flags")?)
                        .jump_if(1, If::Has, libc::O_TRUNC | libc::O_APPEND, "write")
                        .set(8, READ)
                        .here("write");
                }
                c.store(10, -32, 9).load(7, 9, file_name);
                safe_kind(&mut c, t, "deny")?;
                c.load(1, 10, -8).store(10, -48, 1);
                above(&mut c, t, m, 0)?;
                #[cfg(feature = "nested-proof")]
                if matches!(check, Open | After) {
                    // This bit never grants a directory walk. Check the
                    // original inode against the matching ancestor and allow
                    // an open only. file_permission still refuses getdents.
                    c.jump_if(9, If::Has, super::mapping::PROC, "proc-open")
                        .jump("not-proc")
                        .here("proc-open")
                        .load(1, 10, -48)
                        .load(2, 10, -8)
                        .jump_if_both(1, If::Not, 2, "deny")
                        .jump_if(8, If::Not, READ, "deny")
                        .load(1, 10, -32)
                        .load_half(1, 1, t.field("file", "f_flags")?)
                        .and(1, libc::O_DIRECTORY | libc::O_ACCMODE)
                        .jump_if(1, If::Not, libc::O_DIRECTORY, "deny")
                        .call(Call::ThreadAndProcess)
                        .only_half(0)
                        .upper_half(0)
                        .plus(0, super::mapping::PROC)
                        .jump_if_both(0, If::Equal, 9, "allow")
                        .jump("deny")
                        .here("not-proc");
                }
                #[cfg(feature = "nested-proof")]
                if matches!(check, Open | After | Use) {
                    // The map grant carries the writer's TID and no other
                    // permission bits. Even that task gets write-only opens.
                    c.jump_if(9, If::Has, super::mapping::MAP, "map-write")
                        .jump("normal-rule")
                        .here("map-write")
                        .load(1, 10, -32)
                        .load_half(1, 1, t.field("file", "f_mode")?)
                        .and(1, 3)
                        .jump_if(1, If::Not, 2, "deny")
                        .call(Call::ThreadAndProcess)
                        .only_half(0)
                        .upper_half(0)
                        .plus(0, super::mapping::MAP)
                        .jump_if_both(0, If::Equal, 9, "allow")
                        .jump("deny")
                        .here("normal-rule");
                }
                c.jump_if_both(9, If::Has, 8, "allow");
                if matches!(check, Open | After) {
                    // Only a read of a regular file below an explicit question
                    // mark can get as far as fanotify. Directories never wait.
                    c.jump_if(9, If::Not, ASK, "deny")
                        .jump_if(8, If::Not, READ, "deny")
                        .load(1, 6, 0)
                        .load(1, 1, t.field("file", "f_inode")?)
                        .load_quarter(1, 1, t.field("inode", "i_mode")?)
                        .and(1, libc::S_IFMT as i32)
                        .jump_if(1, If::Not, libc::S_IFREG as i32, "deny")
                        .call(Call::ThreadAndProcess)
                        .only_half(0)
                        .store(10, -24, 0);
                    if check == Open {
                        // [inode, time, file] for this thread. Neither a reused
                        // thread number nor another open of that inode suffices.
                        c.call(Call::TimeSinceStart).store(10, -40, 0);
                        update(&mut c, &m.pending, -24, -48);
                    } else {
                        c.look_up(&m.pending, -24)
                            .jump_if(0, If::Equal, 0, "deny")
                            .load(1, 0, 16)
                            .load(2, 10, -32)
                            .jump_if_both(1, If::Not, 2, "deny")
                            .load(7, 0, 8)
                            .look_up(&m.answers, -24)
                            .jump_if(0, If::Equal, 0, "deny")
                            .load(1, 0, 0)
                            .jump_if_both(1, If::Not, 7, "deny");
                        forget(&mut c, &m.answers, -24);
                        forget(&mut c, &m.pending, -24);
                        update(&mut c, &m.once, -32, -24);
                    }
                } else {
                    c.jump("deny");
                }
            }
            _ => unreachable!(),
        }
    }
    c.here("allow").end(0).here("deny").end(-libc::EACCES);
    c.bytes()
}

// The launcher still prohibits AF_UNIX in seccomp unless this entry exists.
// The stream hook gets the actual listener after pathname or abstract lookup.
// A fresh client has a zero cookie until somebody asks for one. Zero can
// never be the Wayland exception, even when no display was registered.
fn channel(c: &mut Code, t: &Types, m: &Maps, what: Channel) -> io::Result<()> {
    let common = t.field("sock", "__sk_common")?;
    let cookie = common + t.field("sock_common", "skc_cookie")?;
    c.call(Call::CurrentCgroup).store(10, -16, 0);
    #[cfg(feature = "nested-proof")]
    if matches!(what, Channel::Send | Channel::Receive) {
        // Check ownership even if an endpoint ever leaves the group.
        // No sender can attach rights or claim credentials. SO_PASSCRED
        // can supply the kernel's credentials alone on receipt.
        c.load(1, 6, 0)
            .load(1, 1, t.field("socket", "sk")?)
            .store(10, -8, 1)
            .look_up(&m.pairs, -8)
            .jump_if(0, If::Equal, 0, "ordinary")
            .load(1, 0, 0)
            .load(2, 10, -16)
            .jump_if_both(1, If::Not, 2, "deny");
        if what == Channel::Send {
            c.load(1, 6, 8)
                .load(1, 1, t.field("msghdr", "msg_controllen")?)
                .jump_if(1, If::Not, 0, "deny");
        }
        c.jump("allow").here("ordinary");
    }
    c.look_up(&m.channels, -16)
        .jump_if(0, If::Equal, 0, "allow");
    match what {
        #[cfg(feature = "nested-proof")]
        Channel::Free => unreachable!(),
        #[cfg(feature = "nested-proof")]
        Channel::Pair => {
            c.load(1, 0, 16)
                .jump_if(1, If::Not, PRIVATE_MESSAGES, "allow");
            // Both endpoints must have been created together by this
            // group. The inherited status channel never passes this hook.
            for arg in [0, 8] {
                c.load(1, 6, arg)
                    .load_quarter(2, 1, t.field("socket", "type")?)
                    .jump_if(2, If::Not, libc::SOCK_SEQPACKET, "deny")
                    .load(1, 1, t.field("socket", "sk")?)
                    .jump_if(1, If::Equal, 0, "deny")
                    .load_quarter(2, 1, common + t.field("sock_common", "skc_family")?)
                    .jump_if(2, If::Not, libc::AF_UNIX, "deny")
                    .store(10, -8, 1);
                update(c, &m.pairs, -8, -16);
            }
        }
        Channel::Create => {
            c.load(1, 6, 0)
                .jump_if(1, If::Not, libc::AF_UNIX, "allow")
                .load(1, 6, 8)
                .jump_if(1, If::Equal, libc::SOCK_STREAM, "stream")
                // Seccomp permits this type only through socketpair.
                .jump_if(1, If::Not, libc::SOCK_SEQPACKET, "deny")
                .load(1, 6, 16)
                .jump_if(1, If::Not, 0, "deny")
                .load(1, 0, 16)
                .jump_if(1, If::Equal, 1, "allow");
            #[cfg(feature = "nested-proof")]
            c.jump_if(1, If::Equal, PRIVATE_MESSAGES, "allow");
            c.jump("deny")
                .here("stream")
                .load(1, 0, 0)
                .jump_if(1, If::Not, 0, "allow")
                .load(1, 0, 24)
                .jump_if(1, If::Not, 0, "allow")
                .load(1, 0, 32)
                .jump_if(1, If::Equal, 0, "deny");
        }
        Channel::Bind => {
            c.load(1, 6, 0)
                .load(1, 1, t.field("socket", "sk")?)
                .jump_if(1, If::Equal, 0, "deny")
                .load_quarter(1, 1, common + t.field("sock_common", "skc_family")?)
                .jump_if(1, If::Equal, libc::AF_UNIX, "deny");
        }
        Channel::Connect | Channel::Send | Channel::Receive => {
            if what == Channel::Connect {
                c.load(1, 6, 8)
                    .load(1, 1, cookie)
                    // An uninspected socket can have a zero cookie. It
                    // must never match an absent listener.
                    .jump_if(1, If::Equal, 0, "display")
                    .load(2, 0, 0)
                    .jump_if_both(1, If::Equal, 2, "allow")
                    .load(2, 0, 24)
                    .jump_if_both(1, If::Equal, 2, "allow")
                    .load(2, 0, 32)
                    .jump_if_both(1, If::Equal, 2, "allow")
                    .here("display")
                    .load(1, 6, 0);
            } else {
                // Reusing WAYLAND_SOCKET's descriptor number must never
                // enable SCM_RIGHTS on status, build, SSH or capture.
                #[cfg(feature = "nested-proof")]
                {
                    // sendto, recvfrom, read and write still exchange ordinary
                    // bytes. Outside the pair, even a control-free sendmsg
                    // or recvmsg from this guest needs the Wayland cookie.
                    let syscall = if what == Channel::Send {
                        libc::SYS_sendmsg
                    } else {
                        libc::SYS_recvmsg
                    };
                    c.load(1, 0, 16)
                        .jump_if(1, If::Not, PRIVATE_MESSAGES, "length")
                        .copy(7, 0)
                        .call(Call::ThisTask)
                        .copy(1, 0)
                        .call(Call::TaskRegisters)
                        .load_half(1, 0, t.field("pt_regs", "orig_ax")?)
                        .copy(0, 7)
                        .jump_if(1, If::Equal, syscall as i32, "wayland")
                        .here("length");
                }
                c.load(1, 6, 8)
                    .load(1, 1, t.field("msghdr", "msg_controllen")?)
                    .jump_if(1, If::Equal, 0, "allow")
                    .here("wayland")
                    .load(1, 6, 0)
                    .load(1, 1, t.field("socket", "sk")?)
                    .jump_if(1, If::Equal, 0, "deny");
            }
            c.load(1, 1, cookie);
            if what != Channel::Connect {
                c.copy(7, 1).copy(8, 0).look_up(&m.media, -16).jump_if(
                    0,
                    If::Equal,
                    0,
                    "display-control",
                );
                media::route(c, t, what == Channel::Send, "display-control")?;
                if what == Channel::Receive {
                    c.load(2, 0, 0)
                        .jump_if(2, If::Equal, 0, "deny")
                        .jump_if_both(7, If::Equal, 2, "allow");
                }
                c.jump("deny").here("display-control").copy(1, 7).copy(0, 8);
            }
            c.load(2, 0, 8)
                .jump_if(2, If::Equal, 0, "deny")
                .jump_if_both(1, If::Not, 2, "deny");
        }
    }
    Ok(())
}

// R8 is the kernel's anonymous pipe filesystem, or zero without a display.
// Neither a FIFO on another filesystem nor a device is such a pipe.
fn pipe(c: &mut Code, t: &Types, other: &str) -> io::Result<()> {
    c.load(1, 9, t.field("file", "f_inode")?)
        .load(2, 1, t.field("inode", "i_sb")?)
        .jump_if_both(2, If::Not, 8, other)
        .load_quarter(2, 1, t.field("inode", "i_mode")?)
        .and(2, libc::S_IFMT as i32)
        .jump_if(2, If::Not, libc::S_IFIFO as i32, "deny")
        .load_half(2, 9, t.field("file", "f_mode")?)
        .and(2, 3);
    Ok(())
}

fn receive(c: &mut Code, t: &Types, m: &Maps) -> io::Result<()> {
    c.load(8, 0, 0).load(9, 6, 0);
    media::access(c, t, m, Receive)?;
    c.jump_if(8, If::Equal, 0, "deny");
    pipe(c, t, "keymap")?;
    // A clipboard source receives only the writer. A paste destination
    // supplies its own pipe and never needs an incoming read end.
    c.jump_if(2, If::Equal, 2, "allow")
        .jump("deny")
        .here("keymap")
        .load(1, 9, t.field("file", "f_cred")?)
        .store(10, -8, 1)
        .look_up(&m.compositor, -8)
        .jump_if(0, If::Equal, 0, "deny")
        .load(7, 0, 0)
        .load(3, 9, t.field("file", "f_inode")?)
        .load_quarter(2, 3, t.field("inode", "i_mode")?)
        .and(2, libc::S_IFMT as i32)
        .jump_if(2, If::Not, libc::S_IFREG as i32, "deny")
        .load_half(2, 3, t.field("inode", "i_nlink")?)
        .jump_if(2, If::Not, 0, "deny")
        .load_half(2, 9, t.field("file", "f_mode")?)
        .and(2, 3)
        .jump_if(2, If::Not, 3, "deny")
        .load(8, 3, t.field("inode", "i_sb")?)
        .jump_if_both(8, If::Not, 7, "per-client-keymap");
    // Only after establishing shmem provenance can we follow the embedded
    // inode back to its seals. All four seals are irreversible.
    let offset =
        t.field("shmem_inode_info", "seals")? - t.field("shmem_inode_info", "vfs_inode")?;
    let seals = libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE;
    c.plus(3, offset.into())
        .copy(1, 10)
        .plus(1, -48)
        .set(2, 4)
        .call(Call::ReadMemory)
        .jump_if(0, If::Not, 0, "deny")
        .load_half(1, 10, -48)
        .and(1, seals)
        .jump_if(1, If::Not, seals, "deny")
        .set(1, 0)
        .jump("remember-keymap")
        .here("per-client-keymap");
    // Before wl_keyboard version 7 the compositor creates a separate
    // O_TMPFILE for each client. An ordinary file unlinked later, even
    // under the same directory and credentials, cannot stand in for it.
    let flags = libc::O_TMPFILE | libc::O_ACCMODE;
    c.load_quarter(1, 3, t.field("inode", "i_mode")?)
        .jump_if(1, If::Has, 0o7111, "deny")
        .load_half(1, 9, t.field("file", "f_flags")?)
        .and(1, flags)
        .jump_if(1, If::Not, libc::O_TMPFILE | libc::O_RDWR, "deny")
        .look_up(&m.pixels, -16)
        .jump_if(0, If::Equal, 0, "deny")
        .load(
            1,
            9,
            t.field("file", "f_path")? + t.field("path", "dentry")?,
        )
        .load(1, 1, t.field("dentry", "d_parent")?)
        .load(1, 1, t.field("dentry", "d_inode")?)
        .store(10, -8, 1)
        .look_up(&m.keymap_dir, -8)
        .jump_if(0, If::Equal, 0, "deny")
        .load(1, 0, 0)
        .jump_if_both(1, If::Not, 8, "deny")
        .set(1, CLIENT_KEYMAP)
        .here("remember-keymap")
        .store(10, -32, 9)
        .store(10, -48, 1);
    update(c, &m.once, -32, -48);
    Ok(())
}

fn use_file(c: &mut Code, t: &Types, m: &Maps, check: Check) -> io::Result<()> {
    c.jump_if(9, If::Equal, 0, "allow");
    if check == Use {
        c.load(8, 0, 0).jump_if(8, If::Equal, 0, "opening");
        pipe(c, t, "opening")?;
        c.load(1, 6, 8)
            .jump_if(2, If::Equal, 2, "writer")
            .jump_if(2, If::Not, 1, "deny")
            .jump_if(1, If::Equal, libc::R_OK, "allow")
            .jump("deny")
            .here("writer")
            .jump_if(1, If::Equal, libc::W_OK, "allow")
            .jump("deny")
            .here("opening");
    }
    #[cfg(feature = "push-proof")]
    if check == Use {
        // SSH uses read/write instead of recv/send. Only established
        // descriptors on sockfs qualify, never an inode from a project.
        // Socket creation, connection and control hooks still apply.
        c.look_up(&m.sockfs, -16)
            .jump_if(0, If::Equal, 0, "not-socket")
            .load(8, 0, 0)
            .jump_if(8, If::Equal, 0, "deny")
            .load(1, 9, t.field("file", "f_inode")?)
            .load(2, 1, t.field("inode", "i_sb")?)
            .jump_if_both(2, If::Not, 8, "not-socket")
            .load_quarter(2, 1, t.field("inode", "i_mode")?)
            .and(2, libc::S_IFMT as i32)
            .jump_if(2, If::Not, libc::S_IFSOCK as i32, "deny")
            .load(1, 6, 8)
            .jump_if(1, If::Equal, libc::R_OK, "allow")
            .jump_if(1, If::Equal, libc::W_OK, "allow")
            .jump("deny")
            .here("not-socket");
    }
    c.store(10, -32, 9)
        .look_up(&m.once, -32)
        .jump_if(0, If::Equal, 0, "ordinary")
        .load(7, 0, 0)
        .jump_if(7, If::Equal, CLIENT_KEYMAP, "read-keymap")
        .jump_if(7, If::Not, 0, "allow")
        .here("read-keymap");
    if check == Use {
        c.load(1, 6, 8).jump_if(1, If::Not, libc::R_OK, "deny");
    } else {
        c.load(1, 6, 16)
            .jump_if(1, If::Not, libc::PROT_READ, "deny")
            .load(1, 6, 24)
            .and(1, libc::MAP_TYPE)
            .jump_if(1, If::Equal, libc::MAP_PRIVATE, "allow")
            .jump_if(7, If::Not, CLIENT_KEYMAP, "deny")
            .jump_if(1, If::Not, libc::MAP_SHARED, "deny");
    }
    c.jump("allow").here("ordinary");
    Ok(())
}

/// A device node is never an ordinary file. Refuse regular files with aliases
/// even if one of the names is inside a chosen project.
fn safe_kind(c: &mut Code, t: &Types, missing: &str) -> io::Result<()> {
    let label = format!("ordinary{}", c.length());
    c.load(1, 7, t.field("dentry", "d_inode")?)
        .jump_if(1, If::Equal, 0, missing)
        .store(10, -8, 1)
        .load_quarter(2, 1, t.field("inode", "i_mode")?)
        .and(2, libc::S_IFMT as i32)
        .jump_if(2, If::Equal, libc::S_IFDIR as i32, &label)
        .jump_if(2, If::Not, libc::S_IFREG as i32, "deny")
        .load_half(2, 1, t.field("inode", "i_nlink")?)
        .jump_if(2, If::Equal, 1, &label)
        // Nix can share identical files. Only immutable runtime grants
        // carry STORE and no change or fanotify answer can satisfy it.
        .jump_if(8, If::Not, READ, "deny")
        .set(8, STORE)
        .here(&label);
    Ok(())
}

fn above(c: &mut Code, t: &Types, m: &Maps, arg: i16) -> io::Result<()> {
    let label = format!("found{arg}");
    for _ in 0..crate::DEEP {
        c.load(1, 7, t.field("dentry", "d_inode")?)
            .store(10, -8, 1)
            .look_up(&m.rules, -8)
            .jump_if(0, If::Not, 0, &label)
            .load(1, 7, t.field("dentry", "d_parent")?)
            .jump_if_both(1, If::Equal, 7, "deny")
            .copy(7, 1);
    }
    c.jump("deny").here(&label).load(9, 0, 0);
    Ok(())
}
