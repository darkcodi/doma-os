//! Waits until there is a way into the internet. The kernel says so, and nothing is asked again and again.

use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::net::netlink::SocketAddrNetlink;
use rustix::net::{AddressFamily, RecvFlags, SocketFlags, SocketType, bind, recv, socket_with};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;

/// `RTMGRP_IPV4_ROUTE` and `RTMGRP_IPV6_ROUTE`.
const ROUTES: u32 = 0x40 | 0x400;
/// `RTM_NEWROUTE`
const NEW_ROUTE: u16 = 24;

/// It listens from the start, so nothing that happens between a failure and the waiting is missed.
#[derive(Debug)]
pub struct Network(OwnedFd);

impl Network {
    pub fn new() -> io::Result<Network> {
        let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
        // Without a number, it is about routes and addresses.
        let own = socket_with(AddressFamily::NETLINK, SocketType::RAW, flags, None)?;
        bind(&own, &SocketAddrNetlink::new(0, ROUTES))?;
        Ok(Network(own))
    }

    /// Whether another way has come since the last time that somebody asked.
    pub fn has_come(&self) -> bool {
        let mut space = [0; 16 * 1024];
        let mut has_come = false;
        loop {
            match recv(&self.0, &mut space[..], RecvFlags::empty()) {
                Ok((0, _)) | Err(Errno::AGAIN) => return has_come,
                Ok((got, _)) => has_come |= is_a_way_out(&space[..got]),
                Err(Errno::INTR) => {}
                // So much has happened that the kernel lost some of it.
                Err(Errno::NOBUFS) => has_come = true,
                Err(why) => {
                    tracing::warn!(
                        "The kernel doesn't say any more when there is a network: {why}"
                    );
                    return has_come;
                }
            }
        }
    }

    /// Until there is one, or somebody says something on this connection.
    pub fn wait(&self, stream: &UnixStream) -> io::Result<()> {
        while !self.has_come() {
            let mut ends = [
                PollFd::new(&self.0, PollFlags::IN),
                PollFd::new(stream, PollFlags::IN),
            ];
            match poll(&mut ends, None) {
                Ok(_) if !ends[1].revents().is_empty() => return Ok(()),
                Ok(_) | Err(Errno::INTR) => {}
                Err(why) => return Err(why.into()),
            }
        }
        Ok(())
    }
}

/// Whether one of these messages is a new route to everywhere. An address alone leads nowhere yet.
fn is_a_way_out(mut messages: &[u8]) -> bool {
    const HEAD: usize = 16;
    let mut found = false;
    while messages.len() >= HEAD {
        let length = u32::from_ne_bytes(messages[..4].try_into().unwrap_or_default()) as usize;
        let kind = u16::from_ne_bytes(messages[4..6].try_into().unwrap_or_default());
        if length < HEAD || length > messages.len() {
            break;
        }
        // The family, and then how many digits of the address count.
        found |= kind == NEW_ROUTE && messages[HEAD..length].get(1) == Some(&0);
        messages = &messages[length.next_multiple_of(4).min(messages.len())..];
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn message(kind: u16, digits: u8) -> Vec<u8> {
        let mut message = 28u32.to_ne_bytes().to_vec();
        message.extend(kind.to_ne_bytes());
        message.extend([0; 10]);
        message.extend([2, digits, 0, 0, 254, 3, 0, 1, 0, 0, 0, 0]);
        message
    }

    #[test]
    fn only_a_way_to_everywhere_counts() {
        assert!(is_a_way_out(&message(NEW_ROUTE, 0)));
        assert!(is_a_way_out(
            &[message(20, 0), message(NEW_ROUTE, 0)].concat()
        ));
        // The own network, a route that goes, and nonsense.
        for nothing in [
            message(NEW_ROUTE, 24),
            message(25, 0),
            vec![0; 40],
            vec![9; 7],
        ] {
            assert!(!is_a_way_out(&nothing), "{nothing:?}");
        }
    }

    #[test]
    fn somebody_who_says_something_ends_the_waiting() {
        let network = Network::new().unwrap();
        let (own, mut other) = UnixStream::pair().unwrap();
        std::thread::scope(|scope| {
            let waits = scope.spawn(|| network.wait(&own));
            other.write_all(b"x").unwrap();
            waits.join().unwrap().unwrap();
        });
    }
}
