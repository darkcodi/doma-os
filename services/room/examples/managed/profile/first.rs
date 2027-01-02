//! The guest's Home already has owner settings and two other profiles.
use super::{MACHINE, OWNER, PRIVATE_ID, ROOMS, ROOTS, outside, session};
use crate::{
    End, Fixture, Level,
    kernel::{QUEUE, expect},
};
use anyhow::{Context, Result, ensure};
use doma_launch_proof::{group::Group, launch::Verified};
use doma_room::managed::{Broker, FirstXdg};
use doma_room_net::shared::Queue;
use rustix::net::{RecvFlags, SendFlags, recv, send};
use rustix::process::{
    Pid, PidfdFlags, WaitId, WaitIdOptions, child_subreaper, getpid, getppid, pidfd_open,
    set_child_subreaper, waitid,
};
use std::{
    fs, io,
    os::fd::{AsFd, OwnedFd},
    path::Path,
};
use tokio::io::unix::AsyncFd;

fn locked(home: &Path, app: &str) -> Result<()> {
    let room = fs::File::open(home.join(ROOMS).join(app))?;
    ensure!(matches!(
        room.try_lock_shared(),
        Err(fs::TryLockError::WouldBlock)
    ));
    Ok(())
}

// The guest adopts just this worker's child so it can check how it ended.
async fn save(
    broker: &Broker,
    pid: OwnedFd,
    line: &tokio::net::UnixDatagram,
    home: &Path,
    app: &str,
) -> Result<()> {
    // SAFETY: each registration owns its pidfd until deregistration.
    let original = unsafe { AsyncFd::register(pid.try_clone()?)? };
    let mut waiting = Box::pin(broker.wait_for_exit(pid));
    expect(line, b'r')
        .await
        .context("Start the profile child")?;
    original.readable().await?.retain_ready();
    // The original has exited. The wait must collect it now and stay
    // pending, even though the only remaining member is blocked on us.
    if let std::task::Poll::Ready(result) = futures_util::poll!(&mut waiting) {
        anyhow::bail!(
            "The profile launch ended before the child saved: {:?}",
            result?
        );
    }
    ensure!(matches!(
        waitid(
            WaitId::PidFd(original.get_ref().as_fd()),
            WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
        ),
        Err(rustix::io::Errno::CHILD)
    ));
    locked(home, app)?;
    // SAFETY: the group supplies a fresh, owned pidfd for a verified member.
    let child = unsafe { AsyncFd::register(broker.group().member()?)? };
    ensure!(line.send(b"s").await? == 1);
    ensure!(waiting.await?.exit_status() == Some(0));
    ensure!(broker.group().events()?.empty()?);
    child.readable().await?.retain_ready();
    let status = waitid(
        WaitId::PidFd(child.get_ref().as_fd()),
        WaitIdOptions::EXITED,
    )?;
    expect(line, b'd')
        .await
        .context("Save from the surviving child")?;
    ensure!(
        status.and_then(|s| s.exit_status()) == Some(0),
        "Profile child failed: {status:?}"
    );
    Ok(())
}

pub async fn prove(fixture: &Fixture, home: &Path, digest: &str) -> Result<()> {
    let app = format!("proof.new.{digest}");
    let image = Verified::open(&app, &std::env::current_exe()?, digest)?;
    let service = fixture.proxy().await?;
    let first = FirstXdg::before_start(&service, &app, &image).await?;
    let mut saved = None;
    for launch in [Some(first), None] {
        let start = if launch.is_some() {
            fixture.start(&app, Level::No).await?
        } else {
            fixture.reopen(&app).await?
        };
        ensure!(
            FirstXdg::before_start(&service, &app, &image)
                .await
                .is_err()
        );
        let answers = start.app.clone();
        let group = Group::create(3, &start.app, OWNER)?;
        let live = fixture.live(group.identity(), start).await?;
        let portal = pidfd_open(getpid(), PidfdFlags::empty())?;
        let broker = Broker::install(group, portal, home.to_owned())?;
        let queue = Queue::bind(QUEUE).await?;
        let work = async {
            let visit = if launch.is_some() { "save" } else { "read" };
            let args = ["--profile-worker".into(), app.as_str().into(), visit.into()];
            if let Some(first) = launch {
                let (pid, line) = first.launch(&broker, &live, OWNER, &args, &[]).await?;
                save(&broker, pid, &line, home, &app).await?;
            } else {
                let (pid, _line) = broker.launch_xdg(&live, &image, OWNER, &args, &[]).await?;
                ensure!(broker.wait_for_exit(pid).await?.exit_status() == Some(0));
            }
            locked(home, &app)
        };
        let offline = |_| async { Err(io::ErrorKind::PermissionDenied.into()) };
        let previous = child_subreaper()?;
        set_child_subreaper(Pid::from_raw(1))?;
        let result = broker.run(&live, queue, offline, Box::pin(work)).await;
        set_child_subreaper(previous)?;
        broker.finish()?;
        ensure!(result? == End::Finished);
        fs::File::open(home.join(ROOMS).join(&app))?.try_lock_shared()?;
        ensure!(answers == fixture.service.app(&app)?);
        let id = fs::read(session(home, &app))?;
        ensure!(id != PRIVATE_ID.trim_ascii() && id != fs::read(MACHINE)?.trim_ascii());
        if let Some(old) = saved.replace(id.clone()) {
            ensure!(old == id);
        }
    }
    println!(
        "After the worker exited, its child saved the locked XDG profile and exited normally. Reopening kept the edit and machine ID. Owner data stayed hidden."
    );
    Ok(())
}

pub fn worker(app: &str, visit: &str) -> Result<()> {
    if visit == "save" {
        let launcher = getppid();
        // SAFETY: single-threaded worker, fork-like clone with no shared
        // memory or files. Only the already permitted SIGCHLD flags.
        match unsafe { libc::syscall(libc::SYS_clone, libc::SIGCHLD, 0, 0, 0, 0) } {
            -1 => return Err(io::Error::last_os_error().into()),
            0 => {}
            _ => return Ok(()),
        }
        // FD 0 is the launcher's private sequenced-packet socket. A file
        // read on a socket correctly fails the ordinary project file rule.
        let line = io::stdin();
        let save = || -> Result<()> {
            send(&line, b"r", SendFlags::empty())?;
            let mut byte = [0];
            ensure!(recv(&line, &mut byte, RecvFlags::empty())?.0 == 1 && byte == *b"s");
            ensure!(launcher.is_some() && getppid() == launcher);
            profile(app, visit)
        };
        if let Err(error) = save() {
            let _ = send(
                &line,
                format!("profile child: {error:#}").as_bytes(),
                SendFlags::empty(),
            );
            return Err(error);
        }
        send(&line, b"d", SendFlags::empty())?;
        return Ok(());
    }
    profile(app, visit)
}

fn profile(app: &str, visit: &str) -> Result<()> {
    let home = std::env::current_dir()?;
    ensure!(home == Path::new(&std::env::var_os("HOME").unwrap_or_default()));
    outside(&home)?;
    let machine = fs::read(MACHINE)?;
    ensure!(machine.len() == 32 && machine.iter().all(u8::is_ascii_hexdigit));
    for (key, _) in ROOTS {
        let file = Path::new(&std::env::var_os(key).unwrap_or_default()).join("session");
        if key == "XDG_CONFIG_HOME" {
            ensure!(file == session(&home, app));
        }
        match visit {
            "save" => {
                use std::io::Write;
                fs::File::create_new(file)?.write_all(&machine)?;
            }
            "read" => ensure!(fs::read(file)? == machine),
            _ => anyhow::bail!("Unexpected visit"),
        }
    }
    Ok(())
}
