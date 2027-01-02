//! PipeWire and WirePlumber with only a synthetic speaker, tone and test pattern.
mod client;
#[path = "../../src/sound/tests/config.rs"]
mod config;

use anyhow::{Context, Result, ensure};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use std::{fs, os::unix::net::UnixStream, path::Path, process::Stdio};
use tokio::{
    io::{Interest, unix::AsyncFd},
    process::{Child, Command},
};

async fn servers(root: &Path, user: Option<u32>) -> Result<[Child; 2]> {
    let command = |binary: &Path| {
        let mut command = Command::new(binary);
        command
            .env_clear()
            .current_dir(root)
            .env("HOME", root)
            .env("XDG_RUNTIME_DIR", root)
            .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
            .stdin(Stdio::null())
            .kill_on_drop(true);
        if let Some(owner) = user {
            command.uid(owner).gid(owner);
        }
        command
    };
    let bin = Path::new("/run/current-system/sw/bin");
    let server = bin.join("pipewire").canonicalize()?;
    let manager = bin.join("wireplumber").canonicalize()?;
    ensure!(server.starts_with("/nix/store") && manager.starts_with("/nix/store"));
    let settings = manager
        .parent()
        .and_then(Path::parent)
        .context("Missing WirePlumber package.")?
        .join("share/wireplumber/wireplumber.conf");
    let file = root.join("pipewire.conf");
    fs::write(&file, config::pipewire(true))?;
    config::wireplumber(root, &settings)?;

    let changes = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
    inotify::add_watch(&changes, root, WatchFlags::CREATE)?;
    // SAFETY: AsyncFd owns the nonblocking inotify descriptor.
    let changes = unsafe { AsyncFd::register(changes) }?;
    let mut pipewire = command(&server).arg("-c").arg(file).spawn()?;
    while !root.join("pipewire-0").exists() {
        tokio::select! {
            status = pipewire.wait() => anyhow::bail!("PipeWire exited: {:?}",status?),
            change = changes.async_io(Interest::READABLE, |fd| {
                rustix::io::read(fd, &mut [0;4096]).map_err(Into::into)
            }) => { change?; }
        }
    }
    let manager = command(&manager)
        .env("WIREPLUMBER_CONFIG_DIR", root.join("wireplumber"))
        .env("XDG_STATE_HOME", root.join("state"))
        .spawn()?;
    Ok([pipewire, manager])
}

#[cfg(test)]
#[tokio::test]
#[ignore = "needs installed PipeWire and WirePlumber on a Doma host"]
async fn private_registry_has_the_three_synthetic_nodes() -> Result<()> {
    use std::time::Duration;
    let root = tempfile::tempdir()?;
    let mut children =
        tokio::time::timeout(Duration::from_secs(5), servers(root.path(), None)).await??;
    let socket = UnixStream::connect(root.path().join("pipewire-0"))?;
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    let nodes = client::nodes(&socket)?;
    for name in ["speaker", "tone", "bars"] {
        ensure!(
            nodes.iter().any(|node| node == name),
            "Missing synthetic {name}."
        );
    }
    for child in children.iter_mut().rev() {
        child.kill().await?;
    }
    Ok(())
}
