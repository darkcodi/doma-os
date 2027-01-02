//! The guest's Home already has owner settings and two other profiles.
use super::{MACHINE, OWNER, PRIVATE_ID, ROOMS, ROOTS, outside, session};
use crate::{End, Fixture, Level, kernel::QUEUE};
use anyhow::{Result, ensure};
use doma_launch_proof::{group::Group, launch::Verified};
use doma_room::managed::{Broker, FirstXdg};
use doma_room_net::shared::Queue;
use rustix::process::{PidfdFlags, WaitId, WaitIdOptions, getpid, pidfd_open, waitid};
use std::{fs, io, os::fd::AsFd, path::Path};
use tokio::io::unix::AsyncFd;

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
            let (pid, _line) = match launch {
                Some(first) => first.launch(&broker, &live, OWNER, &args, &[]).await?,
                None => broker.launch_xdg(&live, &image, OWNER, &args, &[]).await?,
            };
            // SAFETY: AsyncFd owns the stable pidfd until waitid returns.
            let exit = unsafe { AsyncFd::register(pid)? };
            exit.readable().await?.retain_ready();
            let status = waitid(WaitId::PidFd(exit.get_ref().as_fd()), WaitIdOptions::EXITED)?;
            ensure!(
                status.and_then(|s| s.exit_status()) == Some(0),
                "Profile worker failed to {visit}: {status:?}"
            );
            // The worker has exited. The trusted broker still holds the
            // profile for the whole group, on first use and on reopen.
            let room = fs::File::open(home.join(ROOMS).join(&app))?;
            ensure!(matches!(
                room.try_lock_shared(),
                Err(fs::TryLockError::WouldBlock)
            ));
            Ok(())
        };
        let offline = |_| async { Err(io::ErrorKind::PermissionDenied.into()) };
        let result = broker.run(&live, queue, offline, Box::pin(work)).await;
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
        "A new private XDG profile kept the worker's edit and machine ID on reopen. Owner data stayed hidden."
    );
    Ok(())
}

pub fn worker(app: &str, visit: &str) -> Result<()> {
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
