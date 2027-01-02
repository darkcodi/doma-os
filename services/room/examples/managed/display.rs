//! A standalone installed compositor, and an ordinary clipboard peer outside
//! the managed group. Neither process has root or access to a host session.
use super::{kernel::OWNER, window::Window};
use anyhow::{Context, Result, ensure};
use doma_launch_proof::group::Group;
use doma_room::managed::Live;
use rustix::{
    fs::{Mode, OFlags, open},
    io::{FdFlags, fcntl_setfd},
    process::{Pid, PidfdFlags, pidfd_open},
};
use std::{
    fs,
    io::{self, Write},
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::{
            fs::{DirBuilderExt, chown},
            net::{UnixListener, UnixStream},
        },
    },
    path::Path,
    process::Stdio,
};
use tokio::{
    io::AsyncReadExt,
    process::{Child, Command},
};
use wayland_client::Connection;

const WAYLAND: &str = "wayland-direct";
const DESKTOP: &str = "doma/desktop.sock";

fn ordinary(program: &Path, runtime: &Path, owner: u32) -> Command {
    let mut command = Command::new(program);
    command
        .env_clear()
        .current_dir(runtime)
        .env("XDG_RUNTIME_DIR", runtime)
        .env("HOME", runtime)
        .uid(owner)
        .gid(owner)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

pub async fn start(runtime: &Path, group: &Group, live: Live) -> Result<(Child, Live)> {
    let (child, pins) = pinned(runtime, group.owner()).await?;
    Ok((child, pins.attach(group, live)?))
}

pub struct Pins {
    compositor: OwnedFd,
    wayland: OwnedFd,
    desktop: OwnedFd,
}

impl Pins {
    pub fn attach(&self, group: &Group, live: Live) -> Result<Live> {
        live.with_display(
            group,
            self.compositor.try_clone()?,
            None,
            self.wayland.try_clone()?,
            self.desktop.try_clone()?,
        )
    }
}

pub async fn pinned(runtime: &Path, owner: u32) -> Result<(Child, Pins)> {
    let (child, pins, _) = private(runtime, owner, false).await?;
    Ok((child, pins))
}

pub async fn private(
    runtime: &Path,
    owner: u32,
    gesture: bool,
) -> Result<(Child, Pins, Option<UnixStream>)> {
    let program = Path::new("/run/current-system/sw/bin/doma-compositor").canonicalize()?;
    ensure!(program.starts_with("/nix/store"));
    doma_launch_proof::protected(&program)?;
    fs::DirBuilder::new().mode(0o700).create(runtime)?;
    chown(runtime, Some(owner), Some(owner))?;

    // Standalone headless mode binds its own direct and desktop sockets
    // when given a screen listener. Only the driver can connect, before
    // the compositor or any clients start. The screen checks SO_PEERCRED.
    let path = runtime.join("screen");
    let screen = UnixListener::bind(&path)?;
    let input = if gesture {
        chown(&path, Some(owner), Some(owner))?;
        let socket = path.clone();
        Some(
            std::thread::spawn(move || -> io::Result<_> {
                use rustix::{
                    process::{Gid, Uid},
                    thread,
                };
                let (uid, gid) = (Uid::from_raw(owner), Gid::from_raw(owner));
                thread::set_thread_groups(&[])?;
                thread::set_thread_res_gid(gid, gid, gid)?;
                thread::set_thread_res_uid(uid, uid, uid)?;
                UnixStream::connect(socket)
            })
            .join()
            .unwrap()?,
        )
    } else {
        None
    };
    fs::remove_file(path)?;
    let (mut ready, tells) = tokio::net::UnixStream::pair()?;
    let mut command = ordinary(&program, runtime, owner);
    command
        .args([
            "--backend",
            "headless",
            "--display",
            "640x480",
            "--satellite",
            "off",
            "--wayland",
            WAYLAND,
        ])
        .args(["--screen-fd", &screen.as_raw_fd().to_string()])
        .args(["--ready-fd", &tells.as_raw_fd().to_string()]);
    // SAFETY: preserve only the two private descriptors across exec.
    unsafe {
        command.pre_exec(move || {
            fcntl_setfd(&screen, FdFlags::empty())?;
            fcntl_setfd(&tells, FdFlags::empty())?;
            Ok(())
        });
    }
    let child = command.spawn()?;
    drop(command);
    let pid = child.id().context("The compositor exited.")?;
    let pin = pidfd_open(Pid::from_raw(pid as i32).unwrap(), PidfdFlags::empty())?;
    let mut message = String::new();
    ready.read_to_string(&mut message).await?;
    let line: serde_json::Value = serde_json::from_str(&message)?;
    ensure!(line["pid"] == pid, "Compositor startup: {message}");

    // The runtime is still private to the compositor. Pin both sockets
    // before another process runs as this user.
    let node = |name| {
        open(
            runtime.join(name),
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
    };
    Ok((
        child,
        Pins {
            compositor: pin,
            wayland: node(WAYLAND)?,
            desktop: node(DESKTOP)?,
        },
        input,
    ))
}

pub async fn source(runtime: &Path, owner: u32) -> Result<Child> {
    offer(runtime, owner, false).await
}

pub async fn offer(runtime: &Path, owner: u32, twice: bool) -> Result<Child> {
    let mut child = ordinary(&std::env::current_exe()?, runtime, owner)
        .arg(if twice { "--copy-twice" } else { "--copy" })
        .stdout(Stdio::piped())
        .spawn()?;
    ensure!(child.stdout.take().unwrap().read_u8().await? == b'r');
    Ok(child)
}

pub async fn paste(runtime: &Path, owner: u32) -> Result<()> {
    let status = ordinary(&std::env::current_exe()?, runtime, owner)
        .arg("--paste")
        .status()
        .await?;
    ensure!(status.success(), "The clipboard reader failed: {status}");
    Ok(())
}

pub fn other(mode: &str) -> Result<()> {
    let uid = rustix::process::geteuid().as_raw();
    #[cfg(feature = "nested-proof")]
    ensure!(uid == OWNER || uid == super::nested::OWNER);
    #[cfg(not(feature = "nested-proof"))]
    ensure!(uid == OWNER);
    ensure!(rustix::process::getegid().as_raw() == uid);
    ensure!(rustix::process::getgroups()?.is_empty());
    let connection = Connection::from_socket(UnixStream::connect(WAYLAND)?)?;
    let mut window = Window::open(connection, false)?;
    if mode == "--paste" {
        window.paste(true)?;
    } else {
        window.copy(|| {
            let mut ready = io::stdout().lock();
            ready.write_all(b"r")?;
            ready.flush()
        })?;
        if mode == "--copy-twice" {
            window.serve()?;
        }
    }
    Ok(())
}

pub fn restricted(runtime: &Path) -> Result<Window> {
    use rustix::net::{RecvFlags, SendFlags, recvmsg, sendmsg};
    let status = io::stdin();
    ensure!(
        sendmsg(&status, &[], &mut Default::default(), SendFlags::empty())
            == Err(rustix::io::Errno::PERM)
    );
    ensure!(
        recvmsg(
            &status,
            &mut [],
            &mut Default::default(),
            RecvFlags::DONTWAIT
        )
        .unwrap_err()
            == rustix::io::Errno::PERM
    );
    ensure!(UnixStream::pair().unwrap_err().raw_os_error() == Some(libc::EPERM));
    // A stream client is now allowed, but only to the build listener.
    // The kernel denies the compositor's control socket at connect time.
    ensure!(
        UnixStream::connect(runtime.join(DESKTOP))
            .unwrap_err()
            .raw_os_error()
            == Some(libc::EACCES)
    );
    let connection = Connection::connect_to_env()?;
    connection.roundtrip()?;
    Ok(Window::open(connection, true)?)
}
