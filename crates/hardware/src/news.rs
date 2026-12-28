//! Devices that come and go, as udev tells everybody about them once it has written down what it knows.

use rustix::io::Errno;
use rustix::net::{
    AddressFamily, RecvFlags, SocketFlags, SocketType, bind, netlink, recv, socket_with,
};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};

/// Can be read when something has happened. Wait for that: nothing here does.
#[derive(Debug)]
pub struct News(OwnedFd);

impl News {
    pub fn listen() -> io::Result<News> {
        const UDEV: u32 = 2;
        let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
        let kind = Some(netlink::KOBJECT_UEVENT);
        let socket = socket_with(AddressFamily::NETLINK, SocketType::DGRAM, flags, kind)?;
        bind(&socket, &netlink::SocketAddrNetlink::new(0, UDEV))?;
        Ok(News(socket))
    }

    /// Reads all that has been said by now. Returns whether something of these sorts came or went, such as `input` or `usb`.
    pub fn read(&self, sorts: &[&str]) -> io::Result<bool> {
        let mut message = [0; 8192];
        let mut counts = false;
        loop {
            match recv(&self.0, &mut message, RecvFlags::empty()) {
                Ok((length, _)) => counts |= matters(&message[..length], sorts),
                Err(Errno::AGAIN) => return Ok(counts),
                // There was more than fits, so nobody knows what it was.
                Err(Errno::NOBUFS) => counts = true,
                Err(Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
}

impl AsFd for News {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl AsRawFd for News {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

/// Whether a message of udev says that something came or went. A battery tells every few seconds how full it is, and that
/// isn't.
fn matters(message: &[u8], sorts: &[&str]) -> bool {
    // "libudev", a number, the length of this head, and where the text begins, each with 4 bytes
    let start = message.get(16..20).and_then(|bytes| bytes.try_into().ok());
    let start = start.map_or(0, u32::from_ne_bytes) as usize;
    let Some(text) = message
        .get(start..)
        .filter(|_| message.starts_with(b"libudev\0"))
    else {
        return false;
    };
    let say = |name: &[u8]| {
        let mut parts = text.split(|byte| *byte == 0);
        parts
            .find_map(|part| part.strip_prefix(name))
            .unwrap_or_default()
    };
    let from = say(b"SUBSYSTEM=");
    let is_ours = sorts.iter().any(|sort| sort.as_bytes() == from);
    match say(b"ACTION=") {
        b"add" | b"remove" | b"bind" | b"unbind" => is_ours,
        // A display is plugged in, and a radio is switched off.
        b"change" => is_ours && (from == b"drm" || from == b"rfkill"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_device_counts_and_a_battery_that_gets_empty_does_not() {
        let message = |text: &str| {
            let mut message = b"libudev\0".to_vec();
            for number in [0_u32, 40, 40, 0, 0, 0, 0, 0] {
                message.extend(number.to_ne_bytes());
            }
            message.extend(text.as_bytes());
            message
        };
        let matters = |message: &[u8]| matters(message, &["usb", "drm", "power_supply"]);
        assert!(matters(&message(
            "ACTION=add\0DEVPATH=/devices/x\0SUBSYSTEM=usb\0"
        )));
        assert!(matters(&message("ACTION=change\0SUBSYSTEM=drm\0")));
        assert!(!matters(&message(
            "ACTION=change\0SUBSYSTEM=power_supply\0"
        )));
        assert!(!matters(&message("ACTION=add\0SUBSYSTEM=bdi\0")));
        assert!(!matters(b"add@/devices/x\0ACTION=add\0SUBSYSTEM=usb\0"));
        assert!(!matters(b"libudev\0"));
    }
}
