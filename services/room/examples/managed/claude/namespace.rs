//! A notification is a rendezvous, never a trusted pathname. The BPF
//! file hooks decide the actual open independently at every step.
use super::*;
use doma_protected::projects::{ZYGOTE_FLAGS, Zygote};
use doma_room::programs::listener::{Held, Listener};
use rustix::process::Pid;
use std::sync::Arc;
use tokio::sync::mpsc::{Receiver, channel};

mod setup;

type Requests = Option<Receiver<io::Result<Option<Held>>>>;

async fn next(queue: &mut Requests) -> Result<Held> {
    let Some(receiver) = queue else {
        return std::future::pending().await;
    };
    match receiver
        .recv()
        .await
        .context("Lost the seccomp listener")??
    {
        Some(request) => Ok(request),
        None => {
            // All filtered tasks are gone. A pidfd becoming readable can
            // cancel this wait. Remember EOF across the next select so a
            // clean shutdown cannot be mistaken for a broken listener.
            *queue = None;
            std::future::pending().await
        }
    }
}

#[tokio::test]
async fn normal_listener_eof_survives_a_cancelled_pidfd_wait() {
    let (send, recv) = channel(1);
    let mut queue = Some(recv);
    send.send(Ok(None)).await.unwrap();
    drop(send);
    for _ in 0..2 {
        tokio::select! {
            biased;
            event = next(&mut queue) => panic!("Unexpected listener event: {event:?}"),
            () = std::future::ready(()) => {}
        }
    }
    let (send, recv) = channel(1);
    drop(send);
    assert!(next(&mut Some(recv)).await.is_err());
}

fn helper(request: &Held, parent: i32) -> Result<bool> {
    let pid = request.pid;
    let dir = Path::new("/proc").join(pid.to_string());
    if pid == parent as u32
        || fs::metadata(dir.join("ns/user"))?.ino() == fs::metadata("/proc/self/ns/user")?.ino()
    {
        return Ok(false);
    }
    let status = fs::read_to_string(dir.join("status"))?;
    let number = |key: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|s| s.trim().parse::<u32>().ok())
    };
    Ok(number("PPid:") == Some(parent as u32)
        && number("Tgid:") == Some(pid)
        && number("Threads:") == Some(1))
}

fn answer(listener: &Listener, req: Held, allow: bool) {
    listener.answer(req.id, (!allow).then_some(libc::EPERM));
}

fn exiting(req: Held) -> bool {
    matches!(
        req.syscall as libc::c_long,
        libc::SYS_exit | libc::SYS_exit_group
    )
}

fn exec(req: Held) -> bool {
    matches!(
        req.syscall as libc::c_long,
        libc::SYS_execve | libc::SYS_execveat
    )
}

fn ordinary(req: Held) -> bool {
    exiting(req) || exec(req) || req.syscall == libc::SYS_openat as u32
}

// The original descriptor-based exec must run before the loader can
// reach fanotify. Every later exec passes the same independent file hook.
pub(super) async fn initial(fd: OwnedFd, parent: &OwnedFd, who: &Identity) -> Result<i32> {
    let listener = Arc::new(Listener::new(fd));
    let pin = fs::read_to_string(format!("/proc/self/fdinfo/{}", parent.as_raw_fd()))?;
    // seccompiler reasserts no_new_privs before loading each of the two
    // independent filters. The launcher's trusted stub still owns the task.
    for _ in 0..3 {
        let wait = listener.clone();
        let req = tokio::task::spawn_blocking(move || wait.next())
            .await??
            .context("Lost initial exec")?;
        ensure!(pin.lines().any(|line| {
            line.strip_prefix("Pid:")
                .is_some_and(|n| n.trim() == req.pid.to_string())
        }));
        ensure!(registered(parent.as_fd())?.as_ref() == Some(who) && listener.waits(req.id));
        if setup::no_new_privileges(&req) {
            answer(&listener, req, true);
            continue;
        }
        ensure!(
            req.syscall == libc::SYS_execveat as u32 && req.args[4] == libc::AT_EMPTY_PATH as u64
        );
        answer(&listener, req, true);
        return Ok(req.pid as i32);
    }
    anyhow::bail!("Missing initial exec")
}

pub(super) async fn serve(
    broker: &Broker,
    fd: OwnedFd,
    parent: i32,
    original: &OwnedFd,
) -> Result<()> {
    let listener = Arc::new(Listener::new(fd));
    let wait = listener.clone();
    let (send, recv) = channel(1);
    let mut queue = Some(recv);
    // The launcher's deadline and group shutdown release the kernel wait.
    tokio::task::spawn_blocking(move || {
        loop {
            let result = wait.next();
            let ended = !matches!(result, Ok(Some(_)));
            if send.blocking_send(result).is_err() || ended {
                break;
            }
        }
    });
    let (child, initial) = loop {
        let req = next(&mut queue).await?;
        let open = req.syscall == libc::SYS_openat as u32;
        if open
            && req.args[2] & libc::O_ACCMODE as u64 == libc::O_WRONLY as u64
            && listener
                .inspect(req.id, || helper(&req, parent))
                .transpose()?
                .unwrap_or(false)
        {
            let task = Pid::from_raw(req.pid as i32).context("Invalid probe PID")?;
            let child = pidfd_open(task, PidfdFlags::empty())?;
            ensure!(
                listener.waits(req.id),
                "The probe exited before identification"
            );
            break (child, req);
        }
        // Continues only the ordinary open path without adding a file grant.
        answer(&listener, req, ordinary(req));
    };
    // SAFETY: the pidfd stays owned by AsyncFd until deregistration.
    let child = unsafe { AsyncFd::register(child)? };
    let pid = initial.pid;
    let mut probe = broker.map_probe(child.get_ref().as_fd())?;
    ensure!(listener.waits(initial.id));
    println!("The verified namespace child reached its first write-only open.");
    answer(&listener, initial, true);
    let mut dropping = false;
    let mut armed = false;
    let mut token = None;
    loop {
        let req = tokio::select! {
            biased;
            _ = child.readable() => break,
            req = next(&mut queue) => req?,
        };
        if req.pid == pid && armed && exiting(req) && req.args[0] == 0 {
            ensure!(
                registered(child.get_ref().as_fd())?.as_ref() == Some(broker.group().identity())
            );
            ensure!(registered(original.as_fd())?.as_ref() == Some(broker.group().identity()));
            token = Some(probe.completed(original.as_fd())?);
            ensure!(listener.waits(req.id));
            println!("The verified probe entered its second user namespace.");
            answer(&listener, req, true);
            continue;
        }
        if ordinary(req) {
            answer(&listener, req, true);
            continue;
        }
        if req.pid != pid || armed || !listener.waits(req.id) {
            answer(&listener, req, false);
            continue;
        }
        ensure!(registered(child.get_ref().as_fd())?.as_ref() == Some(broker.group().identity()));
        if req.syscall == libc::SYS_capset as u32 && !dropping {
            // Linux capset can only affect this thread. Its result and the
            // actual maps are checked independently at unshare below.
            dropping = true;
            answer(&listener, req, true);
        } else if req.syscall == libc::SYS_capget as u32 && dropping {
            // BPF checks the real target, never the header's PID in memory.
            answer(&listener, req, true);
        } else if req.syscall == libc::SYS_unshare as u32
            && req.args[0] == libc::CLONE_NEWUSER as u64
            && dropping
        {
            probe
                .after_drop()
                .context("Check the signed child's maps and capabilities")?;
            ensure!(listener.waits(req.id));
            armed = true;
            println!("Both exact ID maps and the capability drop were verified. Map access ended.");
            answer(&listener, req, true);
        } else {
            answer(&listener, req, false);
        }
    }
    drop(probe);
    if let Some(mut token) = token {
        loop {
            let req = next(&mut queue).await?;
            if req.syscall == libc::SYS_clone as u32
                && req.pid == parent as u32
                && req.args[0] == ZYGOTE_FLAGS as u64
            {
                ensure!(registered(original.as_fd())?.as_ref() == Some(broker.group().identity()));
                ensure!(listener.waits(req.id));
                token.arm(req.pid)?;
                ensure!(listener.waits(req.id));
                answer(&listener, req, true);
                break;
            }
            answer(&listener, req, ordinary(req));
        }
        renderer(broker, &listener, &mut queue, parent, token).await?;
    }
    loop {
        let req = next(&mut queue).await?;
        answer(&listener, req, ordinary(req));
    }
}

async fn renderer(
    broker: &Broker,
    listener: &Listener,
    queue: &mut Requests,
    parent: i32,
    token: Zygote<'_>,
) -> Result<()> {
    let (child, initial) = loop {
        let req = next(queue).await?;
        if ordinary(req)
            && listener
                .inspect(req.id, || helper(&req, parent))
                .transpose()?
                .unwrap_or(false)
        {
            let task = Pid::from_raw(req.pid as i32).context("Invalid zygote PID")?;
            let child = pidfd_open(task, PidfdFlags::empty())?;
            ensure!(listener.waits(req.id));
            if exec(req) || exiting(req) {
                // The isolated task cannot enter another image before it
                // has installed its own maps. An exit needs no map access.
                answer(listener, req, exiting(req));
                return Ok(());
            }
            break (child, req);
        }
        answer(listener, req, ordinary(req));
    };
    // SAFETY: AsyncFd owns the pidfd until the map rules have been removed.
    let pin = unsafe { AsyncFd::register(child)? };
    let maps = broker.zygote_maps(pin.get_ref().as_fd(), token)?;
    ensure!(listener.waits(initial.id));
    println!(
        "The isolated child is PID 1 with separate user and network namespaces and the original outer credentials and group."
    );
    answer(listener, initial, true);
    let mut setup = setup::Remap::default();
    loop {
        let req = tokio::select! {
            biased;
            _ = pin.readable() => return Ok(()),
            req = next(queue) => req?,
        };
        if req.pid == initial.pid && setup::requested(&req) {
            let allow = listener
                .inspect(req.id, || -> Result<bool> {
                    ensure!(
                        registered(pin.get_ref().as_fd())?.as_ref()
                            == Some(broker.group().identity())
                    );
                    ensure!(helper(&req, parent)?);
                    setup.allow(&req, pin.get_ref(), &maps)
                })
                .transpose()?
                .unwrap_or(false);
            answer(listener, req, allow);
            continue;
        }
        if req.pid == initial.pid && (exec(req) || exiting(req)) {
            if exec(req) {
                ensure!(listener.waits(req.id));
                ensure!(
                    registered(pin.get_ref().as_fd())?.as_ref() == Some(broker.group().identity())
                );
                ensure!(
                    setup.ready(pin.get_ref(), &maps)?,
                    "Unverified standard input"
                );
                let anchor = maps
                    .before_exec()
                    .context("End the isolated child's map access before exec")?;
                ensure!(listener.waits(req.id));
                println!(
                    "The isolated child set both exact ID maps and lost map access before exec."
                );
                answer(listener, req, true);
                // Keep the anchor only for this image in the original
                // isolated thread. A second exec gets no inherited grant.
                loop {
                    let req = tokio::select! {
                        biased;
                        _ = pin.readable() => return Ok(()),
                        req = next(queue) => req?,
                    };
                    if req.pid == initial.pid && (exec(req) || exiting(req)) {
                        drop(anchor);
                        answer(listener, req, true);
                        return Ok(());
                    }
                    answer(listener, req, ordinary(req));
                }
            } else {
                drop(maps);
            }
            answer(listener, req, true);
            return Ok(());
        }
        answer(listener, req, ordinary(req));
    }
}
