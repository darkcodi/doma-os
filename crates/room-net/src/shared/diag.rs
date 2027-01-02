//! NETLINK_SOCK_DIAG. The kernel identifies both the cgroup and the individual
//! socket. A second socket that reuses the same four-tuple has a new cookie.

use super::queue::{attributes, receive, send, socket};
use crate::netlink::{Message, error_in};
use crate::packet::{TCP, UDP};
use rustix::net::netlink::SOCK_DIAG;
use std::io;

const BY_FAMILY: u16 = 20;
const DESTROY: u16 = 21;
const CGROUP_ID: u16 = 21; // INET_DIAG_CGROUP_ID in linux/inet_diag.h
const LISTEN: u8 = 10;
const ESTABLISHED: u8 = 1;

fn cgroup(data: &[u8]) -> io::Result<u64> {
    let (_, id) = attributes(data)
        .find(|(kind, _)| *kind == CGROUP_ID)
        .ok_or(io::ErrorKind::Unsupported)?;
    Ok(u64::from_ne_bytes(
        id.try_into().map_err(|_| io::ErrorKind::InvalidData)?,
    ))
}

fn sockets(group: u64, v6: bool, protocol: u8, states: u32) -> io::Result<Vec<[u8; 48]>> {
    let fd = socket(SOCK_DIAG)?;
    let family = if v6 { 10 } else { 2 };
    let request =
        Message::new(BY_FAMILY).head(&[&[family, protocol, 0, 0], &states.to_ne_bytes(), &[0; 48]]);
    send(&fd, request.finish(0x301))?; // NLM_F_REQUEST | NLM_F_DUMP
    let mut found = Vec::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        let mut data = receive(&fd, &mut buffer)?;
        while data.len() >= 16 {
            let length = u32::from_ne_bytes(data[..4].try_into().unwrap()) as usize;
            let kind = u16::from_ne_bytes(data[4..6].try_into().unwrap());
            let flags = u16::from_ne_bytes(data[6..8].try_into().unwrap());
            if !(16..=data.len()).contains(&length) || flags & 0x10 != 0 {
                return Err(io::ErrorKind::InvalidData.into()); // interrupted dump
            }
            if let Some(code) = error_in(data) {
                return Err(io::Error::from_raw_os_error(code));
            }
            if kind == 3 {
                // NLMSG_DONE
                if length >= 20 && data[16..20] != [0; 4] {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                return Ok(found);
            }
            let entry = &data[16..length];
            if kind != BY_FAMILY || entry.len() < 72 || entry[0] != family {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if cgroup(&entry[72..])? == group {
                found.push(entry[4..52].try_into().unwrap());
            }
            data = data.get(length.next_multiple_of(4)..).unwrap_or_default();
        }
    }
}

pub fn owns(group: u64, v6: bool, cookie: u64) -> io::Result<bool> {
    let listeners = sockets(group, v6, TCP, 1 << LISTEN)?;
    Ok(listeners
        .iter()
        .any(|id| id[40..48] == cookie.to_ne_bytes()))
}

pub fn destroy(group: u64) -> io::Result<usize> {
    let fd = socket(SOCK_DIAG)?;
    let mut count = 0;
    for protocol in [TCP, UDP] {
        for v6 in [false, true] {
            // Connected UDP sockets have the same state number as established TCP.
            for id in sockets(group, v6, protocol, 1 << ESTABLISHED)? {
                let family = if v6 { 10 } else { 2 };
                let request =
                    Message::new(DESTROY).head(&[&[family, protocol, 0, 0], &[0; 4], &id]);
                send(&fd, request.finish(5))?;
                match error_in(receive(&fd, &mut [0; 1024])?) {
                    Some(0) => count += 1,
                    Some(2) => (), // it closed between the dump and SOCK_DESTROY
                    Some(code) => return Err(io::Error::from_raw_os_error(code)),
                    None => return Err(io::ErrorKind::InvalidData.into()),
                }
            }
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_socket_group_and_never_ulp_info() {
        // INET_DIAG_ULP_INFO (19) can also carry eight bytes.
        let entry = Message::new(BY_FAMILY)
            .with(19, &17u64.to_ne_bytes())
            .with(21, &0x1_0000_0008u64.to_ne_bytes())
            .finish(0);
        assert_eq!(cgroup(&entry[16..]).unwrap(), 0x1_0000_0008);
        assert!(cgroup(&entry[16..28]).is_err());
        assert!(cgroup(&entry[16..entry.len() - 1]).is_err());
    }
}
