//! One set of programs per verified group in the proof. Every grant names a held inode.
//! The nearest grant wins. A missing grant, an unreadable field or a walk that runs
//! out of steps refuses the operation. Another LSM's refusal always wins as well.

use super::{ASK, CHANGE, EXECUTE, EXECUTE_ONCE, Maps, READ, STORE};
use crate::code::{Call, Code, If};
use crate::load::Table;
use crate::types::Types;
use std::io;

#[derive(Clone, Copy, PartialEq)]
enum Check {
    Inspect,
    Execute,
    ForgetInode,
    ForgetFile,
    Open,
    After,
    Use,
    ChangeFile,
    Attributes,
    ChangeNames(&'static [i16]),
    Refuse,
}

use Check::*;

// The argument after the last one is the return from earlier BPF programs.
// As in the guard, the verifier also checks the types of the arguments we follow.
const HOOKS: &[(&str, i16, Check)] = &[
    ("inode_free_security", 1, ForgetInode),
    ("file_free_security", 1, ForgetFile),
    ("inode_getattr", 1, Inspect),
    ("bprm_check_security", 1, Execute),
    ("file_open", 1, Open),
    ("file_post_open", 2, After),
    ("file_permission", 2, Use),
    ("mmap_file", 4, Use),
    ("file_truncate", 1, ChangeFile),
    ("inode_create", 3, ChangeNames(&[1])),
    ("inode_mkdir", 3, ChangeNames(&[1])),
    ("inode_setattr", 3, Attributes),
    ("inode_unlink", 2, ChangeNames(&[1])),
    ("inode_rmdir", 2, ChangeNames(&[1])),
    ("inode_rename", 4, ChangeNames(&[1, 3])),
    // In this experiment there is no way to authorise an alias, device,
    // imported descriptor, ACL change or filesystem-specific command.
    ("inode_link", 3, Refuse),
    ("inode_symlink", 3, Refuse),
    ("inode_mknod", 4, Refuse),
    ("inode_setxattr", 6, Refuse),
    ("inode_removexattr", 3, Refuse),
    ("inode_set_acl", 4, Refuse),
    ("inode_remove_acl", 3, Refuse),
    ("file_receive", 1, Refuse),
    ("file_ioctl", 3, Refuse),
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

// R6 holds the context, R7 the current dentry, R8 the required bit. Stack:
// -8 target inode, -16 group, -24 tid, -32 file, -40 timestamp, -48 inode of open.
fn program(t: &Types, m: &Maps, args: i16, check: Check) -> io::Result<Vec<u8>> {
    let mut c = Code::default();
    let inode = t.field("dentry", "d_inode")?;
    let parent = t.field("dentry", "d_parent")?;
    let dentry = t.field("path", "dentry")?;
    let file_name = t.field("file", "f_path")? + dentry;
    if matches!(check, ForgetInode | ForgetFile) {
        c.load(1, 1, 0).store(10, -8, 1);
        forget(
            &mut c,
            if check == ForgetInode {
                &m.rules
            } else {
                &m.once
            },
            -8,
        );
        c.end(0);
        return c.bytes();
    }
    c.copy(6, 1)
        .load(2, 6, args * 8)
        .jump_if(2, If::Not, 0, "deny");
    if check == Inspect {
        // The trusted broker arms this hook around fstat of an already held
        // descriptor. It never opens the name again to identify the inode.
        c.call(Call::ThreadAndProcess)
            .store(10, -24, 0)
            .look_up(&m.inspect, -24)
            .jump_if(0, If::Equal, 0, "allow")
            .load(1, 6, 0)
            .load(1, 1, dentry)
            .load(1, 1, inode)
            .store(0, 0, 1);
    } else {
        c.call(Call::CurrentCgroup)
            .store(10, -16, 0)
            .look_up(&m.groups, -16)
            .jump_if(0, If::Equal, 0, "allow");
        match check {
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
            Refuse => {
                c.jump("deny");
            }
            Attributes => {
                c.set(8, CHANGE).load(7, 6, 8);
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
            Open | After | Use | ChangeFile => {
                c.load(9, 6, 0);
                if check == Use {
                    // mmap with no backing file. An approved one-time open is
                    // valid for reads and mappings of that exact file description.
                    c.jump_if(9, If::Equal, 0, "allow")
                        .store(10, -32, 9)
                        .look_up(&m.once, -32)
                        .jump_if(0, If::Not, 0, "allow");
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
