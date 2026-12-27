//! `doma-portal clipboard`: one clipboard for a preview and the desktop around it. It runs in the system inside.
//!
//! QEMU has a port for this, and speaks SPICE's agent protocol there. Both sides only say *that* something was copied. The
//! text itself goes across when somebody pastes it.
//!
//! ```text
//! an app ◄── ext_data_control ──► this program ◄── the port com.redhat.spice.0 ──► QEMU ◄──► the window of a preview
//! ```

use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::{fs::OpenOptionsExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat},
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1},
    ext_data_control_source_v1::{self as source, ExtDataControlSourceV1},
};

/// The port's name inside.
pub const PORT: &str = "com.redhat.spice.0";

/// In the order in which they are asked for.
const TEXTS: [&str; 4] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
];
/// Marks what this program itself has put on the clipboard inside.
const OURS: &str = "application/x-doma-from-outside";

/// Nobody copies more by hand.
const MOST: usize = 16 * 1024 * 1024;
/// How long an app may take to hand over what it copied, and QEMU to take it.
const PATIENCE: Duration = Duration::from_secs(5);

// The protocol of SPICE's agent. All numbers are little-endian.
const PROTOCOL: u32 = 1;
const CONTENT: u32 = 4;
const ANNOUNCE: u32 = 6;
const COPIED: u32 = 7;
const WANTED: u32 = 8;
const EMPTY: u32 = 9;
/// The only kind of content that goes across.
const TEXT: u32 = 1;
/// Content is given on demand, and what is copied has a number. QEMU keeps a copy without a number to itself.
const ABILITIES: u32 = 1 << 5 | 1 << 17;
const CHUNK: usize = 2048;

/// The port of this machine, if it has one.
pub fn port() -> Option<PathBuf> {
    let ports = std::fs::read_dir("/sys/class/virtio-ports").ok()?;
    let is_ours = |place: &PathBuf| {
        std::fs::read_to_string(place.join("name")).is_ok_and(|name| name.trim() == PORT)
    };
    let ours = ports.flatten().map(|entry| entry.path()).find(is_ours)?;
    Some(Path::new("/dev").join(ours.file_name()?))
}

/// Runs until the desktop is gone. `open` is called whenever QEMU has hung up, which it does for every new window.
pub fn run(
    desktop: UnixStream,
    mut open: impl FnMut() -> io::Result<OwnedFd>,
) -> Result<(), String> {
    let text = |error: &dyn std::fmt::Display| error.to_string();
    let connection = Connection::from_socket(desktop).map_err(|e| text(&e))?;
    let (globals, mut queue) = registry_queue_init::<Inside>(&connection).map_err(|e| text(&e))?;
    let handle = queue.handle();
    let manager: ExtDataControlManagerV1 =
        globals.bind(&handle, 1..=1, ()).map_err(|e| text(&e))?;
    let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ()).map_err(|e| text(&e))?;
    let device = manager.get_data_device(&seat, &handle, ());
    let mut inside = Inside::default();
    let mut pause = Duration::from_millis(50);
    loop {
        if let Ok(port) = open() {
            let mut outside = Outside::new(port);
            let began = Instant::now();
            let ended = talk(
                &connection,
                &mut queue,
                &mut inside,
                &mut outside,
                &manager,
                &device,
            )?;
            tracing::debug!("QEMU has hung up: {ended}");
            // Whatever was asked of it is lost.
            inside.wanted.clear();
            if began.elapsed() > PATIENCE {
                pause = Duration::from_millis(50);
            }
        }
        // Without a window outside, nobody answers for a while.
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_secs(3));
    }
}

/// Passes on what is copied and pasted until QEMU hangs up, and says why. An error means that the desktop is gone.
fn talk(
    connection: &Connection,
    queue: &mut EventQueue<Inside>,
    inside: &mut Inside,
    outside: &mut Outside,
    manager: &ExtDataControlManagerV1,
    device: &ExtDataControlDeviceV1,
) -> Result<io::Error, String> {
    let lost = |error: &dyn std::fmt::Display| format!("The desktop is gone: {error}");
    if let Err(error) = outside.tell(ANNOUNCE, &numbers(&[0, ABILITIES])) {
        return Ok(error);
    }
    inside.is_new = inside.copied.is_some();
    loop {
        queue.dispatch_pending(inside).map_err(|e| lost(&e))?;
        if std::mem::take(&mut inside.is_new) {
            let said = match &inside.copied {
                Some(_) => outside.copied(),
                None => outside.tell(EMPTY, &[]),
            };
            if let Err(error) = said {
                return Ok(error);
            }
        }
        if !inside.wanted.is_empty()
            && !std::mem::replace(&mut inside.asked, true)
            && let Err(error) = outside.tell(WANTED, &numbers(&[TEXT]))
        {
            return Ok(error);
        }
        connection.flush().map_err(|e| lost(&e))?;
        let Some(reading) = queue.prepare_read() else {
            continue;
        };
        let (desktop, port) = {
            let mut fds = [
                PollFd::new(&connection, PollFlags::IN),
                PollFd::new(&outside.port, PollFlags::IN),
            ];
            match poll(&mut fds, None) {
                Ok(_) => {}
                Err(rustix::io::Errno::INTR) => continue,
                Err(error) => return Err(error.to_string()),
            }
            (!fds[0].revents().is_empty(), !fds[1].revents().is_empty())
        };
        if desktop {
            reading.read().map_err(|e| lost(&e))?;
        } else {
            drop(reading);
        }
        if !port {
            continue;
        }
        let messages = match outside.read() {
            Ok(messages) => messages,
            Err(error) => return Ok(error),
        };
        for (kind, content) in messages {
            match kind {
                COPIED => {
                    let handle = queue.handle();
                    let source = manager.create_data_source(&handle, ());
                    for name in TEXTS.iter().chain([&OURS]) {
                        source.offer((*name).to_owned());
                    }
                    device.set_selection(Some(&source));
                    inside.given = Some(source);
                }
                EMPTY => {
                    if let Some(source) = inside.given.take() {
                        source.destroy();
                    }
                }
                WANTED => {
                    let text = inside.read_copied(connection).unwrap_or_else(|error| {
                        tracing::info!("What was copied can't be read: {error}");
                        Vec::new()
                    });
                    let mut content = numbers(&[TEXT]);
                    content.extend(text);
                    if let Err(error) = outside.tell(CONTENT, &content) {
                        return Ok(error);
                    }
                }
                CONTENT => {
                    inside.asked = false;
                    let text = content.get(4..).unwrap_or_default();
                    for app in inside.wanted.drain(..) {
                        let text = text.to_vec();
                        // An app that doesn't read holds up nobody else.
                        std::thread::spawn(move || File::from(app).write_all(&text));
                    }
                }
                _ => {}
            }
        }
    }
}

fn numbers(numbers: &[u32]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
}

/// Waits for a descriptor. False if that takes too long.
fn waits(fd: impl AsFd, flags: PollFlags, until: Instant) -> io::Result<bool> {
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let left = Timespec::try_from(left).map_err(io::Error::other)?;
        match poll(&mut [PollFd::new(&fd, flags)], Some(&left)) {
            Ok(ready) => return Ok(ready > 0),
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

/// QEMU's side.
struct Outside {
    port: File,
    /// Came, but isn't a whole chunk yet.
    raw: Vec<u8>,
    /// The chunks of a message that isn't complete yet.
    message: Vec<u8>,
    /// Of whatever was copied last, on either side. The next one has a higher number.
    number: u32,
}

impl Outside {
    fn new(port: OwnedFd) -> Outside {
        Outside {
            port: port.into(),
            raw: Vec::new(),
            message: Vec::new(),
            number: 0,
        }
    }

    fn copied(&mut self) -> io::Result<()> {
        self.number += 1;
        self.tell(COPIED, &numbers(&[self.number, TEXT]))
    }

    fn tell(&mut self, kind: u32, content: &[u8]) -> io::Result<()> {
        let mut message = numbers(&[PROTOCOL, kind, 0, 0, content.len() as u32]);
        message.extend(content);
        let until = Instant::now() + PATIENCE;
        for part in message.chunks(CHUNK) {
            let mut chunk = numbers(&[1, part.len() as u32]);
            chunk.extend(part);
            let mut rest = chunk.as_slice();
            while !rest.is_empty() {
                match self.port.write(rest) {
                    Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                    Ok(written) => rest = &rest[written..],
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        if !waits(&self.port, PollFlags::OUT, until)? {
                            return Err(io::ErrorKind::TimedOut.into());
                        }
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    /// Everything that has arrived whole: what kind it is, and its content.
    fn read(&mut self) -> io::Result<Vec<(u32, Vec<u8>)>> {
        let mut buffer = [0; 16 * 1024];
        loop {
            match self.port.read(&mut buffer) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(read) => self.raw.extend(&buffer[..read]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error),
            }
            break;
        }
        let number = |bytes: &[u8], at: usize| {
            let four = bytes.get(at * 4..at * 4 + 4)?;
            Some(u32::from_le_bytes(four.try_into().ok()?))
        };
        let mut whole = Vec::new();
        while let Some(size) = number(&self.raw, 1).map(|size| size as usize)
            && self.raw.len() >= 8 + size
        {
            self.message.extend(self.raw.drain(..8 + size).skip(8));
            let Some(length) = number(&self.message, 4).map(|length| length as usize) else {
                continue;
            };
            if length > MOST {
                return Err(io::Error::other("QEMU sends too much at once"));
            }
            if self.message.len() < 20 + length {
                continue;
            }
            let kind = number(&self.message, 1).unwrap_or_default();
            let content = std::mem::take(&mut self.message).split_off(20);
            if kind == COPIED {
                self.number = self.number.max(number(&content, 0).unwrap_or_default());
            }
            whole.push((kind, content));
        }
        Ok(whole)
    }
}

/// The desktop's side.
#[derive(Default)]
struct Inside {
    /// The newest offer, and what it can be read as. Not known yet whether it is about the clipboard.
    offered: Option<(ExtDataControlOfferV1, Vec<String>)>,
    /// What an app has copied, and the name of the text in it.
    copied: Option<(ExtDataControlOfferV1, String)>,
    /// `copied` is different.
    is_new: bool,
    /// Stands for what was copied outside.
    given: Option<ExtDataControlSourceV1>,
    /// Apps that wait for the text from outside.
    wanted: Vec<OwnedFd>,
    /// QEMU knows that somebody waits.
    asked: bool,
}

impl Inside {
    fn read_copied(&self, connection: &Connection) -> io::Result<Vec<u8>> {
        let Some((offer, name)) = &self.copied else {
            return Ok(Vec::new());
        };
        let (from, to) = io::pipe()?;
        offer.receive(name.clone(), to.as_fd());
        connection.flush().map_err(io::Error::other)?;
        drop(to);
        let mut from = File::from(OwnedFd::from(from));
        let until = Instant::now() + PATIENCE;
        let mut text = Vec::new();
        let mut buffer = vec![0; 64 * 1024];
        while text.len() < MOST {
            if !waits(&from, PollFlags::IN, until)? {
                return Err(io::ErrorKind::TimedOut.into());
            }
            match from.read(&mut buffer)? {
                0 => return Ok(text),
                read => text.extend(&buffer[..read]),
            }
        }
        Err(io::Error::other("it is too large"))
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for Inside {
    fn event(
        state: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            device::Event::DataOffer { id } => state.offered = Some((id, Vec::new())),
            device::Event::Selection { id } => {
                let offered = state
                    .offered
                    .take()
                    .filter(|(offer, _)| Some(offer) == id.as_ref());
                let ours = offered
                    .as_ref()
                    .is_some_and(|(_, names)| names.iter().any(|name| name == OURS));
                let copied = offered.and_then(|(offer, names)| {
                    let name = TEXTS
                        .iter()
                        .find(|text| names.iter().any(|name| name == *text));
                    match name.filter(|_| !ours) {
                        Some(name) => Some((offer, (*name).to_owned())),
                        None => {
                            offer.destroy();
                            None
                        }
                    }
                });
                let before = std::mem::replace(&mut state.copied, copied);
                // What came from outside isn't news there.
                state.is_new = !ours && (state.copied.is_some() || before.is_some());
                if let Some((offer, _)) = before {
                    offer.destroy();
                }
            }
            device::Event::PrimarySelection { .. } => {
                if let Some((offer, _)) = state.offered.take() {
                    offer.destroy();
                }
            }
            _ => {}
        }
    }

    event_created_child!(Inside, ExtDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, ()> for Inside {
    fn event(
        state: &mut Self,
        about: &ExtDataControlOfferV1,
        event: offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event
            && let Some((offer, names)) = &mut state.offered
            && offer == about
        {
            names.push(mime_type);
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, ()> for Inside {
    fn event(
        state: &mut Self,
        about: &ExtDataControlSourceV1,
        event: source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            source::Event::Send { fd, .. } => state.wanted.push(fd),
            source::Event::Cancelled => {
                about.destroy();
                if state.given.as_ref() == Some(about) {
                    state.given = None;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Inside {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

wayland_client::delegate_noop!(Inside: ignore wl_seat::WlSeat);
wayland_client::delegate_noop!(Inside: ExtDataControlManagerV1);

/// Opens the port of this machine.
pub fn open_port() -> io::Result<OwnedFd> {
    let port = port().ok_or(io::ErrorKind::NotFound)?;
    let port = File::options()
        .read(true)
        .write(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(port)?;
    Ok(port.into())
}
