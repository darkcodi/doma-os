//! The connection to one compositor: which id means what there, and which serials are its own.
//!
//! Nothing in here outlives that compositor, except [`Serials`].

use std::collections::HashMap;
use std::rc::Rc;

use crate::model::{Pool, Ref};
use crate::protocol::Interface;
use crate::wire::{FIRST_SERVER_ID, Outbox};

/// Room for a compositor whose first serial isn't its lowest.
const GAP: u32 = 1 << 16;

/// Keeps the serials of different compositors apart.
///
/// Every compositor counts from its own start. An app that answers late would hand a number to the new compositor
/// that the old one gave out, and it could mean another click there. So the app sees numbers that go on counting, and
/// the proxy knows which of them belong to the compositor that is there now. For the first compositor, both are equal.
#[derive(Debug, Default)]
pub struct Serials {
    /// The highest one the app has seen.
    last: Option<u32>,
    /// Up to here, they belong to compositors that are gone.
    past: Option<u32>,
    /// The difference to this compositor's numbers. Unknown until it gives out the first one.
    shift: Option<u32>,
}

impl Serials {
    /// A new compositor starts to count.
    pub fn next_compositor(&mut self, first: bool) {
        self.past = self.last.filter(|_| !first);
        self.shift = first.then_some(0);
    }

    pub fn last(&self) -> u32 {
        self.last.unwrap_or(0)
    }

    pub fn for_app(&mut self, serial: u32) -> u32 {
        // Zero means "none" everywhere.
        if serial == 0 {
            return 0;
        }
        let start = self.last().wrapping_add(GAP);
        let told = serial.wrapping_add(*self.shift.get_or_insert(start.wrapping_sub(serial)));
        if self.last.is_none_or(|last| is_later(told, last)) {
            self.last = Some(told);
        }
        told
    }

    /// `None` for a serial of a compositor that is gone.
    pub fn for_compositor(&self, serial: u32) -> Option<u32> {
        if serial == 0 {
            return Some(0);
        }
        if self.past.is_some_and(|past| !is_later(serial, past)) {
            return None;
        }
        Some(serial.wrapping_sub(self.shift?))
    }
}

/// Serials start again at zero after four billion.
pub fn is_later(serial: u32, than: u32) -> bool {
    serial.wrapping_sub(than) as i32 > 0
}

/// Something the proxy asked for itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Own {
    Registry,
    /// Answered once all globals have been named.
    Globals,
    /// Answered once all displays have been named.
    Names,
    /// Answered once the compositor has accepted everything that was rebuilt.
    Settled,
    /// Answered once the app would know of anything newer on the clipboard.
    Selection {
        device: Ref,
        serial: u32,
    },
    /// A display, to learn its name.
    Output(usize),
    /// A picture whose own buffer the app has destroyed or may be drawing into.
    Picture,
    /// Only there to make something else.
    Tool,
}

#[derive(Debug, Clone, Copy)]
pub enum Peer {
    Free,
    /// An object of the app, by the app's id.
    App(u32),
    Own(&'static Interface, Own),
    /// Destroyed, but the compositor may not know yet.
    Dead(&'static Interface),
}

/// A global of this compositor.
#[derive(Debug, Clone)]
pub struct Announced {
    /// The compositor's number for it.
    pub number: u32,
    pub interface: &'static Interface,
    pub version: u32,
    /// The connector of a display, such as `DP-1`.
    pub label: Option<Box<[u8]>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Asked for the globals.
    Globals,
    /// Asked for the names of the displays.
    Names,
    /// The app's requests go through.
    Live,
}

/// Whose fault it is if the compositor refuses something during a rebuild.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blame {
    Object(Ref),
    /// The picture on this surface.
    Picture(Ref),
}

#[derive(Debug)]
pub struct Link {
    pub out: Outbox,
    pub phase: Phase,
    /// The compositor has accepted the rebuilt objects.
    pub settled: bool,
    ids: Vec<Peer>,
    free: Vec<u32>,
    from_compositor: Vec<Peer>,
    pub registry: u32,
    pub announced: Vec<Announced>,
    /// Bindings of the proxy's own, by the app's number for the global and by version.
    pub tools: HashMap<(u32, u32), u32>,
    /// Shared memory this compositor knows, and whether only the proxy uses that object.
    pub pools: Vec<(Rc<Pool>, u32, bool)>,
    /// Windows that wait for their first size.
    pub held: usize,
    /// This compositor's number for the private protocol, and the object bound from it.
    pub own_global: Option<u32>,
    pub own: Option<u32>,
    pub blame: HashMap<u32, Blame>,
}

impl Link {
    pub fn new() -> Link {
        Link {
            out: Outbox::default(),
            phase: Phase::Globals,
            settled: false,
            // Zero is no object, and one is the display, which both sides know as one.
            ids: vec![Peer::Free, Peer::App(1)],
            free: Vec::new(),
            from_compositor: Vec::new(),
            registry: 0,
            announced: Vec::new(),
            tools: HashMap::new(),
            pools: Vec::new(),
            held: 0,
            own_global: None,
            own: None,
            blame: HashMap::new(),
        }
    }

    /// Takes the lowest id that was never used or is free again.
    pub fn allocate(&mut self, peer: Peer) -> u32 {
        match self.free.pop() {
            Some(id) => {
                self.ids[id as usize] = peer;
                id
            }
            None => {
                self.ids.push(peer);
                self.ids.len() as u32 - 1
            }
        }
    }

    pub fn peer(&self, id: u32) -> Peer {
        let peer = match id.checked_sub(FIRST_SERVER_ID) {
            Some(at) => self.from_compositor.get(at as usize),
            None => self.ids.get(id as usize),
        };
        peer.copied().unwrap_or(Peer::Free)
    }

    pub fn set_peer(&mut self, id: u32, peer: Peer) {
        let place = match id.checked_sub(FIRST_SERVER_ID) {
            Some(at) => self.from_compositor.get_mut(at as usize),
            None => self.ids.get_mut(id as usize),
        };
        if let Some(place) = place {
            *place = peer;
        }
    }

    /// Notes an object the compositor has made. False if the id can't be: they count up without gaps, too.
    pub fn insert_from_compositor(&mut self, id: u32, peer: Peer) -> bool {
        let Some(at) = id.checked_sub(FIRST_SERVER_ID) else {
            return false;
        };
        match (at as usize).cmp(&self.from_compositor.len()) {
            std::cmp::Ordering::Less => self.from_compositor[at as usize] = peer,
            std::cmp::Ordering::Equal => self.from_compositor.push(peer),
            std::cmp::Ordering::Greater => return false,
        }
        true
    }

    /// The displays that were bound to learn their names.
    pub fn own_outputs(&self) -> Vec<(u32, &'static Interface)> {
        let own = self
            .ids
            .iter()
            .zip(0..)
            .filter_map(|(peer, id)| match peer {
                Peer::Own(interface, Own::Output(_)) => Some((id, *interface)),
                _ => None,
            });
        own.collect()
    }

    /// The compositor has let go of `id`.
    pub fn release(&mut self, id: u32) {
        if let Some(peer) = self.ids.get_mut(id as usize)
            && id > 1
            && !matches!(peer, Peer::Free)
        {
            *peer = Peer::Free;
            self.free.push(id);
            self.blame.remove(&id);
        }
    }

    /// The app's id for an object of this compositor.
    pub fn app_id(&self, id: u32) -> Option<u32> {
        match self.peer(id) {
            Peer::App(id) => Some(id),
            _ => None,
        }
    }
}

impl Default for Link {
    fn default() -> Link {
        Link::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_compositor_and_the_app_use_the_same_serials() {
        let mut serials = Serials::default();
        serials.next_compositor(true);
        for serial in [0, 17, 18, 16, u32::MAX, 0, 3] {
            assert_eq!(serials.for_app(serial), serial);
            assert_eq!(serials.for_compositor(serial), Some(serial));
        }
        assert_eq!(
            serials.for_compositor(12345),
            Some(12345),
            "not the proxy's business"
        );
    }

    #[test]
    fn serials_of_an_earlier_compositor_are_recognized() {
        let mut serials = Serials::default();
        serials.next_compositor(true);
        serials.for_app(100);
        serials.next_compositor(false);
        assert_eq!(serials.for_compositor(100), None);
        assert_eq!(
            serials.for_compositor(5000),
            None,
            "nothing was given out yet"
        );
        // The new compositor starts at one again, and its first serial isn't the lowest.
        let told = serials.for_app(7);
        assert!(told > 100);
        let earlier = serials.for_app(2);
        assert_eq!(
            (
                serials.for_compositor(told),
                serials.for_compositor(earlier)
            ),
            (Some(7), Some(2))
        );
        assert_eq!(serials.for_compositor(100), None);
        assert_eq!(serials.for_compositor(0), Some(0));

        serials.next_compositor(false);
        let third = serials.for_app(7);
        assert_eq!(serials.for_compositor(told), None);
        assert_eq!(serials.for_compositor(third), Some(7));
    }

    #[test]
    fn serials_may_run_over() {
        let mut serials = Serials::default();
        serials.next_compositor(true);
        serials.for_app(u32::MAX - 10);
        serials.next_compositor(false);
        let told = serials.for_app(1);
        assert_eq!(serials.for_compositor(told), Some(1));
        assert_eq!(serials.for_compositor(u32::MAX - 10), None);
    }

    #[test]
    fn ids_are_used_again_only_after_the_compositor_let_go() {
        let mut link = Link::new();
        let first = link.allocate(Peer::App(5));
        let second = link.allocate(Peer::App(6));
        assert_eq!((first, second), (2, 3));
        link.release(first);
        link.release(first);
        assert_eq!(link.allocate(Peer::App(7)), 2);
        assert_eq!(link.allocate(Peer::App(8)), 4);
    }

    #[test]
    fn ids_of_the_compositor_have_no_gaps() {
        let mut link = Link::new();
        assert!(!link.insert_from_compositor(FIRST_SERVER_ID + 1, Peer::App(9)));
        assert!(!link.insert_from_compositor(5, Peer::App(9)));
        assert!(link.insert_from_compositor(FIRST_SERVER_ID, Peer::App(9)));
        assert_eq!(link.app_id(FIRST_SERVER_ID), Some(9));
        assert!(matches!(link.peer(FIRST_SERVER_ID + 1000), Peer::Free));
    }
}
