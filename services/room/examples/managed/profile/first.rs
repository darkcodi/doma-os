//! The guest's Home already has owner settings and two other profiles.
use super::{MACHINE, PRIVATE_ID, ROOMS, ROOTS, outside, session};
use crate::{
    Fixture, Level,
    display::Pins,
    kernel::{QUEUE, expect},
};
use anyhow::{Context, Result, ensure};
use doma_room::managed::{Broker, Outcome, ProfileGuest, XdgProfile};
use doma_room_net::shared::Queue;
use rustix::net::{RecvFlags, SendFlags, recv, send};
use rustix::process::{
    Pid, WaitId, WaitIdOptions, WaitIdStatus, child_subreaper, getppid, set_child_subreaper, waitid,
};
use std::{
    fs, io,
    os::fd::{AsFd, OwnedFd},
    os::unix::fs::MetadataExt,
    path::Path,
};
use tokio::io::unix::AsyncFd;

const RUNTIME: &str = "/run/doma-launch/runtime";
const NOTE: &str = "while-open";

// The remaining member is waiting on the private line. Inspect its mount
// from the launcher, without granting the app access to /proc.
fn private_runtime(broker: &Broker, child: &OwnedFd) -> Result<()> {
    use rustix::fs::{StatVfsMountFlags as Flags, fstatfs, fstatvfs};

    let group = broker.group();
    let member = fs::read_to_string(group.folder().join("cgroup.procs"))?;
    let pid = member.trim().parse::<u32>()?;
    ensure!(
        doma_launch_proof::registered_peer(child.as_fd(), pid)?.as_ref() == Some(group.identity())
    );
    let mounted = fs::File::open(format!("/proc/{pid}/root{RUNTIME}"))?;
    let original = mounted.metadata()?;
    for target in [RUNTIME, "/dev/shm"] {
        let path = format!("/proc/{pid}/root{target}");
        let info = fs::symlink_metadata(&path)?;
        ensure!(info.is_dir() && (info.dev(), info.ino()) == (original.dev(), original.ino()));
        let tree = fs::File::open(path)?;
        ensure!(fstatfs(&tree)?.f_type == libc::TMPFS_MAGIC);
        ensure!(
            fstatvfs(&tree)?
                .f_flag
                .contains(Flags::NODEV | Flags::NOSUID | Flags::NOEXEC)
        );
        let anchor = fs::symlink_metadata(target)?;
        ensure!(anchor.is_dir() && anchor.uid() == 0 && anchor.dev() != original.dev());
    }
    ensure!(fs::read_dir(RUNTIME)?.next().is_none());
    Ok(())
}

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
) -> Result<WaitIdStatus> {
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
    private_runtime(broker, child.get_ref())?;
    ensure!(line.send(b"s").await? == 1);
    let leader = waiting.await?;
    ensure!(leader.exit_status() == Some(0));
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
    Ok(leader)
}

pub async fn prove(fixture: &Fixture, home: &Path, digest: &str, pins: &Pins) -> Result<()> {
    let app = format!("proof.new.{digest}");
    fixture.first_window(&app, false, Level::No).await?;
    let mut saved = None;
    for profile in [XdgProfile::NewInstallation, XdgProfile::Existing] {
        let (launcher, _) = fixture.connection(3).await?;
        let mut answers = None;
        let queue = Queue::bind(QUEUE).await?;
        let offline = |_| async { Err(io::ErrorKind::PermissionDenied.into()) };
        let previous = child_subreaper()?;
        set_child_subreaper(Pid::from_raw(1))?;
        let result = queue
            .during(offline, async |routes| {
                launcher
                    .run_profile_guest(
                        &ProfileGuest::worker(digest, profile)?,
                        home,
                        routes,
                        |group, live| {
                            answers = Some(live.answers().borrow().0.clone());
                            pins.attach(group, live)
                        },
                        async |broker, _, pid, line| {
                            let status = match profile {
                                XdgProfile::NewInstallation => {
                                    save(broker, pid, &line, home, &app).await?
                                }
                                XdgProfile::Existing => {
                                    let status = broker.wait_for_exit(pid).await?;
                                    expect(&line, b'w').await.context(
                                        "Draw the reopened window and read both keyboard maps",
                                    )?;
                                    status
                                }
                            };
                            locked(home, &app)?;
                            Ok(status)
                        },
                    )
                    .await
            })
            .await;
        set_child_subreaper(previous)?;
        ensure!(matches!(result?, Outcome::Exited(status) if status.exit_status() == Some(0)));
        ensure!(fs::read_dir(RUNTIME)?.next().is_none());
        if profile == XdgProfile::NewInstallation {
            fixture.close_first_window().await?;
        }
        fs::File::open(home.join(ROOMS).join(&app))?.try_lock_shared()?;
        ensure!(answers == Some(fixture.service.app(&app)?));
        let id = fs::read(session(home, &app))?;
        ensure!(id != PRIVATE_ID.trim_ascii() && id != fs::read(MACHINE)?.trim_ascii());
        if let Some(old) = saved.replace(id.clone()) {
            ensure!(old == id);
        }
    }
    println!(
        "After the worker exited, its child saved the locked XDG profile and exited normally. Reopening kept the edit and machine ID. An atomic save in a new settings folder survived reopening. Moves across the profile boundary were refused both ways. Owner data stayed hidden. The compositor acknowledged a shared bitmap frame and released its buffer. The private runtime folder lasted through the child and was fresh on reopening."
    );
    Ok(())
}

pub fn worker(app: &str, visit: &str) -> Result<()> {
    use std::io::Write;

    let runtime = Path::new(RUNTIME);
    ensure!(std::env::var("XDG_RUNTIME_DIR")? == RUNTIME);
    ensure!(std::env::var("TMPDIR")? == RUNTIME);
    ensure!(std::env::var("XCURSOR_THEME")? == "doma");
    fs::File::open(std::env::var("FONTCONFIG_FILE")?)?;
    fs::File::open(Path::new(&std::env::var("XCURSOR_PATH")?).join("doma/cursors/left_ptr"))?;
    let info = fs::symlink_metadata(runtime)?;
    ensure!(info.is_dir() && info.mode() & 0o7777 == 0o700);
    ensure!(info.uid() == rustix::process::geteuid().as_raw());
    ensure!(info.gid() == rustix::process::getegid().as_raw());
    // Leave the same name behind on both visits. Only the profile persists.
    let note = runtime.join(NOTE);
    fs::File::create_new(&note)?.write_all(visit.as_bytes())?;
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
            ensure!(fs::read(&note)? == b"save");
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
    ensure!(fs::read(&note)? == b"read");
    let result = profile(app, visit).and_then(|()| draw());
    match &result {
        Ok(()) => send(&io::stdin(), b"w", SendFlags::empty())?,
        Err(error) => send(
            &io::stdin(),
            format!("reopen: {error:#}").as_bytes(),
            SendFlags::empty(),
        )?,
    };
    result
}

// The GTK 3 fallback makes a new file in the launch's own tmpfs and
// drops the name before sizing it. A named file must stay unchanged.
fn gtk_buffer(size: u64) -> Result<OwnedFd> {
    use rustix::fs::{MemfdFlags, fstat, ftruncate, memfd_create};
    use std::os::fd::FromRawFd;

    ensure!(matches!(
        memfd_create("gtk", MemfdFlags::CLOEXEC),
        Err(rustix::io::Errno::NOSYS)
    ));
    let ordinary = fs::File::options()
        .write(true)
        .open(Path::new(RUNTIME).join(NOTE))?;
    ensure!(ftruncate(&ordinary, size).is_err());
    ensure!(fs::read(Path::new(RUNTIME).join(NOTE))? == b"read");
    let name = c"/gtk-bitmap";
    let flags = libc::O_CREAT | libc::O_EXCL | libc::O_RDWR | libc::O_CLOEXEC;
    // SAFETY: valid fixed name and file mode, no inherited descriptors.
    let fd = unsafe { libc::shm_open(name.as_ptr(), flags, 0o600) };
    if fd < 0 {
        return Err(io::Error::last_os_error()).context("Create private GTK buffer");
    }
    // SAFETY: the successful open returned a new descriptor.
    let file = unsafe { OwnedFd::from_raw_fd(fd) };
    let info = fstat(&file)?;
    ensure!(info.st_dev == fs::metadata(RUNTIME)?.dev() && info.st_nlink == 1);
    ensure!(ftruncate(&file, size).is_err() && fstat(&file)?.st_size == 0);
    // SAFETY: the same live C string used at creation.
    if unsafe { libc::shm_unlink(name.as_ptr()) } != 0 {
        return Err(io::Error::last_os_error()).context("Unlink private GTK buffer");
    }
    ensure!(fstat(&file)?.st_nlink == 0);
    ftruncate(&file, size).context("Size private GTK buffer")?;
    Ok(file)
}

// Only the ordinary display launch gets an app-owned drawing buffer.
// No file in Home, device, or screenshot of the desktop is involved.
fn draw() -> Result<()> {
    use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, ftruncate, memfd_create};
    use std::os::fd::AsRawFd;

    const WIDTH: i32 = 64;
    const HEIGHT: i32 = 40;
    const SIZE: usize = (WIDTH * HEIGHT * 4) as usize;
    let flags = MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING | MemfdFlags::NOEXEC_SEAL;
    let memory = memfd_create("display", flags).context("Create private buffer")?;
    ftruncate(&memory, SIZE as u64).context("Size private buffer")?;
    fcntl_add_seals(&memory, SealFlags::SHRINK | SealFlags::GROW).context("Fix buffer size")?;
    let gtk = gtk_buffer(SIZE as u64)?;
    for memory in [&memory, &gtk] {
        // SAFETY: the new mapping has a fixed size and is still private to
        // this worker. No reference outlives munmap. Never run any of its data.
        unsafe {
            let map = |prot| {
                libc::mmap(
                    std::ptr::null_mut(),
                    SIZE,
                    prot,
                    libc::MAP_SHARED,
                    memory.as_raw_fd(),
                    0,
                )
            };
            let address = map(libc::PROT_READ | libc::PROT_WRITE);
            if address == libc::MAP_FAILED {
                return Err(io::Error::last_os_error()).context("Map private buffer");
            }
            let pixels = std::slice::from_raw_parts_mut(address.cast::<u32>(), SIZE / 4);
            for row in pixels.chunks_exact_mut(WIDTH as usize) {
                let (left, right) = row.split_at_mut(WIDTH as usize / 2);
                left.fill(0xff00_0000);
                right.fill(0xffff_ffff);
            }
            ensure!(libc::munmap(address, SIZE) == 0);
            ensure!(map(libc::PROT_READ | libc::PROT_EXEC) == libc::MAP_FAILED);
            ensure!(matches!(
                io::Error::last_os_error().raw_os_error(),
                Some(libc::EPERM | libc::EACCES)
            ));
        }
    }
    let connection = wayland_client::Connection::connect_to_env()?;
    crate::window::Window::show(connection, true, Some((memory.as_fd(), WIDTH, HEIGHT)))?;
    Ok(())
}

fn settings(home: &Path, config: &Path, visit: &str) -> Result<()> {
    let folder = config.join("editor");
    let menu = folder.join("menu.conf");
    if visit == "save" {
        fs::create_dir(&folder)?;
        fs::write(&menu, "old")?;
        let scratch = folder.join("scratch");
        fs::create_dir(&scratch)?;
        let staged = scratch.join("menu.tmp");
        fs::write(&staged, "new")?;
        let replacement = fs::metadata(&staged)?.ino();
        fs::rename(&staged, &menu)?;
        ensure!(fs::metadata(&menu)?.ino() == replacement);
        fs::write(&staged, "abandoned")?;
        fs::remove_file(&staged)?;
        fs::remove_dir(&scratch)?;
    }
    // Both sides belong to the same guest account and filesystem. Only
    // the app's own config directory allows changes.
    let owner = home.join(".config/owner");
    for result in [
        fs::create_dir(home.join(".config/editor")),
        fs::rename(&owner, folder.join("outside")),
        fs::rename(&menu, home.join(".config/menu.conf")),
        fs::remove_file(&owner),
    ] {
        ensure!(result.is_err_and(|e| e.raw_os_error() == Some(libc::EACCES)));
    }
    ensure!(fs::read(menu)? == b"new");
    Ok(())
}

fn profile(app: &str, visit: &str) -> Result<()> {
    let home = std::env::current_dir()?;
    ensure!(home == Path::new(&std::env::var_os("HOME").unwrap_or_default()));
    outside(&home)?;
    let machine = fs::read(MACHINE)?;
    ensure!(machine.len() == 32 && machine.iter().all(u8::is_ascii_hexdigit));
    for (key, _) in ROOTS {
        let root = std::env::var_os(key).context("Missing XDG folder")?;
        let root = Path::new(&root);
        let file = root.join("session");
        if key == "XDG_CONFIG_HOME" {
            ensure!(file == session(&home, app));
            settings(&home, root, visit).context("Save private settings")?;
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
