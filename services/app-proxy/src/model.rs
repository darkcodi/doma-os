//! What the proxy remembers of one app: every object it made, and what of it still holds.
//!
//! This is the only source for a rebuild. A request changes the model first and is passed on second, so it makes no
//! difference whether a compositor was there to hear it.

use std::cell::Cell;
use std::collections::VecDeque;
use std::os::fd::OwnedFd;
use std::rc::Rc;

use crate::protocol::{Class, Interface};
use crate::wire::FIRST_SERVER_ID;

/// What one app may make the proxy remember. A browser with hundreds of tabs stays far below all three.
pub const MOST_OBJECTS: usize = 1 << 18;
pub const MOST_BYTES: usize = 64 << 20;
pub const MOST_DESCRIPTORS: usize = 8192;
/// A region with more rectangles is remembered as "everywhere".
const MOST_RECTANGLES: usize = 1024;
/// No icon has more sizes than this.
const MOST_ICON_SIZES: usize = 64;

/// Counts what one app makes the proxy hold on to.
#[derive(Debug)]
pub struct Budget {
    bytes: Cell<usize>,
    descriptors: Cell<usize>,
    most_descriptors: usize,
}

impl Budget {
    pub fn new(most_descriptors: usize) -> Budget {
        Budget {
            bytes: Cell::new(0),
            descriptors: Cell::new(0),
            most_descriptors,
        }
    }
    pub fn charge(self: &Rc<Self>, bytes: usize, descriptors: usize) -> Charge {
        self.bytes.set(self.bytes.get() + bytes);
        self.descriptors.set(self.descriptors.get() + descriptors);
        Charge {
            budget: self.clone(),
            bytes,
            descriptors,
        }
    }

    pub fn used(&self) -> (usize, usize) {
        (self.bytes.get(), self.descriptors.get())
    }

    pub fn exceeded(&self) -> bool {
        self.bytes.get() > MOST_BYTES || self.descriptors.get() > self.most_descriptors
    }
}

/// A share of the budget. Dropping it gives the share back.
#[derive(Debug)]
pub struct Charge {
    budget: Rc<Budget>,
    bytes: usize,
    descriptors: usize,
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.budget.bytes.set(self.budget.bytes.get() - self.bytes);
        self.budget
            .descriptors
            .set(self.budget.descriptors.get() - self.descriptors);
    }
}

/// One particular object. Ids are used again, numbers never are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ref {
    pub id: u32,
    pub number: u64,
}

/// A request that still holds, in the app's own ids.
#[derive(Debug)]
pub struct Retained {
    pub opcode: u16,
    /// The newest object there was. An id that belongs to a newer one now meant an object that is gone.
    pub newest: u64,
    pub body: Box<[u8]>,
    pub fd: Option<Rc<OwnedFd>>,
    /// The region it names, as it was then. Apps destroy theirs right after use.
    pub region: Option<Rc<Region>>,
    pub charge: Charge,
}

#[derive(Debug, Default, Clone)]
pub struct Region {
    /// Added or taken away: x, y, width, height.
    pub rectangles: Vec<(bool, [u32; 4])>,
    /// It had too many parts to remember.
    pub everywhere: bool,
}

impl Region {
    pub fn change(&mut self, add: bool, rectangle: [u32; 4]) {
        if self.rectangles.len() < MOST_RECTANGLES && !self.everywhere {
            self.rectangles.push((add, rectangle));
        } else {
            self.everywhere = true;
            self.rectangles = Vec::new();
        }
    }
}

/// Memory an app shares with the compositor.
#[derive(Debug)]
pub struct Pool {
    pub fd: Rc<OwnedFd>,
    pub size: Cell<u32>,
    pub _charge: Charge,
}

/// One plane of a picture on the graphics card: index, offset, stride and both halves of the modifier.
#[derive(Debug, Clone)]
pub struct Plane {
    pub fd: Rc<OwnedFd>,
    pub words: [u32; 5],
    pub _charge: Rc<Charge>,
}

/// How to make a `wl_buffer` again. Outlives the buffer, because an app may destroy one that is still on screen.
#[derive(Debug)]
pub enum Picture {
    /// Offset, width, height, stride, format.
    Shared { pool: Rc<Pool>, words: [u32; 5] },
    /// Width, height, format, flags.
    Planes {
        planes: Rc<[Plane]>,
        words: [u32; 4],
    },
    /// Red, green, blue, alpha.
    Pixel([u32; 4]),
}

/// A picture on a surface, and the buffer it came from.
#[derive(Debug, Clone)]
pub struct Shown {
    /// None if it can't be made again.
    pub picture: Option<Rc<Picture>>,
    pub buffer: Ref,
}

/// A setting that has a latest value, and perhaps one that waits for a commit.
#[derive(Debug)]
pub struct Slot {
    pub key: u8,
    pub holds: Option<Rc<Retained>>,
    pub waits: Option<Rc<Retained>>,
}

#[derive(Debug, Default)]
pub struct Surface {
    /// Attached but not committed. `Some(None)` takes the picture away.
    pub next: Option<Option<Shown>>,
    pub shown: Option<Shown>,
    /// Frame callbacks for the next commit, and those of commits before.
    pub next_frames: Vec<Ref>,
    pub frames: VecDeque<Ref>,
    /// Objects with a setting that waits for this surface's commit.
    pub changed: Vec<Ref>,
    /// Objects whose settings belong to this surface.
    pub anchored: Vec<Ref>,
    /// Subsurfaces from bottom to top, with the surface itself among them. Empty if there never was one.
    pub stack: Vec<Ref>,
    /// The `wl_subsurface` that makes this one a part of another.
    pub part: Option<Ref>,
    pub xdg: Option<Ref>,
    /// The app has committed it at least once.
    pub committed: bool,
    /// Its window waits for a size from the new compositor. Until then, nothing about its content may be sent.
    pub held: bool,
    /// Displays the app believes it is on, and whether this compositor has said so too.
    pub outputs: Vec<(Ref, bool)>,
    pub scale: Option<u32>,
    pub transform: Option<u32>,
}

/// How a request can be sent again when the object it went to may be gone.
#[derive(Debug, Clone)]
pub struct Parent {
    pub object: Ref,
    pub interface: &'static Interface,
    pub version: u32,
    /// The app's number for the global it was bound from.
    pub global: Option<u32>,
}

#[derive(Debug, Default, Clone)]
pub struct Icon {
    /// The whole argument, with length and padding.
    pub name: Option<Rc<Retained>>,
    /// Pictures with their scale.
    pub pictures: Vec<(Rc<Picture>, u32)>,
}

impl Icon {
    pub fn add(&mut self, picture: Rc<Picture>, scale: u32) {
        if self.pictures.len() < MOST_ICON_SIZES {
            self.pictures.push((picture, scale));
        }
    }
}

#[derive(Debug)]
pub struct Window {
    pub xdg: Ref,
    /// The same on every compositor. See `protocol/doma-app-proxy-v1.xml`.
    pub number: u32,
    pub maximized: bool,
    /// Fullscreen, and the display it asked for.
    pub fullscreen: Option<Option<Ref>>,
    /// The last size it was given.
    pub size: (i32, i32),
    /// Settings that were sent to another object, such as the tag.
    pub settings: Vec<(u8, Rc<Parent>, Rc<Retained>)>,
    pub icon: Option<(Rc<Parent>, Rc<Icon>)>,
}

#[derive(Debug, Default)]
pub struct Selection {
    /// The app knows of something it could paste.
    pub offered: bool,
    /// The app's own source, if what is on the clipboard comes from it.
    pub own: Option<Ref>,
    /// The new compositor hasn't been told about `own` yet.
    pub owed: bool,
}

#[derive(Debug)]
pub enum Kind {
    Plain,
    /// The surface of a frame callback, or nothing for a sync.
    Callback(Option<Ref>),
    Region(Rc<Region>),
    Pool(Rc<Pool>),
    Buffer {
        picture: Option<Rc<Picture>>,
        /// The app has committed it and waits until it may draw into it again.
        busy: bool,
    },
    Planes {
        planes: Vec<Plane>,
        /// `create` was sent: width, height, format, flags.
        wanted: Option<[u32; 4]>,
        finished: bool,
    },
    Surface(Box<Surface>),
    Subsurface {
        surface: Ref,
        parent: Ref,
    },
    XdgSurface {
        surface: Ref,
        role: Option<Ref>,
        /// The app has asked for its first size.
        begun: bool,
        /// A configure of this compositor that the proxy has already answered.
        answered: Option<u32>,
    },
    Window(Box<Window>),
    Popup {
        xdg: Ref,
    },
    Seat {
        capabilities: u32,
    },
    /// Pointers, keyboards and touch screens.
    Device {
        /// The capability its seat needs to have.
        needs: u32,
        seat: Option<u32>,
        focus: Option<Ref>,
        touched: bool,
    },
    DataDevice {
        primary: bool,
        seat: Option<u32>,
        dragging: bool,
        selection: Selection,
    },
    /// Clipboard and primary selection of a clipboard tool.
    ControlDevice([Selection; 2]),
    Source {
        dragged: bool,
    },
    TextInput {
        focus: Option<Ref>,
        /// Commits the app has made, and how many of them were before this compositor.
        commits: u32,
        before: u32,
    },
    InputMethod {
        on: bool,
        /// `done` events the app has heard, and how many of them were before this compositor.
        dones: u32,
        before: u32,
    },
    Token {
        committed: bool,
        done: bool,
    },
    Icon(Rc<Icon>),
    FractionalScale(Option<u32>),
    Constraint {
        once: bool,
        on: bool,
        spent: bool,
    },
    /// Chooses among the usual pointers.
    CursorShape {
        /// The seat of the `wl_pointer` it was made for. None for the tool of a tablet.
        seat: Option<u32>,
    },
    /// Something that is on or off: a gesture, an idle app, an inhibitor.
    Switch(bool),
    Tool {
        near: bool,
        down: bool,
    },
    Pad {
        focus: Option<Ref>,
    },
}

/// Where the compositor has an object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Up {
    /// Under this id.
    At(u32),
    /// Nowhere yet, because there is no compositor or its seat has no such device.
    Later,
    /// Nowhere, for good. The proxy answers for it until the app destroys it.
    Never,
}

#[derive(Debug)]
pub struct Object {
    pub interface: &'static Interface,
    /// The version the app knows it by.
    pub version: u32,
    /// The version it has on this compositor. Never higher.
    pub up_version: u32,
    pub number: u64,
    pub up: Up,
    /// Destroyed by the app. The id is free again once the compositor agrees.
    pub dying: bool,
    /// It was there on an earlier compositor.
    pub seen: bool,
    /// Bound from this global, in the app's numbers.
    pub global: Option<u32>,
    /// What it was made from, unless it was bound or the compositor made it.
    pub parent: Option<Rc<Parent>>,
    /// The request that made it, if sending it again makes another one.
    pub request: Option<Rc<Retained>>,
    pub slots: Vec<Slot>,
    /// Requests that all hold.
    pub collected: Vec<Rc<Retained>>,
    /// The surface whose commit makes its settings count.
    pub anchor: Option<Ref>,
    /// It is in that surface's list.
    pub anchored: bool,
    pub kind: Kind,
}

impl Object {
    pub fn class(&self) -> Class {
        self.interface.class
    }

    pub fn slot(&mut self, key: u8) -> &mut Slot {
        let at = match self.slots.iter().position(|slot| slot.key == key) {
            Some(at) => at,
            None => {
                self.slots.push(Slot {
                    key,
                    holds: None,
                    waits: None,
                });
                self.slots.len() - 1
            }
        };
        &mut self.slots[at]
    }

    pub fn surface(&self) -> Option<&Surface> {
        match &self.kind {
            Kind::Surface(surface) => Some(surface),
            _ => None,
        }
    }

    pub fn surface_mut(&mut self) -> Option<&mut Surface> {
        match &mut self.kind {
            Kind::Surface(surface) => Some(surface),
            _ => None,
        }
    }
}

/// An id the app may not use for a new object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadId;

/// All objects of one app, by its own ids.
#[derive(Debug, Default)]
pub struct Objects {
    from_app: Vec<Option<Object>>,
    from_compositor: Vec<Option<Object>>,
    free: Vec<u32>,
    count: usize,
    newest: u64,
}

impl Objects {
    /// How many there are.
    pub fn count(&self) -> usize {
        self.count
    }

    /// The number of the object made last.
    pub fn newest(&self) -> u64 {
        self.newest
    }

    pub fn next_number(&mut self) -> u64 {
        self.newest += 1;
        self.newest
    }

    pub fn get(&self, id: u32) -> Option<&Object> {
        match id.checked_sub(FIRST_SERVER_ID) {
            Some(at) => self.from_compositor.get(at as usize)?.as_ref(),
            None => self.from_app.get(id as usize)?.as_ref(),
        }
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Object> {
        match id.checked_sub(FIRST_SERVER_ID) {
            Some(at) => self.from_compositor.get_mut(at as usize)?.as_mut(),
            None => self.from_app.get_mut(id as usize)?.as_mut(),
        }
    }

    /// The object that was meant, unless it is gone and its id belongs to another one now.
    pub fn find(&self, wanted: Ref) -> Option<&Object> {
        self.get(wanted.id)
            .filter(|object| object.number == wanted.number)
    }

    pub fn find_mut(&mut self, wanted: Ref) -> Option<&mut Object> {
        self.get_mut(wanted.id)
            .filter(|object| object.number == wanted.number)
    }

    pub fn surface(&mut self, wanted: Ref) -> Option<&mut Surface> {
        self.find_mut(wanted)?.surface_mut()
    }

    pub fn reference(&self, id: u32) -> Option<Ref> {
        self.get(id).map(|object| Ref {
            id,
            number: object.number,
        })
    }

    /// Whether the app may use `id` for a new object. It has to count up without gaps, as in libwayland. That also
    /// keeps the table from growing for a made-up id.
    pub fn check(&self, id: u32) -> Result<(), BadId> {
        match self.from_app.get(id as usize) {
            _ if id == 0 => Err(BadId),
            Some(Some(_)) => Err(BadId),
            Some(None) => Ok(()),
            None if id as usize == self.from_app.len().max(1) => Ok(()),
            None => Err(BadId),
        }
    }

    /// Puts in an object of the app. Call `check` first.
    pub fn insert(&mut self, id: u32, object: Object) -> Ref {
        let at = id as usize;
        if self.from_app.len() <= at {
            self.from_app.resize_with(at + 1, || None);
        }
        let number = object.number;
        self.from_app[at] = Some(object);
        self.count += 1;
        Ref { id, number }
    }

    /// Puts in an object the compositor made, under an id of the app's side.
    pub fn insert_from_compositor(&mut self, object: Object) -> Ref {
        let number = object.number;
        let at = match self.free.pop() {
            Some(at) => at,
            None => {
                self.from_compositor.push(None);
                self.from_compositor.len() as u32 - 1
            }
        };
        self.from_compositor[at as usize] = Some(object);
        self.count += 1;
        Ref {
            id: FIRST_SERVER_ID + at,
            number,
        }
    }

    pub fn remove(&mut self, id: u32) -> Option<Object> {
        let removed = match id.checked_sub(FIRST_SERVER_ID) {
            Some(at) => {
                let removed = self.from_compositor.get_mut(at as usize)?.take();
                if removed.is_some() {
                    self.free.push(at);
                }
                removed
            }
            None => self.from_app.get_mut(id as usize)?.take(),
        };
        if removed.is_some() {
            self.count -= 1;
        }
        removed
    }

    /// Everything there is, in the order it was made.
    pub fn in_order(&self) -> Vec<Ref> {
        let from_app = self.from_app.iter().zip(0u32..);
        let from_compositor = self.from_compositor.iter().zip(FIRST_SERVER_ID..);
        let mut all: Vec<Ref> = from_app
            .chain(from_compositor)
            .filter_map(|(object, id)| {
                object.as_ref().map(|object| Ref {
                    id,
                    number: object.number,
                })
            })
            .collect();
        all.sort_unstable_by_key(|one| one.number);
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Interfaces;

    fn object(objects: &mut Objects) -> Object {
        Object {
            interface: Interfaces::get().known("wl_callback"),
            version: 1,
            up_version: 1,
            number: objects.next_number(),
            up: Up::Later,
            dying: false,
            seen: false,
            global: None,
            parent: None,
            request: None,
            slots: Vec::new(),
            collected: Vec::new(),
            anchor: None,
            anchored: false,
            kind: Kind::Plain,
        }
    }

    #[test]
    fn ids_count_up_without_gaps() {
        let mut objects = Objects::default();
        assert_eq!(objects.check(0), Err(BadId));
        for id in 1..5 {
            assert_eq!(objects.check(id + 1), Err(BadId), "a gap before {id}");
            assert_eq!(objects.check(id), Ok(()));
            let one = object(&mut objects);
            objects.insert(id, one);
            assert_eq!(objects.check(id), Err(BadId), "{id} is taken");
        }
        for made_up in [1000, FIRST_SERVER_ID - 1, FIRST_SERVER_ID, u32::MAX] {
            assert_eq!(objects.check(made_up), Err(BadId));
        }
        objects.remove(3);
        assert_eq!(objects.check(3), Ok(()));
        assert_eq!(objects.count(), 3);
    }

    #[test]
    fn a_reference_never_means_a_later_object() {
        let mut objects = Objects::default();
        let one = object(&mut objects);
        let first = objects.insert(1, one);
        assert!(objects.find(first).is_some());
        objects.remove(1);
        let one = object(&mut objects);
        let second = objects.insert(1, one);
        assert!(objects.find(first).is_none());
        assert!(objects.find(second).is_some());
    }

    #[test]
    fn ids_of_the_compositor_are_used_again() {
        let mut objects = Objects::default();
        let first = object(&mut objects);
        let first = objects.insert_from_compositor(first);
        let second = object(&mut objects);
        let second = objects.insert_from_compositor(second);
        assert_eq!(
            (first.id, second.id),
            (FIRST_SERVER_ID, FIRST_SERVER_ID + 1)
        );
        objects.remove(first.id);
        objects.remove(first.id);
        let third = object(&mut objects);
        assert_eq!(objects.insert_from_compositor(third).id, first.id);
        let fourth = object(&mut objects);
        assert_eq!(
            objects.insert_from_compositor(fourth).id,
            FIRST_SERVER_ID + 2
        );
        assert_eq!(
            objects
                .in_order()
                .iter()
                .map(|one| one.id - FIRST_SERVER_ID)
                .collect::<Vec<_>>(),
            [1, 0, 2]
        );
    }

    #[test]
    fn the_budget_gets_back_what_is_dropped() {
        let budget = Rc::new(Budget::new(10));
        let charge = budget.charge(100, 2);
        let more = budget.charge(MOST_BYTES, 0);
        assert!(budget.exceeded());
        drop(more);
        assert!(!budget.exceeded());
        assert!({
            let _files = budget.charge(0, 9);
            budget.exceeded()
        });
        assert_eq!(budget.used(), (100, 2));
        drop(charge);
        assert_eq!(budget.used(), (0, 0));
    }

    #[test]
    fn a_region_with_too_many_parts_becomes_everywhere() {
        let mut region = Region::default();
        for _ in 0..=MOST_RECTANGLES {
            region.change(true, [0, 0, 1, 1]);
        }
        assert!(region.everywhere);
        assert!(region.rectangles.is_empty());
        region.change(true, [0, 0, 1, 1]);
        assert!(region.rectangles.is_empty());
    }
}
