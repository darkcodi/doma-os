//! The opt-in launcher experiment. See docs/PROOF_IDENTITY.md.
mod launch;
#[path = "../probe/mod.rs"]
mod probe;
mod service;

use doma_permissions::Level;
use launch::{Result, Setup};
use rustix::{
    event::{PollFd, PollFlags, poll},
    process::{WaitId, WaitIdOptions, waitid},
    time::Timespec,
};
use std::{
    os::fd::{AsFd, OwnedFd},
    path::Path,
};

fn wait(fd: &OwnedFd) -> Result<()> {
    let mut end = [PollFd::new(fd, PollFlags::IN)];
    let deadline = Timespec {
        tv_sec: 10,
        tv_nsec: 0,
    };
    if poll(&mut end, Some(&deadline))? != 1 {
        return Err("child timed out".into());
    }
    let status = waitid(
        WaitId::PidFd(fd.as_fd()),
        WaitIdOptions::EXITED | WaitIdOptions::NOHANG,
    )?;
    if status.and_then(|s| s.exit_status()) != Some(0) {
        return Err("child did not exit successfully".into());
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--survivor"] {
        // The launcher acknowledges this only after it reaps our parent.
        if probe::send(b'w') != 0 || probe::send(b'm') > 1 || probe::send(b'c') != 0 {
            return Err("tool inherited the wrong permissions".into());
        }
        return Ok(());
    }
    let [uid, gid, probe, denied, first, sum_one, second, sum_two] = args.as_slice() else {
        return Err("usage: before UID GID PROBE DENIED ELF1 SHA256-1 ELF2 SHA256-2".into());
    };
    // SAFETY: the launcher is the reaper only of its own descendants.
    if unsafe { libc::geteuid() != 0 || libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) < 0 }
    {
        return Err("this proof needs an isolated root fixture".into());
    }
    let setup = Setup {
        uid: uid.parse()?,
        gid: gid.parse()?,
        probe: probe.into(),
        denied: denied.into(),
        helper: std::env::current_exe()?,
    };
    let yes = service::policy("electron.one", Level::Yes);
    let no = service::policy("electron.two", Level::No);
    let one = setup.start(1, &yes, Path::new(first), sum_one)?;
    let two = setup.start(2, &no, Path::new(second), sum_two)?;
    let service = service::Service([
        (one.group.identity().clone(), yes),
        (two.group.identity().clone(), no),
    ]);
    for run in [&one, &two] {
        service.answer(&run.socket, run.group.identity(), b'm')?;
    }
    one.socket.send(&two.pid.to_ne_bytes())?;
    two.socket.send(&one.pid.to_ne_bytes())?;
    for run in [&one, &two] {
        for op in *b"lc" {
            service.answer(&run.socket, run.group.identity(), op)?;
        }
    }
    for run in [&one, &two] {
        wait(&run.exit)?;
        for op in *b"wm" {
            service.answer(&run.socket, run.group.identity(), op)?;
        }
        let tool = service.answer(&run.socket, run.group.identity(), b'c')?;
        wait(&tool)?;
    }
    println!("Two images, two opposite answers, each repeated after exec and parent exit.");
    Ok(())
}
