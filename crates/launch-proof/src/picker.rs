//! A fresh connection for each selection. Only the launcher knows the live
//! project maps, and only the installed portal knows what the owner chose.
//! Neither a successful Chosen call nor writing the request counts as a grant.

use super::{Identity, RECORDS, number, protected, refused, registered};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read, Write},
    os::{
        fd::{AsFd, BorrowedFd},
        unix::{
            fs::{FileTypeExt, MetadataExt},
            net::UnixStream,
        },
    },
    path::{Path, PathBuf},
    time::Duration,
};

const LIMIT: u64 = 1 << 20;
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Access {
    Read,
    Change,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    app: String,
    group: u64,
    files: Vec<PathBuf>,
    access: Access,
}

pub fn socket(group: u64) -> PathBuf {
    Path::new(RECORDS).join(format!("pick-{group}"))
}

/// The launcher binds this socket as root in a nondelegated directory, then
/// permits the session user to connect. The socket itself can be writable.
pub fn confirm(who: &Identity, files: Vec<PathBuf>, access: Access) -> io::Result<()> {
    protected(Path::new(RECORDS))?;
    let path = socket(who.group);
    let info = std::fs::symlink_metadata(&path)?;
    if info.uid() != 0 || !info.file_type().is_socket() {
        return Err(refused());
    }
    let stream = UnixStream::connect(path)?;
    if !rustix::net::sockopt::socket_peercred(&stream)?
        .uid
        .is_root()
    {
        return Err(refused());
    }
    send(
        stream,
        &Selection {
            app: who.app.clone(),
            group: who.group,
            files,
            access,
        },
    )
}

fn send(mut stream: UnixStream, selection: &Selection) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let request = serde_json::to_vec(selection)?;
    if request.len() as u64 > LIMIT {
        return Err(refused());
    }
    stream.write_all(&request)?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut answer = [0];
    stream.read_exact(&mut answer)?;
    if answer != [1] {
        return Err(refused());
    }
    Ok(())
}

/// The installed launcher can never be its own portal.
pub fn verify_installed_portal(portal: BorrowedFd<'_>, owner: u32) -> io::Result<()> {
    if number(portal)? == rustix::process::getpid().as_raw_nonzero().get() {
        return Err(refused());
    }
    verify_portal(portal, owner)
}

/// The trusted session supplies the portal pidfd separately, never over
/// the socket being authorized. A disposable launcher may act as its own
/// picker. Every other process must be the installed portal of this user.
pub fn verify_portal(portal: BorrowedFd<'_>, owner: u32) -> io::Result<()> {
    let pid = number(portal)?;
    if pid != rustix::process::getpid().as_raw_nonzero().get() {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status"))?;
        let users = status
            .lines()
            .find_map(|line| line.strip_prefix("Uid:"))
            .ok_or_else(refused)?;
        let exe = format!("/proc/{pid}/exe");
        if owner == 0
            || !users
                .split_whitespace()
                .map(|id| id.parse::<u32>().ok())
                .eq([Some(owner); 4])
            || !doma_who::is_in_a_system(Path::new(&exe), "doma-portal")
        {
            return Err(refused());
        }
    }
    if registered(portal)?.is_some() {
        return Err(refused());
    }
    Ok(())
}

/// Serve one accepted connection for a known launch. The launcher pins the
/// trusted portal from the session, never from this request. `member` is a
/// live member of the launch, which can outlive the original app process.
/// `pick` must install the exact requested access with Projects::pick.
pub fn serve(
    stream: &UnixStream,
    trusted_portal: BorrowedFd<'_>,
    owner: u32,
    member: BorrowedFd<'_>,
    who: &Identity,
    pick: impl FnMut(&Path, Access) -> io::Result<PathBuf>,
) -> io::Result<()> {
    let peer = doma_who::other_end(stream.as_fd())?;
    let verify = || {
        verify_portal(trusted_portal, owner)?;
        if number(peer.as_fd())? != number(trusted_portal)?
            || registered(member)?.as_ref() != Some(who)
        {
            return Err(refused());
        }
        Ok(())
    };
    verify()?;
    receive(stream, who, verify, pick)
}

fn receive(
    mut stream: &UnixStream,
    who: &Identity,
    verify: impl Fn() -> io::Result<()>,
    mut pick: impl FnMut(&Path, Access) -> io::Result<PathBuf>,
) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut bytes = Vec::new();
    stream.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(refused());
    }
    let selection: Selection = serde_json::from_slice(&bytes)?;
    if selection.group != who.group
        || selection.app != who.app
        || selection.files.is_empty()
        || selection.files.iter().any(|p| !p.is_absolute())
    {
        return Err(refused());
    }
    for path in selection.files {
        verify()?;
        if pick(&path, selection.access)? != path {
            return Err(refused());
        }
    }
    verify()?;
    stream.write_all(&[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installed_launcher_cannot_be_its_own_portal() -> io::Result<()> {
        use rustix::process::{PidfdFlags, getpid, getuid, pidfd_open};
        let own = pidfd_open(getpid(), PidfdFlags::empty())?;
        assert!(verify_installed_portal(own.as_fd(), getuid().as_raw()).is_err());
        Ok(())
    }

    #[test]
    fn another_program_of_this_user_is_not_the_portal() {
        use rustix::process::{Pid, PidfdFlags, getuid, pidfd_open};
        use std::process::{Command, Stdio};
        let mut child = Command::new("cat").stdin(Stdio::piped()).spawn().unwrap();
        let fd = pidfd_open(
            Pid::from_raw(child.id() as i32).unwrap(),
            PidfdFlags::empty(),
        )
        .unwrap();
        let answer = verify_portal(fd.as_fd(), getuid().as_raw());
        child.wait().unwrap();
        assert!(answer.is_err());
        assert!(verify_portal(fd.as_fd(), getuid().as_raw()).is_err());
    }

    #[test]
    fn only_the_same_live_launch_and_all_installed_paths_get_a_reply() {
        let who = Identity {
            app: "a".into(),
            group: 42,
        };
        for case in [
            "accepted",
            "wrong group",
            "wrong app",
            "gone",
            "denied",
            "changed",
        ] {
            let (client, server) = UnixStream::pair().unwrap();
            let message = Selection {
                app: if case == "wrong app" { "b" } else { "a" }.into(),
                group: if case == "wrong group" { 43 } else { 42 },
                files: vec!["/a".into(), "/b".into()],
                access: Access::Read,
            };
            let waiting = std::thread::spawn(move || send(client, &message));
            let mut seen = Vec::new();
            let reply = receive(
                &server,
                &who,
                || {
                    if case == "gone" {
                        return Err(refused());
                    }
                    Ok(())
                },
                |path, access| {
                    assert_eq!(access, Access::Read);
                    seen.push(path.to_owned());
                    match case {
                        "denied" if seen.len() == 2 => Err(refused()),
                        "changed" => Ok("/elsewhere".into()),
                        _ => Ok(path.into()),
                    }
                },
            );
            drop(server);
            assert_eq!(reply.is_ok(), case == "accepted", "{case}");
            assert_eq!(
                waiting.join().unwrap().is_ok(),
                case == "accepted",
                "{case}"
            );
            if matches!(case, "gone" | "wrong group" | "wrong app") {
                assert!(seen.is_empty());
            }
        }
    }
}
