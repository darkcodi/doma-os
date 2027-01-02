//! One service for both packages. A socket is a communication channel,
//! never proof of identity. A link is a typed operation with one argument,
//! with no way to pass command line switches or get a browser handle.

use doma_launch_proof::{Identity, registered};
use doma_permissions::{App, Everywhere, From, Kind, Level, Program, Request, Verdict};
use std::{
    io,
    os::{
        fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
        unix::net::UnixDatagram,
    },
    time::Duration,
};

pub fn policy(app: &str, microphone: Level) -> App {
    let allow = |name: &str| Program {
        program: name.into(),
        from: From::YourApps,
        answer: Some(Level::Yes),
        last_started: None,
        until_closed: false,
    };
    App {
        app: app.into(),
        levels: [(Kind::Microphone, microphone), (Kind::Programs, Level::No)].into(),
        programs: vec![allow("before")],
        open_with: vec![allow("firefox")],
        ..App::default()
    }
}

pub fn tool(app: &App, name: &str) -> bool {
    let request = Request::Program {
        program: name.to_owned(),
        from: From::YourApps,
        command: name.to_owned(),
    };
    // Opening a link in Firefox confers no right to run Firefox. Only
    // tools from the trusted catalog are eligible to execute in this group.
    name == "before" && app.verdict(&Everywhere::default(), &request) == Verdict::Yes
}

pub fn permitted(app: &App, action: u8) -> bool {
    let request = match action {
        b'm' => Request::Microphone,
        b'l' => Request::Open {
            with: "firefox".into(),
            name: "Firefox".into(),
            target: "https://example.org/".into(),
        },
        _ => return false,
    };
    app.verdict(&Everywhere::default(), &request) == Verdict::Yes
}

// Linux 6.5. Both constants are missing from libc.
const SO_PASSPIDFD: libc::c_int = 76;
const SCM_PIDFD: libc::c_int = 4;

pub fn channel() -> io::Result<(UnixDatagram, UnixDatagram)> {
    let (service, app) = UnixDatagram::pair()?;
    let yes: libc::c_int = 1;
    // SAFETY: setsockopt reads one int.
    if unsafe {
        libc::setsockopt(
            service.as_raw_fd(),
            libc::SOL_SOCKET,
            SO_PASSPIDFD,
            (&raw const yes).cast(),
            size_of_val(&yes) as _,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    service.set_read_timeout(Some(Duration::from_secs(10)))?;
    service.set_write_timeout(Some(Duration::from_secs(10)))?;
    app.set_read_timeout(Some(Duration::from_secs(15)))?;
    app.set_write_timeout(Some(Duration::from_secs(15)))?;
    Ok((service, app))
}

/// No sendmsg in the app's syscall allowlist. Still close any rights
/// delivered with an invalid message, also if the kernel truncated it.
pub fn receive(socket: &UnixDatagram) -> io::Result<(OwnedFd, u8)> {
    let mut op = 0u8;
    let mut bytes = libc::iovec {
        iov_base: (&raw mut op).cast(),
        iov_len: 1,
    };
    let mut control = [0usize; 16];
    // SAFETY: msg points at the two live buffers above. We follow only
    // kernel-provided headers and take ownership of delivered descriptors.
    unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut bytes;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = size_of_val(&control);
        let size = loop {
            let size = libc::recvmsg(socket.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC);
            if size >= 0 {
                break size;
            }
            // The other app may exit while we wait for this request.
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        };
        let mut valid = size == 1 && msg.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) == 0;
        let mut sender = None;
        let mut header = libc::CMSG_FIRSTHDR(&msg);
        while !header.is_null() {
            let kind = (*header).cmsg_type;
            if (*header).cmsg_level == libc::SOL_SOCKET
                && matches!(kind, SCM_PIDFD | libc::SCM_RIGHTS)
            {
                let words = ((*header).cmsg_len - libc::CMSG_LEN(0) as usize) / size_of::<i32>();
                for index in 0..words {
                    let raw = libc::CMSG_DATA(header)
                        .cast::<i32>()
                        .add(index)
                        .read_unaligned();
                    if raw < 0 {
                        valid = false;
                        continue;
                    }
                    let fd = OwnedFd::from_raw_fd(raw);
                    if kind == SCM_PIDFD && sender.is_none() {
                        sender = Some(fd);
                    } else {
                        valid = false;
                    }
                }
            } else {
                valid = false;
            }
            header = libc::CMSG_NXTHDR(&msg, header);
        }
        sender
            .filter(|_| valid)
            .map(|fd| (fd, op))
            .ok_or_else(|| io::Error::other("no unique sender"))
    }
}

pub struct Service(pub [(Identity, App); 2]);

impl Service {
    pub fn answer(
        &self,
        socket: &UnixDatagram,
        expected: &Identity,
        op: u8,
    ) -> io::Result<OwnedFd> {
        let (fd, action) = receive(socket)?;
        let caller =
            registered(fd.as_fd())?.ok_or_else(|| io::Error::other("unregistered sender"))?;
        let (_, app) = self
            .0
            .iter()
            .find(|(known, _)| *known == caller)
            .ok_or_else(|| io::Error::other("stale registration"))?;
        let yes = permitted(app, action);
        if &caller != expected || action != op || (op == b'm' && yes != (caller == self.0[0].0)) {
            return Err(io::Error::other("wrong app, action or verdict"));
        }
        socket.send(&[u8::from(yes)])?;
        Ok(fd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_a_link_never_grants_an_exec_or_control() {
        let mut policy = policy("app", Level::No);
        assert!(!permitted(&policy, b'm'));
        assert!(permitted(&policy, b'l'));
        assert!(!permitted(&policy, b'c'));
        let firefox = Request::Program {
            program: "firefox".into(),
            from: From::YourApps,
            command: "firefox".into(),
        };
        assert_eq!(
            policy.verdict(&Everywhere::default(), &firefox),
            Verdict::No
        );
        assert!(!tool(&policy, "firefox"));
        assert!(tool(&policy, "before"));
        policy.programs[0].answer = Some(Level::Ask);
        assert!(!tool(&policy, "before"));
        policy.programs[0].answer = Some(Level::No);
        assert!(!tool(&policy, "before"));
        policy.everything = true;
        assert!(permitted(&policy, b'm'));
        assert!(!permitted(&policy, b'c'));
        assert!(!tool(&policy, "firefox"));
    }

    #[test]
    fn every_datagram_requires_a_live_kernel_sender_and_one_action() {
        let (server, app) = channel().unwrap();
        for op in *b"ml" {
            app.send(&[op]).unwrap();
            let (held, action) = receive(&server).unwrap();
            assert_eq!(op, action);
            let info =
                std::fs::read_to_string(format!("/proc/self/fdinfo/{}", held.as_raw_fd())).unwrap();
            assert!(
                info.lines()
                    .any(|line| line == format!("Pid:\t{}", std::process::id()))
            );
        }
        app.send(b"ml").unwrap();
        assert!(receive(&server).is_err());
    }
}
