//! The sockets: apps on one side, the compositor on the other, and each app's own connection through.
//!
//! One thread waits for all of them. It never waits for a single one, so an app that hangs holds up nobody else.

use std::cell::Cell;
use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rustix::event::Timespec;
use rustix::event::epoll::{self, CreateFlags, Event, EventData, EventFlags};
use rustix::io::Errno;
use rustix::net::{
    AddressFamily, SocketAddrUnix, SocketFlags, SocketType, accept_with, connect, socket_with,
    sockopt,
};
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

use crate::app::{App, End, Fault};
use crate::model::MOST_DESCRIPTORS;
use crate::wire::{Arrived, Inbox, Outbox, Unreadable};

/// What is read from a socket in one go.
const PIECE: usize = 64 * 1024;
/// With more than this waiting for one side, the other side isn't listened to. The kernel then makes it wait.
const MOST_WAITING: usize = 4 << 20;
const MOST_WAITING_DESCRIPTORS: usize = 512;
/// The pause after a connection that failed, and the longest one after many of them.
const FIRST_PAUSE: Duration = Duration::from_millis(50);
const LONGEST_PAUSE: Duration = Duration::from_secs(2);
/// When a compositor goes, all apps lose it within this time. They then connect to the next one in their order.
const ALL_HAVE_LOST_IT: Duration = Duration::from_millis(25);
/// Without room for another file, new apps wait in line.
const PAUSE_WITHOUT_ROOM: Duration = Duration::from_secs(1);

/// The listening socket. Every app has two more numbers from here on.
const LISTENER: u64 = 0;
/// Another proxy takes the new apps.
const RETIRES: u64 = u64::MAX;
/// So many windows can have a number of their own before the numbers of another proxy begin.
const WINDOWS_OF_ONE: u32 = 1024;

/// One app and its connections.
struct Client {
    app: App,
    socket: OwnedFd,
    inbox: Inbox,
    listens_for: EventFlags,
    compositor: Option<Upstream>,
    /// When to look for a compositor again. Unset if there is no reason to wait.
    not_before: Option<Instant>,
    failures: u32,
}

struct Upstream {
    socket: OwnedFd,
    inbox: Inbox,
    listens_for: EventFlags,
}

/// Why an app is let go.
enum Leaves {
    ByItself,
    Ended(End),
    Unreadable(Unreadable),
}

pub struct Proxy {
    epoll: OwnedFd,
    /// `None` once another proxy takes the new apps. This one stays for as long as it has some.
    listener: Option<UnixListener>,
    _retires: OwnedFd,
    /// Nobody is let in before this, because there was no room.
    full_until: Option<Instant>,
    compositor: PathBuf,
    clients: HashMap<u64, Client>,
    next: u64,
    scratch: Vec<u8>,
    windows: Rc<Cell<u32>>,
    descriptors: usize,
}

impl Proxy {
    /// `listener` is where apps connect, and `compositor` is the path of the compositor's socket. Once there is something to
    /// read from `retires`, this proxy lets nobody else in.
    pub fn new(
        listener: UnixListener,
        compositor: PathBuf,
        retires: OwnedFd,
    ) -> std::io::Result<Proxy> {
        let epoll = epoll::create(CreateFlags::CLOEXEC)?;
        epoll::add(
            &epoll,
            &listener,
            EventData::new_u64(LISTENER),
            EventFlags::IN,
        )?;
        epoll::add(
            &epoll,
            &retires,
            EventData::new_u64(RETIRES),
            EventFlags::IN | EventFlags::ONESHOT,
        )?;
        // An app may use up a part of what this process may have open, but never all of it.
        let descriptors = MOST_DESCRIPTORS.min(allow_many_descriptors() / 4);
        Ok(Proxy {
            epoll,
            listener: Some(listener),
            _retires: retires,
            full_until: None,
            compositor,
            clients: HashMap::new(),
            next: 1,
            scratch: vec![0; PIECE],
            // A compositor knows a window by its number, also when another proxy has windows, too.
            windows: Rc::new(Cell::new(std::process::id().wrapping_mul(WINDOWS_OF_ONE))),
            descriptors,
        })
    }

    /// Serves apps until something is wrong with the sockets as such, or until the last one has left after another proxy has
    /// taken over.
    pub fn run(&mut self) -> std::io::Result<()> {
        let mut events: Vec<Event> = Vec::with_capacity(64);
        loop {
            events.clear();
            let timeout = self.next_time().map(|at| {
                // A little later, so that it doesn't wake up just before the time has come.
                let left = at.saturating_duration_since(Instant::now()) + Duration::from_millis(1);
                Timespec {
                    tv_sec: left.as_secs() as i64,
                    tv_nsec: left.subsec_nanos().into(),
                }
            });
            match epoll::wait(
                &self.epoll,
                rustix::buffer::spare_capacity(&mut events),
                timeout.as_ref(),
            ) {
                Ok(_) | Err(Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
            for event in &events {
                match event.data.u64() {
                    LISTENER => self.accept(),
                    RETIRES => self.retire(),
                    number => self.ready(number, event.flags),
                }
            }
            self.catch_up();
            if self.listener.is_none() && self.clients.is_empty() {
                return Ok(());
            }
        }
    }

    fn retire(&mut self) {
        tracing::info!(
            apps = self.clients.len(),
            "Another proxy takes the new apps from now on"
        );
        if let Some(listener) = self.listener.take() {
            // Closing it isn't enough, because the session manager has it open, too.
            let _ = epoll::delete(&self.epoll, &listener);
        }
        self.full_until = None;
    }

    /// Whether to hear of new apps.
    fn listen(&self, flags: EventFlags) {
        if let Some(listener) = &self.listener {
            let _ = epoll::modify(&self.epoll, listener, EventData::new_u64(LISTENER), flags);
        }
    }

    /// When something has to happen without anybody saying so. Nothing, as long as a compositor is there.
    fn next_time(&self) -> Option<Instant> {
        let clients = self
            .clients
            .values()
            .filter(|client| client.compositor.is_none() && !client.is_slow());
        clients
            .filter_map(|client| client.not_before)
            .chain(self.full_until)
            .min()
    }

    fn catch_up(&mut self) {
        if self.next_time().is_none_or(|at| at > Instant::now()) {
            return;
        }
        let now = Instant::now();
        if self.full_until.is_some_and(|until| until <= now) {
            self.full_until = None;
            self.listen(EventFlags::IN);
        }
        // Whoever has lost the compositor a little later than the first one comes along.
        let due = |client: &Client| {
            client.compositor.is_none()
                && client
                    .not_before
                    .is_some_and(|at| at <= now + ALL_HAVE_LOST_IT)
        };
        let mut due: Vec<(u32, u64)> = self
            .clients
            .iter()
            .filter(|(_, client)| due(client))
            .map(|(number, client)| (client.app.oldest_window().unwrap_or(u32::MAX), *number))
            .collect();
        // Two terminals look the same to a compositor. It gives the first one that comes back the place of the older one,
        // so another order would swap them, and what is typed would end up in the wrong window.
        due.sort_unstable();
        for (_, number) in due {
            if let Some(client) = self.clients.get_mut(&number) {
                client.not_before = None;
            }
            self.after(number, Ok(()));
        }
    }

    fn accept(&mut self) {
        while let Some(listener) = &self.listener {
            match accept_with(listener, SocketFlags::CLOEXEC | SocketFlags::NONBLOCK) {
                Ok(socket) => self.welcome(socket),
                Err(Errno::AGAIN) => return,
                Err(Errno::INTR | Errno::CONNABORTED) => {}
                Err(error) => {
                    tracing::warn!("An app can't connect: {error}. Trying again soon.");
                    self.full_until = Some(Instant::now() + PAUSE_WITHOUT_ROOM);
                    self.listen(EventFlags::empty());
                    return;
                }
            }
        }
    }

    fn welcome(&mut self, socket: OwnedFd) {
        // This protocol only forwards a numeric PID. A managed app must
        // reach the compositor directly so it can check SO_PEERPIDFD.
        if !matches!(doma_launch_proof::peer(socket.as_fd()), Ok(None)) {
            return;
        }
        // Zero stands for a process that can't be seen from here.
        let process =
            sockopt::socket_peercred(&socket).map_or(0, |peer| peer.pid.as_raw_nonzero().get());
        let number = self.next;
        self.next += 2;
        if let Err(error) = epoll::add(
            &self.epoll,
            &socket,
            EventData::new_u64(number),
            EventFlags::IN,
        ) {
            tracing::warn!(process, "An app can't be let in: {error}");
            return;
        }
        let client = Client {
            app: App::new(process, self.windows.clone(), self.descriptors),
            socket,
            inbox: Inbox::default(),
            listens_for: EventFlags::IN,
            compositor: None,
            not_before: None,
            failures: 0,
        };
        self.clients.insert(number, client);
        self.after(number, Ok(()));
    }

    /// Something has happened on one of the two sockets of an app.
    fn ready(&mut self, number: u64, flags: EventFlags) {
        let is_compositor = number.is_multiple_of(2);
        let number = number - u64::from(is_compositor);
        // It may have gone a moment ago.
        let Some(client) = self.clients.get_mut(&number) else {
            return;
        };
        let result = match is_compositor {
            true => client.hear_compositor(flags, &mut self.scratch),
            false => client.hear_app(flags, &mut self.scratch),
        };
        self.after(number, result);
    }

    /// Sends what there is to send, and connects to a compositor if there is none.
    fn after(&mut self, number: u64, result: Result<(), Leaves>) {
        let Some(client) = self.clients.get_mut(&number) else {
            return;
        };
        let result = result.and_then(|()| {
            client.look_for_compositor(&self.compositor, &self.epoll, number + 1);
            client.send(&self.epoll, number)
        });
        let Err(why) = result else { return };
        let Some(mut client) = self.clients.remove(&number) else {
            return;
        };
        let process = client.app.process;
        match why {
            Leaves::ByItself => tracing::debug!(process, "An app has left"),
            Leaves::Ended(end) => {
                client.app.refuse(&end);
                match end {
                    End::Refused { reason, .. } => {
                        tracing::warn!(process, "An app was cut off: {reason}")
                    }
                    End::RefusedByCompositor { reason, .. } => {
                        tracing::warn!(process, "The compositor cut an app off: {reason}");
                    }
                }
            }
            Leaves::Unreadable(why) => {
                tracing::warn!(
                    process,
                    "An app was cut off, because it can't be read any more: {why:?}"
                );
            }
        }
        // Its last words. What an app has sent just before it left still counts, too.
        let _ = client.app.down.flush(&client.socket);
        if let (Some(link), Some(compositor)) = (&mut client.app.link, &client.compositor) {
            let _ = link.out.flush(&compositor.socket);
        }
    }
}

impl Client {
    /// The app doesn't read what it is told.
    fn is_slow(&self) -> bool {
        is_full(&self.app.down)
    }

    fn hear_app(&mut self, flags: EventFlags, scratch: &mut [u8]) -> Result<(), Leaves> {
        if !flags.intersects(EventFlags::IN | EventFlags::HUP | EventFlags::ERR) {
            return Ok(());
        }
        if !self.listens_for.contains(EventFlags::IN) {
            // It has left while nobody could hear it out.
            return match flags.intersects(EventFlags::HUP | EventFlags::ERR) {
                true => Err(Leaves::ByItself),
                false => Ok(()),
            };
        }
        match self.inbox.receive(&self.socket, scratch) {
            Ok(Arrived::Nothing) => Ok(()),
            Ok(Arrived::End) => Err(Leaves::ByItself),
            Ok(Arrived::Bytes(length)) => {
                let used = self
                    .app
                    .from_app(&scratch[..length], &mut self.inbox.descriptors)
                    .map_err(Leaves::Ended)?;
                self.inbox.keep(&scratch[used..length]);
                Ok(())
            }
            Err(Unreadable::Socket(Errno::CONNRESET)) => Err(Leaves::ByItself),
            Err(why) => Err(Leaves::Unreadable(why)),
        }
    }

    fn hear_compositor(&mut self, flags: EventFlags, scratch: &mut [u8]) -> Result<(), Leaves> {
        let Some(compositor) = &mut self.compositor else {
            return Ok(());
        };
        if !flags.intersects(EventFlags::IN | EventFlags::HUP | EventFlags::ERR) {
            return Ok(());
        }
        if !compositor.listens_for.contains(EventFlags::IN) {
            if flags.intersects(EventFlags::HUP | EventFlags::ERR) {
                self.lost(None);
            }
            return Ok(());
        }
        let length = match compositor.inbox.receive(&compositor.socket, scratch) {
            Ok(Arrived::Nothing) => return Ok(()),
            Ok(Arrived::Bytes(length)) => length,
            Ok(Arrived::End) | Err(Unreadable::Socket(_)) => {
                self.lost(None);
                return Ok(());
            }
            Err(why) => {
                self.lost(Some(&format!("{why:?}")));
                return Ok(());
            }
        };
        match self
            .app
            .from_compositor(&scratch[..length], &mut compositor.inbox.descriptors)
        {
            Ok(used) => compositor.inbox.keep(&scratch[used..length]),
            Err(Fault::End(end)) => return Err(Leaves::Ended(end)),
            Err(Fault::Rebuild(what)) => {
                tracing::warn!(
                    process = self.app.process,
                    "The compositor didn't take back {what}. Going on without it"
                );
                self.lost(None);
                // It isn't the compositor's fault, and the number of tries is limited.
                self.not_before = Some(Instant::now());
            }
            Err(Fault::Nonsense(what)) => self.lost(Some(&what)),
        }
        Ok(())
    }

    /// The compositor is gone, or what it says makes no sense.
    fn lost(&mut self, why: Option<&str>) {
        let Some(_) = self.compositor.take() else {
            return;
        };
        let process = self.app.process;
        match why {
            Some(why) => tracing::error!(
                process,
                "The compositor can't be understood: {why}. Connecting again"
            ),
            None => tracing::info!(
                process,
                "The compositor has gone. The app waits for the next one"
            ),
        }
        let worked = self.app.link.as_ref().is_some_and(|link| link.settled);
        self.app.lost();
        if why.is_none() && worked {
            self.failures = 0;
            self.not_before = Some(Instant::now() + ALL_HAVE_LOST_IT);
        } else {
            self.pause();
        }
    }

    /// Waits before the next try, longer each time.
    fn pause(&mut self) {
        let pause = FIRST_PAUSE
            .saturating_mul(1 << self.failures.min(10))
            .min(LONGEST_PAUSE);
        self.failures = self.failures.saturating_add(1);
        self.not_before = Some(Instant::now() + pause);
    }

    /// The session manager's socket is there all the time, and whoever connects waits in line for the compositor. So
    /// this works at the first try, except when something is wrong.
    fn look_for_compositor(&mut self, path: &std::path::Path, epoll: &OwnedFd, number: u64) {
        if self.compositor.is_some()
            || self.is_slow()
            || self.not_before.is_some_and(|at| at > Instant::now())
        {
            return;
        }
        let connected = open(path).and_then(|socket| {
            epoll::add(epoll, &socket, EventData::new_u64(number), EventFlags::IN)?;
            Ok(socket)
        });
        match connected {
            Ok(socket) => {
                self.not_before = None;
                self.compositor = Some(Upstream {
                    socket,
                    inbox: Inbox::default(),
                    listens_for: EventFlags::IN,
                });
                self.app.connected();
            }
            Err(error) => {
                if self.failures == 0 {
                    let path = path.display();
                    tracing::warn!(
                        "The compositor can't be reached at {path}: {error}. Trying again until it is there"
                    );
                }
                self.pause();
            }
        }
    }

    /// Sends in both directions what the sockets take, and listens to whoever may go on.
    fn send(&mut self, epoll: &OwnedFd, number: u64) -> Result<(), Leaves> {
        let mut compositor_is_full = false;
        if let (Some(link), Some(compositor)) = (&mut self.app.link, &mut self.compositor) {
            if link.out.flush(&compositor.socket).is_err() {
                // It has gone. Perhaps it has said why, so that is read first.
                link.out.clear();
            }
            link.out.compact();
            compositor_is_full = is_full(&link.out);
        }
        if self.app.down.flush(&self.socket).is_err() {
            return Err(Leaves::ByItself);
        }
        self.app.down.compact();

        let app_is_slow = self.is_slow();
        // An app that doesn't read its answers may not ask for more of them.
        let wanted = wanted(!compositor_is_full && !app_is_slow, &self.app.down);
        listen(epoll, &self.socket, number, &mut self.listens_for, wanted);
        if let (Some(link), Some(compositor)) = (&self.app.link, &mut self.compositor) {
            let wanted = self::wanted(!app_is_slow, &link.out);
            listen(
                epoll,
                &compositor.socket,
                number + 1,
                &mut compositor.listens_for,
                wanted,
            );
        }
        Ok(())
    }
}

fn is_full(out: &Outbox) -> bool {
    out.len() > MOST_WAITING || out.descriptors() > MOST_WAITING_DESCRIPTORS
}

fn wanted(read: bool, out: &Outbox) -> EventFlags {
    let read = if read {
        EventFlags::IN
    } else {
        EventFlags::empty()
    };
    let write = if out.is_empty() {
        EventFlags::empty()
    } else {
        EventFlags::OUT
    };
    read | write
}

fn listen(
    epoll: &OwnedFd,
    socket: impl AsFd,
    number: u64,
    now: &mut EventFlags,
    wanted: EventFlags,
) {
    if *now != wanted && epoll::modify(epoll, socket, EventData::new_u64(number), wanted).is_ok() {
        *now = wanted;
    }
}

/// Connects without ever waiting.
fn open(path: &std::path::Path) -> rustix::io::Result<OwnedFd> {
    let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
    let socket = socket_with(AddressFamily::UNIX, SocketType::STREAM, flags, None)?;
    connect(&socket, &SocketAddrUnix::new(path)?)?;
    Ok(socket)
}

/// Every picture an app shows may be an open file here. Returns how many files this process may have open.
fn allow_many_descriptors() -> usize {
    let limit = getrlimit(Resource::Nofile);
    let raised = Rlimit {
        current: limit.maximum,
        maximum: limit.maximum,
    };
    let now = match setrlimit(Resource::Nofile, raised) {
        Ok(()) => limit.maximum,
        Err(_) => limit.current,
    };
    now.map_or(usize::MAX, |now| usize::try_from(now).unwrap_or(usize::MAX))
}
