//! Crash a second launcher while the ordinary verified worker is live.
//! No PID or cleanup path is taken from an app.
use super::kernel::OWNER;
use anyhow::{Context, Result, ensure};
use doma_launch_proof::{GROUPS, Identity, RECORDS, group::Group, launch::clone_in, registered};
use doma_permissions::App;
use rustix::{
    io::{FdFlags, fcntl_setfd},
    process::{Pid, PidfdFlags, WaitId, WaitIdOptions, pidfd_open, waitid},
};
use std::{
    fs,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::process::ExitStatusExt,
    },
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, unix::AsyncFd},
    process::Command,
};

const APP: &str = "proof.launcher-loss";
pub const MODE: &str = "--lost-launcher";

pub fn launcher() -> Result<()> {
    ensure!(
        std::env::var("DOMA_TEST_VM").as_deref() == Ok("yes")
            && rustix::process::geteuid().is_root()
            && std::env::current_exe()? == Path::new("/opt/proof/managed")
    );
    // Deliberately inheritable. Even this must not reach the watch.
    let sentinel = fs::File::open("/dev/null")?;
    fcntl_setfd(&sentinel, FdFlags::empty())?;
    let app = App {
        app: APP.into(),
        ..App::default()
    };
    let group = Group::create(1, &app, OWNER)?;
    // SAFETY: single-threaded guest fixture. Only a fixed readiness byte
    // after dropping all privileges. No exec, callback or input from an app.
    unsafe {
        let _child = clone_in(&group, || {
            if libc::syscall(libc::SYS_close_range, 2u32, u32::MAX, 0) < 0
                || libc::close(0) < 0
                || libc::setgroups(0, std::ptr::null()) < 0
                || libc::setresgid(OWNER, OWNER, OWNER) < 0
                || libc::setresuid(OWNER, OWNER, OWNER) < 0
                || libc::write(1, b"r".as_ptr().cast(), 1) != 1
                || libc::close(1) < 0
            {
                libc::_exit(120);
            }
            libc::pause();
            libc::_exit(121);
        })?;
        libc::pause();
    }
    anyhow::bail!("The disposable launcher was meant to die without Drop.")
}

fn pin(pid: i32) -> Result<OwnedFd> {
    Ok(pidfd_open(
        Pid::from_raw(pid).context("missing child")?,
        PidfdFlags::empty(),
    )?)
}

async fn reap(child: OwnedFd) -> Result<rustix::process::WaitIdStatus> {
    // SAFETY: no other owner can close this pidfd before the wait.
    let child = unsafe { AsyncFd::register(child)? };
    child.readable().await?.retain_ready();
    waitid(
        WaitId::PidFd(child.get_ref().as_fd()),
        WaitIdOptions::EXITED,
    )?
    .context("child status")
}

pub async fn prove(other: BorrowedFd<'_>, who: &Identity) -> Result<()> {
    // The guest adopts and reaps both children of the crashed launcher.
    let previous = rustix::process::child_subreaper()?;
    rustix::process::set_child_subreaper(Pid::from_raw(1))?;
    let result = tokio::time::timeout(Duration::from_secs(6), crash()).await;
    rustix::process::set_child_subreaper(previous)?;
    result??;
    ensure!(registered(other)?.as_ref() == Some(who));
    println!(
        "Launcher loss ended only its own group and registration. The other worker stayed live."
    );
    Ok(())
}

async fn crash() -> Result<()> {
    let mut launcher = Command::new("/opt/proof/managed")
        .arg(MODE)
        .env_clear()
        .env("DOMA_TEST_VM", "yes")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let pid = launcher.id().context("launcher")?;
    ensure!(launcher.stdout.take().unwrap().read_u8().await? == b'r');
    let name = format!("{pid}-1");
    let folder = Path::new(GROUPS).join(&name);
    let registration = Path::new(RECORDS).join(name);
    let member = fs::read_to_string(folder.join("cgroup.procs"))?
        .trim()
        .parse::<i32>()?;
    let worker = pin(member)?;
    ensure!(registered(worker.as_fd())?.is_some_and(|id| id.app == APP));
    let children = fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))?;
    let mut children = children
        .split_whitespace()
        .map(str::parse::<i32>)
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(children.len() == 2);
    children.retain(|&id| id != member);
    let [watch] = *children.as_slice() else {
        anyhow::bail!("Expected exactly one independent group watch");
    };
    let monitor = pin(watch)?;
    ensure!(fs::read(format!("/proc/{watch}/environ"))?.is_empty());
    // Kill file, private socket, registration and the launcher's pidfd.
    ensure!(fs::read_dir(format!("/proc/{watch}/fd"))?.count() == 4);
    launcher.start_kill()?;
    ensure!(launcher.wait().await?.signal() == Some(libc::SIGKILL));
    ensure!(reap(worker).await?.terminating_signal() == Some(libc::SIGKILL));
    ensure!(reap(monitor).await?.exit_status() == Some(0));
    ensure!(!folder.try_exists()? && !registration.try_exists()?);
    Ok(())
}
