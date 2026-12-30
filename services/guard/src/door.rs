//! The socket for hooks that run as root, see [`doma_guard::root`]. Only root can open it. Who asks is the process itself, and the
//! kernel says which one that is.

use crate::guard::Guard;
use doma_guard::Kind;
use doma_guard::root::{AT_ONCE, LONGEST, Request, Step, free};
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

/// The socket that systemd has opened, or a new one at this place.
pub fn open(place: &Path) -> io::Result<UnixListener> {
    let _ = std::fs::remove_file(place);
    // Nobody else gets in between the two lines, because its folder belongs to root alone.
    let listener = UnixListener::bind(place)?;
    std::fs::set_permissions(place, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Answers for as long as this service runs. `askers` are the users who may ask, which is root alone outside of tests.
pub async fn serve(listener: UnixListener, guard: Arc<Guard>, askers: Vec<u32>) {
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let is_asker = stream
                    .peer_cred()
                    .is_ok_and(|peer| askers.contains(&peer.uid()));
                if !is_asker {
                    tracing::warn!("Somebody who isn't root was at the door");
                    continue;
                }
                let guard = guard.clone();
                tokio::spawn(async move {
                    if let Err(error) = answer(stream, &guard).await {
                        tracing::warn!("A question about root wasn't answered: {error}");
                    }
                });
            }
            Err(error) => {
                // Too many files are open. The next one that closes makes room.
                tracing::error!("Nobody can ask at the door: {error}");
                tokio::time::sleep(AT_ONCE).await;
            }
        }
    }
}

/// The process at the other end, held by the kernel since it has connected.
fn peer(stream: &UnixStream) -> io::Result<OwnedFd> {
    let mut held: libc::c_int = -1;
    let mut size = size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: the kernel writes one number, into the place for one.
    let done = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERPIDFD,
            (&raw mut held).cast(),
            &raw mut size,
        )
    };
    if done != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the kernel has just made it, for nobody else.
    Ok(unsafe { OwnedFd::from_raw_fd(held) })
}

async fn answer(mut stream: UnixStream, guard: &Guard) -> io::Result<()> {
    let who = peer(&stream)?;
    let mut line = Vec::new();
    {
        let mut words = BufReader::new((&mut stream).take(LONGEST));
        let read = words.read_until(b'\n', &mut line);
        let read = tokio::time::timeout(AT_ONCE, read).await;
        read.map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
    }
    let request: Request = serde_json::from_slice(&line)?;
    let gone = || io::Error::other("whoever asked has ended");
    let chain = guard.reader.of_pidfd(who.as_fd()).ok_or_else(gone)?;
    let is_free = request.free.or_else(|| free(&chain)).is_some();
    let is_allowed = || guard.grants.covers(Kind::Root, "", &chain).is_some();
    let asks = !is_free && !is_allowed();
    say(&mut stream, &Step::Heard { asks }).await?;
    let (mut read, mut write) = stream.into_split();
    let verdict = tokio::select! {
        verdict = guard.root(&request, &chain, who, || {}) => verdict,
        // It says nothing more, so this is its end: somebody has pressed Ctrl+C.
        _ = read.read_u8() => return Ok(()),
    };
    let mut line = serde_json::to_vec(&Step::Over(verdict))?;
    line.push(b'\n');
    write.write_all(&line).await
}

async fn say(stream: &mut UnixStream, step: &Step) -> io::Result<()> {
    let mut line = serde_json::to_vec(step)?;
    line.push(b'\n');
    stream.write_all(&line).await
}
