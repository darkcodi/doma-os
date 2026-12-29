//! The network in the machine: only the machine itself, or one cable to `doma-vm`.

use std::io;
use std::net::Ipv4Addr;
use std::os::fd::{AsRawFd, OwnedFd};

use doma_vm::Network;

pub fn start(network: Option<&Network>) -> io::Result<()> {
    let socket = rustix::net::socket(
        rustix::net::AddressFamily::INET,
        rustix::net::SocketType::DGRAM,
        None,
    )?;
    up(&socket, "lo")?;
    let Some(network) = network else { return Ok(()) };
    address(&socket, "eth0", libc::SIOCSIFADDR, network.address)?;
    let mask = Ipv4Addr::from(u32::MAX.checked_shl(32 - u32::from(network.prefix)).unwrap_or(0));
    address(&socket, "eth0", libc::SIOCSIFNETMASK, mask)?;
    up(&socket, "eth0")?;
    default_route(&socket, network.gateway)?;
    crate::system::write("/etc/resolv.conf", &format!("nameserver {}\n", network.gateway))
}

fn request(name: &str) -> libc::ifreq {
    // SAFETY: all zeros is a request without a name.
    let mut request: libc::ifreq = unsafe { std::mem::zeroed() };
    for (to, from) in request.ifr_name.iter_mut().zip(name.bytes()) {
        *to = from as libc::c_char;
    }
    request
}

fn send<T>(socket: &OwnedFd, what: libc::Ioctl, argument: &mut T) -> io::Result<()> {
    // SAFETY: each caller passes the structure that this request takes.
    match unsafe { libc::ioctl(socket.as_raw_fd(), what, argument) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn up(socket: &OwnedFd, name: &str) -> io::Result<()> {
    let mut request = request(name);
    request.ifr_ifru.ifru_flags = (libc::IFF_UP | libc::IFF_RUNNING) as libc::c_short;
    send(socket, libc::SIOCSIFFLAGS as libc::Ioctl, &mut request)
}

fn place(address: Ipv4Addr) -> libc::sockaddr {
    let address = libc::sockaddr_in {
        sin_family: libc::AF_INET as libc::sa_family_t,
        sin_port: 0,
        sin_addr: libc::in_addr { s_addr: u32::from(address).to_be() },
        sin_zero: [0; 8],
    };
    // SAFETY: both have the same size, and the family says which one it is.
    unsafe { std::mem::transmute(address) }
}

fn address(socket: &OwnedFd, name: &str, what: libc::c_ulong, address: Ipv4Addr) -> io::Result<()> {
    let mut request = request(name);
    request.ifr_ifru.ifru_addr = place(address);
    send(socket, what as libc::Ioctl, &mut request)
}

fn default_route(socket: &OwnedFd, gateway: Ipv4Addr) -> io::Result<()> {
    // SAFETY: all zeros is an empty route.
    let mut route: libc::rtentry = unsafe { std::mem::zeroed() };
    route.rt_dst = place(Ipv4Addr::UNSPECIFIED);
    route.rt_genmask = place(Ipv4Addr::UNSPECIFIED);
    route.rt_gateway = place(gateway);
    route.rt_flags = libc::RTF_UP | libc::RTF_GATEWAY;
    send(socket, libc::SIOCADDRT as libc::Ioctl, &mut route)
}
