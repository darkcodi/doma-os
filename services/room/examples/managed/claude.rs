//! Only the disposable managed guest with the exact public, signed package.
//! Hold the loader's first access to the bundled codec before Electron's main.
#[cfg(target_arch = "x86_64")]
mod denied_clone;
#[cfg(feature = "nested-proof")]
mod namespace;

use super::{
    Fixture, display,
    kernel::{OWNER, QUEUE},
    profile,
};
use anyhow::{Context, Result, ensure};
use doma_launch_proof::{Identity, group::Group, launch::Verified, registered};
use doma_permissions::{Kind, Level};
use doma_room::managed::{Broker, End};
use doma_room_net::shared::Queue;
use rustix::process::{PidfdFlags, WaitId, WaitIdOptions, getpid, pidfd_open, waitid};
use std::{
    ffi::CString,
    fs::{self, File},
    io,
    os::{
        fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
        unix::fs::{MetadataExt, PermissionsExt},
    },
    path::Path,
    time::Duration,
};
use tokio::{io::unix::AsyncFd, time::timeout};

use doma_launch_proof::launch::SIGNED_GUEST_APP as APP;
const NAME: &str = "claude-desktop";
const VERSION: &str = "20.12914.0";

pub async fn prove() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o711))?;
    let home = root.path().join("home");
    fs::rename("/opt/proof/home", &home)?;
    let fixture = Fixture::new(root.path()).await?;
    let original = profile::Original::prepare(&home, APP)?;
    let start = fixture.start(APP, Level::No).await?;
    ensure!(
        Kind::ALL
            .into_iter()
            .all(|kind| start.app.level(kind) == Level::No)
    );
    let group = Group::create(1, &start.app, OWNER)?;
    let live = fixture.live(group.identity(), start).await?;
    let (mut compositor, live) = display::start(&root.path().join("display"), &group, live).await?;
    let portal = pidfd_open(getpid(), PidfdFlags::empty())?;
    let broker = Broker::install(group, portal, home.clone())?;
    let runtime = fs::read_to_string("/work/claude")?;
    let image = broker
        .downloaded(NAME, VERSION, OWNER, Path::new(&runtime))
        .context("Verify and unpack the signed package")?;
    let file = image.for_app(APP)?;
    let path = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    let folder = path.parent().context("Missing package directory")?;
    let archive = folder.join("resources/app.asar");
    let codec = folder.join("libffmpeg.so");
    for path in [folder, &path, &codec, &archive] {
        ensure!(doma_launch_proof::protected(path)?.mode() & 0o222 == 0);
    }
    println!("Verified {NAME} {VERSION}, its immutable image, resources and runtime.");
    let queue = Queue::bind(QUEUE).await?;
    let mut child = None;
    let work = async {
        let watch = watch(&codec)?;
        let (exit, _status, startup) = broker
            .launch_signed_check(&live, image, OWNER)
            .await
            .context("Start the verified XDG app on the private display")?;
        // SAFETY: AsyncFd owns this pidfd until the child is reaped.
        let exit = child.insert(unsafe { AsyncFd::register(exit)? });
        #[cfg(feature = "nested-proof")]
        let original = namespace::initial(
            startup.listener()?.try_clone()?,
            exit.get_ref(),
            broker.group().identity(),
        )
        .await?;
        // Bare read-only opens may already occur in the ELF loader.
        #[cfg(feature = "nested-proof")]
        let mut controls = Box::pin(namespace::serve(
            &broker,
            startup.listener()?.try_clone()?,
            original,
            exit.get_ref(),
        ));
        #[cfg(not(feature = "nested-proof"))]
        let mut controls = Box::pin(std::future::pending::<Result<()>>());
        tokio::select! {
            _ = exit.readable() => anyhow::bail!("The signed app exited before opening its bundled codec."),
            ready = watch.readable() => ready?.retain_ready(),
            result = &mut controls => {
                result?;
                anyhow::bail!("The namespace broker ended before the loader check.");
            }
        }
        let pid = check_loader(
            &watch,
            exit.get_ref(),
            broker.group().identity(),
            image,
            &home,
            &runtime,
        )?;
        println!(
            "The signed image entered its ELF loader as the registered user with XDG, seccomp and a private /lib64."
        );
        // The optional sample is separate from the syscall numbers and results.
        let tracing = Path::new("/sys/kernel/tracing");
        let trace = &tracing.join("events/raw_syscalls/sys_exit");
        #[cfg(target_arch = "x86_64")]
        let denied = denied_clone::Sample::watch(trace, pid).ok();
        // This is a fresh tracefs in a disposable guest. Follow only tasks
        // started by the verified thread after the loader is released.
        fs::write(tracing.join("set_event_pid"), pid.to_string())?;
        fs::write(tracing.join("options/event-fork"), "1")?;
        fs::write(
            trace.join("filter"),
            format!(
                "ret == -1 || ret == -13 || ((id == {} || id == {} || id == {} || id == {} || id == {}) && ret == 0) || (id == {} && ret == -{}) || ((id == {} || id == {}) && ret > 0) || id == {} || id == {} || id == {}",
                libc::SYS_pipe2,
                libc::SYS_socketpair,
                libc::SYS_setsockopt,
                libc::SYS_capset,
                libc::SYS_unshare,
                libc::SYS_clone3,
                libc::ENOSYS,
                libc::SYS_clone,
                libc::SYS_sendmsg,
                libc::SYS_recvmsg,
                libc::SYS_execve,
                libc::SYS_execveat
            ),
        )?;
        fs::write(trace.join("enable"), "1")?;
        // Closing the last listener releases the loader. The BPF file rules
        // still decide whether the access succeeds.
        drop(watch);
        let exited = tokio::select! {
            result = timeout(Duration::from_secs(3), exit.readable()) => result,
            result = &mut controls => {
                result?;
                anyhow::bail!("The namespace broker ended before its launch.");
            }
        };
        drop(controls);
        fs::write(trace.join("enable"), "0")?;
        #[cfg(target_arch = "x86_64")]
        if let Some(flags) = denied.and_then(|sample| sample.flags()) {
            println!("First clone refused with EPERM used flags {flags:#x}.");
        }
        if let Some(diagnostic) = startup.diagnostic()? {
            println!("Startup diagnostic from the app: {diagnostic}.");
        }
        for (thread, number, result) in last_calls(&fs::read_to_string(tracing.join("trace"))?) {
            let task = if thread == pid { "main" } else { "helper" };
            println!("Signed {task} syscall: NR {number} = {result}");
        }
        if let Ok(ready) = exited {
            ready?.retain_ready();
            println!("The process exited during startup.");
        } else {
            println!("The process was still running at the observation deadline.");
        }
        Ok(())
    };
    let deny = |_: String| async { Err(io::ErrorKind::PermissionDenied.into()) };
    let result = broker.run(&live, queue, deny, work).await;
    if let Some(exit) = child {
        exit.readable().await?.retain_ready();
        let status = waitid(WaitId::PidFd(exit.get_ref().as_fd()), WaitIdOptions::EXITED)?;
        println!("Claude Desktop status after the identity check: {status:?}");
    }
    broker.finish()?;
    compositor.kill().await?;
    original.unchanged(&home, APP)?;
    ensure!(result? == End::Finished);
    Ok(())
}

// Discard task names and all other text. Read backwards so early probes
// cannot crowd the last failure out of the bounded report.
fn last_calls(trace: &str) -> Vec<(i32, libc::c_long, i32)> {
    let mut calls: Vec<_> = trace
        .lines()
        .rev()
        .filter_map(|s| {
            let (prefix, event) = s.rsplit_once("sys_exit: NR ")?;
            let (task, _) = prefix.rsplit_once('[')?;
            let (_, pid) = task.trim_end().rsplit_once('-')?;
            let (number, result) = event.split_once(" = ")?;
            Some((
                pid.parse().ok()?,
                number.parse().ok()?,
                result.parse().ok()?,
            ))
        })
        .take(20)
        .collect();
    calls.reverse();
    calls
}

#[test]
fn only_the_last_twenty_numeric_results_leave_the_trace() {
    let mut trace = "secret-name-123   [000] ... 0.1: sys_exit: NR 46 = 7\n".repeat(20);
    trace.push_str("worker-234 [001] ... 0.2: sys_exit: NR 47 = -1\n");
    trace.push_str("worker-234 [001] ... 0.3: sys_exit: NR 12 = 3 extra text\n");
    let got = last_calls(&trace);
    assert_eq!(got.len(), 20);
    assert_eq!(got[0], (123, 46, 7));
    assert_eq!(got[19], (234, 47, -1));
}

fn watch(path: &Path) -> Result<AsyncFd<OwnedFd>> {
    let path = CString::new(path.as_os_str().as_encoded_bytes())?;
    let flags = libc::FAN_CLOEXEC | libc::FAN_NONBLOCK | libc::FAN_CLASS_CONTENT;
    // SAFETY: No pointers. Success returns a new, owned descriptor.
    let fd = unsafe { libc::fanotify_init(flags, (libc::O_RDONLY | libc::O_CLOEXEC) as _) };
    if fd < 0 {
        return Err(io::Error::last_os_error().into());
    }
    // SAFETY: The new descriptor has exactly one owner and never moves out of AsyncFd.
    let queue = unsafe { AsyncFd::register(OwnedFd::from_raw_fd(fd))? };
    // SAFETY: The descriptor and terminated path are valid for the call.
    if unsafe {
        libc::fanotify_mark(
            fd,
            libc::FAN_MARK_ADD,
            libc::FAN_OPEN_PERM,
            libc::AT_FDCWD,
            path.as_ptr(),
        )
    } != 0
    {
        return Err(io::Error::last_os_error().into());
    }
    Ok(queue)
}

fn check_loader(
    watch: &AsyncFd<OwnedFd>,
    child: &OwnedFd,
    who: &Identity,
    image: &Verified,
    home: &Path,
    runtime: &str,
) -> Result<i32> {
    let mut event = [0; size_of::<libc::fanotify_event_metadata>()];
    ensure!(rustix::io::read(watch.get_ref(), &mut event)? == event.len());
    // SAFETY: One complete metadata record, consisting only of integers.
    let event = unsafe {
        event
            .as_ptr()
            .cast::<libc::fanotify_event_metadata>()
            .read_unaligned()
    };
    ensure!(event.fd >= 0);
    // SAFETY: A permission event supplies a new descriptor to this listener.
    let _codec = unsafe { File::from_raw_fd(event.fd) };
    ensure!(event.mask == libc::FAN_OPEN_PERM && event.pid > 0);
    let pid = event.pid;
    let pin = fs::read_to_string(format!("/proc/self/fdinfo/{}", child.as_raw_fd()))?;
    ensure!(pin.lines().any(|s| {
        s.strip_prefix("Pid:")
            .is_some_and(|s| s.trim() == pid.to_string())
    }));
    ensure!(registered(child.as_fd())?.as_ref() == Some(who));
    let proc = Path::new("/proc").join(pid.to_string());
    let same = |a: fs::Metadata, b: fs::Metadata| (a.dev(), a.ino()) == (b.dev(), b.ino());
    ensure!(same(
        image.for_app(APP)?.metadata()?,
        fs::metadata(proc.join("exe"))?
    ));
    ensure!(same(
        fs::metadata(format!("{runtime}/usr/lib64"))?,
        fs::metadata(proc.join("root/lib64"))?
    ));
    let status = fs::read_to_string(proc.join("status"))?;
    ensure!(status.lines().any(|s| s.trim() == "Groups:"));
    ensure!(status.lines().any(|s| s == "Seccomp:\t2"));
    ensure!(status.lines().any(|s| s == "NoNewPrivs:\t1"));
    let env = fs::read(proc.join("environ"))?;
    profile::check_environment(&env, home, APP)?;
    ensure!(registered(child.as_fd())?.as_ref() == Some(who));
    Ok(pid)
}
