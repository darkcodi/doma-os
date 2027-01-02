//! A private listener shared with the owner, never another desktop's build server.
use super::kernel::OWNER;
use anyhow::{Context, Result, ensure};
use doma_launch_proof::group::Group;
use doma_room::{
    builds::{Desk, SOCKET, serve_managed},
    managed::Live,
};
use rustix::{
    process::{Gid, Uid},
    thread,
};
use std::{
    fs,
    io::Read,
    os::unix::{
        fs::chown,
        net::{UnixListener, UnixStream},
    },
    path::Path,
};
use tokio::{io::AsyncReadExt, sync::oneshot};

// The first byte of services/build-server/src/channel.rs and the broker's No.
const REFUSED: u8 = 2;
const READY_OFFLINE: u8 = 3;

/// Before threads start. Both for-room and the optional local daemon use
/// this empty, disposable state. Neither sees the host's server selection.
pub fn settings() -> Result<tempfile::TempDir> {
    let root = tempfile::tempdir()?;
    fs::write(
        root.path().join("settings.json"),
        r#"{"enabled":true,"mode":"Local"}"#,
    )?;
    chown(root.path(), Some(OWNER), Some(OWNER))?;
    // SAFETY: the guest's main thread hasn't started an executor yet.
    unsafe {
        std::env::set_var("DOMA_BUILD_STATE", root.path());
        std::env::set_var("DOMA_BUILD_CACHE", root.path().join("cache"));
    }
    Ok(root)
}

pub struct Service {
    stop: oneshot::Sender<()>,
    stopped: oneshot::Receiver<Result<()>>,
}

impl Service {
    pub async fn check_peer_and_stop(self) -> Result<()> {
        let _ = self.stop.send(());
        self.stopped.await?
    }
}

pub async fn start(root: &Path, group: &Group, live: Live) -> Result<(Live, Service)> {
    let path = root.join(SOCKET);
    let listener = UnixListener::bind(&path)?;
    chown(&path, Some(OWNER), Some(OWNER))?;
    listener.set_nonblocking(true)?;
    let live = live.with_builds(group, listener.try_clone()?)?;
    let who = group.identity().clone();
    let server = Path::new("/run/current-system/sw/bin/doma-build-server").canonicalize()?;
    ensure!(server.starts_with("/nix/store"));
    doma_launch_proof::protected(&server)?;
    let desk = Desk {
        app: who.app.clone(),
        name: "Verified worker".into(),
        gate: live.gate(),
        now: live.answers(),
        server,
    };
    let (stop, end) = oneshot::channel();
    let (ready, wait) = oneshot::channel();
    let (done, stopped) = oneshot::channel();
    // Never borrow a launcher executor thread. This owner drops every root
    // credential before creating the runtime that accepts and starts builds.
    std::thread::Builder::new().spawn(move || {
        let serve = || -> Result<_> {
            let uid = Uid::from_raw(OWNER);
            let gid = Gid::from_raw(OWNER);
            thread::set_thread_groups(&[])?;
            thread::set_thread_res_gid(gid, gid, gid)?;
            thread::set_thread_res_uid(uid, uid, uid)?;
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            runtime.block_on(async {
                let listener = tokio::net::UnixListener::from_std(listener)?;
                let _service = serve_managed(listener, desk, who)?;
                let _ = ready.send(());
                end.await?;
                // The worker already got a Yes on this very listener.
                // The same user outside the group must still get a No.
                let mut wrong = tokio::net::UnixStream::connect(path).await?;
                ensure!(wrong.read_u8().await? == REFUSED);
                Ok(())
            })
        };
        let _ = done.send(serve());
    })?;
    if wait.await.is_err() {
        stopped.await??;
        anyhow::bail!("The build service ended before startup.");
    }
    Ok((live, Service { stop, stopped }))
}

pub fn request(allowed: bool) -> Result<UnixStream> {
    let path = std::env::var_os("DOMA_ROOM_BUILDS").context("No private build channel")?;
    let mut line = UnixStream::connect(&path).context("Connecting to the pinned build listener")?;
    let mut answer = [0];
    line.read_exact(&mut answer)
        .context("Reading the build server's reply")?;
    let expected = if allowed { READY_OFFLINE } else { REFUSED };
    ensure!(
        answer == [expected],
        "Build reply {answer:?}, expected {expected}"
    );
    Ok(line)
}
