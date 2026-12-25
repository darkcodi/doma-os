//! There is a new compositor. Everything the model holds is made there again.
//!
//! The order matters, because the compositor checks it: first all objects, oldest first, so that whatever an object
//! refers to is there. Then what they were set to. Then the content, from the innermost subsurface outwards. A window
//! asks for its size first and gets its content once the answer is here, see [`App::answer_configure`].
//!
//! The first compositor takes the same way, with nothing to make yet.

use std::collections::HashSet;
use std::rc::Rc;

use crate::app::{App, Global, Unsent, send_bind};
use crate::link::{Blame, Link, Own, Peer, Phase};
use crate::model::{
    Icon, Kind, Object, Parent, Picture, Plane, Pool, Ref, Retained, Shown, Slot, Up,
};
use crate::protocol::{Class, Interface, Interfaces, OWN_PROTOCOL, Req, op};

/// The version of the private protocol that the proxy speaks.
const OWN_VERSION: u32 = 1;
/// Displays tell their connector from this version on.
const OUTPUT_NAMES: u32 = 4;
/// Pictures on the graphics card can be made in one step from this version on.
const CREATE_IMMED: u32 = 2;
/// Damage can be counted in the picture's own pixels from this version on.
const DAMAGE_BUFFER: u32 = 4;

impl App {
    // ---- finding the globals again ----

    /// All globals are known. With several displays, their order means nothing: ask which is which.
    pub fn ask_for_names(&mut self) {
        let Some(link) = &mut self.link else { return };
        let is_output = |interface: &Interface| interface.class == Class::Output;
        let outputs = link
            .announced
            .iter()
            .filter(|global| is_output(global.interface))
            .count();
        let known = self
            .globals
            .iter()
            .filter(|global| is_output(global.interface) && global.up.is_some());
        if outputs < 2 && known.count() < 2 || self.compositors == 0 {
            self.resume();
            return;
        }
        link.phase = Phase::Names;
        for at in 0..link.announced.len() {
            let global = &link.announced[at];
            if is_output(global.interface) && global.version >= OUTPUT_NAMES {
                let (number, interface) = (global.number, global.interface);
                let id = link.allocate(Peer::Own(interface, Own::Output(at)));
                send_bind(link, number, interface.name, OUTPUT_NAMES, id);
            }
        }
        self.ask(Own::Names);
    }

    /// Gives every global of the app its counterpart on this compositor.
    fn match_globals(&mut self) {
        let Some(link) = &mut self.link else { return };
        let mut announced = std::mem::take(&mut link.announced);
        announced.retain(|global| global.version > 0);
        // In the order the last compositor had them. The app's own numbers can be in another one after a display came
        // and went.
        let mut known: Vec<usize> = (0..self.globals.len()).collect();
        known.sort_by_key(|at| self.globals[*at].up.map_or(u32::MAX, |(number, _)| number));
        let mut taken = vec![false; announced.len()];
        let mut gone = Vec::new();
        for by_name in [true, false] {
            for at in std::mem::take(&mut known) {
                let global = &mut self.globals[at];
                if global.interface.class == Class::Fixes {
                    continue;
                }
                let found = announced.iter().enumerate().position(|(at, new)| {
                    !taken[at]
                        && new.interface.name == global.interface.name
                        && (!by_name || global.label.is_some() && new.label == global.label)
                });
                match found {
                    Some(found) => {
                        taken[found] = true;
                        let new = &announced[found];
                        global.up = Some((new.number, new.version));
                        global.version = global.version.max(new.version);
                        global.label = new.label.clone().or(global.label.take());
                    }
                    None if by_name => known.push(at),
                    None => gone.push(at),
                }
            }
        }
        gone.sort_unstable();
        for at in gone.into_iter().rev() {
            self.withdraw_global(at);
        }
        for (new, _) in announced.into_iter().zip(taken).filter(|(_, taken)| !taken) {
            self.offer_global(
                new.interface,
                new.version,
                (new.number, new.version),
                new.label,
            );
        }
    }

    /// Tells the app of a global it doesn't know.
    pub fn offer_global(
        &mut self,
        interface: &'static Interface,
        version: u32,
        up: (u32, u32),
        label: Option<Box<[u8]>>,
    ) {
        let number = self.next_global;
        self.next_global += 1;
        self.globals.push(Global {
            number,
            interface,
            version,
            up: Some(up),
            label,
        });
        for registry in self.registries.clone() {
            self.tell_global(registry, number, interface.name, version);
        }
    }

    /// Tells the app that a global is gone, and so are the displays it stood for.
    pub fn withdraw_global(&mut self, at: usize) {
        let global = self.globals.remove(at);
        for registry in self.registries.clone() {
            self.tell(registry.id, op::REGISTRY_GLOBAL_REMOVE, &[global.number]);
        }
        if global.interface.class != Class::Output || self.compositors == 0 {
            return;
        }
        let all = self.objects.in_order();
        let of_global = |one: &&Ref| {
            self.objects
                .find(**one)
                .is_some_and(|o| o.global == Some(global.number))
        };
        let outputs: Vec<Ref> = all.iter().filter(of_global).copied().collect();
        for one in all {
            let Some(surface) = self.objects.surface(one) else {
                continue;
            };
            // A compositor that is still there says so itself.
            let left: Vec<Ref> = surface
                .outputs
                .iter()
                .filter(|(output, confirmed)| !confirmed && outputs.contains(output))
                .map(|(output, _)| *output)
                .collect();
            surface.outputs.retain(|(output, _)| !left.contains(output));
            for output in left {
                self.leave_output(one, output);
            }
        }
    }

    // ---- making everything again ----

    /// The compositor is ready. From here on, the app's requests go through.
    pub fn resume(&mut self) {
        let first = self.compositors == 0;
        self.compositors = self.compositors.saturating_add(1);
        self.serials.next_compositor(first);
        if first {
            let fixes = Interfaces::get().known("wl_fixes");
            // The proxy answers registries, so it takes this one over as well.
            self.offer_global(fixes, fixes.version, (0, fixes.version), None);
        }
        self.release_names();
        self.match_globals();
        if let Some(link) = &mut self.link {
            link.phase = Phase::Live;
            link.settled = first;
        }
        self.introduce_process();
        if let Some(display) = self.objects.get_mut(1) {
            display.up = Up::At(1);
        }
        let all = self.objects.in_order();
        for one in &all {
            if self
                .objects
                .find(*one)
                .is_some_and(|object| object.up == Up::Later)
            {
                self.make(*one);
            }
        }
        for one in &all {
            self.set_up(*one);
        }
        // By now the compositor knows what kinds of data each source has.
        for device in self.selections.clone() {
            self.restore_selection(device);
        }
        for surface in self.innermost_first(&all) {
            self.show_again(surface);
        }
        for one in &all {
            match self.objects.find(*one).map(|object| &object.kind) {
                Some(Kind::Callback(None)) => self.make_callback(*one, 1, op::DISPLAY_SYNC),
                Some(Kind::Callback(Some(surface))) if self.objects.find(*surface).is_none() => {
                    self.drop_callback(*one)
                }
                _ => {}
            }
        }
        self.drop_pools_if_done();
        self.settle();
    }

    /// The displays were bound to learn their names. That is done.
    fn release_names(&mut self) {
        let Some(link) = &self.link else { return };
        for (id, interface) in link.own_outputs() {
            if let Some(opcode) = interface.destructor(OUTPUT_NAMES) {
                self.discard(id, opcode);
            }
        }
    }

    /// Doma's compositor learns which program this is. Otherwise all apps would look like the proxy.
    fn introduce_process(&mut self) {
        let process = self.process as u32;
        let Some(link) = &mut self.link else { return };
        let Some(number) = link.own_global else {
            return;
        };
        let id = link.allocate(Peer::Own(Interfaces::get().known("wl_registry"), Own::Tool));
        send_bind(link, number, OWN_PROTOCOL, OWN_VERSION, id);
        link.out.message(id, op::OWN_SET_PROCESS, &[process]);
        link.own = Some(id);
    }

    /// Doma's compositor can put a window back where it was, if it knows which one it is.
    fn introduce_window(&mut self, id: u32, number: u32, again: bool) {
        if let Some(link) = &mut self.link
            && let Some(own) = link.own
        {
            link.out
                .message(own, op::OWN_SET_WINDOW, &[id, number, u32::from(again)]);
        }
    }

    /// Doma's compositor takes back what was on the clipboard at once, if nobody has copied anything since. Any other
    /// one does so only once the app has the keyboard, see [`App::offer_selection`].
    fn restore_selection(&mut self, device: Ref) {
        let Some(Kind::DataDevice {
            primary: false,
            selection,
            ..
        }) = self.objects.find(device).map(|device| &device.kind)
        else {
            return;
        };
        let (Some(source), true) = (selection.own, selection.owed) else {
            return;
        };
        let (Some(to), Some(source)) = (self.up_id(device), self.up_id(source)) else {
            return;
        };
        let Some(link) = &mut self.link else { return };
        let Some(own) = link.own else { return };
        link.out
            .message(own, op::OWN_RESTORE_SELECTION, &[to, source]);
        if let Some(Kind::DataDevice { selection, .. }) =
            self.objects.find_mut(device).map(|device| &mut device.kind)
        {
            selection.owed = false;
        }
    }

    /// Makes an object on the compositor. Also used when the app has just asked for it.
    pub fn make(&mut self, one: Ref) {
        let live = self.is_live();
        let Some(object) = self.objects.find(one) else {
            return;
        };
        let class = object.class();
        let version = object.version;
        let made = match (class, &object.kind) {
            // The proxy answers for these, or they are made in their own way.
            (Class::Display | Class::Registry | Class::Callback, _) => return,
            (Class::Fixes, _) => Err(Unsent::Never),
            // A menu isn't worth keeping. The click that opened it is long over.
            (Class::Popup, _) if object.seen || !live => Err(Unsent::Never),
            _ if !live => return,
            (_, Kind::Buffer { picture, .. }) => match picture.clone() {
                Some(picture) => self.make_picture(&picture, Peer::App(one.id), Blame::Object(one)),
                None => Err(Unsent::Never),
            }
            .map(|id| (id, version)),
            (_, Kind::Pool(pool)) => {
                let pool = pool.clone();
                self.make_pool(&pool, Peer::App(one.id))
            }
            (_, Kind::Device { needs, .. }) if !self.seat_has(object, *needs) => Err(Unsent::Later),
            (_, Kind::CursorShape { seat: Some(seat) }) => {
                let seat = *seat;
                match self.request_again(one, object.parent.clone(), object.request.clone()) {
                    Err(Unsent::Never) => self.make_cursor_shape(one, seat),
                    made => made,
                }
            }
            _ if object.global.is_some() => {
                self.bind_again(one.id, object.global.unwrap_or(0), version)
            }
            _ => self.request_again(one, object.parent.clone(), object.request.clone()),
        };
        let Some(object) = self.objects.find_mut(one) else {
            return;
        };
        match made {
            Ok((id, there)) => {
                (object.up, object.up_version) = (Up::At(id), version.min(there));
                match &mut object.kind {
                    Kind::TextInput {
                        commits, before, ..
                    } => *before = *commits,
                    Kind::InputMethod { dones, before, .. } => *before = *dones,
                    Kind::Window(window) => {
                        let (number, again) = (window.number, object.seen);
                        self.introduce_window(id, number, again);
                    }
                    _ => {}
                }
                self.blame(id, Blame::Object(one));
            }
            Err(Unsent::Later) => {
                object.up = Up::Later;
                if class == Class::Popup {
                    self.give_up(one);
                } else {
                    self.wait(one);
                }
            }
            Err(Unsent::Never) => {
                object.up = Up::Never;
                self.give_up(one);
            }
        }
    }

    /// Notes an object that can't be made yet.
    fn wait(&mut self, one: Ref) {
        // An app may ask for such objects and destroy them all day long.
        if self.waiting.len() > 2 * self.objects.count() {
            let objects = &self.objects;
            self.waiting
                .retain(|waiting| objects.find(*waiting).is_some());
        }
        self.waiting.push(one);
    }

    fn bind_again(&mut self, id: u32, global: u32, version: u32) -> Result<(u32, u32), Unsent> {
        let link = self.link.as_mut().ok_or(Unsent::Later)?;
        let known = self.globals.iter().find(|one| one.number == global);
        let Some((global, (number, highest))) = known.and_then(|global| Some((global, global.up?)))
        else {
            return Err(Unsent::Never);
        };
        let version = version.min(highest);
        let made = link.allocate(Peer::App(id));
        send_bind(link, number, global.interface.name, version, made);
        Ok((made, version))
    }

    fn request_again(
        &mut self,
        one: Ref,
        parent: Option<Rc<Parent>>,
        request: Option<Rc<Retained>>,
    ) -> Result<(u32, u32), Unsent> {
        let (Some(parent), Some(request)) = (parent, request) else {
            return Err(Unsent::Never);
        };
        let (to, version) = self.stand_in(&parent)?;
        let made = self.repeat(
            to,
            parent.interface,
            version,
            &request,
            Some(Peer::App(one.id)),
        )?;
        Ok((made, version))
    }

    /// An app may give its pointer back and still choose what it looks like. Chrome does. The compositor wants to see a
    /// pointer once more before it makes this object.
    fn make_cursor_shape(&mut self, one: Ref, seat: u32) -> Result<(u32, u32), Unsent> {
        let parent = self
            .objects
            .find(one)
            .and_then(|object| object.parent.clone())
            .ok_or(Unsent::Never)?;
        let (manager, version) = self.stand_in(&parent)?;
        let all = self.objects.in_order();
        let seat = all
            .into_iter()
            .filter_map(|other| self.objects.find(other))
            .find(|object| object.global == Some(seat) && matches!(object.up, Up::At(_)));
        let Some(Object {
            up: Up::At(seat),
            up_version,
            kind: Kind::Seat { capabilities },
            ..
        }) = seat
        else {
            return Err(Unsent::Never);
        };
        if capabilities & 1 == 0 {
            return Err(Unsent::Later);
        }
        let known = Interfaces::get().known("wl_pointer");
        let release = known.destructor(*up_version);
        let link = self.link.as_mut().ok_or(Unsent::Later)?;
        let pointer = link.allocate(Peer::Own(known, Own::Tool));
        link.out.message(*seat, op::SEAT_GET_POINTER, &[pointer]);
        let made = link.allocate(Peer::App(one.id));
        link.out
            .message(manager, op::SHAPE_GET_POINTER, &[made, pointer]);
        if let Some(release) = release {
            self.discard(pointer, release);
        }
        Ok((made, version))
    }

    /// Sends a request once more, if this compositor's version of the object has it.
    fn repeat(
        &mut self,
        to: u32,
        on: &'static Interface,
        version: u32,
        kept: &Retained,
        new: Option<Peer>,
    ) -> Result<u32, Unsent> {
        if on
            .request(kept.opcode)
            .is_none_or(|message| message.since > version)
        {
            return Err(Unsent::Never);
        }
        self.send_again(to, on, kept, new)
    }

    /// Asking a seat for a device it never had is an error, and a new compositor finds its devices one by one.
    fn seat_has(&self, device: &Object, needs: u32) -> bool {
        let seat = device
            .parent
            .as_ref()
            .and_then(|parent| self.objects.find(parent.object));
        match seat.map(|seat| &seat.kind) {
            Some(Kind::Seat { capabilities }) => capabilities & needs != 0,
            _ => false,
        }
    }

    /// A seat has changed. What waited for a device may have it now.
    pub fn wake(&mut self) {
        for one in std::mem::take(&mut self.waiting) {
            if self
                .objects
                .find(one)
                .is_some_and(|object| object.up == Up::Later)
            {
                self.make(one);
                self.set_up(one);
            }
        }
    }

    // ---- pictures ----

    fn make_pool(&mut self, pool: &Rc<Pool>, peer: Peer) -> Result<(u32, u32), Unsent> {
        let (shm, version) = self.tool("wl_shm").ok_or(Unsent::Never)?;
        let link = self.link.as_mut().ok_or(Unsent::Later)?;
        let id = link.allocate(peer);
        let start = link.out.begin(shm, op::SHM_CREATE_POOL);
        link.out.word(id);
        link.out.descriptor(start, pool.fd.clone());
        link.out.word(pool.size.get());
        link.out.finish(start);
        link.pools
            .push((pool.clone(), id, matches!(peer, Peer::Own(..))));
        Ok((id, version))
    }

    /// Makes a buffer as the app once did, for the app or for the proxy itself.
    fn make_picture(&mut self, picture: &Picture, peer: Peer, blame: Blame) -> Result<u32, Unsent> {
        let known = Interfaces::get();
        let (maker, opcode, words, tool) = match picture {
            Picture::Shared { pool, words } => {
                let link = self.link.as_ref().ok_or(Unsent::Later)?;
                let there = link
                    .pools
                    .iter()
                    .find(|(known, _, _)| Rc::ptr_eq(known, pool))
                    .map(|(_, id, _)| *id);
                let pool = match there {
                    Some(id) => id,
                    None => {
                        self.make_pool(pool, Peer::Own(known.known("wl_shm_pool"), Own::Tool))?
                            .0
                    }
                };
                (pool, op::POOL_CREATE_BUFFER, &words[..], None)
            }
            Picture::Planes { planes, words } => {
                let (dmabuf, version) = self.tool("zwp_linux_dmabuf_v1").ok_or(Unsent::Never)?;
                if version < CREATE_IMMED {
                    return Err(Unsent::Never);
                }
                let link = self.link.as_mut().ok_or(Unsent::Later)?;
                let params = link.allocate(Peer::Own(
                    known.known("zwp_linux_buffer_params_v1"),
                    Own::Tool,
                ));
                link.out
                    .message(dmabuf, op::DMABUF_CREATE_PARAMS, &[params]);
                for plane in planes.iter() {
                    add_plane(link, params, plane);
                }
                self.blame(params, blame);
                (params, op::PARAMS_CREATE_IMMED, &words[..], Some(params))
            }
            Picture::Pixel(words) => {
                let (manager, _) = self
                    .tool("wp_single_pixel_buffer_manager_v1")
                    .ok_or(Unsent::Never)?;
                (manager, op::PIXEL_CREATE_BUFFER, &words[..], None)
            }
        };
        let link = self.link.as_mut().ok_or(Unsent::Later)?;
        let id = link.allocate(peer);
        let start = link.out.begin(maker, opcode);
        link.out.word(id);
        for value in words {
            link.out.word(*value);
        }
        link.out.finish(start);
        if let Some(params) = tool {
            self.discard(params, op::PARAMS_DESTROY);
        }
        self.blame(id, blame);
        Ok(id)
    }

    /// The app has destroyed a pool, or changed its size. `only_own` leaves the app's own object in the list.
    pub fn forget_pool(&mut self, pool: &Rc<Pool>, only_own: bool) {
        let Some(link) = &mut self.link else { return };
        let mut own = Vec::new();
        link.pools.retain(|(known, id, of_proxy)| {
            let goes = Rc::ptr_eq(known, pool) && (*of_proxy || !only_own);
            if goes && *of_proxy {
                own.push(*id);
            }
            !goes
        });
        for id in own {
            self.discard(id, op::POOL_DESTROY);
        }
    }

    /// Pools of the proxy are only needed until all windows show something again.
    fn drop_pools_if_done(&mut self) {
        let Some(link) = self.link.as_mut().filter(|link| link.held == 0) else {
            return;
        };
        let mut own = Vec::new();
        link.pools.retain(|(_, id, of_proxy)| {
            if *of_proxy {
                own.push(*id);
            }
            !of_proxy
        });
        for id in own {
            self.discard(id, op::POOL_DESTROY);
        }
    }

    // ---- settings ----

    /// Tells the compositor what an object was set to, except for what belongs to a surface's commit.
    fn set_up(&mut self, one: Ref) {
        let Some(object) = self.objects.find(one) else {
            return;
        };
        let Up::At(to) = object.up else { return };
        let (interface, version) = (object.interface, object.up_version);
        let kept: Vec<Rc<Retained>> = object
            .slots
            .iter()
            .filter_map(|slot| slot.holds.clone())
            .chain(object.collected.iter().cloned())
            .filter(|kept| !waits_for_commit(interface, kept))
            .collect();
        for kept in kept {
            let _ = self.repeat(to, interface, version, &kept, None);
        }
        let Some(object) = self.objects.find(one) else {
            return;
        };
        match &object.kind {
            Kind::Region(region) => {
                let region = region.clone();
                self.fill_region(to, &region);
            }
            Kind::Planes {
                planes,
                wanted,
                finished: false,
            } => {
                let (planes, wanted) = (planes.clone(), *wanted);
                let Some(link) = &mut self.link else { return };
                for plane in &planes {
                    add_plane(link, to, plane);
                }
                if let Some(words) = wanted {
                    link.out.message(to, op::PARAMS_CREATE, &words);
                }
            }
            Kind::Window(window) => {
                let (maximized, fullscreen) = (window.maximized, window.fullscreen);
                let (settings, icon) = (window.settings.clone(), window.icon.clone());
                let output = fullscreen
                    .flatten()
                    .and_then(|output| self.up_id(output))
                    .unwrap_or(0);
                let Some(link) = &mut self.link else { return };
                if maximized {
                    link.out.message(to, op::TOPLEVEL_SET_MAXIMIZED, &[]);
                }
                if fullscreen.is_some() {
                    link.out.message(to, op::TOPLEVEL_SET_FULLSCREEN, &[output]);
                }
                for (_, manager, kept) in settings {
                    if let Ok((manager_id, version)) = self.stand_in(&manager) {
                        let _ = self.repeat(manager_id, manager.interface, version, &kept, None);
                    }
                }
                if let Some((manager, icon)) = icon {
                    self.give_icon(one, to, &manager, &icon);
                }
            }
            Kind::Icon(icon) => {
                let icon = icon.clone();
                // Its buffers have to stay for as long as the icon does, and nobody tells when that is over.
                self.fill_icon(to, &icon, Blame::Object(one));
            }
            Kind::Token {
                committed: true,
                done: false,
            } => {
                if let Some(link) = &mut self.link {
                    link.out.message(to, op::TOKEN_COMMIT, &[]);
                }
            }
            Kind::ControlDevice(selections) => {
                let sources = [selections[0].own, selections[1].own];
                for (source, opcode) in sources
                    .into_iter()
                    .zip([op::CONTROL_SET_SELECTION, op::CONTROL_SET_PRIMARY])
                {
                    if let Some(source) = source.and_then(|source| self.up_id(source))
                        && let Some(link) = &mut self.link
                    {
                        link.out.message(to, opcode, &[source]);
                    }
                }
            }
            _ => {}
        }
    }

    /// The compositor's id of an object, if it has one there.
    pub fn up_id(&self, one: Ref) -> Option<u32> {
        match self.objects.find(one).filter(|object| !object.dying)?.up {
            Up::At(id) => Some(id),
            _ => None,
        }
    }

    fn give_icon(&mut self, window: Ref, to: u32, manager: &Parent, icon: &Icon) {
        let Ok((manager, _)) = self.stand_in(manager) else {
            return;
        };
        let Some(link) = &mut self.link else { return };
        let id = link.allocate(Peer::Own(
            Interfaces::get().known("xdg_toplevel_icon_v1"),
            Own::Tool,
        ));
        link.out
            .message(manager, op::ICON_MANAGER_CREATE_ICON, &[id]);
        let buffers = self.fill_icon(id, icon, Blame::Object(window));
        if let Some(link) = &mut self.link {
            link.out
                .message(manager, op::ICON_MANAGER_SET_ICON, &[to, id]);
        }
        self.discard(id, op::ICON_DESTROY);
        for buffer in buffers {
            self.discard(buffer, op::BUFFER_DESTROY);
        }
    }

    fn fill_icon(&mut self, id: u32, icon: &Icon, blame: Blame) -> Vec<u32> {
        let known = Interfaces::get();
        if let Some(name) = &icon.name {
            let _ = self.send_again(id, known.known("xdg_toplevel_icon_v1"), name, None);
        }
        let mut buffers = Vec::new();
        for (picture, scale) in &icon.pictures {
            if let Ok(buffer) = self.make_picture(
                picture,
                Peer::Own(known.known("wl_buffer"), Own::Tool),
                blame,
            ) && let Some(link) = &mut self.link
            {
                link.out.message(id, op::ICON_ADD_BUFFER, &[buffer, *scale]);
                buffers.push(buffer);
            }
        }
        buffers
    }

    // ---- content ----

    /// All surfaces, each one after its subsurfaces. A synchronized subsurface shows its content together with its
    /// parent's.
    fn innermost_first(&self, all: &[Ref]) -> Vec<Ref> {
        let surface = |one: Ref| self.objects.find(one).and_then(Object::surface);
        let mut order = Vec::new();
        let mut met = HashSet::new();
        for root in all
            .iter()
            .filter(|one| surface(**one).is_some_and(|surface| surface.part.is_none()))
        {
            // Without recursion, because an app decides how deep this goes.
            let mut next = vec![*root];
            while let Some(one) = next.pop() {
                if let Some(known) = surface(one)
                    && met.insert(one.number)
                {
                    order.push(one);
                    next.extend(known.stack.iter().filter(|part| **part != one));
                }
            }
        }
        order.reverse();
        order
    }

    /// Brings a surface back. A window first has to ask how large it may be.
    fn show_again(&mut self, one: Ref) {
        let Some(to) = self.up_id(one) else { return };
        let Some(surface) = self.objects.surface(one) else {
            return;
        };
        let xdg = surface.xdg;
        if let Some(Kind::XdgSurface {
            role: Some(_),
            begun: true,
            ..
        }) = xdg
            .and_then(|xdg| self.objects.find(xdg))
            .filter(|xdg| matches!(xdg.up, Up::At(_)))
            .map(|xdg| &xdg.kind)
        {
            if let Some(surface) = self.objects.surface(one) {
                surface.held = true;
            }
            if let Some(link) = &mut self.link {
                link.held += 1;
                link.out.message(to, op::SURFACE_COMMIT, &[]);
            }
            return;
        }
        self.show(one);
    }

    /// Sends what a surface showed, and then what the app has changed since.
    pub fn show(&mut self, one: Ref) {
        let Some(to) = self.up_id(one) else { return };
        let Some(surface) = self.objects.surface(one) else {
            return;
        };
        let (committed, xdg) = (surface.committed, surface.xdg);
        let (shown, next) = (surface.shown.clone(), surface.next.clone());
        let anchored = surface.anchored.clone();
        let frames: Vec<Ref> = surface.frames.iter().copied().collect();
        let next_frames = surface.next_frames.clone();
        // A window that has given up its content starts over with a commit of the app. What it was set to counts from
        // then on.
        let begun = match xdg
            .and_then(|xdg| self.objects.find(xdg))
            .map(|xdg| &xdg.kind)
        {
            Some(Kind::XdgSurface { begun, .. }) => *begun,
            _ => true,
        };
        for object in &anchored {
            self.repeat_for_commit(*object, |slot| slot.holds.clone());
        }
        self.stack_again(one);
        if committed
            && begun
            && let Some(shown) = &shown
        {
            // The app waits for this buffer, or it may be drawing into it.
            let lent = match self.objects.find(shown.buffer).map(|buffer| &buffer.kind) {
                Some(Kind::Buffer { busy, .. }) => *busy || shown.picture.is_none(),
                _ => false,
            };
            self.attach_again(one, to, shown, lent);
        }
        for frame in frames {
            self.make_callback(frame, to, op::SURFACE_FRAME);
        }
        if committed
            && begun
            && let Some(link) = &mut self.link
        {
            link.out.message(to, op::SURFACE_COMMIT, &[]);
        }
        for object in &anchored {
            self.repeat_for_commit(*object, |slot| slot.waits.clone());
        }
        match next {
            Some(Some(shown)) => self.attach_again(one, to, &shown, true),
            Some(None) => {
                if let Some(link) = &mut self.link {
                    link.out.message(to, op::SURFACE_ATTACH, &[0, 0, 0]);
                }
            }
            None => {}
        }
        for frame in next_frames {
            self.make_callback(frame, to, op::SURFACE_FRAME);
        }
    }

    fn repeat_for_commit(&mut self, one: Ref, which: fn(&Slot) -> Option<Rc<Retained>>) {
        let Some(object) = self.objects.find(one) else {
            return;
        };
        let Up::At(to) = object.up else { return };
        let (interface, version) = (object.interface, object.up_version);
        let kept: Vec<Rc<Retained>> = object
            .slots
            .iter()
            .filter_map(which)
            .filter(|kept| waits_for_commit(interface, kept))
            .collect();
        for kept in kept {
            let _ = self.repeat(to, interface, version, &kept, None);
        }
    }

    /// Puts a picture on a surface. The app's own buffer goes there while it is lent to the compositor. One that the app
    /// has back, or has destroyed, is replaced by one of the proxy's that shows the same memory.
    fn attach_again(&mut self, one: Ref, to: u32, shown: &Shown, lent: bool) {
        let there = self.up_id(shown.buffer).filter(|_| lent);
        let id = match (there, &shown.picture) {
            (Some(id), _) => id,
            (None, Some(picture)) => {
                let peer = Peer::Own(Interfaces::get().known("wl_buffer"), Own::Picture);
                match self.make_picture(picture, peer, Blame::Picture(one)) {
                    Ok(id) => id,
                    Err(_) => return,
                }
            }
            (None, None) => return,
        };
        if let Some(link) = &mut self.link {
            link.out.message(to, op::SURFACE_ATTACH, &[id, 0, 0]);
        }
        self.damage_everything(one);
    }

    pub fn damage_everything(&mut self, one: Ref) {
        let Some(object) = self.objects.find(one) else {
            return;
        };
        let Up::At(to) = object.up else { return };
        let damage = if object.up_version >= DAMAGE_BUFFER {
            op::SURFACE_DAMAGE_BUFFER
        } else {
            op::SURFACE_DAMAGE
        };
        if let Some(link) = &mut self.link {
            link.out
                .message(to, damage, &[0, 0, i32::MAX as u32, i32::MAX as u32]);
        }
    }

    /// Subsurfaces lie on top of each other in the order they were made, unless the app has moved them.
    fn stack_again(&mut self, one: Ref) {
        let Some(surface) = self.objects.find(one).and_then(Object::surface) else {
            return;
        };
        // The compositor's ids of each surface and its `wl_subsurface`. The parent itself has none.
        let stack: Vec<(u32, Option<(u32, u64)>)> = surface
            .stack
            .iter()
            .filter_map(|part| {
                let surface = self.up_id(*part)?;
                if *part == one {
                    return Some((surface, None));
                }
                let part = self.objects.find(*part)?.surface()?.part?;
                Some((surface, Some((self.up_id(part)?, part.number))))
            })
            .collect();
        let in_order = stack.is_sorted_by_key(|(_, part)| part.map_or(0, |(_, number)| number));
        let Some(parent) = stack
            .iter()
            .position(|(_, part)| part.is_none())
            .filter(|_| !in_order)
        else {
            return;
        };
        let Some(link) = &mut self.link else { return };
        for at in parent + 1..stack.len() {
            if let Some((part, _)) = stack[at].1 {
                link.out
                    .message(part, op::SUBSURFACE_PLACE_ABOVE, &[stack[at - 1].0]);
            }
        }
        for at in (0..parent).rev() {
            if let Some((part, _)) = stack[at].1 {
                link.out
                    .message(part, op::SUBSURFACE_PLACE_BELOW, &[stack[at + 1].0]);
            }
        }
    }

    /// Asks for an answer that the app still waits for.
    fn make_callback(&mut self, one: Ref, to: u32, opcode: u16) {
        let Some(object) = self
            .objects
            .find_mut(one)
            .filter(|object| object.up == Up::Later)
        else {
            return;
        };
        let Some(link) = &mut self.link else { return };
        let id = link.allocate(Peer::App(one.id));
        link.out.message(to, opcode, &[id]);
        object.up = Up::At(id);
    }

    /// The surface of a frame callback is gone, so nobody will ever answer.
    pub fn drop_callback(&mut self, one: Ref) {
        if self
            .objects
            .find(one)
            .is_some_and(|object| !matches!(object.up, Up::At(_)))
        {
            self.objects.remove(one.id);
            self.free_id(one.id);
        }
    }

    /// One window less waits for its size.
    pub fn stop_holding(&mut self) {
        let Some(link) = &mut self.link else { return };
        link.held = link.held.saturating_sub(1);
        if link.held == 0 {
            self.drop_pools_if_done();
            self.settle();
        }
    }

    /// Asks whether the compositor has accepted everything.
    fn settle(&mut self) {
        if self
            .link
            .as_ref()
            .is_some_and(|link| !link.settled && link.held == 0)
        {
            self.ask(Own::Settled);
        }
    }

    /// A surface has lost its role, and with it what it showed. If it was still waiting for a size, the compositor has
    /// to hear what else the app has set.
    pub fn release_surface(&mut self, one: Ref) {
        let Some(surface) = self.objects.surface(one).filter(|surface| surface.held) else {
            return;
        };
        surface.held = false;
        let shown = surface.shown.take();
        self.show(one);
        self.stop_holding();
        if let Some(shown) = shown {
            self.give_back(shown.buffer);
        }
    }

    // ---- a compositor that refuses ----

    /// Leaves out what the compositor didn't accept, so that the next try can work. Returns what that was.
    pub fn leave_out(&mut self, blame: Option<Blame>) -> String {
        match blame {
            None => "something".to_owned(),
            Some(Blame::Picture(one)) => {
                if let Some(surface) = self.objects.surface(one) {
                    surface.next = None;
                    if let Some(shown) = &mut surface.shown {
                        shown.picture = None;
                    }
                }
                "the picture of a window".to_owned()
            }
            Some(Blame::Object(one)) => {
                let Some(object) = self.objects.find_mut(one) else {
                    return "something".to_owned();
                };
                let name = object.interface.name;
                // Rather a window without its icon than no window.
                let mut had_settings = !object.slots.is_empty() || !object.collected.is_empty();
                for slot in &mut object.slots {
                    (slot.holds, slot.waits) = (None, None);
                }
                object.slots.clear();
                object.collected.clear();
                if let Kind::Window(window) = &mut object.kind {
                    had_settings |= window.icon.take().is_some() | !window.settings.is_empty();
                    window.settings.clear();
                }
                if had_settings {
                    return format!("the settings of {name}");
                }
                object.up = Up::Never;
                self.give_up(one);
                name.to_owned()
            }
        }
    }
}

/// Whether a request that was kept belongs to the next commit of a surface.
fn waits_for_commit(interface: &Interface, kept: &Retained) -> bool {
    matches!(
        interface.request(kept.opcode).map(|message| message.means),
        Some(Req::OnCommit(_))
    )
}

fn add_plane(link: &mut Link, params: u32, plane: &Plane) {
    let start = link.out.begin(params, op::PARAMS_ADD);
    link.out.descriptor(start, plane.fd.clone());
    for value in plane.words {
        link.out.word(value);
    }
    link.out.finish(start);
}
