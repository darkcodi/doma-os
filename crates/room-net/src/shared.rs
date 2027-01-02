//! An opt-in experiment. One broker serves many app cgroups on the same network.
//! The launcher supplies the cgroup and Gate. Only the kernel supplies a packet's
//! identity. Nothing in the ordinary room path installs hooks or uses this code.

mod diag;
pub mod mark;
mod queue;
pub use queue::Queue;
mod routes;
pub use routes::{Registration, Routes};

use crate::places::{Place, name_at_home, place};
use crate::right::{Right, request};
use doma_permissions::{Asking, Gate, Pattern, Request, Verdict, canonical};
use rustix::net::sockopt::{socket_acceptconn, socket_cookie, socket_reuseport};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::timeout;

const TTL: Duration = Duration::from_secs(10);
const LOOKUPS: usize = 4096;

/// Time out *inside* the shared question, so a later attempt can ask again.
/// A timeout is never turned into an answer for the permission service to save.
struct Timed(Arc<dyn Gate>, Duration);

impl Gate for Timed {
    fn look(&self, request: &Request) -> Verdict {
        self.0.look(request)
    }

    fn ask(&self, request: Request) -> Asking {
        let Some(deadline) = Instant::now().checked_add(self.1) else {
            return Box::pin(std::future::ready(Verdict::No));
        };
        let answer = self.0.ask_until(request, deadline);
        Box::pin(async move {
            match tokio::time::timeout_at(deadline.into(), answer).await {
                Ok(verdict) if Instant::now() < deadline => verdict,
                _ => Verdict::No,
            }
        })
    }
}

struct Callback {
    // Keep the port occupied even if the app exits while Firefox is opening it.
    _listener: TcpListener,
    target_group: u64,
    address: SocketAddr,
    until: Instant,
    client: Option<SocketAddr>,
    id: Rc<()>,
}

/// Until the browser accepts the link, an error or a cancelled request must
/// immediately close the exception. Its deadline still applies after that.
pub struct PendingCallback {
    slot: Weak<RefCell<Option<Callback>>>,
    id: Rc<()>,
}

impl PendingCallback {
    pub fn opened(mut self) {
        self.slot = Weak::new();
    }
}

impl Drop for PendingCallback {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.upgrade()
            && slot
                .borrow()
                .as_ref()
                .is_some_and(|cb| Rc::ptr_eq(&cb.id, &self.id))
        {
            slot.take();
        }
    }
}

impl Callback {
    fn accepts(&mut self, from: SocketAddr, to: SocketAddr, syn: bool) -> bool {
        if self.address != to || Instant::now() >= self.until {
            return false;
        }
        if syn && self.client.is_none() {
            self.client = Some(from);
        }
        self.client == Some(from)
    }
}

/// One launch, including all its descendants. Use on a Tokio LocalSet.
/// Never reuse an instance (or a socket mark) for a different launch.
pub struct Network {
    group: u64,
    right: Right,
    // A second name for the same IP makes the attribution uncertain.
    names: RefCell<HashMap<IpAddr, (Option<String>, Instant)>>,
    callback: Rc<RefCell<Option<Callback>>>,
    streams: RefCell<HashMap<(SocketAddr, SocketAddr), (Place, Instant)>>,
    revoked: Cell<bool>,
}

impl Network {
    pub fn group(&self) -> u64 {
        self.group
    }

    /// The trusted launcher keeps the corresponding cgroup alive until teardown.
    pub fn new(group: u64, gate: Arc<dyn Gate>, patience: Duration) -> io::Result<Self> {
        if group == 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Self {
            group,
            right: Right::new(Arc::new(Timed(gate, patience)))?,
            names: RefCell::default(),
            callback: Rc::default(),
            streams: RefCell::default(),
            revoked: Cell::new(false),
        })
    }

    /// The trusted portal supplies the verified destination cgroup and the
    /// actual listener passed over the authenticated portal connection.
    pub fn callback(
        &self,
        target_group: u64,
        listener: &TcpListener,
        lifetime: Duration,
    ) -> io::Result<()> {
        self.pending_callback(target_group, listener, lifetime)?
            .opened();
        Ok(())
    }

    /// For a browser that still has to accept the link.
    pub fn pending_callback(
        &self,
        target_group: u64,
        listener: &TcpListener,
        lifetime: Duration,
    ) -> io::Result<PendingCallback> {
        let address = listener.local_addr()?;
        if self.revoked.get()
            || !address.ip().is_loopback()
            || lifetime.is_zero()
            || lifetime > Duration::from_secs(120)
            || !socket_acceptconn(listener)?
            || socket_reuseport(listener)?
            || !diag::owns(target_group, address.is_ipv6(), socket_cookie(listener)?)?
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if self
            .callback
            .borrow()
            .as_ref()
            .is_some_and(|cb| Instant::now() < cb.until)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let until = Instant::now() + lifetime;
        let id = Rc::new(());
        self.callback.replace(Some(Callback {
            _listener: listener.try_clone()?,
            target_group,
            address,
            until,
            client: None,
            id: id.clone(),
        }));
        let lease = || PendingCallback {
            slot: Rc::downgrade(&self.callback),
            id: id.clone(),
        };
        let deadline = lease();
        tokio::task::spawn_local(async move {
            tokio::time::sleep_until(until.into()).await;
            drop(deadline);
        });
        Ok(lease())
    }

    /// Both ends of a callback are marked. Only the verified listener's group
    /// can reply, and only to the browser socket that sent the first SYN.
    fn loopback(
        &self,
        apps: &[(u32, Rc<Network>)],
        from: SocketAddr,
        to: SocketAddr,
        syn: bool,
    ) -> bool {
        if self.revoked.get() || !from.ip().is_loopback() {
            return false;
        }
        if let Some(cb) = self.callback.borrow_mut().as_mut()
            && apps
                .iter()
                .any(|(_, app)| app.group == cb.target_group && !app.revoked.get())
            && cb.accepts(from, to, syn)
        {
            return true;
        }
        !syn && apps.iter().any(|(_, app)| {
            !app.revoked.get()
                && app.callback.borrow().as_ref().is_some_and(|cb| {
                    cb.target_group == self.group
                        && cb.address == from
                        && cb.client == Some(to)
                        && Instant::now() < cb.until
                })
        })
    }

    /// Check *before* entering a resolver, even if nsncd can answer from cache.
    /// Only the normalized name ever crosses that boundary. The resolver is trusted.
    pub async fn resolve<F: Future<Output = io::Result<Vec<IpAddr>>>>(
        &self,
        name: &str,
        resolver: impl FnOnce(String) -> F,
    ) -> io::Result<Vec<IpAddr>> {
        let Ok(Pattern::Name(name)) = Pattern::read(name) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
        if self.revoked.get()
            || name.ends_with(".arpa")
            || self.right.look_up(&name, name_at_home(&name, &[])).await != Some(true)
            || self.revoked.get()
        {
            return Err(denied());
        }
        let addresses = timeout(Duration::from_secs(4), resolver(name.clone())).await??;
        if self.revoked.get() {
            return Err(denied());
        }
        let now = Instant::now();
        let mut names = self.names.borrow_mut();
        names.retain(|_, (_, until)| *until > now);
        for &ip in addresses.iter().take(20) {
            let ip = canonical(ip);
            if let Some((known, until)) = names.get_mut(&ip) {
                if known.as_ref() != Some(&name) {
                    *known = None;
                }
                *until = now + TTL;
            } else if names.len() < LOOKUPS {
                names.insert(ip, (Some(name.clone()), now + TTL));
            }
        }
        Ok(addresses)
    }

    async fn remote(&self, ip: IpAddr, port: u16) -> bool {
        let ip = canonical(ip);
        let here = place(self.right.kernel(), ip);
        if !matches!(here, Place::Home | Place::Internet) || self.revoked.get() {
            return false;
        }
        let about = || {
            let names = self.names.borrow();
            let name = names
                .get(&ip)
                .filter(|(_, until)| *until > Instant::now())
                .and_then(|(name, _)| name.as_deref());
            request(here == Place::Home, name, Some(ip), Some(port))
        };
        let requests = [about()];
        let yes = match self.right.look(&requests) {
            Verdict::Yes => true,
            Verdict::Ask => self.right.ask(&requests).await == Some(true),
            _ => false,
        };
        // A route or name might have changed while the owner was deciding.
        yes && !self.revoked.get()
            && place(self.right.kernel(), ip) == here
            && about() == requests[0]
    }

    /// A one-time answer belongs to a connection, not to just its SYN.
    /// Every fresh SYN needs permission, even when the ports have been reused.
    async fn tcp(&self, from: SocketAddr, to: SocketAddr, syn: bool, end: bool) -> bool {
        let key = (from, to);
        if self.revoked.get() {
            return false;
        }
        if !syn {
            let mut streams = self.streams.borrow_mut();
            let Some((here, last)) = streams.get_mut(&key) else {
                return false;
            };
            let same = *here == place(self.right.kernel(), to.ip());
            *last = Instant::now();
            if end || !same {
                streams.remove(&key);
            }
            return same;
        }
        self.streams.borrow_mut().remove(&key);
        let here = place(self.right.kernel(), to.ip());
        if !self.remote(to.ip(), to.port()).await || place(self.right.kernel(), to.ip()) != here {
            return false;
        }
        let mut streams = self.streams.borrow_mut();
        if streams.len() >= LOOKUPS {
            streams.retain(|_, (_, last)| last.elapsed() < Duration::from_secs(3600));
            if streams.len() >= LOOKUPS {
                return false;
            }
        }
        streams.insert(key, (here, Instant::now()));
        true
    }

    /// Stop admitting packets first, including replies to open questions. Then
    /// close already-connected sockets by their kernel cookies in this namespace.
    /// An error means the launcher must keep this group stopped.
    pub fn revoke(&self) -> io::Result<usize> {
        self.stop();
        diag::destroy(self.group)
    }

    /// Synchronously close the broker before stopping an entire launch.
    /// The launcher must also revoke the group's sockets before releasing it.
    pub fn stop(&self) {
        self.revoked.set(true);
        self.callback.take();
        self.streams.borrow_mut().clear();
        self.names.borrow_mut().clear();
    }
}

#[cfg(test)]
mod tests;
