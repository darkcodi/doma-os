//! PipeWire and WirePlumber with only a synthetic speaker, tone and test pattern.
mod client;
#[path = "../../src/sound/tests/config.rs"]
mod config;
mod stream;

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

use super::{
    End, Fixture, Level, display,
    kernel::{OWNER, QUEUE, expect},
    profile,
};
use doma_launch_proof::{group::Group, launch::Verified, registered};
use doma_permissions::{Change, Kind};
use doma_room::managed::Broker;
use doma_room_net::shared::Queue;
use rustix::{
    net::{RecvFlags, SendFlags, recv, send},
    process::{PidfdFlags, WaitId, WaitIdOptions, getpid, pidfd_open, waitid},
};
use std::{
    io,
    os::{
        fd::{AsFd, FromRawFd, OwnedFd},
        unix::{
            fs::{MetadataExt, PermissionsExt, chown},
            net::UnixListener,
        },
    },
    path::PathBuf,
};

const OTHER: &str = "proof.unrelated";

pub async fn prove() -> Result<()> {
    // Granting the camera or revoking either source requires a restart.
    // Fresh launches also rule out stale grants for the very same app.
    for (kind, source) in [(Kind::Microphone, "tone"), (Kind::Camera, "bars")] {
        launch(kind, source)
            .await
            .with_context(|| format!("Checking {source}"))?;
    }
    println!(
        "Verified graphical workers kept their XDG sessions, mapped sealed keymaps, tested denied and allowed paste and copied both selections. They captured a tone and an RGB frame, each seeing only its permitted source. Direct connections failed and both revocations stopped capture."
    );
    Ok(())
}

pub async fn private(root: &Path) -> Result<(PathBuf, UnixListener, [Child; 2])> {
    let runtime = root.join("server");
    fs::create_dir(&runtime)?;
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700))?;
    chown(&runtime, Some(OWNER), Some(OWNER))?;
    let children = servers(&runtime, Some(OWNER)).await?;
    let path = root.join("capture");
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    chown(&path, Some(OWNER), Some(OWNER))?;
    Ok((runtime.join("pipewire-0"), listener, children))
}

async fn launch(kind: Kind, source: &str) -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o711))?;
    let home = root.path().join("home");
    fs::create_dir(&home)?;
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700))?;
    chown(&home, Some(OWNER), Some(OWNER))?;
    let (server, listener, mut children) = private(root.path()).await?;
    let pid = rustix::process::Pid::from_raw(children[0].id().context("PipeWire exited")? as i32)
        .context("Invalid PipeWire pid")?;
    let daemon = pidfd_open(pid, PidfdFlags::empty())?;
    let fixture = Fixture::new(root.path()).await?;
    let digest = std::env::var("DOMA_PROOF_SHA256")?;
    let app = format!("proof.{digest}");
    let original = profile::Original::signed_in(&home, &app)?;
    profile::Original::signed_in(&home, OTHER)?;
    let login = fs::File::open(profile::session(&home, &app))?;
    let image = Verified::open(&app, &std::env::current_exe()?, &digest)?;
    let mut start = fixture.start(&app, Level::No).await?;
    let set = |level| {
        fixture
            .service
            .change(&app, &[Change::Level { kind, level }])
    };
    set(Level::Yes)?;
    start.app = fixture.service.app(&app)?;
    let group = Group::create(1, &start.app, OWNER)?;
    let who = group.identity().clone();
    let live = fixture
        .live(&who, start)
        .await?
        .with_capture(&group, OWNER, server, listener)?
        .with_native_capture(daemon)?;
    let desktop = root.path().join("display");
    let (mut compositor, live) = display::start(&desktop, &group, live).await?;
    let mut clipboard = display::source(&desktop, OWNER).await?;
    let portal = pidfd_open(getpid(), PidfdFlags::empty())?;
    let broker = Broker::install(group, portal, home.clone())?;
    let mut child = None;
    let mut ready = None;
    let work = async {
        let args = [
            "--capture-worker".into(),
            source.into(),
            app.as_str().into(),
        ];
        let (fd, line) = broker.launch_xdg(&live, &image, OWNER, &args, &[]).await?;
        // SAFETY: the registered pidfd remains owned here until reaped.
        let exit = child.insert(unsafe { AsyncFd::register(fd)? });
        tokio::select! {
            result = expect(&line,b'p') => result?,
            _ = exit.readable() => anyhow::bail!("Worker exited before receiving data."),
        }
        ensure!(registered(exit.get_ref().as_fd())?.as_ref() == Some(&who));
        // The same process already has a recording and a focused window.
        // Change only the clipboard answer, then use the original offer.
        fixture.service.change(
            &app,
            &[Change::Level {
                kind: Kind::Clipboard,
                level: Level::Yes,
            }],
        )?;
        live.answers()
            .wait_for(|(app, _)| app.level(Kind::Clipboard) == Level::Yes)
            .await?;
        line.send(b"a").await?;
        expect(&line, b'c').await?;
        ensure!(clipboard.wait().await?.success());
        display::paste(&desktop, OWNER).await?;
        expect(&line, b'r').await?;
        // Keep the status socket open while the service withdraws this grant.
        ready = Some(line);
        set(Level::No)?;
        std::future::pending().await
    };
    let deny = |_: String| async { Err(io::ErrorKind::PermissionDenied.into()) };
    let result = broker
        .run(&live, Queue::bind(QUEUE).await?, deny, work)
        .await;
    let mut status = None;
    if let Some(exit) = child {
        exit.readable().await?.retain_ready();
        status = waitid(WaitId::PidFd(exit.get_ref().as_fd()), WaitIdOptions::EXITED)?;
    }
    broker.finish()?;
    drop(live);
    compositor.kill().await?;
    for server in children.iter_mut().rev() {
        server.kill().await?;
    }
    ensure!(
        result? == End::Revoked
            && ready.is_some()
            && status.and_then(|s| s.terminating_signal()) == Some(libc::SIGKILL),
        "Expected a live worker killed on withdrawal."
    );
    original.check(&home, &app)?;
    let path = profile::session(&home, &app);
    let (before, now) = (login.metadata()?, fs::metadata(&path)?);
    ensure!((before.dev(), before.ino()) == (now.dev(), now.ino()));
    ensure!(now.nlink() == 1 && fs::read_to_string(path)? == app);
    ensure!(fs::read_to_string(profile::session(&home, OTHER))? == OTHER);
    ensure!(!home.join(".config/session").try_exists()?);
    Ok(())
}

fn connect() -> Result<(PathBuf, UnixStream)> {
    let remote = PathBuf::from(std::env::var_os("PIPEWIRE_REMOTE").context("No capture socket")?);
    let server = remote
        .parent()
        .context("Missing parent")?
        .join("server/pipewire-0");
    let direct = UnixStream::connect(server)
        .err()
        .context("The real server was reachable.")?;
    ensure!(
        direct.raw_os_error() == Some(libc::EACCES),
        "Direct access: {direct}"
    );
    let socket = UnixStream::connect(&remote).context("Connecting to the private listener")?;
    Ok((remote, socket))
}

#[cfg(feature = "push-proof")]
pub fn no_sources() -> Result<()> {
    let (_, socket) = connect()?;
    let nodes = client::nodes(&socket)?;
    ensure!(nodes.is_empty(), "Unexpected capture sources: {nodes:?}");
    Ok(())
}

#[cfg(feature = "push-proof")]
pub fn has_tone(server: &Path) -> Result<()> {
    let socket = UnixStream::connect(server)?;
    socket.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
    let nodes = client::nodes(&socket)?;
    ensure!(
        nodes.iter().any(|node| node == "tone"),
        "Missing synthetic microphone: {nodes:?}"
    );
    Ok(())
}

pub fn worker(source: &str, app: &str) -> Result<()> {
    let line = io::stdin();
    let run = || -> Result<()> {
        let fd = std::env::var("DOMA_PIPEWIRE_FD")?.parse::<i32>()?;
        ensure!(fd != std::env::var("WAYLAND_SOCKET")?.parse::<i32>()?);
        // SAFETY: This is the first action in the single-threaded worker.
        // Its launcher supplies separate Wayland and PipeWire descriptors.
        // Check the number and that it is an open, inherited descriptor.
        ensure!(fd >= 3 && unsafe { libc::fcntl(fd, libc::F_GETFD) } == 0);
        // SAFETY: The inherited descriptor has no other owner in this worker.
        let native = unsafe { OwnedFd::from_raw_fd(fd) };
        let home = std::env::current_dir()?;
        ensure!(home == Path::new(&std::env::var_os("HOME").unwrap_or_default()));
        profile::worker(&home, app)?;
        ensure!(fs::read_to_string(profile::session(&home, app))? == app);
        let denied = profile::session(&home, OTHER);
        ensure!(fs::read(&denied).unwrap_err().kind() == io::ErrorKind::PermissionDenied);
        ensure!(
            fs::OpenOptions::new()
                .write(true)
                .open(denied)
                .unwrap_err()
                .kind()
                == io::ErrorKind::PermissionDenied
        );
        let mut window = display::restricted(
            &home
                .parent()
                .context("Missing home parent")?
                .join("display"),
        )?;
        window.paste(false)?;
        let (remote, socket) = connect()?;
        let nodes = client::nodes(&socket)?;
        ensure!(nodes == [source], "Unexpected synthetic sources: {nodes:?}");
        rustix::net::connect(&native, &rustix::net::SocketAddrUnix::new(&remote)?)?;
        stream::check(native, source, || {
            ensure!(send(&line, b"p", SendFlags::NOSIGNAL)? == 1);
            let mut byte = [0];
            ensure!(recv(&line, &mut byte, RecvFlags::empty())?.0 == 1 && byte == *b"a");
            window.paste(true)?;
            window.copy(|| {
                send(&line, b"c", SendFlags::NOSIGNAL)
                    .map(|_| ())
                    .map_err(Into::into)
            })?;
            ensure!(send(&line, b"r", SendFlags::NOSIGNAL)? == 1);
            Ok(())
        })
    };
    let result = run();
    if let Err(error) = &result {
        let _ = send(
            &line,
            format!("Capture check: {error:#}").as_bytes(),
            SendFlags::NOSIGNAL,
        );
    }
    result
}

#[cfg(test)]
#[tokio::test]
#[ignore = "needs installed PipeWire and WirePlumber on a Doma host"]
async fn native_microphone_and_camera_on_a_private_server() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut children = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        servers(root.path(), None),
    )
    .await??;
    for source in ["tone", "bars"] {
        let socket = UnixStream::connect(root.path().join("pipewire-0"))?;
        stream::check(socket.into(), source, || Ok(()))?;
    }
    for server in children.iter_mut().rev() {
        server.kill().await?;
    }
    Ok(())
}
