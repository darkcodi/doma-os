//! Which connections belong to services of Doma. [`doma_guard::proof`] says why they have to prove it. Everybody of this computer can knock
//! here, so nothing counts but what the kernel says.

use crate::guard::Guard;
use doma_guard::proof::{Connection, HELLO, LONGEST, PATIENCE, YES};
use doma_who::{Chain, Reader};
use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg, sockopt::set_socket_passcred,
};
use std::collections::HashMap;
use std::io::{self, IoSliceMut, Read, Write};
use std::mem::MaybeUninit;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::net::UnixListener;
use tokio::sync::Semaphore;

/// So many can knock at the same time. The others wait outside.
const AT_ONCE: usize = 8;

type Key = (i32, u64);

/// Whose each connection is.
#[derive(Default)]
pub struct Proofs(Mutex<HashMap<Connection, Key>>);

impl Proofs {
    fn add(&self, reader: &Reader, connection: Connection, key: Key) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, (pid, start)| reader.is_there((*pid, *start)));
        all.insert(connection, key);
    }

    /// Whether a service of Doma has proven that this connection is its own, and still runs.
    pub fn has(&self, reader: &Reader, connection: &Connection) -> bool {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.get(connection)
            .is_some_and(|(pid, start)| reader.is_there((*pid, *start)))
    }
}

pub fn open(place: &Path) -> io::Result<UnixListener> {
    let _ = std::fs::remove_file(place);
    let listener = UnixListener::bind(place)?;
    std::fs::set_permissions(place, std::fs::Permissions::from_mode(0o666))?;
    Ok(listener)
}

/// Listens for as long as this service runs.
pub async fn serve(listener: UnixListener, guard: Arc<Guard>) {
    let places = Arc::new(Semaphore::new(AT_ONCE));
    loop {
        let Ok(place) = places.clone().acquire_owned().await else {
            return;
        };
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream.into_std(),
            Err(error) => {
                tracing::error!("Nobody can prove anything: {error}");
                tokio::time::sleep(PATIENCE).await;
                continue;
            }
        };
        let guard = guard.clone();
        tokio::task::spawn_blocking(move || {
            let _place = place;
            // The window of Doma Keys lets nobody look into it. So the profile service can't see whose it is, and asks here, too.
            let is_service =
                |chain: &Chain| chain.service_of_doma().is_some() || chain.part_of_doma().is_some();
            let done = stream.and_then(|stream| {
                hear(stream, &guard.reader, is_service, |connection, key| {
                    guard.proofs.add(&guard.reader, connection, key);
                })
            });
            if let Err(error) = done {
                tracing::info!("A connection wasn't proven: {error}");
            }
        });
    }
}

/// Hears one of them out, and calls `believe` with what is proven then.
fn hear(
    mut stream: UnixStream,
    reader: &Reader,
    is_service: impl Fn(&Chain) -> bool,
    believe: impl FnOnce(Connection, Key),
) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    set_socket_passcred(&stream, true)?;
    // Not before that, or the first message would have no sender.
    writeln!(stream, "{HELLO}")?;
    let (line, pid) = message(&stream)?;
    let connection: Connection = serde_json::from_str(&line)?;
    let no = |why: &str| Err(io::Error::other(why.to_owned()));
    let Some(chain) = reader.of_pid(pid) else {
        return no("whoever wanted to has ended");
    };
    if !is_service(&chain) {
        return no("it is no service of Doma");
    }
    // Now it is the real one. What it was before can't answer any more.
    let mut number = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut number)?;
    let number: String = number.iter().map(|byte| format!("{byte:02x}")).collect();
    writeln!(stream, "{number}")?;
    let (answer, by) = message(&stream)?;
    let key = chain.first().key();
    if answer != number || by != pid || !reader.is_there(key) {
        return no("somebody else has answered");
    }
    // It has to count before the service goes on.
    believe(connection, key);
    writeln!(stream, "{YES}")
}

/// One line, and the process that has sent all of it.
fn message(stream: &UnixStream) -> io::Result<(String, i32)> {
    let mut line = Vec::new();
    let mut sender = None;
    loop {
        let mut some = [0u8; LONGEST];
        let mut space =
            [MaybeUninit::uninit(); rustix::cmsg_space!(ScmCredentials(1), ScmRights(4))];
        let mut beside = RecvAncillaryBuffer::new(&mut space);
        let mut into = [IoSliceMut::new(&mut some)];
        let read = recvmsg(stream, &mut into, &mut beside, RecvFlags::CMSG_CLOEXEC)?.bytes;
        let by = beside.drain().find_map(|message| match message {
            RecvAncillaryMessage::ScmCredentials(by) => Some(by.pid.as_raw_nonzero().get()),
            _ => None,
        });
        if read == 0 || by.is_none() || sender.is_some_and(|sender| Some(sender) != by) {
            return Err(io::Error::other("nobody says who has sent this"));
        }
        sender = by;
        line.extend_from_slice(&some[..read]);
        if line.len() > LONGEST {
            return Err(io::Error::other("this is too long"));
        }
        if let Some((b'\n', text)) = line.split_last() {
            let text = String::from_utf8(text.to_vec()).map_err(io::Error::other)?;
            return Ok((text, sender.unwrap_or_default()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_guard::proof::{Bus, say};
    use std::io::{BufRead, BufReader};
    use std::os::fd::OwnedFd;
    use std::process::{Command, Stdio};

    fn own() -> Connection {
        Connection {
            bus: Bus::System,
            name: ":1.57".into(),
        }
    }

    /// What the guard believes after somebody has knocked like this.
    fn after(is_service: bool, knock: impl FnOnce(&Path) + Send + 'static) -> Option<Key> {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().join("proof.sock");
        let listener = std::os::unix::net::UnixListener::bind(&place).unwrap();
        let knocks = std::thread::spawn(move || knock(&place));
        let reader = Reader::default();
        let proofs = Proofs::default();
        let (stream, _) = listener.accept().unwrap();
        let mut whose = None;
        let _ = hear(
            stream,
            &reader,
            |_| is_service,
            |connection, key| {
                proofs.add(&reader, connection, key);
                whose = Some(key);
            },
        );
        knocks.join().unwrap();
        assert_eq!(proofs.has(&reader, &own()), whose.is_some());
        let other = Connection {
            bus: Bus::Session,
            ..own()
        };
        assert!(
            !proofs.has(&reader, &other),
            "each bus has names of its own"
        );
        whose
    }

    #[test]
    fn a_service_proves_which_connection_is_its_own() {
        let whose = after(true, |place| assert!(say(place, &own()).unwrap()));
        assert_eq!(
            whose.map(|(pid, _)| pid),
            i32::try_from(std::process::id()).ok()
        );
        let whose = after(false, |place| {
            assert!(!say(place, &own()).is_ok_and(|believed| believed));
        });
        assert_eq!(whose, None);
    }

    /// It opens the connection, lets another process have it, and turns into the real service. From then on, only the other one answers.
    #[test]
    fn a_program_that_turns_into_the_service_proves_nothing() {
        let whose = after(true, |place| {
            let stream = UnixStream::connect(place).unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            assert_eq!(lines.next().unwrap().unwrap(), HELLO);
            let line = serde_json::to_string(&own()).unwrap();
            writeln!(&stream, "{line}").unwrap();
            let end = || Stdio::from(OwnedFd::from(stream.try_clone().unwrap()));
            let mut other = Command::new("sh");
            other.args(["-c", "read -r number; echo \"$number\""]);
            other.stdin(end()).stdout(end());
            assert!(other.status().unwrap().success());
        });
        assert_eq!(whose, None);
    }
}
