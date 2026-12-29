//! The network cable of a machine, without any rights on this computer.
//!
//! crosvm wants a TAP device, and only root may make one. But anybody is root in a network namespace of their own. So a copy of this
//! program goes into a new one, makes the device there, and hands two ends out: the device itself for crosvm, and a socket that
//! reads and writes the frames on its other side. **The namespace leads nowhere,** so whatever the machine sends ends in that socket,
//! and `doma_room_net` decides about it.

use std::fs::{self, File};
use std::io::{self, IoSlice, IoSliceMut};
use std::mem::{MaybeUninit, size_of, zeroed};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use doma_permissions::{Asking, Gate, Request, Verdict};
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
};

const NAME: &[u8] = b"vm0";
/// The largest packet, as on every other Ethernet.
pub const MTU: u16 = 1500;

#[derive(Debug)]
pub struct Cable {
    /// The end for crosvm.
    pub device: OwnedFd,
    /// And ours.
    pub frames: OwnedFd,
    pub place: Place,
}

/// The namespaces of the device, because crosvm looks it up by its name. Whoever is in there finds this one device and nothing else.
#[derive(Debug)]
pub struct Place {
    user: OwnedFd,
    network: OwnedFd,
}

impl Place {
    fn here() -> io::Result<Place> {
        let user = File::open("/proc/self/ns/user")?.into();
        let network = File::open("/proc/self/ns/net")?.into();
        Ok(Place { user, network })
    }

    /// Goes there, for the program that this process is about to become. Only makes calls that are allowed between fork and exec.
    pub fn enter(&self) -> io::Result<()> {
        for (place, kind) in [
            (&self.user, libc::CLONE_NEWUSER),
            (&self.network, libc::CLONE_NEWNET),
        ] {
            // SAFETY: no pointers.
            check(unsafe { libc::setns(place.as_raw_fd(), kind) })?;
        }
        Ok(())
    }
}

/// Has to be called while this program has one thread, so before anything else.
pub fn lay() -> io::Result<Cable> {
    let (ours, theirs) = UnixStream::pair()?;
    // SAFETY: there is only one thread, so the copy may do everything.
    match unsafe { libc::fork() } {
        -1 => Err(io::Error::last_os_error()),
        0 => {
            drop(ours);
            let said = made().and_then(|cable| send(&theirs, &cable));
            if let Err(e) = &said {
                eprintln!("A machine gets no network: {e}");
            }
            // SAFETY: leaves everything else of the copied program alone.
            unsafe { libc::_exit(said.is_err().into()) }
        }
        child => {
            drop(theirs);
            let got = receive(&ours);
            // SAFETY: waits for the copy from above.
            unsafe { libc::waitpid(child, std::ptr::null_mut(), 0) };
            got
        }
    }
}

fn made() -> io::Result<Cable> {
    let user = rustix::process::getuid().as_raw();
    let group = rustix::process::getgid().as_raw();
    // SAFETY: no pointers, and there is only one thread.
    check(unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET) })?;
    // Whoever goes there later still owns the same files.
    fs::write("/proc/self/setgroups", "deny")?;
    fs::write("/proc/self/uid_map", format!("{user} {user} 1"))?;
    fs::write("/proc/self/gid_map", format!("{group} {group} 1"))?;
    // Otherwise the kernel says things on the cable that nobody wants to know. Without IPv6 it isn't there, and quiet anyway.
    let _ = fs::write("/proc/sys/net/ipv6/conf/default/disable_ipv6", "1");

    let device = File::options()
        .read(true)
        .write(true)
        .open("/dev/net/tun")?;
    // SAFETY: all zeros is an empty request.
    let mut request: libc::ifreq = unsafe { zeroed() };
    for (to, from) in request.ifr_name.iter_mut().zip(NAME) {
        *to = *from as libc::c_char;
    }
    request.ifr_ifru.ifru_flags =
        (libc::IFF_TAP | libc::IFF_NO_PI | libc::IFF_VNET_HDR) as libc::c_short;
    ask(&device, libc::TUNSETIFF as libc::Ioctl, &mut request)?;

    // SAFETY: a new socket, which nobody else has.
    let frames = unsafe {
        let kind = libc::SOCK_RAW | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
        OwnedFd::from_raw_fd(check(libc::socket(libc::AF_PACKET, kind, 0))?)
    };
    ask(&frames, libc::SIOCGIFINDEX as libc::Ioctl, &mut request)?;
    // SAFETY: the kernel has just written this one.
    let number = unsafe { request.ifr_ifru.ifru_ifindex };
    // Before the socket is bound, or it begins by saying that the network is down.
    request.ifr_ifru.ifru_flags = (libc::IFF_UP | libc::IFF_RUNNING) as libc::c_short;
    ask(&frames, libc::SIOCSIFFLAGS as libc::Ioctl, &mut request)?;

    // SAFETY: all zeros is an empty address.
    let mut place: libc::sockaddr_ll = unsafe { zeroed() };
    place.sll_family = libc::AF_PACKET as u16;
    place.sll_protocol = (libc::ETH_P_ALL as u16).to_be();
    place.sll_ifindex = number;
    // SAFETY: the address has this length.
    check(unsafe {
        let length = size_of::<libc::sockaddr_ll>() as libc::socklen_t;
        libc::bind(frames.as_raw_fd(), (&raw const place).cast(), length)
    })?;
    // What we send ourselves isn't for us.
    let yes: libc::c_int = 1;
    const PACKET_IGNORE_OUTGOING: libc::c_int = 23;
    // SAFETY: the option is a number.
    check(unsafe {
        let length = size_of::<libc::c_int>() as libc::socklen_t;
        let (socket, value) = (frames.as_raw_fd(), (&raw const yes).cast());
        libc::setsockopt(
            socket,
            libc::SOL_PACKET,
            PACKET_IGNORE_OUTGOING,
            value,
            length,
        )
    })?;
    Ok(Cable {
        device: device.into(),
        frames,
        place: Place::here()?,
    })
}

fn ask(of: &impl AsRawFd, what: libc::Ioctl, request: &mut libc::ifreq) -> io::Result<()> {
    // SAFETY: the kernel reads and writes a request of this kind for each of the calls above.
    check(unsafe { libc::ioctl(of.as_raw_fd(), what, request) }).map(drop)
}

fn check(result: libc::c_int) -> io::Result<libc::c_int> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

fn send(to: &UnixStream, cable: &Cable) -> io::Result<()> {
    let Cable {
        device,
        frames,
        place,
    } = cable;
    let ends = [device, frames, &place.user, &place.network].map(AsFd::as_fd);
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(4))];
    let mut more = SendAncillaryBuffer::new(&mut space);
    more.push(SendAncillaryMessage::ScmRights(&ends));
    sendmsg(to, &[IoSlice::new(b"!")], &mut more, SendFlags::empty())?;
    Ok(())
}

fn receive(from: &UnixStream) -> io::Result<Cable> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(4))];
    let mut more = RecvAncillaryBuffer::new(&mut space);
    let mut word = [0];
    recvmsg(
        from,
        &mut [IoSliceMut::new(&mut word)],
        &mut more,
        RecvFlags::CMSG_CLOEXEC,
    )?;
    let mut ends = more.drain().filter_map(|message| match message {
        RecvAncillaryMessage::ScmRights(ends) => Some(ends),
        _ => None,
    });
    let mut ends = ends.next().into_iter().flatten();
    let mut next = || {
        let gone = || io::Error::other("the network of the machine couldn't be made");
        ends.next().ok_or_else(gone)
    };
    Ok(Cable {
        device: next()?,
        frames: next()?,
        place: Place {
            user: next()?,
            network: next()?,
        },
    })
}

/// Lets the next program have it. For between fork and exec.
pub fn keep(end: RawFd) -> io::Result<()> {
    // SAFETY: only changes a flag of a descriptor.
    check(unsafe { libc::fcntl(end, libc::F_SETFD, 0) }).map(drop)
}

/// **With internet** means the internet, and nothing at home and nothing on this computer.
#[derive(Debug)]
pub struct OnlyInternet;

impl OnlyInternet {
    fn verdict(request: &Request) -> Verdict {
        match request {
            Request::Internet { ip, .. } if ip.is_none_or(is_far) => Verdict::Yes,
            _ => Verdict::No,
        }
    }
}

impl Gate for OnlyInternet {
    fn look(&self, request: &Request) -> Verdict {
        OnlyInternet::verdict(request)
    }

    fn ask(&self, request: Request) -> Asking {
        Box::pin(std::future::ready(OnlyInternet::verdict(&request)))
    }
}

/// `doma_room_net` sorts the addresses already. This is for the day on which it makes a mistake.
fn is_far(ip: IpAddr) -> bool {
    let is_far_4 = |ip: Ipv4Addr| {
        let shared = ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64;
        !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified())
            && !(ip.is_multicast() || ip.is_broadcast() || shared || ip.octets()[0] == 0)
    };
    let is_far_6 = |ip: Ipv6Addr| {
        let close = ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_loopback();
        !(close || ip.is_unspecified() || ip.is_multicast())
    };
    match ip {
        IpAddr::V4(ip) => is_far_4(ip),
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or_else(|| is_far_6(ip), is_far_4),
    }
}

/// The internet of one machine, for as long as this is there.
pub fn connect(frames: OwnedFd) -> io::Result<doma_room_net::Running> {
    let gate = Arc::new(OnlyInternet);
    doma_room_net::run(
        frames,
        doma_room_net::Medium::Ethernet,
        gate,
        Default::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn internet(name: Option<&str>, ip: Option<&str>) -> Verdict {
        let ip = ip.map(|ip| ip.parse().unwrap());
        OnlyInternet.look(&Request::Internet {
            name: name.map(Into::into),
            ip,
            port: Some(443),
        })
    }

    #[test]
    fn the_internet_is_open_and_nothing_else() {
        assert_eq!(internet(Some("example.org"), None), Verdict::Yes);
        assert_eq!(
            internet(Some("example.org"), Some("93.184.215.14")),
            Verdict::Yes
        );
        assert_eq!(internet(None, Some("2606:2800:21f:cb07::1")), Verdict::Yes);
        let home = Request::Home {
            name: None,
            ip: Some("192.168.1.1".parse().unwrap()),
            port: Some(80),
        };
        assert_eq!(OnlyInternet.look(&home), Verdict::No);
        assert_eq!(OnlyInternet.look(&Request::Screen), Verdict::No);
        assert_eq!(OnlyInternet.look(&Request::Clipboard), Verdict::No);
    }

    /// A name on the internet can lead home, and a machine must not get there that way.
    #[test]
    fn a_far_name_with_a_near_number_stays_closed() {
        for near in [
            "192.168.1.1",
            "10.0.0.1",
            "172.16.0.1",
            "127.0.0.1",
            "169.254.1.1",
            "100.100.1.1",
            "0.0.0.0",
            "224.0.0.251",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "ff02::fb",
            "::ffff:192.168.1.1",
            "::ffff:127.0.0.1",
        ] {
            assert_eq!(
                internet(Some("example.org"), Some(near)),
                Verdict::No,
                "{near}"
            );
        }
    }
}
