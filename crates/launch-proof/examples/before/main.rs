//! The opt-in launcher experiment. See docs/PROOF_IDENTITY.md.
mod launch;
#[path = "../probe/mod.rs"]
mod probe;
mod service;

use doma_permissions::Level;
use launch::{Electron, Package, Result, Setup};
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
    doma_launch_proof::group::watch_group();
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--survivor"] {
        // The launcher acknowledges this only after it reaps our parent.
        if probe::send(b'w') != 0 || probe::send(b'm') > 1 || probe::send(b'c') != 0 {
            return Err("tool inherited the wrong permissions".into());
        }
        return Ok(());
    }
    let [
        uid,
        gid,
        probe,
        denied,
        electron,
        sum,
        first,
        sum_one,
        second,
        sum_two,
    ] = args.as_slice()
    else {
        return Err(
            "usage: before UID GID PROBE DENIED ELECTRON SHA256 ASAR1 SHA256-1 ASAR2 SHA256-2"
                .into(),
        );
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
        electron: Electron::open(Path::new(electron), sum)?,
    };
    let yes = Package::open(Path::new(first), sum_one, Level::Yes)?;
    let no = Package::open(Path::new(second), sum_two, Level::No)?;
    if yes.policy.app == no.policy.app {
        return Err("same package twice".into());
    }
    let one = setup.start(1, &yes)?;
    let two = setup.start(2, &no)?;
    let service = service::Service([
        (one.group.identity().clone(), yes.policy),
        (two.group.identity().clone(), no.policy),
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
