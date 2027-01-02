//! Bind a native PipeWire stream to one listener, one client socket and
//! the kernel credentials of the daemon the trusted launcher started.
use super::*;
use rustix::{
    event::{EventfdFlags, eventfd},
    fs::{MemfdFlags, memfd_create},
    net::{AddressFamily, SocketFlags, SocketType, socket_with},
};
mod runtime;

impl Projects {
    /// Only for an XDG launch with the verified display as its sole service.
    /// Grant only the new, detached runtime directory created here. Both
    /// listener pins identify where the compositor creates its per-client
    /// keymaps. No path grant to that directory follows.
    pub fn display_runtime(
        &mut self,
        group: u64,
        client: BorrowedFd<'_>,
        nodes: [BorrowedFd<'_>; 2],
        uid: u32,
        gid: u32,
    ) -> io::Result<OwnedFd> {
        if group != self.group
            || self.keymap_dir.is_some()
            || self.maps.groups.get::<_, 1>(&group)? == [0]
            || self.maps.channels.get::<_, 5>(&group)? != [0, stream(client, false)?, 0, 0, 0]
        {
            return Err(denied());
        }
        let mem = memfd_create("reference", MemfdFlags::CLOEXEC)?;
        let shmem = self.maps.object(mem.as_fd())?[1];
        let folder = runtime::fresh(uid, gid)?;
        let private = self.maps.object(folder.as_fd())?[1];
        let dir = runtime::keymap_dir(nodes, uid)?;
        let [parent, tmpfs] = self.maps.object(dir.as_fd())?;
        if private == shmem || tmpfs == shmem || tmpfs == private {
            return Err(denied());
        }
        self.keymap_dir = Some(dir);
        self.maps.keymap_dir.put(&parent, &[tmpfs])?;
        // Hold the mount as long as its superblock identifies the private buffers.
        self.grant(folder.try_clone()?, (READ | CHANGE) as u64)?;
        self.maps.pixels.put(&group, &[shmem, private])?;
        Ok(folder)
    }

    /// The launcher supplies the PID from a live, supervised pidfd and
    /// checks that same handle again before releasing the child.
    /// The display's eventual child fd is distinct from the setup socket
    /// whose cookie was pinned by channels(). Neither comes from the app.
    pub fn capture_stream(
        &self,
        group: u64,
        pid: i32,
        display: Option<BorrowedFd<'_>>,
    ) -> io::Result<OwnedFd> {
        let number = display.map_or(0, |fd| fd.as_raw_fd());
        if pid <= 1
            || group != self.group
            || display.is_some() && number < 3
            || !matches!(self.maps.channels.get(&group)?, [0, wayland, 0, 0, cookie]
                if cookie != 0 && (wayland != 0) == display.is_some())
            || !matches!(self.maps.media.get::<_, 5>(&group), Err(e) if e.kind()==io::ErrorKind::NotFound)
        {
            return Err(denied());
        }
        let socket = socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            SocketFlags::CLOEXEC,
            None,
        )?;
        let cookie = stream(socket.as_fd(), false)?;
        let mem = memfd_create("reference", MemfdFlags::CLOEXEC)?;
        let shmem = self.maps.object(mem.as_fd())?[1];
        let event = eventfd(0, EventfdFlags::CLOEXEC)?;
        let [ops, _] = self.maps.inspect([2, 1], || {
            // SAFETY: Pass a real eventfd and a valid result word. Only
            // the inspection hook matters, even if FIONREAD is unsupported.
            let mut count = 0_i32;
            unsafe { libc::ioctl(event.as_raw_fd(), libc::FIONREAD, &raw mut count) };
            Ok(())
        })?;
        self.maps.inspect([3, group], || {
            // SAFETY: No pointers. The hook records the actual credential.
            if unsafe { libc::getpgid(pid) } < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        })?;
        self.maps.media.put(
            &group,
            &[cookie, shmem, ops, socket.as_raw_fd() as u64, number as u64],
        )?;
        Ok(socket)
    }
}
