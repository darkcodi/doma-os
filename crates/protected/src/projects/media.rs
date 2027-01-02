//! Bind a native PipeWire stream to one listener, one client socket and
//! the kernel credentials of the daemon the trusted launcher started.
use super::*;
use rustix::{
    event::{EventfdFlags, eventfd},
    fs::{MemfdFlags, memfd_create},
    net::{AddressFamily, SocketFlags, SocketType, socket_with},
};

impl Projects {
    /// The launcher supplies the PID from a live, supervised pidfd and
    /// checks that same handle again before releasing the child.
    pub fn capture_stream(&self, group: u64, pid: i32) -> io::Result<OwnedFd> {
        if pid <= 1
            || group != self.group
            || !matches!(self.maps.channels.get(&group)?, [0, 0, 0, 0, cookie] if cookie != 0)
            || !matches!(self.maps.media.get::<_, 3>(&group), Err(e) if e.kind()==io::ErrorKind::NotFound)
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
        self.maps.media.put(&group, &[cookie, shmem, ops])?;
        Ok(socket)
    }
}
