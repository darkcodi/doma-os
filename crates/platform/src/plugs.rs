//! Devices that somebody plugs in or pulls out, as udev tells everybody.
//!
//! Only about USB and memory cards. The kernel compares that by itself (`filter`), so this sleeps while a battery says every few
//! seconds how full it is. No program of the system has to run for this besides udev.

use rustix::net::{
    AddressFamily, RecvFlags, SocketFlags, SocketType, bind, netlink, recv, socket_with,
};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plug {
    In,
    Out,
}

/// Hears of every device from now on.
#[derive(Debug)]
pub struct Plugs(AsyncFd<OwnedFd>);

/// To those who want to know what udev has worked out, and not only what the kernel says.
const UDEV: u32 = 2;
const KINDS: [&str; 2] = ["usb", "mmc"];

impl Plugs {
    pub fn listen() -> io::Result<Plugs> {
        let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
        let kind = Some(netlink::KOBJECT_UEVENT);
        let socket = socket_with(AddressFamily::NETLINK, SocketType::DGRAM, flags, kind)?;
        // Before it hears anything.
        filter(&socket)?;
        bind(&socket, &netlink::SocketAddrNetlink::new(0, UDEV))?;
        Plugs::on(socket)
    }

    fn on(socket: OwnedFd) -> io::Result<Plugs> {
        // SAFETY: `OwnedFd` always gives the same descriptor and keeps it open until `AsyncFd` has let go of it.
        unsafe { AsyncFd::register_with_interest(socket, Interest::READABLE) }
            .map(Plugs)
            .map_err(Into::into)
    }

    /// Waits for the next one.
    pub async fn next(&mut self) -> io::Result<Plug> {
        loop {
            let mut message = [0; 8192];
            let mut ready = self.0.readable().await?;
            match recv(self.0.get_ref(), &mut message, RecvFlags::empty()) {
                Ok((_, length)) => {
                    if let Some(plug) = plug(&message[..length.min(message.len())]) {
                        return Ok(plug);
                    }
                }
                Err(rustix::io::Errno::AGAIN) => ready.clear_ready(),
                // More has happened than there was room for. The next one is heard again.
                Err(rustix::io::Errno::NOBUFS | rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
}

/// Lets only messages about [`KINDS`] through. udev writes a hash of the kind into the head of each message for this.
fn filter(socket: &OwnedFd) -> io::Result<()> {
    let step = |code: u32, yes: u8, no: u8, k: u32| libc::sock_filter {
        code: code as u16,
        jt: yes,
        jf: no,
        k,
    };
    let [usb, cards] = KINDS.map(hash);
    let equals = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let mut steps = [
        step(
            libc::BPF_LD | libc::BPF_W | libc::BPF_ABS,
            0,
            0,
            KIND as u32,
        ),
        step(equals, 1, 0, usb),
        step(equals, 0, 1, cards),
        step(libc::BPF_RET | libc::BPF_K, 0, 0, u32::MAX),
        step(libc::BPF_RET | libc::BPF_K, 0, 0, 0),
    ];
    let program = libc::sock_fprog {
        len: steps.len() as u16,
        filter: steps.as_mut_ptr(),
    };
    // SAFETY: the kernel copies the steps before this returns, and the length is that of the struct.
    let set = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_ATTACH_FILTER,
            (&raw const program).cast(),
            size_of::<libc::sock_fprog>() as libc::socklen_t,
        )
    };
    match set {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Where the head of a message has the hash of its kind.
const KIND: usize = 24;

/// MurmurHash2, as in udev.
fn hash(text: &str) -> u32 {
    const M: u32 = 0x5bd1_e995;
    let mut hash = text.len() as u32;
    let (fours, rest) = text.as_bytes().as_chunks::<4>();
    for four in fours {
        let mut k = u32::from_ne_bytes(*four).wrapping_mul(M);
        k ^= k >> 24;
        hash = hash.wrapping_mul(M) ^ k.wrapping_mul(M);
    }
    if !rest.is_empty() {
        for (at, byte) in rest.iter().enumerate() {
            hash ^= u32::from(*byte) << (8 * at);
        }
        hash = hash.wrapping_mul(M);
    }
    hash ^= hash >> 13;
    hash = hash.wrapping_mul(M);
    hash ^ (hash >> 15)
}

/// What a message of udev is about, if it is a whole device that a person can hold. Each also tells of its parts and of the hub
/// inside of a dock.
fn plug(message: &[u8]) -> Option<Plug> {
    // "libudev", a number, the length of this head, and where the text begins, each with 4 bytes
    let start = message.get(16..20)?;
    let start = u32::from_ne_bytes([start[0], start[1], start[2], start[3]]) as usize;
    let text = message
        .get(start..)
        .filter(|_| message.starts_with(b"libudev\0"))?;
    let say = |name: &[u8]| {
        let mut parts = text.split(|byte| *byte == 0);
        parts.find_map(|part| part.strip_prefix(name))
    };
    let whole = match say(b"SUBSYSTEM=")? {
        b"usb" => {
            say(b"DEVTYPE=") == Some(b"usb_device")
                // The class of hubs
                && !say(b"TYPE=").is_some_and(|class| class.starts_with(b"9/"))
        }
        b"mmc" => true,
        _ => false,
    };
    match say(b"ACTION=")? {
        b"add" if whole => Some(Plug::In),
        b"remove" if whole => Some(Plug::Out),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::net::{SendFlags, send, socketpair};
    use std::time::Duration;

    /// As udev writes it.
    fn message(kind: &str, rest: &[&str]) -> Vec<u8> {
        let mut message = b"libudev\0\xfe\xed\xca\xfe".to_vec();
        let text = format!("SUBSYSTEM={kind}\0{}\0", rest.join("\0"));
        for number in [40, 40, text.len() as u32] {
            message.extend(number.to_ne_bytes());
        }
        message.extend(hash(kind).to_be_bytes());
        message.extend([0; 12]);
        message.extend(text.bytes());
        message
    }

    #[test]
    fn only_whole_devices_count() {
        let stick = message("usb", &["ACTION=add", "DEVTYPE=usb_device", "TYPE=0/0/0"]);
        assert_eq!(plug(&stick), Some(Plug::In));
        let gone = message("usb", &["ACTION=remove", "DEVTYPE=usb_device"]);
        assert_eq!(plug(&gone), Some(Plug::Out));
        assert_eq!(plug(&message("mmc", &["ACTION=add"])), Some(Plug::In));
        for other in [
            message("usb", &["ACTION=bind", "DEVTYPE=usb_device"]),
            message("usb", &["ACTION=add", "DEVTYPE=usb_interface"]),
            message("usb", &["ACTION=add", "DEVTYPE=usb_device", "TYPE=9/0/1"]),
            message("power_supply", &["ACTION=add"]),
            b"add@/devices/usb1\0SUBSYSTEM=usb".to_vec(),
            Vec::new(),
        ] {
            assert_eq!(plug(&other), None);
        }
        for at in 0..stick.len() {
            let _ = plug(&stick[..at]);
        }
    }

    /// These are in the filters that libudev makes.
    #[test]
    fn the_hash_is_that_of_udev() {
        let known = [
            ("usb", 0x0577_c5e5),
            ("mmc", 0x4fba_773d),
            ("power_supply", 0xb1ac_bcca),
        ];
        for (text, value) in known {
            assert_eq!(hash(text), value, "{text}");
        }
    }

    #[tokio::test]
    async fn the_kernel_leaves_out_what_is_about_something_else() {
        let kinds = (AddressFamily::UNIX, SocketType::DGRAM);
        let (here, there) = socketpair(kinds.0, kinds.1, SocketFlags::NONBLOCK, None).unwrap();
        filter(&here).unwrap();
        for battery in 0..50 {
            let percent = format!("POWER_SUPPLY_CAPACITY={battery}");
            let line = message("power_supply", &["ACTION=change", &percent]);
            // What nobody lets in is gone, and takes no room.
            send(&there, &line, SendFlags::empty()).unwrap();
        }
        assert!(recv(&here, &mut [0; 8192], RecvFlags::empty()).is_err());
        send(
            &there,
            &message("mmc", &["ACTION=remove"]),
            SendFlags::empty(),
        )
        .unwrap();
        let mut plugs = Plugs::on(here).unwrap();
        let next = tokio::time::timeout(Duration::from_secs(20), plugs.next());
        assert_eq!(next.await.unwrap().unwrap(), Plug::Out);
    }
}
