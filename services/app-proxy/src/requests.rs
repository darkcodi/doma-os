//! From the app: each request changes the model, and goes on to the compositor if one is there.
//!
//! The checks here are those of libwayland, because nobody else can make them: an id that isn't there can't be
//! translated. Everything else is left to the compositor, which refuses what it doesn't like.

use std::cell::Cell;
use std::collections::VecDeque;
use std::os::fd::OwnedFd;
use std::rc::Rc;

use crate::app::{App, End, Sending, Unsent, code, new_object};
use crate::link::{Peer, is_later};
use crate::model::{
    Kind, MOST_OBJECTS, Object, Parent, Picture, Plane, Pool, Ref, Region, Retained, Shown, Up,
    Window,
};
use crate::protocol::{Arg, Class, Interface, Interfaces, Message, Req, Spots, op, text};
use crate::wire::{BadSize, FIRST_SERVER_ID, HEADER, Header, word};

/// No picture format has more.
const MOST_PLANES: usize = 4;

/// A request that has passed the checks.
pub struct Call<'a> {
    pub on: Ref,
    pub opcode: u16,
    pub message: &'static Message<Req>,
    pub spots: Spots,
    pub body: &'a [u8],
    pub fd: Option<Rc<OwnedFd>>,
    /// The id for the object it makes.
    pub new: Option<u32>,
}

impl Call<'_> {
    fn word(&self, argument: usize) -> u32 {
        word(self.body, self.spots.at(argument))
    }

    fn words<const N: usize>(&self, first: usize) -> [u32; N] {
        std::array::from_fn(|at| self.word(first + at))
    }
}

impl App {
    /// Takes all whole messages at the start of `bytes`. Returns how much that was.
    pub fn from_app(&mut self, bytes: &[u8], fds: &mut VecDeque<OwnedFd>) -> Result<usize, End> {
        let mut at = 0;
        loop {
            match Header::read(&bytes[at..]) {
                Ok(None) => return Ok(at),
                Ok(Some(header)) => {
                    self.request(header, &bytes[at + HEADER..at + header.size], fds)?;
                    at += header.size;
                }
                Err(BadSize(size)) => {
                    return Err(End::malformed(format!("a message can't have {size} bytes")));
                }
            }
        }
    }

    fn request(
        &mut self,
        header: Header,
        body: &[u8],
        fds: &mut VecDeque<OwnedFd>,
    ) -> Result<(), End> {
        let id = header.object;
        let Some(object) = self.objects.get(id).filter(|object| !object.dying) else {
            return Err(refused(
                1,
                code::INVALID_OBJECT,
                format!("invalid object {id}"),
            ));
        };
        let (interface, version, on) = (
            object.interface,
            object.version,
            Ref {
                id,
                number: object.number,
            },
        );
        let opcode = header.opcode;
        let Some(message) = interface
            .request(opcode)
            .filter(|message| message.since <= version)
        else {
            let reason = format!("invalid method {opcode}, object {}#{id}", interface.name);
            return Err(refused(1, code::INVALID_METHOD, reason));
        };
        let broken = || {
            End::malformed(format!(
                "invalid arguments for {}#{id}.{}",
                interface.name, message.name
            ))
        };
        let spots = message.spots(body).map_err(|_| broken())?;
        let fd = match message.has_fd {
            true => Some(Rc::new(fds.pop_front().ok_or_else(broken)?)),
            false => None,
        };
        let mut new = None;
        for (at, arg) in message.args.iter().enumerate() {
            match arg {
                Arg::Object {
                    optional,
                    interface,
                } => {
                    let named = word(body, spots.at(at));
                    let fits = match self.objects.get(named) {
                        _ if named == 0 => *optional,
                        Some(object) => {
                            !object.dying
                                && interface.is_none_or(|name| name == object.interface.name)
                        }
                        None => false,
                    };
                    if !fits {
                        return Err(refused(
                            1,
                            code::INVALID_OBJECT,
                            format!("invalid object {named}"),
                        ));
                    }
                }
                Arg::New => {
                    let id = word(body, spots.at(at));
                    if self.objects.check(id).is_err() {
                        return Err(refused(
                            1,
                            code::INVALID_OBJECT,
                            format!("invalid new id {id}"),
                        ));
                    }
                    new = Some(id);
                }
                _ => {}
            }
        }
        self.act(Call {
            on,
            opcode,
            message,
            spots,
            body,
            fd,
            new,
        })?;
        if self.objects.count() > MOST_OBJECTS || self.budget.exceeded() {
            let (bytes, descriptors) = self.budget.used();
            let reason = format!(
                "too much to remember: {} objects, {bytes} bytes, {descriptors} files",
                self.objects.count()
            );
            return Err(refused(1, code::NO_MEMORY, reason));
        }
        Ok(())
    }

    fn act(&mut self, call: Call<'_>) -> Result<(), End> {
        if call.message.destroys {
            self.destroy(&call);
            return Ok(());
        }
        match call.message.means {
            Req::Pass => {
                let _ = self.pass(&call, None);
            }
            Req::Create => self.create(&call),
            Req::Keep(key) => {
                let kept = self.keep(&call);
                if let Some(object) = self.objects.find_mut(call.on) {
                    object.slot(key).holds = Some(kept);
                }
                let _ = self.pass(&call, None);
            }
            Req::OnCommit(key) => {
                self.keep_until_commit(&call, key);
                if self.takes_content(self.anchor_of(call.on)) {
                    let _ = self.pass(&call, None);
                }
            }
            Req::Collect => {
                let kept = self.keep(&call);
                if let Some(object) = self.objects.find_mut(call.on) {
                    object.collected.push(kept);
                }
                let _ = self.pass(&call, None);
            }
            Req::KeepForWindow(key) => {
                let kept = self.keep(&call);
                let manager = self.parent(call.on);
                if let Some(window) = self.window(call.word(0)) {
                    window.settings.retain(|(known, _, _)| *known != key);
                    window.settings.push((key, manager, kept));
                }
                let _ = self.pass(&call, None);
            }
            Req::Sync => {
                self.insert(&call, Kind::Callback(None));
                self.pass_new(&call);
            }
            Req::GetRegistry => self.get_registry(&call),
            Req::Bind => self.bind_global(&call)?,
            Req::DestroyRegistry => {
                let id = call.word(0);
                self.registries.retain(|registry| registry.id != id);
                self.objects.remove(id);
                self.free_id(id);
            }
            // The proxy never offers the number of a global twice, so it needs no permission.
            Req::AckGlobalRemove => {}
            Req::CreateBuffer => {
                let picture = self.picture(&call);
                self.insert(
                    &call,
                    Kind::Buffer {
                        picture,
                        busy: false,
                    },
                );
                self.pass_new(&call);
            }
            Req::ResizePool => {
                if let Some(Kind::Pool(pool)) =
                    self.objects.find(call.on).map(|object| &object.kind)
                {
                    let pool = pool.clone();
                    pool.size.set(call.word(0));
                    let _ = self.pass(&call, None);
                    self.forget_pool(&pool, true);
                }
            }
            Req::AddPlane => {
                let charge = Rc::new(self.budget.charge(0, 1));
                let words = call.words(1);
                if let Some(Kind::Planes { planes, .. }) = self
                    .objects
                    .find_mut(call.on)
                    .map(|object| &mut object.kind)
                    && let Some(fd) = &call.fd
                    && planes.len() < MOST_PLANES
                {
                    planes.push(Plane {
                        fd: fd.clone(),
                        words,
                        _charge: charge,
                    });
                }
                let _ = self.pass(&call, None);
            }
            Req::CreateFromPlanes => {
                let words = call.words(0);
                if let Some(Kind::Planes { wanted, .. }) = self
                    .objects
                    .find_mut(call.on)
                    .map(|object| &mut object.kind)
                {
                    *wanted = Some(words);
                }
                if self.pass(&call, None) == Err(Unsent::Never) {
                    self.give_up(call.on);
                }
            }
            Req::AddRectangle | Req::SubtractRectangle => {
                let add = call.message.means == Req::AddRectangle;
                let rectangle = call.words(0);
                if let Some(Kind::Region(region)) = self
                    .objects
                    .find_mut(call.on)
                    .map(|object| &mut object.kind)
                {
                    Rc::make_mut(region).change(add, rectangle);
                }
                let _ = self.pass(&call, None);
            }
            Req::Attach => {
                let shown = self.objects.get(call.word(0)).map(|object| Shown {
                    picture: match &object.kind {
                        Kind::Buffer { picture, .. } => picture.clone(),
                        _ => None,
                    },
                    buffer: Ref {
                        id: call.word(0),
                        number: object.number,
                    },
                });
                if let Some(surface) = self.objects.surface(call.on) {
                    surface.next = Some(shown);
                }
                self.pass_content(&call);
            }
            Req::Damage => self.pass_content(&call),
            Req::DamageBuffer => {
                let old = self
                    .objects
                    .find(call.on)
                    .is_some_and(|object| object.up_version < call.message.since);
                if old && self.takes_content(Some(call.on)) {
                    // Counted in other units there, so take all of it.
                    self.damage_everything(call.on);
                } else {
                    self.pass_content(&call);
                }
            }
            Req::Frame => {
                let Some(frame) = self.insert(&call, Kind::Callback(Some(call.on))) else {
                    return Ok(());
                };
                if let Some(surface) = self.objects.surface(call.on) {
                    surface.next_frames.push(frame);
                }
                if self.takes_content(Some(call.on)) {
                    self.pass_new(&call);
                }
            }
            Req::Commit => self.commit(&call),
            Req::PlaceAbove | Req::PlaceBelow => {
                let above = call.message.means == Req::PlaceAbove;
                self.restack(call.on, call.word(0), above);
                if self.takes_content(self.anchor_of(call.on)) {
                    let _ = self.pass(&call, None);
                }
            }
            Req::AckConfigure => {
                let answered = match self.objects.find(call.on).map(|object| &object.kind) {
                    Some(Kind::XdgSurface { answered, .. }) => *answered,
                    _ => None,
                };
                // The proxy answers the first configure of a new compositor itself. Twice would be an error.
                let known = self.serials.for_compositor(call.word(0));
                if known.is_some_and(|serial| answered.is_none_or(|last| is_later(serial, last))) {
                    let _ = self.pass(&call, None);
                }
            }
            Req::SetMaximized(on) => {
                if let Some(window) = self.window(call.on.id) {
                    window.maximized = on;
                }
                let _ = self.pass(&call, None);
            }
            Req::SetFullscreen(on) => {
                let output = if on {
                    self.objects.reference(call.word(0))
                } else {
                    None
                };
                if let Some(window) = self.window(call.on.id) {
                    window.fullscreen = on.then_some(output);
                }
                let _ = self.pass(&call, None);
            }
            Req::GrabPopup => {
                if self.pass(&call, None).is_err() && self.is_there(call.on) {
                    // The click that opened it was on a compositor that is gone. A menu that can't take the pointer
                    // would never close again.
                    self.tell(call.on.id, op::POPUP_DONE, &[]);
                }
            }
            Req::StartDrag => {
                let source = self.objects.reference(call.word(0));
                if let Some(Kind::Source { dragged }) = source
                    .and_then(|source| self.objects.find_mut(source))
                    .map(|object| &mut object.kind)
                {
                    *dragged = true;
                }
                if self.pass(&call, None).is_err()
                    && let Some(source) = source
                {
                    self.cancel(source);
                }
            }
            Req::SetSelection => {
                let own = self.objects.reference(call.word(0));
                let sent = self.pass(&call, None).is_ok();
                if let Some(Kind::DataDevice { selection, .. }) = self
                    .objects
                    .find_mut(call.on)
                    .map(|object| &mut object.kind)
                {
                    selection.own = own;
                    selection.owed = !sent && own.is_some();
                }
            }
            Req::ControlSelection(which) => {
                let own = self.objects.reference(call.word(0));
                if let Some(Kind::ControlDevice(selections)) = self
                    .objects
                    .find_mut(call.on)
                    .map(|object| &mut object.kind)
                {
                    selections[usize::from(which)].own = own;
                }
                let _ = self.pass(&call, None);
            }
            Req::CommitText => {
                if let Some(Kind::TextInput { commits, .. }) = self
                    .objects
                    .find_mut(call.on)
                    .map(|object| &mut object.kind)
                {
                    *commits = commits.wrapping_add(1);
                }
                let _ = self.pass(&call, None);
            }
            Req::CommitInputMethod => {
                // Says how many `done` it has seen. This compositor has only sent the later ones.
                if let Some(Kind::InputMethod { before, .. }) =
                    self.objects.find(call.on).map(|object| &object.kind)
                    && let Some(count) = call.word(0).checked_sub(*before)
                {
                    let _ = self.pass(
                        &Call {
                            body: &count.to_ne_bytes(),
                            ..call
                        },
                        None,
                    );
                }
            }
            Req::CommitToken => {
                if let Some(Kind::Token { committed, .. }) = self
                    .objects
                    .find_mut(call.on)
                    .map(|object| &mut object.kind)
                {
                    *committed = true;
                }
                if self.pass(&call, None) == Err(Unsent::Never) {
                    self.give_up(call.on);
                }
            }
            Req::SetIcon => {
                let icon = match self.objects.get(call.word(1)).map(|object| &object.kind) {
                    Some(Kind::Icon(icon)) => Some(icon.clone()),
                    _ => None,
                };
                let manager = self.parent(call.on);
                if let Some(window) = self.window(call.word(0)) {
                    window.icon = icon.map(|icon| (manager, icon));
                }
                let _ = self.pass(&call, None);
            }
            Req::IconName => {
                let kept = self.keep(&call);
                if let Some(Kind::Icon(icon)) = self
                    .objects
                    .find_mut(call.on)
                    .map(|object| &mut object.kind)
                {
                    Rc::make_mut(icon).name = Some(kept);
                }
                let _ = self.pass(&call, None);
            }
            Req::IconBuffer => {
                let picture = match self.objects.get(call.word(0)).map(|object| &object.kind) {
                    Some(Kind::Buffer { picture, .. }) => picture.clone(),
                    _ => None,
                };
                if let Some(Kind::Icon(icon)) = self
                    .objects
                    .find_mut(call.on)
                    .map(|object| &mut object.kind)
                    && let Some(picture) = picture
                {
                    Rc::make_mut(icon).add(picture, call.word(1));
                }
                let _ = self.pass(&call, None);
            }
            Req::Feedback => {
                let Some(feedback) = self.insert(&call, Kind::Plain) else {
                    return Ok(());
                };
                if self.pass_new(&call).is_none() {
                    self.give_up(feedback);
                }
            }
        }
        Ok(())
    }

    // ---- passing on ----

    /// Sends the request to the compositor. Returns the compositor's id for a new object.
    fn pass(&mut self, call: &Call<'_>, new: Option<Peer>) -> Result<u32, Unsent> {
        let Some(object) = self.objects.find(call.on) else {
            return Err(Unsent::Never);
        };
        let to = match object.up {
            Up::At(id) => id,
            Up::Later => return Err(Unsent::Later),
            Up::Never => return Err(Unsent::Never),
        };
        if call.message.since > object.up_version {
            // The app learned about this from a newer compositor. All such requests are optional.
            return Err(Unsent::Never);
        }
        self.send(Sending {
            to,
            opcode: call.opcode,
            message: call.message,
            spots: call.spots,
            body: call.body,
            fd: call.fd.clone(),
            newest: None,
            region: None,
            new,
        })
    }

    /// Sends the request that makes the object `call.new`, which is in the model already.
    fn pass_new(&mut self, call: &Call<'_>) -> Option<u32> {
        let new = call.new?;
        let sent = self.pass(call, Some(Peer::App(new)));
        if let Some(object) = self.objects.get_mut(new) {
            object.up = match sent {
                Ok(id) => Up::At(id),
                Err(Unsent::Later) => Up::Later,
                Err(Unsent::Never) => Up::Never,
            };
        }
        sent.ok()
    }

    /// Passes on something that belongs to a surface's next commit.
    fn pass_content(&mut self, call: &Call<'_>) {
        if self.takes_content(Some(call.on)) {
            let _ = self.pass(call, None);
        }
    }

    /// A window that is being rebuilt can't show anything before the compositor has given it a size. Until then its
    /// content stays in the model, and [`App::show`] sends all of it at once.
    fn takes_content(&self, surface: Option<Ref>) -> bool {
        match surface
            .and_then(|surface| self.objects.find(surface))
            .and_then(Object::surface)
        {
            Some(surface) => !surface.held,
            None => true,
        }
    }

    /// The surface whose commit makes the settings of `object` count. For a surface, that is itself.
    fn anchor_of(&self, one: Ref) -> Option<Ref> {
        let object = self.objects.find(one)?;
        if object.surface().is_some() {
            Some(one)
        } else {
            object.anchor
        }
    }

    fn is_there(&self, object: Ref) -> bool {
        self.objects
            .find(object)
            .is_some_and(|object| matches!(object.up, Up::At(_)))
    }

    // ---- remembering ----

    /// A copy of the request that can be sent again.
    fn keep(&self, call: &Call<'_>) -> Rc<Retained> {
        let mut region = None;
        for (at, arg) in call.message.args.iter().enumerate() {
            if let Arg::Object {
                interface: Some("wl_region"),
                ..
            } = arg
                && let Some(Kind::Region(named)) =
                    self.objects.get(call.word(at)).map(|object| &object.kind)
            {
                region = Some(named.clone());
            }
        }
        let rectangles = region
            .as_ref()
            .map_or(0, |region: &Rc<Region>| region.rectangles.len());
        let bytes =
            size_of::<Retained>() + call.body.len() + rectangles * size_of::<(bool, [u32; 4])>();
        Rc::new(Retained {
            opcode: call.opcode,
            newest: self.objects.newest(),
            body: call.body.into(),
            fd: call.fd.clone(),
            region,
            charge: self.budget.charge(bytes, usize::from(call.fd.is_some())),
        })
    }

    fn keep_until_commit(&mut self, call: &Call<'_>, key: u8) {
        let kept = self.keep(call);
        let anchor = self.anchor_of(call.on);
        let Some(object) = self.objects.find_mut(call.on) else {
            return;
        };
        let first = !std::mem::replace(&mut object.anchored, true);
        let changed = object.slots.iter().any(|slot| slot.waits.is_some());
        object.slot(key).waits = Some(kept);
        if let Some(surface) = anchor.and_then(|anchor| self.objects.surface(anchor)) {
            if first {
                surface.anchored.push(call.on);
            }
            if !changed {
                surface.changed.push(call.on);
            }
        }
    }

    /// How to reach `object` later, when it may be gone.
    pub fn parent(&self, object: Ref) -> Rc<Parent> {
        let known = self.objects.find(object);
        Rc::new(Parent {
            object,
            interface: known.map_or_else(
                || Interfaces::get().known("wl_display"),
                |known| known.interface,
            ),
            version: known.map_or(1, |known| known.version),
            global: known.and_then(|known| known.global),
        })
    }

    fn window(&mut self, id: u32) -> Option<&mut Window> {
        match self.objects.get_mut(id).map(|object| &mut object.kind) {
            Some(Kind::Window(window)) => Some(window),
            _ => None,
        }
    }

    /// Puts the object that `call` makes into the model.
    fn insert(&mut self, call: &Call<'_>, kind: Kind) -> Option<Ref> {
        let interface: &'static Interface = Interfaces::get().find(call.message.child?)?;
        let version = self.objects.find(call.on)?.version;
        let mut object = new_object(interface, version, self.objects.next_number(), kind);
        object.parent = Some(self.parent(call.on));
        Some(self.objects.insert(call.new?, object))
    }

    /// Makes an object that a repeated request will make again.
    fn create(&mut self, call: &Call<'_>) {
        // The object itself is newer than the request, so the request can't mean it.
        let kept = self.keep(call);
        let Some(class) = call
            .message
            .child
            .and_then(|name| Interfaces::get().find(name))
            .map(|child| child.class)
        else {
            return;
        };
        // The first surface a request names is the one that the new object is about.
        let surfaces: Vec<Ref> = call
            .message
            .args
            .iter()
            .enumerate()
            .filter(|(_, arg)| {
                matches!(
                    arg,
                    Arg::Object {
                        interface: Some("wl_surface"),
                        ..
                    }
                )
            })
            .filter_map(|(at, _)| self.objects.reference(call.word(at)))
            .collect();
        let global_of = |id: u32| self.objects.get(id).and_then(|object| object.global);
        let kind = match class {
            Class::Surface => Kind::Surface(Box::default()),
            Class::Region => Kind::Region(Rc::new(Region::default())),
            Class::Pool => match &call.fd {
                Some(fd) => Kind::Pool(Rc::new(Pool {
                    fd: fd.clone(),
                    size: Cell::new(call.word(2)),
                    _charge: self.budget.charge(size_of::<Pool>(), 1),
                })),
                None => return,
            },
            Class::Planes => Kind::Planes {
                planes: Vec::new(),
                wanted: None,
                finished: false,
            },
            Class::Subsurface => match surfaces[..] {
                [surface, parent] => Kind::Subsurface { surface, parent },
                _ => return,
            },
            Class::XdgSurface => match surfaces[..] {
                [surface] => Kind::XdgSurface {
                    surface,
                    role: None,
                    begun: false,
                    answered: None,
                },
                _ => return,
            },
            Class::Toplevel => {
                self.windows.set(self.windows.get().wrapping_add(1));
                Kind::Window(Box::new(Window {
                    xdg: call.on,
                    number: self.windows.get(),
                    maximized: false,
                    fullscreen: None,
                    size: (0, 0),
                    settings: Vec::new(),
                    icon: None,
                }))
            }
            Class::Popup => Kind::Popup { xdg: call.on },
            Class::Pointer | Class::Keyboard | Class::Touch => Kind::Device {
                needs: match class {
                    Class::Pointer => 1,
                    Class::Keyboard => 2,
                    _ => 4,
                },
                seat: global_of(call.on.id),
                focus: None,
                touched: false,
            },
            Class::DataDevice => Kind::DataDevice {
                primary: call.message.child != Some("wl_data_device"),
                seat: global_of(call.word(1)),
                dragging: false,
                selection: Default::default(),
            },
            Class::ControlDevice => Kind::ControlDevice(Default::default()),
            Class::Source => Kind::Source { dragged: false },
            Class::TextInput => Kind::TextInput {
                focus: None,
                commits: 0,
                before: 0,
            },
            Class::InputMethod => Kind::InputMethod {
                on: false,
                dones: 0,
                before: 0,
            },
            Class::Token => Kind::Token {
                committed: false,
                done: false,
            },
            Class::Icon => Kind::Icon(Default::default()),
            Class::FractionalScale => Kind::FractionalScale(None),
            // The last argument says how long it lasts, and one means once.
            Class::Constraint => Kind::Constraint {
                once: call.word(4) == 1,
                on: false,
                spent: false,
            },
            Class::Gesture | Class::IdleNotification | Class::Inhibitor => Kind::Switch(false),
            Class::CursorShape => Kind::CursorShape {
                seat: match self.objects.get(call.word(1)).map(|object| &object.kind) {
                    Some(Kind::Device { seat, .. }) => *seat,
                    _ => None,
                },
            },
            _ => Kind::Plain,
        };
        let Some(made) = self.insert(call, kind) else {
            return;
        };
        if let Some(object) = self.objects.find_mut(made) {
            // A pool can be needed after its object is gone, so it remembers for itself how to be made.
            object.request = (class != Class::Pool).then_some(kept);
            object.anchor = match class {
                Class::Subsurface => surfaces.get(1).copied(),
                _ => surfaces.first().copied(),
            };
        }
        match class {
            Class::Subsurface => {
                if let Some(surface) = self.objects.surface(surfaces[0]) {
                    surface.part = Some(made);
                }
                if let Some(parent) = self.objects.surface(surfaces[1]) {
                    if parent.stack.is_empty() {
                        parent.stack.push(surfaces[1]);
                    }
                    parent.stack.retain(|one| *one != surfaces[0]);
                    parent.stack.push(surfaces[0]);
                }
            }
            Class::XdgSurface => {
                if let Some(surface) = self.objects.surface(surfaces[0]) {
                    surface.xdg = Some(made);
                }
            }
            Class::Toplevel | Class::Popup => {
                if let Some(Kind::XdgSurface { role, begun, .. }) = self
                    .objects
                    .find_mut(call.on)
                    .map(|object| &mut object.kind)
                {
                    (*role, *begun) = (Some(made), false);
                }
            }
            Class::DataDevice | Class::ControlDevice => self.selections.push(made),
            _ => {}
        }
        self.make(made);
    }

    /// How to make the buffer again that `call` makes.
    fn picture(&self, call: &Call<'_>) -> Option<Rc<Picture>> {
        Some(Rc::new(match &self.objects.find(call.on)?.kind {
            Kind::Pool(pool) => Picture::Shared {
                pool: pool.clone(),
                words: call.words(1),
            },
            Kind::Planes { planes, .. } => Picture::Planes {
                planes: planes.clone().into(),
                words: call.words(1),
            },
            _ => Picture::Pixel(call.words(1)),
        }))
    }

    // ---- globals ----

    fn get_registry(&mut self, call: &Call<'_>) {
        let Some(registry) = self.insert(call, Kind::Plain) else {
            return;
        };
        // The compositor knows only the proxy's own registry.
        if let Some(object) = self.objects.find_mut(registry) {
            object.up = Up::Never;
        }
        self.registries.push(registry);
        for at in 0..self.globals.len() {
            let global = &self.globals[at];
            if let Some((_, version)) = global.up {
                let (number, interface) = (global.number, global.interface.name);
                self.tell_global(registry, number, interface, version);
            }
        }
    }

    pub fn tell_global(&mut self, registry: Ref, number: u32, interface: &str, version: u32) {
        let start = self.down.begin(registry.id, op::REGISTRY_GLOBAL);
        self.down.word(number);
        self.down.text(interface);
        self.down.word(version);
        self.down.finish(start);
    }

    fn bind_global(&mut self, call: &Call<'_>) -> Result<(), End> {
        let (number, version) = (call.word(0), call.word(2));
        let name = text(call.body, call.spots.at(1));
        let refuse = |why: &str| {
            let name = String::from_utf8_lossy(name).into_owned();
            Err(refused(
                call.on.id,
                code::INVALID_OBJECT,
                format!("{why} global {name} ({number})"),
            ))
        };
        let Some(interface) = std::str::from_utf8(name)
            .ok()
            .and_then(|name| Interfaces::get().find(name))
            .filter(|one| one.global)
        else {
            return refuse("invalid");
        };
        let Some(id) = call.new else {
            return refuse("invalid");
        };
        let known = self.globals.iter().find(|global| global.number == number);
        match known {
            Some(global) if global.interface.name != interface.name => {
                return refuse("invalid interface for");
            }
            Some(global) if version == 0 || version > global.version => {
                return refuse("invalid version for");
            }
            // It has been there and is gone. The app can't know yet.
            None if number == 0
                || number >= self.next_global
                || version == 0
                || version > interface.version =>
            {
                return refuse("invalid");
            }
            _ => {}
        }
        let kind = match interface.class {
            Class::Seat => Kind::Seat { capabilities: 0 },
            _ => Kind::Plain,
        };
        let mut object = new_object(interface, version, self.objects.next_number(), kind);
        object.global = Some(number);
        let made = self.objects.insert(id, object);
        self.make(made);
        Ok(())
    }

    // ---- content ----

    fn commit(&mut self, call: &Call<'_>) {
        let passes = self.is_there(call.on) && self.takes_content(Some(call.on));
        let Some(surface) = self.objects.surface(call.on) else {
            return;
        };
        let changed = std::mem::take(&mut surface.changed);
        let frames = std::mem::take(&mut surface.next_frames);
        surface.frames.extend(frames);
        surface.committed = true;
        let next = surface.next.take();
        let xdg = surface.xdg;
        let mut before = None;
        let attached = next.is_some();
        if let Some(next) = next {
            before = std::mem::replace(&mut surface.shown, next);
        }
        let now = surface.shown.as_ref().map(|shown| shown.buffer);
        for object in changed {
            for slot in self
                .objects
                .find_mut(object)
                .map_or(&mut [][..], |object| &mut object.slots)
            {
                if let Some(waits) = slot.waits.take() {
                    slot.holds = Some(waits);
                }
            }
        }
        if attached {
            if let Some(Kind::Buffer { busy, .. }) = now
                .and_then(|now| self.objects.find_mut(now))
                .map(|object| &mut object.kind)
            {
                *busy = true;
            }
            // No compositor has seen the one before, so none will ever give it back.
            if !passes
                && let Some(before) = before.as_ref().filter(|before| Some(before.buffer) != now)
            {
                self.give_back(before.buffer);
            }
        }
        if let Some(xdg) = xdg {
            self.commit_window(xdg, attached && before.is_some() && now.is_none());
        }
        self.pass_content(call);
    }

    /// The first commit of a window asks for its size. Taking its picture away starts over.
    fn commit_window(&mut self, xdg: Ref, taken_away: bool) {
        let Some(Kind::XdgSurface {
            role: Some(role),
            begun,
            ..
        }) = self.objects.find_mut(xdg).map(|object| &mut object.kind)
        else {
            return;
        };
        *begun = !taken_away;
        let role = *role;
        if taken_away
            && let Some(object) = self.objects.find_mut(role)
            && let Kind::Window(window) = &mut object.kind
        {
            // xdg-shell says that a window without content has forgotten its title and everything else.
            window.maximized = false;
            window.fullscreen = None;
            window.size = (0, 0);
            window.settings.clear();
            window.icon = None;
            object.slots.clear();
        }
    }

    /// Tells the app that it may draw into a buffer again.
    pub fn give_back(&mut self, buffer: Ref) {
        if let Some(object) = self.objects.find_mut(buffer)
            && let Kind::Buffer { busy, .. } = &mut object.kind
            && *busy
        {
            *busy = false;
            self.tell(buffer.id, op::BUFFER_RELEASE, &[]);
        }
    }

    fn restack(&mut self, part: Ref, sibling: u32, above: bool) {
        let Some(Kind::Subsurface { surface, parent }) =
            self.objects.find(part).map(|object| &object.kind)
        else {
            return;
        };
        let (surface, parent) = (*surface, *parent);
        let Some(parent) = self.objects.surface(parent) else {
            return;
        };
        if surface.id == sibling || !parent.stack.iter().any(|one| one.id == sibling) {
            return;
        }
        parent.stack.retain(|one| *one != surface);
        if let Some(at) = parent.stack.iter().position(|one| one.id == sibling) {
            parent
                .stack
                .insert(if above { at + 1 } else { at }, surface);
        }
    }

    // ---- the end of an object ----

    fn destroy(&mut self, call: &Call<'_>) {
        self.let_go(call.on);
        let id = call.on.id;
        let Some(object) = self.objects.get_mut(id) else {
            return;
        };
        let (up, understood, interface) = (
            object.up,
            call.message.since <= object.up_version,
            object.interface,
        );
        if let Up::At(there) = up
            && let Some(link) = &mut self.link
        {
            if understood {
                link.out.message(there, call.opcode, &[]);
            }
            if understood && id < FIRST_SERVER_ID {
                // Events that are on their way may still name it. The app gets its id back when the compositor does.
                object.dying = true;
                object.kind = Kind::Plain;
                (object.request, object.parent) = (None, None);
                (object.slots, object.collected) = (Vec::new(), Vec::new());
                return;
            }
            // An older compositor doesn't know this request, and keeps an object that nobody listens to any more.
            link.set_peer(there, Peer::Dead(interface));
        }
        self.objects.remove(id);
        self.free_id(id);
    }

    /// Unties an object from the others before it goes.
    fn let_go(&mut self, one: Ref) {
        let Some(object) = self.objects.find(one) else {
            return;
        };
        if let Some(anchor) = object.anchor.filter(|_| object.anchored)
            && let Some(surface) = self.objects.surface(anchor)
        {
            surface.anchored.retain(|other| *other != one);
            surface.changed.retain(|other| *other != one);
        }
        let Some(object) = self.objects.find(one) else {
            return;
        };
        let there = matches!(object.up, Up::At(_));
        match &object.kind {
            Kind::Surface(surface) => {
                let (part, shown, held) = (surface.part, surface.shown.clone(), surface.held);
                let frames: Vec<Ref> = surface
                    .frames
                    .iter()
                    .chain(&surface.next_frames)
                    .copied()
                    .collect();
                // The compositor lets go of those it knows.
                for frame in frames {
                    self.drop_callback(frame);
                }
                let parent = match part
                    .and_then(|part| self.objects.find(part))
                    .map(|part| &part.kind)
                {
                    Some(Kind::Subsurface { parent, .. }) => Some(*parent),
                    _ => None,
                };
                if let Some(parent) = parent.and_then(|parent| self.objects.surface(parent)) {
                    parent.stack.retain(|other| *other != one);
                }
                // Nobody else will: the compositor has never seen it here.
                if let Some(shown) = shown.filter(|_| !there || held) {
                    self.give_back(shown.buffer);
                }
                if held {
                    self.stop_holding();
                }
            }
            Kind::Subsurface { surface, parent } => {
                let (surface, parent) = (*surface, *parent);
                if let Some(surface) = self.objects.surface(surface) {
                    surface.part = None;
                }
                if let Some(parent) = self.objects.surface(parent) {
                    parent.stack.retain(|other| *other != surface);
                }
            }
            Kind::XdgSurface { surface, .. } => {
                let surface = *surface;
                self.release_surface(surface);
                if let Some(surface) = self.objects.surface(surface) {
                    surface.xdg = None;
                }
            }
            Kind::Popup { xdg } => self.end_role(*xdg),
            Kind::Window(window) => self.end_role(window.xdg),
            Kind::Pool(pool) => {
                let pool = pool.clone();
                self.forget_pool(&pool, false);
            }
            Kind::DataDevice { .. } | Kind::ControlDevice(_) => {
                self.selections.retain(|other| *other != one)
            }
            Kind::Source { .. } => self.forget_source(one),
            _ => {}
        }
    }

    fn end_role(&mut self, xdg: Ref) {
        if let Some(Kind::XdgSurface {
            role,
            begun,
            surface,
            ..
        }) = self.objects.find_mut(xdg).map(|object| &mut object.kind)
        {
            (*role, *begun) = (None, false);
            let surface = *surface;
            self.release_surface(surface);
        }
    }

    /// The source is no longer what any clipboard of this app holds.
    pub fn forget_source(&mut self, source: Ref) {
        for at in 0..self.selections.len() {
            let selections = match self
                .objects
                .find_mut(self.selections[at])
                .map(|object| &mut object.kind)
            {
                Some(Kind::DataDevice { selection, .. }) => std::slice::from_mut(selection),
                Some(Kind::ControlDevice(selections)) => &mut selections[..],
                _ => continue,
            };
            for selection in selections
                .iter_mut()
                .filter(|selection| selection.own == Some(source))
            {
                (selection.own, selection.owed) = (None, false);
            }
        }
    }
}

fn refused(object: u32, code: u32, reason: String) -> End {
    End::Refused {
        object,
        code,
        reason,
    }
}
