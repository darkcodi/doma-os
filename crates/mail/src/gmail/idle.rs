//! IDLE owns a second connection. A slow read or a draft selecting another
//! mailbox on the command connection must not interrupt inbox notifications.

use super::{Gmail, WAIT, Wire, connection};
use crate::{Error, Result, google::Access};
use imap::{extensions::idle::SetReadTimeout, types::UnsolicitedResponse};
use std::{
    net::{Shutdown, TcpStream},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

impl SetReadTimeout for Wire {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> imap::Result<()> {
        // Restore the normal deadline for DONE, including on errors.
        Ok(self
            .inner
            .socket()
            .set_read_timeout(timeout.or(Some(WAIT)))?)
    }
}

pub(crate) struct Watch {
    until: Instant,
    socket: Arc<Mutex<Option<TcpStream>>>,
    stop: mpsc::Sender<()>,
    task: thread::JoinHandle<()>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        // Wake an IDLE read right away. If the thread is connecting, it
        // holds only a Weak until it can register the new socket.
        if let Ok(mut current) = self.socket.lock()
            && let Some(socket) = current.take()
        {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

impl Watch {
    pub(crate) fn current(&self, session: &Gmail) -> bool {
        self.until == session.access.until && !self.task.is_finished()
    }

    pub(crate) fn start(
        session: &Gmail,
        total: usize,
        changed: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        Self::spawn(session, total, changed, connection)
    }

    fn spawn(
        session: &Gmail,
        total: usize,
        changed: impl Fn() + Send + 'static,
        connect: impl Fn() -> Result<Wire> + Send + 'static,
    ) -> Result<Self> {
        let socket = Arc::new(Mutex::new(None));
        let weak = Arc::downgrade(&socket);
        let (stop, stopped) = mpsc::channel();
        let address = session.address.clone();
        let access = session.access.clone();
        let task = thread::Builder::new()
            .name("Gmail IDLE".into())
            .spawn(move || {
                let mut delay = Duration::from_secs(5);
                let mut expected = Some(total);
                while Instant::now() < access.until {
                    let result = connect().and_then(|wire| {
                        {
                            let control = weak.upgrade().ok_or(Error::Cancelled)?;
                            let mut handle = control.lock().map_err(|_| Error::Cancelled)?;
                            if stopped.try_recv() != Err(mpsc::TryRecvError::Empty) {
                                return Err(Error::Cancelled);
                            }
                            *handle = Some(
                                wire.inner
                                    .socket()
                                    .try_clone()
                                    .map_err(|_| Error::Offline)?,
                            );
                        }
                        listen(&address, access.clone(), wire, expected, &changed)
                    });
                    if !matches!(result, Err(Error::Offline)) {
                        break;
                    }
                    // Losing connectivity must not put the UI or the worker
                    // to sleep. Dropping the watch interrupts this wait too.
                    if stopped.recv_timeout(delay) != Err(mpsc::RecvTimeoutError::Timeout) {
                        break;
                    }
                    expected = None;
                    delay = (delay * 2).min(Duration::from_secs(60));
                }
            })
            .map_err(|_| Error::Offline)?;
        Ok(Self {
            until: session.access.until,
            socket,
            stop,
            task,
        })
    }
}

fn listen(
    address: &str,
    access: Access,
    wire: Wire,
    expected: Option<usize>,
    changed: &impl Fn(),
) -> Result<()> {
    let mut session = Gmail::login(address, access, wire)?;
    let (_, total) = session.select()?;
    // Close the gap between fetching the list and starting IDLE. On a
    // reconnect, also catch changes that left the message count untouched.
    if expected != Some(total as usize) {
        changed();
    }
    loop {
        use UnsolicitedResponse::{Bye, Exists, Expunge, Fetch};
        let outcome = session
            .session
            .idle()
            .keepalive(false)
            .timeout(Duration::from_secs(25 * 60))
            .wait_while(|response| {
                match response {
                    Bye { .. } => return false,
                    Exists(_) | Expunge(_) | Fetch { .. } => changed(),
                    _ => {}
                }
                true
            })?;
        if outcome == imap::extensions::idle::WaitOutcome::MailboxChanged {
            return Err(Error::Offline);
        }
        if session.expired() {
            return Ok(());
        }
    }
}

#[cfg(test)]
impl Watch {
    pub(crate) fn fake(
        session: &Gmail,
        host: std::net::SocketAddr,
        changed: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        Self::spawn(session, 1, changed, move || {
            let socket = TcpStream::connect_timeout(&host, WAIT).map_err(|_| Error::Offline)?;
            socket
                .set_read_timeout(Some(WAIT))
                .map_err(|_| Error::Offline)?;
            Ok(Wire::new(socket))
        })
    }
}
