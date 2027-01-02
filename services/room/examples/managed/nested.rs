//! A verified fixture, never a downloaded app. The launcher is a subreaper
//! so it can wait on the surviving child's own pidfd after revocation.
use super::{
    End, Fixture, Level, display,
    kernel::{QUEUE, expect},
    window::Window,
};
use anyhow::{Context, Result, ensure};
use doma_launch_proof::{RECORDS, group::Group, launch::Verified, picker, registered};
use doma_permissions::{Address, Change, Kind};
use doma_room::managed::Broker;
use doma_room_net::shared::Queue;
use rustix::{
    net::{RecvFlags, SendFlags, recv, send},
    process::{PidfdFlags, WaitId, WaitIdOptions, getpid, pidfd_open, waitid},
};
use std::{
    fs, io,
    net::UdpSocket,
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::{
            fs::{MetadataExt, PermissionsExt, chown},
            net::UnixStream,
        },
    },
    path::Path,
};
use tokio::io::unix::AsyncFd;
use wayland_client::Connection;
mod channel;
mod mapping;

// Distinct from Linux's unmapped IDs and the other fixtures.
pub const OWNER: u32 = 65533;
const SLOT: usize = 3;

fn inspect(child: &OwnedFd, group: &Group) -> Result<()> {
    let fd = child.as_fd();
    ensure!(registered(fd)?.as_ref() == Some(group.identity()));
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", fd.as_raw_fd()))?;
    let pid = info
        .lines()
        .find_map(|s| s.strip_prefix("Pid:"))
        .context("No PID on the surviving member's pidfd")?
        .trim()
        .parse::<u32>()?;
    let dir = Path::new("/proc").join(pid.to_string());
    for ns in ["user", "mnt", "net", "pid", "cgroup"] {
        let path = format!("ns/{ns}");
        let same = fs::metadata(dir.join(&path))?.ino()
            == fs::metadata(Path::new("/proc/self").join(path))?.ino();
        ensure!(same == (ns != "user"), "unexpected {ns} namespace");
    }
    for map in ["uid_map", "gid_map"] {
        ensure!(
            fs::read(dir.join(map))?.is_empty(),
            "unexpected {map} mapping"
        );
    }
    let status = fs::read_to_string(dir.join("status"))?;
    let field = |prefix: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(prefix))
            .map(str::trim)
    };
    for name in ["Uid:", "Gid:"] {
        let ids = field(name)
            .context("Missing ID")?
            .split_whitespace()
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()?;
        ensure!(ids == [OWNER; 4]);
    }
    ensure!(field("Groups:") == Some(""));
    ensure!(field("PPid:").context("No parent")?.parse::<u32>()? == std::process::id());
    ensure!(field("Seccomp:") == Some("2") && field("NoNewPrivs:") == Some("1"));
    ensure!(u64::from_str_radix(field("CapEff:").context("Missing capabilities")?, 16)? != 0);
    ensure!(registered(fd)?.as_ref() == Some(group.identity()));
    Ok(())
}

pub async fn prove() -> Result<()> {
    // SAFETY: only descendants of the disposable guest fixture can be adopted.
    ensure!(unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) } == 0);
    let digest = std::env::var("DOMA_PROOF_SHA256")?;
    let image = Verified::nested_guest(&digest)?;
    let app = format!("proof.{digest}");
    let root = tempfile::tempdir()?;
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o711))?;
    let home = root.path().join("home");
    for dir in ["work", "other"] {
        let dir = home.join(dir);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("note"), b"original")?;
        chown(dir.join("note"), Some(OWNER), Some(OWNER))?;
    }
    chown(&home, Some(OWNER), Some(OWNER))?;
    let fixture = Fixture::new(root.path()).await?;
    fixture.service.change(
        &app,
        &[Change::Address {
            address: Address {
                address: "deny.example".into(),
                allow: false,
                last_used: None,
                until_closed: false,
            },
        }],
    )?;
    let start = fixture.start(&app, Level::Yes).await?;
    let run = start.run.clone();
    let group = Group::create(SLOT, &start.app, OWNER)?;
    let who = group.identity().clone();
    let live = fixture.live(&who, start).await?;
    let runtime = root.path().join("display");
    let (mut compositor, live) = display::start(&runtime, &group, live).await?;
    let mut source = display::source(&runtime, OWNER).await?;
    let portal = pidfd_open(getpid(), PidfdFlags::empty())?;
    let broker = Broker::install(group, portal, home.clone())?;
    let mut survivor = None;
    let mut held = None;
    let work = async {
        let (parent, line) = broker
            .launch(&live, &image, OWNER, &["--nested-worker".into()], &[])
            .await?;
        // SAFETY: AsyncFd owns the stable pidfd through waitid.
        let parent = unsafe { AsyncFd::register(parent)? };
        expect(&line, b'r')
            .await
            .context("Start the nested worker")?;
        ensure!(registered(parent.get_ref().as_fd())?.as_ref() == Some(&who));
        line.send(b"g").await?;
        expect(&line, b'c')
            .await
            .context("Create the user namespace")?;
        parent.readable().await?.retain_ready();
        let status = waitid(
            WaitId::PidFd(parent.get_ref().as_fd()),
            WaitIdOptions::EXITED,
        )?;
        ensure!(status.and_then(|s| s.exit_status()) == Some(0));
        // Resolve the remaining process from the protected group. Never
        // take a PID, namespace ID or owner ID from the worker.
        let child = broker.group().member()?;
        // SAFETY: ownership and registration last until the group is killed.
        let pin = survivor.insert(unsafe { AsyncFd::register(child)? });
        inspect(pin.get_ref(), broker.group())?;
        let mut probe = broker.map_probe(pin.get_ref().as_fd())?;
        line.send(b"m").await?;
        expect(&line, b'i')
            .await
            .context("Map only the caller and drop capabilities")?;
        ensure!(registered(pin.get_ref().as_fd())?.as_ref() == Some(&who));
        probe.after_drop()?;
        line.send(b"u").await?;
        expect(&line, b'n')
            .await
            .context("Enter one further user namespace")?;
        inspect(pin.get_ref(), broker.group())?;
        drop(probe);
        line.send(b"p").await?;
        expect(&line, b'f')
            .await
            .context("Check recursion, inherited restrictions, keymap and denied paste")?;
        inspect(pin.get_ref(), broker.group())?;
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
        expect(&line, b'o')
            .await
            .context("Paste and copy from the surviving child")?;
        ensure!(source.wait().await?.success());
        display::paste(&runtime, OWNER).await?;
        expect(&line, b'd')
            .await
            .context("Restrict transfers on the reused display FD")?;
        fixture.choose(&run).await?;
        let project = home.join("work");
        tokio::task::spawn_blocking(move || {
            picker::confirm(&who, vec![project], picker::Access::Change)
        })
        .await??;
        line.send(b"e").await?;
        expect(&line, b'y')
            .await
            .context("Use only the selected project and allowed name")?;
        ensure!(fs::read(home.join("work/note"))? == b"edited");
        ensure!(fs::read(home.join("other/note"))? == b"original");
        inspect(pin.get_ref(), broker.group())?;
        held = Some(line);
        fixture.revoke(&app)?;
        std::future::pending().await
    };
    // Every name reaching the resolver succeeds. A denied lookup can only
    // get NXDOMAIN if the broker enforces the refusal before resolution.
    let lookup = |_: String| async { Ok(vec![[203, 0, 113, 6].into()]) };
    let result = broker
        .run(&live, Queue::bind(QUEUE).await?, lookup, Box::pin(work))
        .await;
    let mut killed = false;
    if let Some(pin) = survivor {
        pin.readable().await?.retain_ready();
        let status = waitid(WaitId::PidFd(pin.get_ref().as_fd()), WaitIdOptions::EXITED)?;
        killed = status.and_then(|s| s.terminating_signal()) == Some(libc::SIGKILL);
    }
    broker.finish()?;
    compositor.kill().await?;
    ensure!(result? == End::Revoked && held.is_some() && killed);
    println!(
        "Surviving child passed identity, own ID maps, capability drop, one further user namespace, syscall, file, service, DNS, Wayland keymap, denied and allowed paste, copy, packet pair, descriptor reuse and group revocation checks."
    );
    Ok(())
}

pub fn worker() -> Result<()> {
    let line = io::stdin();
    let run = || -> Result<()> {
        let mut byte = [0];
        let mut wait = |wanted| -> Result<()> {
            ensure!(recv(&line, &mut byte, RecvFlags::empty())?.0 == 1 && byte == [wanted]);
            Ok(())
        };
        let launcher = rustix::process::getppid().context("missing launcher")?;
        let display = std::env::var("WAYLAND_SOCKET")?.parse()?;
        let connection = Connection::connect_to_env()?;
        // The opener must be alive when the compositor checks the peer.
        connection.roundtrip()?;
        send(&line, b"r", SendFlags::empty())?;
        wait(b'g')?;
        let pid = clone_user();
        if pid < 0 {
            return Err(io::Error::last_os_error().into());
        }
        if pid > 0 {
            // A second request from the original, mapped namespace has
            // no kernel mapping error to hide a missing one-use policy.
            ensure!(refused_clone()? == libc::EACCES);
            return Ok(());
        }
        restrictions(launcher.as_raw_nonzero().get())?;
        send(&line, b"c", SendFlags::empty())?;
        wait(b'm')?;
        let old_map = mapping::initialize(launcher.as_raw_nonzero().get())?;
        send(&line, b"i", SendFlags::empty())?;
        wait(b'u')?;
        mapping::enter(old_map)?;
        send(&line, b"n", SendFlags::empty())?;
        wait(b'p')?;
        ensure!(rustix::process::getppid() == Some(launcher));
        // An unmapped user may already fail before the LSM hook.
        ensure!(matches!(refused_clone()?, libc::EPERM | libc::EACCES));
        restrictions(launcher.as_raw_nonzero().get())?;
        let mut window = Window::open(connection, true)?;
        window.paste(false)?;
        send(&line, b"f", SendFlags::empty())?;
        wait(b'a')?;
        window.paste(true)?;
        window.copy(|| {
            send(&line, b"o", SendFlags::empty())
                .map(|_| ())
                .map_err(Into::into)
        })?;
        channel::check(window, display)?;
        send(&line, b"d", SendFlags::empty())?;
        wait(b'e')?;
        ensure!(fs::read("work/note")? == b"original");
        fs::write("work/note", b"edited")?;
        ensure!(fs::read("other/note").unwrap_err().kind() == io::ErrorKind::PermissionDenied);
        ensure!(
            fs::write("other/note", b"changed").unwrap_err().kind()
                == io::ErrorKind::PermissionDenied
        );
        names()?;
        send(&line, b"y", SendFlags::empty())?;
        wait(b'!')?;
        anyhow::bail!("Only death on revocation counts")
    };
    let result = run();
    if let Err(error) = &result {
        let _ = send(
            &line,
            format!("nested worker: {error:#}").as_bytes(),
            SendFlags::empty(),
        );
    }
    result
}

fn clone_user() -> libc::c_long {
    // SAFETY: single-threaded fixture. No shared memory or FD table.
    unsafe {
        libc::syscall(
            libc::SYS_clone,
            libc::CLONE_NEWUSER | libc::SIGCHLD,
            0,
            0,
            0,
            0,
        )
    }
}

fn refused_clone() -> Result<i32> {
    let child = clone_user();
    if child == 0 {
        // SAFETY: an unexpected child must not use the inherited channel.
        unsafe { libc::_exit(1) }
    }
    ensure!(child == -1, "user namespace grant could be reused");
    io::Error::last_os_error()
        .raw_os_error()
        .context("No clone error")
}

fn restrictions(launcher: i32) -> Result<()> {
    ensure!(
        rustix::process::geteuid().as_raw() != OWNER
            && rustix::process::getegid().as_raw() != OWNER
    );
    ensure!(rustix::process::getgroups()?.is_empty());
    for file in ["work/note", "other/note"] {
        ensure!(fs::read(file).unwrap_err().kind() == io::ErrorKind::PermissionDenied);
    }
    for file in [
        "/proc/self/uid_map",
        "/proc/self/gid_map",
        "/proc/self/setgroups",
        "/sys/fs/cgroup/cgroup.procs",
        "/sys/fs/cgroup/cgroup.threads",
        &format!("{RECORDS}/{launcher}-{SLOT}"),
        &format!("/proc/{launcher}/uid_map"),
        &format!("/proc/{launcher}/mem"),
    ] {
        let denied = fs::OpenOptions::new().write(true).open(file).unwrap_err();
        ensure!(
            denied.kind() == io::ErrorKind::PermissionDenied,
            "{file}: {denied}"
        );
    }
    ensure!(UnixStream::connect("../bus").unwrap_err().raw_os_error() == Some(libc::EPERM));
    let denied = |result: libc::c_long, errno| -> Result<()> {
        ensure!(result == -1 && io::Error::last_os_error().raw_os_error() == Some(errno));
        Ok(())
    };
    // SAFETY: signal zero, invalid descriptors, no user pointers. All must
    // fail in seccomp before an argument is examined by the syscall.
    unsafe {
        denied(libc::syscall(libc::SYS_kill, launcher, 0), libc::EPERM)?;
        denied(
            libc::syscall(libc::SYS_setns, -1, libc::CLONE_NEWUSER),
            libc::EPERM,
        )?;
        denied(libc::syscall(libc::SYS_unshare, 0), libc::EPERM)?;
        denied(libc::syscall(libc::SYS_setresuid, 0, 0, 0), libc::EPERM)?;
        denied(libc::syscall(libc::SYS_setresgid, 0, 0, 0), libc::EPERM)?;
        denied(libc::syscall(libc::SYS_setgroups, 0, 0), libc::EPERM)?;
        denied(libc::syscall(libc::SYS_mount, 0, 0, 0, 0, 0), libc::EPERM)?;
        denied(libc::syscall(libc::SYS_clone3, 0, 0), libc::ENOSYS)?;
    }
    Ok(())
}

fn names() -> Result<()> {
    let sock = UdpSocket::bind("127.0.0.1:0")?;
    sock.connect("127.0.0.1:53")?;
    let mut query = *b"\x12\x34\x01\0\0\x01\0\0\0\0\0\0\x04site\x07example\0\0\x01\0\x01";
    for (label, code) in [(b"site", 0), (b"deny", 3)] {
        query[13..17].copy_from_slice(label);
        ensure!(send(&sock, &query, SendFlags::empty())? == query.len());
        let mut reply = [0; 512];
        let (n, _) = recv(&sock, &mut reply, RecvFlags::empty())?;
        ensure!(n >= 12 && reply[3] & 15 == code);
        if code == 0 {
            ensure!(reply[..n].ends_with(&[203, 0, 113, 6]));
        } else {
            ensure!(reply[6..8] == [0, 0]);
        }
    }
    Ok(())
}
