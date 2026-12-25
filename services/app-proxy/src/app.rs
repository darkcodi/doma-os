//! One app, from its first message to its last, however many compositors that takes.
//!
//! Both sides count their objects themselves, and the proxy translates. That is what lets a new compositor give an old
//! window a new id. [`App`] does no input or output: bytes go in, and bytes come out in [`App::down`] and in
//! [`Link::out`].
//!
//! | File | What happens there |
//! | --- | --- |
//! | `requests.rs` | The app wants something. The model changes, and the compositor hears of it |
//! | `events.rs` | The compositor says something |
//! | `loss.rs` | The compositor is gone. The app is told what ends with it |
//! | `rebuild.rs` | There is a new one. Everything in the model is made again |

use std::cell::Cell;
use std::os::fd::OwnedFd;
use std::rc::Rc;

use crate::link::{Blame, Link, Own, Peer, Phase, Serials};
use crate::model::{Budget, Kind, Object, Objects, Parent, Ref, Region, Retained, Slot, Up};
use crate::protocol::{Arg, Interface, Interfaces, Message, Req, Spots, op};
use crate::wire::{FIRST_SERVER_ID, Outbox, word};

/// Errors of `wl_display`, which any object may cause.
pub mod code {
    pub const INVALID_OBJECT: u32 = 0;
    pub const INVALID_METHOD: u32 = 1;
    pub const NO_MEMORY: u32 = 2;
    pub const IMPLEMENTATION: u32 = 3;
}

/// The connection to the app is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// The app did something it may not do, or wanted too much. It is told before the connection closes.
    Refused {
        object: u32,
        code: u32,
        reason: String,
    },
    /// The compositor refused it. The app has its error already.
    RefusedByCompositor { code: u32, reason: String },
}

impl End {
    pub fn malformed(reason: impl Into<String>) -> End {
        End::Refused {
            object: 1,
            code: code::INVALID_METHOD,
            reason: reason.into(),
        }
    }
}

/// The connection to the compositor is over, although the socket is still open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// The app ends with it.
    End(End),
    /// Something that was rebuilt isn't welcome. The next try leaves it out.
    Rebuild(String),
    /// What it says can't be understood.
    Nonsense(String),
}

/// A global, as the app knows it.
#[derive(Debug)]
pub struct Global {
    pub number: u32,
    pub interface: &'static Interface,
    /// The highest version the app was ever offered.
    pub version: u32,
    /// Number and version on this compositor.
    pub up: Option<(u32, u32)>,
    /// The connector of a display. It finds the same display again on the next compositor.
    pub label: Option<Box<[u8]>>,
}

/// Why a request didn't go out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsent {
    Later,
    Never,
}

/// One request to send, in the app's ids.
pub struct Sending<'a> {
    /// The compositor's id for the object it goes to.
    pub to: u32,
    pub opcode: u16,
    pub message: &'static Message<Req>,
    pub spots: Spots,
    pub body: &'a [u8],
    pub fd: Option<Rc<OwnedFd>>,
    /// Objects newer than this weren't meant. See [`Retained::newest`].
    pub newest: Option<u64>,
    /// The region it names, if that has to be made first.
    pub region: Option<&'a Region>,
    /// What the new object is, if it makes one.
    pub new: Option<Peer>,
}

pub struct App {
    pub objects: Objects,
    pub budget: Rc<Budget>,
    pub globals: Vec<Global>,
    pub next_global: u32,
    /// All registries of the app. The proxy answers for them.
    pub registries: Vec<Ref>,
    /// All its devices for clipboard and selection.
    pub selections: Vec<Ref>,
    /// What waits for a seat to have a pointer, keyboard or touch screen.
    pub waiting: Vec<Ref>,
    pub serials: Serials,
    /// On its way to the app.
    pub down: Outbox,
    pub link: Option<Link>,
    /// How many there have been. Zero until the first one answers.
    pub compositors: u32,
    /// Rebuilds in a row that a compositor refused.
    pub refusals: u32,
    pub process: i32,
    /// Counts windows across all apps.
    pub windows: Rc<Cell<u32>>,
}

impl App {
    /// `descriptors`: how many files the app may make this program keep open.
    pub fn new(process: i32, windows: Rc<Cell<u32>>, descriptors: usize) -> App {
        let mut objects = Objects::default();
        let display = Interfaces::get().known("wl_display");
        let number = objects.next_number();
        let mut display = new_object(display, 1, number, Kind::Plain);
        display.up = Up::Later;
        objects.insert(1, display);
        App {
            objects,
            budget: Rc::new(Budget::new(descriptors)),
            globals: Vec::new(),
            next_global: 1,
            registries: Vec::new(),
            selections: Vec::new(),
            waiting: Vec::new(),
            serials: Serials::default(),
            down: Outbox::default(),
            link: None,
            compositors: 0,
            refusals: 0,
            process,
            windows,
        }
    }

    /// The number of the window that was opened first, of those that are still there.
    pub fn oldest_window(&self) -> Option<u32> {
        let all = self.objects.in_order().into_iter();
        all.filter_map(|one| match self.objects.find(one)?.kind {
            Kind::Window(ref window) => Some(window.number),
            _ => None,
        })
        .min()
    }

    /// Requests go through to a compositor.
    pub fn is_live(&self) -> bool {
        self.link
            .as_ref()
            .is_some_and(|link| link.phase == Phase::Live)
    }

    /// There is a connection. Ask what the compositor has.
    pub fn connected(&mut self) {
        let mut link = Link::new();
        let known = Interfaces::get();
        link.registry = link.allocate(Peer::Own(known.known("wl_registry"), Own::Registry));
        link.out
            .message(1, op::DISPLAY_GET_REGISTRY, &[link.registry]);
        self.link = Some(link);
        self.ask(Own::Globals);
    }

    /// Asks for an answer once everything so far has been done.
    pub fn ask(&mut self, own: Own) {
        if let Some(link) = &mut self.link {
            let id = link.allocate(Peer::Own(Interfaces::get().known("wl_callback"), own));
            link.out.message(1, op::DISPLAY_SYNC, &[id]);
        }
    }

    /// Sends a request with ids and serials of this compositor. Returns the id of the new object, or zero.
    pub fn send(&mut self, sending: Sending<'_>) -> Result<u32, Unsent> {
        let region = match sending.region {
            // Null means the whole surface, or no hint. Both are safe.
            Some(region) if region.everywhere => Some(0),
            Some(region) => Some(self.make_region(region).ok_or(Unsent::Never)?),
            None => None,
        };
        let App {
            objects,
            link,
            serials,
            ..
        } = self;
        let Some(link) = link else {
            return Err(Unsent::Later);
        };
        let start = link.out.begin(sending.to, sending.opcode);
        let first = start + crate::wire::HEADER;
        link.out.raw(sending.body);
        let mut made = 0;
        let mut failed = None;
        if !sending.message.plain {
            for (at, arg) in sending.message.args.iter().enumerate() {
                let spot = sending.spots.at(at);
                match arg {
                    Arg::Object {
                        optional,
                        interface,
                    } => {
                        let id = word(sending.body, spot);
                        if id == 0 {
                            continue;
                        }
                        if let Some(region) = region
                            && *interface == Some("wl_region")
                        {
                            link.out.set(first + spot, region);
                            continue;
                        }
                        let object = objects.get(id).filter(|object| {
                            !object.dying
                                && sending.newest.is_none_or(|newest| object.number <= newest)
                        });
                        match object.map_or(Up::Never, |object| object.up) {
                            Up::At(id) => link.out.set(first + spot, id),
                            _ if *optional => link.out.set(first + spot, 0),
                            Up::Never => failed = Some(Unsent::Never),
                            Up::Later => failed = failed.or(Some(Unsent::Later)),
                        }
                    }
                    Arg::Serial => match serials.for_compositor(word(sending.body, spot)) {
                        Some(serial) => link.out.set(first + spot, serial),
                        None => failed = Some(Unsent::Never),
                    },
                    Arg::Fd => match &sending.fd {
                        Some(fd) => link.out.descriptor(start, fd.clone()),
                        None => failed = Some(Unsent::Never),
                    },
                    _ => {}
                }
            }
        }
        if failed.is_some() {
            link.out.cancel(start);
        } else {
            if let Some(peer) = sending.new
                && let Some(at) = sending.message.args.iter().position(|arg| *arg == Arg::New)
            {
                made = link.allocate(peer);
                link.out.set(first + sending.spots.at(at), made);
            }
            link.out.finish(start);
        }
        // The compositor keeps its own copy.
        if let Some(region) = region.filter(|region| *region != 0) {
            self.discard(region, op::REGION_DESTROY);
        }
        failed.map_or(Ok(made), Err)
    }

    /// Sends a request that was kept.
    pub fn send_again(
        &mut self,
        to: u32,
        on: &'static Interface,
        kept: &Retained,
        new: Option<Peer>,
    ) -> Result<u32, Unsent> {
        let Some(message) = on.request(kept.opcode) else {
            return Err(Unsent::Never);
        };
        let Ok(spots) = message.spots(&kept.body) else {
            return Err(Unsent::Never);
        };
        self.send(Sending {
            to,
            opcode: kept.opcode,
            message,
            spots,
            body: &kept.body,
            fd: kept.fd.clone(),
            newest: Some(kept.newest),
            region: kept.region.as_deref(),
            new,
        })
    }

    /// Destroys an object of the proxy's own.
    pub fn discard(&mut self, id: u32, destructor: u16) {
        if let Some(link) = &mut self.link {
            link.out.message(id, destructor, &[]);
            if let Peer::Own(interface, _) = link.peer(id) {
                link.set_peer(id, Peer::Dead(interface));
            }
        }
    }

    fn make_region(&mut self, region: &Region) -> Option<u32> {
        let (compositor, _) = self.tool("wl_compositor")?;
        let link = self.link.as_mut()?;
        let id = link.allocate(Peer::Own(Interfaces::get().known("wl_region"), Own::Tool));
        link.out
            .message(compositor, op::COMPOSITOR_CREATE_REGION, &[id]);
        self.fill_region(id, region);
        Some(id)
    }

    pub fn fill_region(&mut self, id: u32, region: &Region) {
        let Some(link) = &mut self.link else { return };
        for (add, rectangle) in &region.rectangles {
            link.out.message(
                id,
                if *add {
                    op::REGION_ADD
                } else {
                    op::REGION_SUBTRACT
                },
                rectangle,
            );
        }
        if region.everywhere {
            let start = i32::MIN / 2;
            link.out.message(
                id,
                op::REGION_ADD,
                &[start as u32, start as u32, i32::MAX as u32, i32::MAX as u32],
            );
        }
    }

    /// The proxy's own binding of a global, for things whose maker the app has destroyed long ago.
    pub fn tool(&mut self, interface: &str) -> Option<(u32, u32)> {
        let global = self
            .globals
            .iter()
            .find(|global| global.interface.name == interface && global.up.is_some())?;
        let (number, version) = (global.number, global.version);
        self.bind(number, version)
    }

    /// Binds a global of the app for the proxy. Returns id and version.
    pub fn bind(&mut self, global: u32, version: u32) -> Option<(u32, u32)> {
        let global = self.globals.iter().find(|one| one.number == global)?;
        let (up_number, up_version) = global.up?;
        let version = version.min(up_version);
        let link = self.link.as_mut()?;
        if let Some(id) = link.tools.get(&(global.number, version)) {
            return Some((*id, version));
        }
        let id = link.allocate(Peer::Own(global.interface, Own::Tool));
        send_bind(link, up_number, global.interface.name, version, id);
        link.tools.insert((global.number, version), id);
        Some((id, version))
    }

    /// Where to send a request that belongs to `parent`: to the app's object, or to one of the proxy's own like it.
    pub fn stand_in(&mut self, parent: &Parent) -> Result<(u32, u32), Unsent> {
        if let Some(object) = self
            .objects
            .find(parent.object)
            .filter(|object| !object.dying)
        {
            match object.up {
                Up::At(id) => return Ok((id, object.up_version)),
                Up::Later => return Err(Unsent::Later),
                Up::Never => {}
            }
        }
        parent
            .global
            .and_then(|global| self.bind(global, parent.version))
            .ok_or(Unsent::Never)
    }

    /// Tells the app something from the proxy itself.
    pub fn tell(&mut self, object: u32, opcode: u16, words: &[u32]) {
        self.down.message(object, opcode, words);
    }

    /// The app may use the id again. The compositor's ids are its own to give out.
    pub fn free_id(&mut self, id: u32) {
        if id < FIRST_SERVER_ID {
            self.tell(1, op::DISPLAY_DELETE_ID, &[id]);
        }
    }

    /// Something is wrong with the app. Say so, as a compositor would.
    pub fn refuse(&mut self, end: &End) {
        if let End::Refused {
            object,
            code,
            reason,
        } = end
        {
            let start = self.down.begin(1, op::DISPLAY_ERROR);
            self.down.word(*object);
            self.down.word(*code);
            self.down.text(reason);
            self.down.finish(start);
        }
    }

    pub fn blame(&mut self, id: u32, blame: Blame) {
        if let Some(link) = &mut self.link
            && !link.settled
        {
            link.blame.insert(id, blame);
        }
    }
}

pub fn send_bind(link: &mut Link, number: u32, interface: &str, version: u32, id: u32) {
    let start = link.out.begin(link.registry, op::REGISTRY_BIND);
    link.out.word(number);
    link.out.text(interface);
    link.out.word(version);
    link.out.word(id);
    link.out.finish(start);
}

pub fn new_object(interface: &'static Interface, version: u32, number: u64, kind: Kind) -> Object {
    Object {
        interface,
        version,
        up_version: version,
        number,
        up: Up::Later,
        dying: false,
        seen: false,
        global: None,
        parent: None,
        request: None,
        slots: Vec::<Slot>::new(),
        collected: Vec::new(),
        anchor: None,
        anchored: false,
        kind,
    }
}
