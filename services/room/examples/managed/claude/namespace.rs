//! A notification is a rendezvous, never a trusted pathname. The BPF
//! file hooks decide the actual open independently at every step.
use super::*;
use doma_room::programs::listener::{Held, Listener};
use rustix::process::Pid;
use std::sync::Arc;
use tokio::sync::mpsc::{Receiver, channel};

async fn next(queue: &mut Receiver<io::Result<Option<Held>>>) -> Result<Held> {
    match queue.recv().await.context("Lost the seccomp listener")?? {
        Some(request) => Ok(request),
        None => std::future::pending().await,
    }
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

pub(super) async fn serve(broker: &Broker, fd: OwnedFd, parent: i32) -> Result<()> {
    let listener = Arc::new(Listener::new(fd));
    let wait = listener.clone();
    let (send, mut queue) = channel(1);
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
        answer(&listener, req, open);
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
    loop {
        let req = tokio::select! {
            biased;
            _ = child.readable() => break,
            req = next(&mut queue) => req?,
        };
        if req.syscall == libc::SYS_openat as u32 {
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
    loop {
        let req = next(&mut queue).await?;
        answer(&listener, req, req.syscall == libc::SYS_openat as u32);
    }
}
