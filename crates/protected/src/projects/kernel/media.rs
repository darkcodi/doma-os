//! A native capture client has a single receiving socket. The sender's
//! claims about descriptor numbers, filenames and kinds count for nothing.
use super::*;

// Use the actual recvmsg argument in both socket_recvmsg and file_receive.
// A number alone grants nothing. The socket hook must match that slot to
// the pinned cookie before the file hook accepts anything for that service.
// No last-receiver state can survive an interrupted call or cross threads.
pub(super) fn route(c: &mut Code, t: &Types, send: bool, display: &str) -> io::Result<()> {
    let call = if send {
        libc::SYS_sendmsg
    } else {
        libc::SYS_recvmsg
    };
    c.store(10, -64, 0)
        .call(Call::ThisTask)
        .copy(1, 0)
        .call(Call::TaskRegisters)
        .load_half(1, 0, t.field("pt_regs", "orig_ax")?)
        .jump_if(1, If::Not, call as i32, "deny")
        .load_half(1, 0, t.field("pt_regs", "di")?)
        .jump_if(1, If::Equal, 0, "deny")
        .load(0, 10, -64)
        .load(2, 0, 32)
        .jump_if_both(1, If::Equal, 2, display)
        .load(2, 0, 24)
        .jump_if_both(1, If::Not, 2, "deny");
    Ok(())
}

// r0 holds the group's grant, r3 the inode. The in-kernel shmem
// mount is distinct from every tmpfs mount available by pathname.
fn anonymous(c: &mut Code, t: &Types, mount: i16, other: &str) -> io::Result<()> {
    c.load(1, 3, t.field("inode", "i_sb")?)
        .load(2, 0, mount)
        .jump_if_both(1, If::Not, 2, other)
        .load_quarter(1, 3, t.field("inode", "i_mode")?)
        .and(1, libc::S_IFMT as i32)
        .jump_if(1, If::Not, libc::S_IFREG as i32, "deny")
        .load_half(1, 3, t.field("inode", "i_nlink")?)
        .jump_if(1, If::Not, 0, "deny");
    Ok(())
}

// A wl_shm client paints through its own non-executable shared mappings.
// No path open, transfer, read or write can obtain a grant here. Keymaps
// received on the display have their own read-only rule and a write seal.
pub(super) fn pixels(c: &mut Code, t: &Types, m: &Maps, check: Check) -> io::Result<()> {
    const OTHER: &str = "ordinary-pixels";
    c.look_up(&m.pixels, -16).jump_if(0, If::Equal, 0, OTHER);
    if check == Attributes {
        c.load(3, 7, t.field("dentry", "d_inode")?)
            .jump_if(3, If::Equal, 0, "deny");
    } else {
        c.load(3, 9, t.field("file", "f_inode")?);
    }
    let ordinary = if check == ChangeFile {
        "other-truncate"
    } else {
        OTHER
    };
    // shm_open followed by shm_unlink. This exact filesystem was created
    // noexec and pinned by the broker. Named files keep their usual checks.
    c.load(1, 3, t.field("inode", "i_sb")?)
        .load(2, 0, 8)
        .jump_if_both(1, If::Not, 2, "memfd-pixels")
        .load_half(1, 3, t.field("inode", "i_nlink")?)
        .jump_if(1, If::Not, 0, ordinary)
        .load_quarter(1, 3, t.field("inode", "i_mode")?)
        .and(1, (libc::S_IFMT | 0o111) as i32)
        .jump_if(1, If::Not, libc::S_IFREG as i32, "deny")
        .jump("check-pixels")
        .here("memfd-pixels");
    anonymous(c, t, 0, ordinary)?;
    let offset =
        t.field("shmem_inode_info", "seals")? - t.field("shmem_inode_info", "vfs_inode")?;
    c.load_quarter(1, 3, t.field("inode", "i_mode")?)
        .jump_if(1, If::Has, 0o111, "deny")
        .plus(3, offset.into())
        .copy(1, 10)
        .plus(1, -48)
        .set(2, 4)
        .call(Call::ReadMemory)
        .jump_if(0, If::Not, 0, "deny")
        .load_half(1, 10, -48)
        .and(1, libc::F_SEAL_EXEC | libc::F_SEAL_WRITE)
        .jump_if(1, If::Not, libc::F_SEAL_EXEC, "deny")
        .here("check-pixels");
    if check == Attributes {
        // Only size, never mode, user or group. file_truncate has already
        // checked the particular writable description and its credentials.
        const ATTR_SIZE: i32 = 1 << 3;
        c.load(1, 6, 16)
            .load_half(1, 1, t.field("iattr", "ia_valid")?)
            .and(1, 0xf)
            .jump_if(1, If::Not, ATTR_SIZE, "deny");
    } else {
        c.call(Call::ThisTask)
            .load(1, 0, t.field("task_struct", "cred")?)
            .load(2, 9, t.field("file", "f_cred")?)
            .jump_if_both(1, If::Not, 2, "deny")
            .load_half(1, 9, t.field("file", "f_mode")?)
            .and(1, 3)
            .jump_if(1, If::Not, 3, "deny");
        if matches!(check, Map | Protect) {
            c.load(1, 6, 16)
                .jump_if(1, If::Has, !(libc::PROT_READ | libc::PROT_WRITE), "deny");
        }
        if check == Map {
            c.load(1, 6, 24)
                .and(1, libc::MAP_TYPE)
                .jump_if(1, If::Not, libc::MAP_SHARED, "deny");
        }
    }
    c.jump("allow");
    if check == ChangeFile {
        // The new ftruncate syscall is for buffers alone. Preserve the
        // ordinary checks on O_TRUNC in a project or the app's profile.
        c.here("other-truncate")
            .call(Call::ThisTask)
            .copy(1, 0)
            .call(Call::TaskRegisters)
            .load_half(1, 0, t.field("pt_regs", "orig_ax")?)
            .jump_if(1, If::Equal, libc::SYS_ftruncate as i32, "deny");
    }
    c.here(OTHER);
    Ok(())
}

pub(super) fn resize(c: &mut Code, t: &Types, m: &Maps) -> io::Result<()> {
    c.look_up(&m.media, -16)
        .jump_if(0, If::Equal, 0, "ordinary-media")
        .load(3, 7, t.field("dentry", "d_inode")?)
        .jump_if(3, If::Equal, 0, "deny");
    anonymous(c, t, 8, "ordinary-media")?;
    // ftruncate of a fresh local buffer, before adding its seals.
    // Received buffers have irreversible shrink and grow seals.
    const ATTR_SIZE: i32 = 1 << 3;
    c.load(1, 6, 16)
        .load_half(1, 1, t.field("iattr", "ia_valid")?)
        .jump_if(1, If::Has, ATTR_SIZE, "allow")
        .jump("deny")
        .here("ordinary-media");
    Ok(())
}

pub(super) fn access(c: &mut Code, t: &Types, m: &Maps, check: Check) -> io::Result<()> {
    c.look_up(&m.media, -16)
        .jump_if(0, If::Equal, 0, "ordinary-media");
    if check == Receive {
        route(c, t, false, "ordinary-media")?;
        // The exact open-time credentials of the daemon. Even another
        // process running as the same owner cannot supply its own event.
        c.copy(7, 0)
            .load(1, 9, t.field("file", "f_cred")?)
            .store(10, -56, 1)
            .look_up(&m.daemon, -56)
            .jump_if(0, If::Equal, 0, "deny")
            .load(1, 0, 0)
            .load(2, 10, -16)
            .jump_if_both(1, If::Not, 2, "deny")
            .copy(0, 7);
    }
    if matches!(check, Receive | Use) {
        c.load(1, 9, t.field("file", "f_op")?)
            .load(2, 0, 16)
            .jump_if_both(1, If::Not, 2, "not-event");
        if check == Use {
            c.load(1, 6, 8)
                .jump_if(1, If::Equal, libc::R_OK, "allow")
                .jump_if(1, If::Not, libc::W_OK, "deny");
        }
        c.jump("allow").here("not-event");
    }
    c.load(3, 9, t.field("file", "f_inode")?);
    anonymous(
        c,
        t,
        8,
        if check == Receive {
            "deny"
        } else {
            "ordinary-media"
        },
    )?;
    if check == Use {
        c.jump("deny");
    } else {
        if check == ChangeFile {
            // A keymap shares the shmem mount, never the resize grant.
            c.store(10, -32, 9)
                .look_up(&m.once, -32)
                .jump_if(0, If::Not, 0, "deny");
        }
        c.load_half(1, 9, t.field("file", "f_mode")?)
            .and(1, 3)
            .jump_if(1, If::Not, 3, "deny");
        if matches!(check, Protect | Map) {
            c.load(1, 6, 16)
                .jump_if(1, If::Has, !(libc::PROT_READ | libc::PROT_WRITE), "deny");
        }
        if check == Map {
            c.load(1, 6, 24)
                .and(1, libc::MAP_TYPE)
                .jump_if(1, If::Not, libc::MAP_SHARED, "deny");
        }
        if matches!(check, Receive | Map) {
            // Audio and video data must remain writable, with fixed size.
            let seals = libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW;
            let offset =
                t.field("shmem_inode_info", "seals")? - t.field("shmem_inode_info", "vfs_inode")?;
            c.plus(3, offset.into())
                .copy(1, 10)
                .plus(1, -48)
                .set(2, 4)
                .call(Call::ReadMemory)
                .jump_if(0, If::Not, 0, "deny")
                .load_half(1, 10, -48)
                .and(1, seals)
                .jump_if(1, If::Not, seals, "deny");
        }
        c.jump("allow");
    }
    c.here("ordinary-media");
    Ok(())
}
