//! From the compositor: each event is noted if it matters for a rebuild, and goes on to the app.

use std::collections::VecDeque;
use std::os::fd::OwnedFd;
use std::rc::Rc;

use crate::app::{App, End, Fault, new_object};
use crate::link::{Announced, Blame, Own, Peer, Phase};
use crate::model::{Kind, Picture, Ref, Up};
use crate::protocol::{
    Arg, Class, Ev, Interface, Interfaces, Message, OWN_PROTOCOL, Spots, array, op, text,
};
use crate::wire::{BadSize, HEADER, Header, word};

/// States in `xdg_toplevel.configure`.
const MAXIMIZED: u32 = 1;
const FULLSCREEN: u32 = 2;
/// Rebuilds in a row that may fail before the app has to go.
const MOST_REFUSALS: u32 = 8;

/// An event for an object of the app.
struct News<'a> {
    /// In the app's ids.
    about: Ref,
    opcode: u16,
    message: &'static Message<Ev>,
    spots: Spots,
    body: &'a [u8],
    fd: Option<Rc<OwnedFd>>,
    /// The object it introduces.
    new: Option<Ref>,
}

impl News<'_> {
    fn word(&self, argument: usize) -> u32 {
        word(self.body, self.spots.at(argument))
    }
}

impl App {
    /// Takes all whole messages at the start of `bytes`. Returns how much that was.
    pub fn from_compositor(
        &mut self,
        bytes: &[u8],
        fds: &mut VecDeque<OwnedFd>,
    ) -> Result<usize, Fault> {
        let mut at = 0;
        loop {
            match Header::read(&bytes[at..]) {
                Ok(None) => return Ok(at),
                Ok(Some(header)) => {
                    self.event(header, &bytes[at + HEADER..at + header.size], fds)?;
                    at += header.size;
                }
                Err(BadSize(size)) => {
                    return Err(Fault::Nonsense(format!("a message of {size} bytes")));
                }
            }
        }
    }

    fn event(
        &mut self,
        header: Header,
        body: &[u8],
        fds: &mut VecDeque<OwnedFd>,
    ) -> Result<(), Fault> {
        let nonsense = |what: String| Err(Fault::Nonsense(what));
        let Some(link) = &self.link else {
            return Ok(());
        };
        let peer = link.peer(header.object);
        let interface: &'static Interface = match peer {
            Peer::App(id) => match self.objects.get(id) {
                Some(object) => object.interface,
                None => return nonsense(format!("an event for {id}, which is gone")),
            },
            Peer::Own(interface, _) | Peer::Dead(interface) => interface,
            Peer::Free => {
                return nonsense(format!(
                    "an event for {}, which was never made",
                    header.object
                ));
            }
        };
        let Some(message) = interface.event(header.opcode) else {
            return nonsense(format!("event {} of {}", header.opcode, interface.name));
        };
        let Ok(spots) = message.spots(body) else {
            return nonsense(format!(
                "broken arguments for {}.{}",
                interface.name, message.name
            ));
        };
        let fd = match (
            message.has_fd,
            message.has_fd.then(|| fds.pop_front()).flatten(),
        ) {
            (true, None) => {
                return nonsense(format!(
                    "{}.{} without its file",
                    interface.name, message.name
                ));
            }
            (_, fd) => fd.map(Rc::new),
        };
        let new = message
            .args
            .iter()
            .position(|arg| *arg == Arg::New)
            .map(|at| word(body, spots.at(at)));
        match peer {
            Peer::Own(_, own) => {
                if let Some(new) = new {
                    self.nobody_wants(new, message);
                }
                self.own_event(own, header.object, message, body, &spots)?;
            }
            Peer::App(id) if self.objects.get(id).is_some_and(|object| !object.dying) => {
                let about = Ref {
                    id,
                    number: self.objects.get(id).map_or(0, |object| object.number),
                };
                let new = match new {
                    Some(new) => match self.introduce(about, new, message) {
                        Some(new) => Some(new),
                        None => return nonsense(format!("a new object with id {new}")),
                    },
                    None => None,
                };
                let news = News {
                    about,
                    opcode: header.opcode,
                    message,
                    spots,
                    body,
                    fd,
                    new,
                };
                self.news(&news)?;
                if message.destroys {
                    self.ended(about);
                }
            }
            _ => {
                if let Some(new) = new {
                    self.nobody_wants(new, message);
                }
            }
        }
        Ok(())
    }

    /// Notes an object that the compositor has made, and gives it an id on the app's side.
    fn introduce(&mut self, from: Ref, id: u32, message: &Message<Ev>) -> Option<Ref> {
        let maker = self.objects.find(from)?;
        let interface = Interfaces::get().find(message.child?)?;
        let (version, up_version) = (maker.version, maker.up_version);
        let kind = match (interface.class, &maker.kind) {
            (
                Class::Buffer,
                Kind::Planes {
                    planes,
                    wanted: Some(words),
                    ..
                },
            ) => Kind::Buffer {
                picture: Some(Rc::new(Picture::Planes {
                    planes: planes.clone().into(),
                    words: *words,
                })),
                busy: false,
            },
            (Class::Buffer, _) => Kind::Buffer {
                picture: None,
                busy: false,
            },
            (Class::TabletTool, _) => Kind::Tool {
                near: false,
                down: false,
            },
            (Class::TabletPad, _) => Kind::Pad { focus: None },
            _ => Kind::Plain,
        };
        let mut object = new_object(interface, version, self.objects.next_number(), kind);
        (object.up, object.up_version) = (Up::At(id), up_version);
        let made = self.objects.insert_from_compositor(object);
        if self
            .link
            .as_mut()?
            .insert_from_compositor(id, Peer::App(made.id))
        {
            return Some(made);
        }
        self.objects.remove(made.id);
        None
    }

    /// The compositor made something for an object that the app has destroyed meanwhile.
    fn nobody_wants(&mut self, id: u32, message: &Message<Ev>) {
        if let Some(interface) = message.child.and_then(|name| Interfaces::get().find(name))
            && let Some(link) = &mut self.link
        {
            link.insert_from_compositor(id, Peer::Dead(interface));
        }
    }

    /// An event has ended its own object, as `done` ends a callback.
    fn ended(&mut self, one: Ref) {
        if let Some(object) = self.objects.find_mut(one) {
            object.dying = true;
            if let Kind::Callback(Some(surface)) = object.kind
                && let Some(surface) = self.objects.surface(surface)
                // They come in order, so it is nearly always the first.
                && let Some(at) = surface.frames.iter().position(|frame| *frame == one)
            {
                surface.frames.remove(at);
            }
        }
    }

    fn news(&mut self, news: &News<'_>) -> Result<(), Fault> {
        let me = news.about;
        match news.message.means {
            Ev::Pass => self.pass_on(news),
            Ev::Error => return self.refused(news),
            Ev::DeleteId => {
                let id = news.word(0);
                if let Some(link) = &mut self.link {
                    let peer = link.peer(id);
                    link.release(id);
                    if let Peer::App(id) = peer
                        && self.objects.remove(id).is_some()
                    {
                        self.free_id(id);
                    }
                }
            }
            // The app's registries are answered by the proxy.
            Ev::Global | Ev::GlobalRemove => {}
            Ev::ToldOnce => {
                if self.objects.find(me).is_some_and(|object| !object.seen) {
                    self.pass_on(news);
                }
            }
            Ev::ReleaseBuffer => {
                if let Some(Kind::Buffer { busy, .. }) = self.kind(me) {
                    *busy = false;
                }
                self.pass_on(news);
            }
            Ev::PlanesDone => {
                if let Some(Kind::Planes { finished, .. }) = self.kind(me) {
                    *finished = true;
                }
                self.pass_on(news);
            }
            Ev::EnterOutput => self.enter_output(news),
            Ev::LeaveOutput => {
                let output = self.named(news.word(0));
                if let Some(surface) = self.objects.surface(me) {
                    surface.outputs.retain(|(known, _)| Some(*known) != output);
                }
                self.pass_on(news);
            }
            Ev::PreferredScale => self.pass_if_new(news, |kind| match kind {
                Kind::Surface(surface) => Some(&mut surface.scale),
                _ => None,
            }),
            Ev::PreferredTransform => self.pass_if_new(news, |kind| match kind {
                Kind::Surface(surface) => Some(&mut surface.transform),
                _ => None,
            }),
            Ev::PreferredFraction => self.pass_if_new(news, |kind| match kind {
                Kind::FractionalScale(told) => Some(told),
                _ => None,
            }),
            Ev::Capabilities => {
                let now = news.word(0);
                if let Some(Kind::Seat { capabilities }) = self.kind(me) {
                    *capabilities = now;
                }
                self.pass_on(news);
                self.wake();
            }
            Ev::OutputName => {
                let number = self.objects.find(me).and_then(|object| object.global);
                let name = text(news.body, news.spots.at(0));
                if let Some(global) = self
                    .globals
                    .iter_mut()
                    .find(|global| Some(global.number) == number)
                {
                    global.label = Some(name.into());
                }
                self.pass_on(news);
            }
            Ev::PointerEnter | Ev::KeyboardEnter => {
                let surface = self.named(news.word(1));
                let mut seat = None;
                if let Some(Kind::Device {
                    focus, seat: of, ..
                }) = self.kind(me)
                {
                    *focus = surface;
                    seat = *of;
                }
                self.pass_on(news);
                if news.message.means == Ev::KeyboardEnter {
                    self.offer_selection(seat, news.word(0));
                } else {
                    self.end_pointer_frame(me);
                }
            }
            Ev::PointerLeave | Ev::KeyboardLeave => {
                if let Some(Kind::Device { focus, .. }) = self.kind(me) {
                    *focus = None;
                }
                self.pass_on(news);
                if news.message.means == Ev::PointerLeave {
                    self.end_pointer_frame(me);
                }
            }
            Ev::PointerPart => {
                self.pass_on(news);
                self.end_pointer_frame(me);
            }
            Ev::AxisDiscrete => {
                let translate = self
                    .objects
                    .find(me)
                    .is_some_and(|object| object.version >= 8);
                if translate {
                    // Apps that know version 8 listen to the finer event only. One notch is 120 of its units.
                    let steps = (news.word(1) as i32).wrapping_mul(120);
                    self.tell(
                        me.id,
                        op::POINTER_AXIS_VALUE120,
                        &[news.word(0), steps as u32],
                    );
                } else {
                    self.pass_on(news);
                }
            }
            Ev::TouchDown | Ev::TouchFinished => {
                if let Some(Kind::Device { touched, .. }) = self.kind(me) {
                    // One finger up doesn't mean that all are, but a needless cancel is harmless.
                    *touched |= news.message.means == Ev::TouchDown;
                    if news.message.name == "cancel" {
                        *touched = false;
                    }
                }
                self.pass_on(news);
            }
            Ev::ConfigureWindow => self.configure_window(news),
            Ev::ConfigureSurface => {
                self.answer_configure(me, news.word(0));
                self.pass_on(news);
            }
            Ev::Cancelled => {
                self.forget_source(me);
                self.pass_on(news);
            }
            Ev::DragEnter | Ev::DragLeave => {
                if let Some(Kind::DataDevice { dragging, .. }) = self.kind(me) {
                    *dragging = news.message.means == Ev::DragEnter;
                }
                self.pass_on(news);
            }
            Ev::Selection => self.selection(news),
            Ev::ControlSelection(which) => {
                if let Some(Kind::ControlDevice(selections)) = self.kind(me) {
                    selections[usize::from(which)].offered = news.word(0) != 0;
                }
                self.pass_on(news);
            }
            Ev::TokenDone => {
                if let Some(Kind::Token { done, .. }) = self.kind(me) {
                    *done = true;
                }
                self.pass_on(news);
            }
            Ev::TextEnter | Ev::TextLeave => {
                let surface = self
                    .named(news.word(0))
                    .filter(|_| news.message.means == Ev::TextEnter);
                if let Some(Kind::TextInput { focus, .. }) = self.kind(me) {
                    *focus = surface;
                }
                self.pass_on(news);
            }
            Ev::TextDone | Ev::TextAction => {
                // Says how many commits it has seen. The app counts those before this compositor, too.
                let before = match self.kind(me) {
                    Some(Kind::TextInput { before, .. }) => *before,
                    _ => 0,
                };
                let at = news.message.args.len() - 1;
                let mut body = news.body.to_vec();
                let spot = news.spots.at(at);
                body[spot..spot + 4]
                    .copy_from_slice(&news.word(at).wrapping_add(before).to_ne_bytes());
                self.pass_on(&News {
                    body: &body,
                    fd: None,
                    ..*news
                });
            }
            Ev::InputMethodOn | Ev::InputMethodOff => {
                if let Some(Kind::InputMethod { on, .. }) = self.kind(me) {
                    *on = news.message.means == Ev::InputMethodOn;
                }
                self.pass_on(news);
            }
            Ev::InputMethodDone => {
                if let Some(Kind::InputMethod { dones, .. }) = self.kind(me) {
                    *dones = dones.wrapping_add(1);
                }
                self.pass_on(news);
            }
            Ev::On | Ev::Off | Ev::GestureBegin | Ev::GestureEnd => {
                let now = matches!(news.message.means, Ev::On | Ev::GestureBegin);
                match self.kind(me) {
                    Some(Kind::Switch(on)) => *on = now,
                    Some(Kind::Constraint { on, spent, once }) => {
                        *on = now;
                        *spent |= *once && !now;
                    }
                    _ => {}
                }
                self.pass_on(news);
            }
            Ev::ToolIn | Ev::ToolOut | Ev::ToolDown | Ev::ToolUp => {
                if let Some(Kind::Tool { near, down }) = self.kind(me) {
                    match news.message.means {
                        Ev::ToolIn => *near = true,
                        Ev::ToolOut => (*near, *down) = (false, false),
                        Ev::ToolDown => *down = true,
                        _ => *down = false,
                    }
                }
                self.pass_on(news);
            }
            Ev::PadEnter | Ev::PadLeave => {
                let surface = match news.message.means {
                    Ev::PadEnter => self.named(news.word(2)),
                    _ => None,
                };
                if let Some(Kind::Pad { focus }) = self.kind(me) {
                    *focus = surface;
                }
                self.pass_on(news);
            }
        }
        Ok(())
    }

    fn kind(&mut self, one: Ref) -> Option<&mut Kind> {
        self.objects.find_mut(one).map(|object| &mut object.kind)
    }

    /// The app's object behind an id of the compositor.
    fn named(&self, id: u32) -> Option<Ref> {
        self.objects.reference(self.link.as_ref()?.app_id(id)?)
    }

    /// Hands the event to the app, with the app's ids and serials.
    fn pass_on(&mut self, news: &News<'_>) {
        let App {
            down,
            link,
            serials,
            ..
        } = self;
        let Some(link) = link else { return };
        let start = down.begin(news.about.id, news.opcode);
        down.raw(news.body);
        if !news.message.plain {
            for (at, arg) in news.message.args.iter().enumerate() {
                let spot = news.spots.at(at);
                let place = start + HEADER + spot;
                match arg {
                    Arg::Object { optional, .. } => {
                        let id = word(news.body, spot);
                        match link.app_id(id) {
                            _ if id == 0 => {}
                            Some(id) => down.set(place, id),
                            None if *optional => down.set(place, 0),
                            None => {
                                // libwayland ends an app that hears of an object it doesn't have.
                                down.cancel(start);
                                return;
                            }
                        }
                    }
                    Arg::Serial => {
                        let serial = serials.for_app(word(news.body, spot));
                        down.set(place, serial);
                    }
                    Arg::New => down.set(place, news.new.map_or(0, |new| new.id)),
                    Arg::Fd => {
                        if let Some(fd) = &news.fd {
                            down.descriptor(start, fd.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
        down.finish(start);
    }

    /// Passes on a value unless the app has it already.
    ///
    /// A rebuilt object is told its scale again. GTK keeps some of those objects after it has freed what belongs to
    /// them, and trips over an event that comes too late. Olo found this the hard way.
    fn pass_if_new(&mut self, news: &News<'_>, place: fn(&mut Kind) -> Option<&mut Option<u32>>) {
        let value = news.word(0);
        if let Some(told) = self.kind(news.about).and_then(place)
            && told.replace(value) != Some(value)
        {
            self.pass_on(news);
        }
    }

    /// Before version 5, compositors didn't mark the end of what belongs together. Newer apps wait for that.
    fn end_pointer_frame(&mut self, pointer: Ref) {
        if self
            .objects
            .find(pointer)
            .is_some_and(|object| object.version >= 5 && object.up_version < 5)
        {
            self.tell(pointer.id, op::POINTER_FRAME, &[]);
        }
    }

    /// The new compositor says again where every window is. The app hears only of what is different.
    fn enter_output(&mut self, news: &News<'_>) {
        let Some(output) = self.named(news.word(0)) else {
            return;
        };
        let Some(surface) = self.objects.surface(news.about) else {
            return;
        };
        let known = surface
            .outputs
            .iter_mut()
            .find(|(known, _)| *known == output);
        let is_new = match known {
            Some((_, confirmed)) => std::mem::replace(confirmed, true),
            None => {
                surface.outputs.push((output, true));
                true
            }
        };
        let gone: Vec<Ref> = surface
            .outputs
            .iter()
            .filter(|(_, confirmed)| !confirmed)
            .map(|(gone, _)| *gone)
            .collect();
        surface.outputs.retain(|(_, confirmed)| *confirmed);
        if is_new {
            self.pass_on(news);
        }
        for output in gone {
            self.leave_output(news.about, output);
        }
    }

    /// Tells the app that a window isn't on this display any more.
    pub fn leave_output(&mut self, surface: Ref, output: Ref) {
        if self.objects.find(output).is_some() {
            self.tell(surface.id, op::SURFACE_LEAVE, &[output.id]);
        }
    }

    fn configure_window(&mut self, news: &News<'_>) {
        let states = array(news.body, news.spots.at(2));
        let has = |wanted: u32| {
            states
                .as_chunks::<4>()
                .0
                .iter()
                .any(|state| u32::from_ne_bytes(*state) == wanted)
        };
        let (maximized, fullscreen) = (has(MAXIMIZED), has(FULLSCREEN));
        let size = (news.word(0) as i32, news.word(1) as i32);
        let Some(Kind::Window(window)) = self.kind(news.about) else {
            return;
        };
        window.maximized = maximized;
        window.fullscreen = match (fullscreen, window.fullscreen) {
            (false, _) => None,
            (true, None) => Some(None),
            (true, known) => known,
        };
        let known = window.size;
        if size.0 > 0 && size.1 > 0 {
            window.size = size;
        }
        let xdg = window.xdg;
        if size == (0, 0)
            && !maximized
            && !fullscreen
            && let Some((width, height)) = self.size_before(xdg, known)
        {
            // "As you like" would send the window back to the size it had when it first opened.
            let mut body = news.body.to_vec();
            body[..4].copy_from_slice(&width.to_ne_bytes());
            body[4..8].copy_from_slice(&height.to_ne_bytes());
            self.pass_on(&News {
                body: &body,
                fd: None,
                ..*news
            });
            return;
        }
        self.pass_on(news);
    }

    /// The size of a window that is being rebuilt, as far as anybody told.
    fn size_before(&self, xdg: Ref, last: (i32, i32)) -> Option<(i32, i32)> {
        let object = self.objects.find(xdg)?;
        let Kind::XdgSurface { surface, .. } = object.kind else {
            return None;
        };
        if !self.objects.find(surface)?.surface()?.held {
            return None;
        }
        // The app's own word for it counts more than what it was once asked to be.
        let own = object
            .slots
            .iter()
            .find_map(|slot| slot.holds.as_ref())
            .map(|geometry| {
                let word = |at| word(&geometry.body, at) as i32;
                (word(8), word(12))
            });
        own.or(Some(last)).filter(|size| size.0 > 0 && size.1 > 0)
    }

    /// The first size after a rebuild. The proxy accepts it for the app and shows what the window showed before. The
    /// app then draws in its own time.
    fn answer_configure(&mut self, xdg: Ref, serial: u32) {
        let Some(Kind::XdgSurface { surface, .. }) = self.kind(xdg) else {
            return;
        };
        let surface = *surface;
        let Some(held) = self
            .objects
            .surface(surface)
            .map(|surface| &mut surface.held)
            .filter(|held| **held)
        else {
            return;
        };
        *held = false;
        if let Some(Kind::XdgSurface { answered, .. }) = self.kind(xdg) {
            *answered = Some(serial);
        }
        if let Some(Up::At(id)) = self.objects.find(xdg).map(|object| object.up)
            && let Some(link) = &mut self.link
        {
            link.out
                .message(id, op::XDG_SURFACE_ACK_CONFIGURE, &[serial]);
        }
        self.show(surface);
        self.stop_holding();
    }

    fn selection(&mut self, news: &News<'_>) {
        let offered = news.word(0) != 0;
        let mut replaced = None;
        if let Some(Kind::DataDevice { selection, .. }) = self.kind(news.about) {
            selection.offered = offered;
            if offered && std::mem::take(&mut selection.owed) {
                // Somebody has copied something else in the meantime.
                replaced = selection.own.take();
            }
        }
        self.pass_on(news);
        if let Some(source) = replaced {
            self.cancel(source);
        }
    }

    /// The app has the keyboard again. If it owned the clipboard before the compositor went away, it can have it back,
    /// unless there is something newer. Compositors say so together with the keyboard, but not in a fixed order.
    fn offer_selection(&mut self, seat: Option<u32>, serial: u32) {
        for device in self.selections.clone() {
            if let Some(Kind::DataDevice {
                selection,
                seat: of,
                ..
            }) = self.kind(device)
                && selection.owed
                && *of == seat
            {
                self.ask(Own::Selection { device, serial });
            }
        }
    }

    fn give_selection(&mut self, device: Ref, serial: u32) {
        let Some(Kind::DataDevice {
            selection,
            primary,
            seat,
            ..
        }) = self.kind(device)
        else {
            return;
        };
        let (Some(source), true, primary, seat) = (selection.own, selection.owed, *primary, *seat)
        else {
            return;
        };
        // The compositor listens only to the app that has the keyboard.
        let focused = self.objects.in_order().into_iter().any(|one| {
            matches!(self.objects.find(one).map(|object| &object.kind),
                Some(Kind::Device { needs: 2, focus: Some(_), seat: of, .. }) if *of == seat)
        });
        if !focused {
            return;
        }
        let up = |app: &App, one: Ref| match app.objects.find(one).map(|object| object.up) {
            Some(Up::At(id)) => Some(id),
            _ => None,
        };
        if let (Some(to), Some(from)) = (up(self, device), up(self, source))
            && let Some(link) = &mut self.link
        {
            let opcode = if primary {
                op::PRIMARY_SET_SELECTION
            } else {
                op::DATA_DEVICE_SET_SELECTION
            };
            link.out.message(to, opcode, &[from, serial]);
            if let Some(Kind::DataDevice { selection, .. }) = self.kind(device) {
                selection.owed = false;
            }
        }
    }

    // ---- the proxy's own objects ----

    fn own_event(
        &mut self,
        own: Own,
        id: u32,
        message: &Message<Ev>,
        body: &[u8],
        spots: &Spots,
    ) -> Result<(), Fault> {
        if message.destroys
            && let Some(link) = &mut self.link
            && let Peer::Own(interface, _) = link.peer(id)
        {
            link.set_peer(id, Peer::Dead(interface));
        }
        match own {
            Own::Registry if message.means == Ev::Global => {
                let name = text(body, spots.at(1));
                self.global_came(word(body, spots.at(0)), name, word(body, spots.at(2)));
            }
            Own::Registry => self.global_went(word(body, spots.at(0))),
            Own::Globals => self.ask_for_names(),
            Own::Names => self.resume(),
            Own::Settled => {
                self.refusals = 0;
                if let Some(link) = &mut self.link {
                    link.settled = true;
                    link.blame.clear();
                }
            }
            Own::Selection { device, serial } => self.give_selection(device, serial),
            Own::Output(at) => {
                if message.means == Ev::OutputName
                    && let Some(output) = self
                        .link
                        .as_mut()
                        .and_then(|link| link.announced.get_mut(at))
                {
                    output.label = Some(text(body, spots.at(0)).into());
                }
            }
            Own::Picture => {
                if message.means == Ev::ReleaseBuffer {
                    self.discard(id, op::BUFFER_DESTROY);
                }
            }
            Own::Tool => {}
        }
        Ok(())
    }

    fn global_came(&mut self, number: u32, name: &[u8], version: u32) {
        let Some(link) = &mut self.link else { return };
        if name == OWN_PROTOCOL.as_bytes() {
            link.own_global = Some(number);
            return;
        }
        let known = std::str::from_utf8(name)
            .ok()
            .and_then(|name| Interfaces::get().find(name));
        let Some(interface) =
            known.filter(|one| one.global && one.class != Class::Fixes && version > 0)
        else {
            return;
        };
        let version = version.min(interface.version);
        if link.phase != Phase::Live {
            link.announced.push(Announced {
                number,
                interface,
                version,
                label: None,
            });
            return;
        }
        self.offer_global(interface, version, (number, version), None);
    }

    fn global_went(&mut self, number: u32) {
        let Some(link) = &mut self.link else { return };
        if link.phase != Phase::Live {
            // Its place stays, because the answers about displays count on it.
            if let Some(global) = link
                .announced
                .iter_mut()
                .find(|global| global.number == number)
            {
                global.version = 0;
            }
            return;
        }
        if let Some(at) = self
            .globals
            .iter()
            .position(|global| global.up.is_some_and(|(up, _)| up == number))
        {
            self.withdraw_global(at);
        }
    }

    // ---- errors ----

    /// The compositor ends the connection. During a rebuild that is about the proxy, otherwise about the app.
    fn refused(&mut self, news: &News<'_>) -> Result<(), Fault> {
        let about = news.word(0);
        let code = news.word(1);
        let reason = String::from_utf8_lossy(text(news.body, news.spots.at(2))).into_owned();
        let Some(link) = &self.link else {
            return Ok(());
        };
        let blame = link.blame.get(&about).copied();
        let id = link.app_id(about);
        if !link.settled && self.refusals < MOST_REFUSALS {
            self.refusals += 1;
            let blame = blame.or_else(|| self.objects.reference(id?).map(Blame::Object));
            let what = self.leave_out(blame);
            return Err(Fault::Rebuild(format!("{what}: {reason}")));
        }
        let start = self.down.begin(1, op::DISPLAY_ERROR);
        self.down.word(id.unwrap_or(1));
        self.down.word(code);
        self.down.text(&reason);
        self.down.finish(start);
        Err(Fault::End(End::RefusedByCompositor { code, reason }))
    }
}
