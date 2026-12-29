//! The files and folders that the kernel knows by a number, and where each of them is.
//!
//! A node has a name and a folder and no open descriptor. So whatever is done with it goes the way of its path again, and that is the
//! path which the owner has allowed.

use crate::disk::Identity;
use rustix::io::Errno;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

pub const TOP: u64 = 1;
/// `others` at the top.
pub const OTHERS: u64 = 2;
pub const HOME: u64 = 3;
/// The first of the other places. The rest follow.
pub const FIRST_OTHER: u64 = 4;

/// Whose files these are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// In the app's own home.
    Own,
    /// In an empty folder that the app sees in place of the owner's.
    Empty,
    Owner,
}

/// Where something is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Place {
    pub side: Side,
    /// 0 is Home, 1 the first of the other places.
    pub space: usize,
    /// Below that.
    pub rel: PathBuf,
}

impl Place {
    pub fn join(&self, name: &OsStr) -> Place {
        Place {
            rel: self.rel.join(name),
            ..self.clone()
        }
    }

    pub fn on(&self, side: Side) -> Place {
        Place {
            side,
            ..self.clone()
        }
    }

    /// The folder it is in, unless it is the top of its place.
    pub fn parent(&self) -> Option<Place> {
        let rel = self.rel.parent()?.to_owned();
        Some(Place {
            rel,
            ..self.clone()
        })
    }

    pub fn name(&self) -> &OsStr {
        self.rel.file_name().unwrap_or_default()
    }
}

/// What a number stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spot {
    Top,
    Others,
    /// The folder that is put together from two.
    Home,
    In(Place),
}

/// When a file looked last like what the kernel has in its memory: changed, its notes changed, size.
pub type Looked = ((i64, u32), (i64, u32), u64);

struct Node {
    parent: u64,
    name: OsString,
    side: Side,
    id: Option<Identity>,
    /// How often the kernel was told the number.
    lookups: u64,
    children: HashMap<OsString, u64>,
    /// It was deleted, or something else has its name now.
    gone: bool,
    /// What is open of it.
    open: Vec<u64>,
    looked: Option<Looked>,
}

pub struct Nodes {
    all: HashMap<u64, Node>,
    next: u64,
    fixed: u64,
}

impl Nodes {
    pub fn new(others: usize) -> Nodes {
        let fixed = FIRST_OTHER + others as u64;
        let node = |side| Node {
            parent: TOP,
            name: OsString::new(),
            side,
            id: None,
            lookups: 1,
            children: HashMap::new(),
            gone: false,
            open: Vec::new(),
            looked: None,
        };
        let mut all = HashMap::new();
        for n in TOP..fixed {
            let side = if n < FIRST_OTHER {
                Side::Own
            } else {
                Side::Owner
            };
            all.insert(n, node(side));
        }
        Nodes {
            all,
            next: fixed.max(1000),
            fixed,
        }
    }

    pub fn spot(&self, number: u64) -> Result<Spot, Errno> {
        match number {
            TOP => return Ok(Spot::Top),
            OTHERS => return Ok(Spot::Others),
            HOME => return Ok(Spot::Home),
            _ => {}
        }
        let side = self.all.get(&number).ok_or(Errno::STALE)?.side;
        let mut names = Vec::new();
        let mut at = number;
        while at >= self.fixed {
            let node = self.all.get(&at).ok_or(Errno::STALE)?;
            if node.gone {
                return Err(Errno::STALE);
            }
            names.push(node.name.as_os_str());
            at = node.parent;
        }
        let space = match at {
            HOME => 0,
            other if other >= FIRST_OTHER => (other - FIRST_OTHER) as usize + 1,
            _ => return Err(Errno::STALE),
        };
        let rel = names.into_iter().rev().collect();
        Ok(Spot::In(Place { side, space, rel }))
    }

    pub fn identity(&self, number: u64) -> Option<Identity> {
        self.all.get(&number)?.id
    }

    /// The kernel gets to know a name. The same file keeps its number, and another one with the same name gets a new one.
    pub fn enter(&mut self, parent: u64, name: &OsStr, side: Side, id: Identity) -> u64 {
        let known = self.all.get(&parent).and_then(|p| p.children.get(name));
        if let Some(&number) = known {
            if let Some(node) = self.all.get_mut(&number)
                && node.id == Some(id)
                && node.side == side
            {
                node.lookups += 1;
                return number;
            }
            self.leave(parent, name);
        }
        let number = self.next;
        self.next += 1;
        self.all.insert(
            number,
            Node {
                parent,
                name: name.to_owned(),
                side,
                id: Some(id),
                lookups: 1,
                children: HashMap::new(),
                gone: false,
                open: Vec::new(),
                looked: None,
            },
        );
        if let Some(parent) = self.all.get_mut(&parent) {
            parent.children.insert(name.to_owned(), number);
        }
        number
    }

    /// Nothing has this name any more.
    pub fn leave(&mut self, parent: u64, name: &OsStr) {
        let Some(number) = self
            .all
            .get_mut(&parent)
            .and_then(|p| p.children.remove(name))
        else {
            return;
        };
        if let Some(node) = self.all.get_mut(&number) {
            node.gone = true;
        }
        self.tidy(number);
    }

    pub fn rename(&mut self, from: (u64, &OsStr), to: (u64, &OsStr), exchange: bool) {
        let moved = self
            .all
            .get_mut(&from.0)
            .and_then(|p| p.children.remove(from.1));
        let other = match exchange {
            true => self
                .all
                .get_mut(&to.0)
                .and_then(|p| p.children.remove(to.1)),
            false => {
                self.leave(to.0, to.1);
                None
            }
        };
        for (number, (parent, name)) in [(moved, to), (other, from)] {
            let Some(number) = number else { continue };
            if let Some(node) = self.all.get_mut(&number) {
                (node.parent, node.name) = (parent, name.to_owned());
            }
            if let Some(parent) = self.all.get_mut(&parent) {
                parent.children.insert(name.to_owned(), number);
            }
        }
        // The kernel may have forgotten the old folder meanwhile.
        self.tidy(from.0);
    }

    /// Another file has this name now, and for the kernel it is the same one.
    pub fn becomes(&mut self, parent: u64, name: &OsStr, side: Side, id: Identity) {
        let known = self.all.get(&parent).and_then(|p| p.children.get(name));
        if let Some(node) = known.copied().and_then(|number| self.all.get_mut(&number)) {
            (node.side, node.id, node.looked) = (side, Some(id), None);
        }
    }

    pub fn forget(&mut self, number: u64, times: u64) {
        if number < self.fixed {
            return;
        }
        if let Some(node) = self.all.get_mut(&number) {
            node.lookups = node.lookups.saturating_sub(times);
        }
        self.tidy(number);
    }

    /// Several threads read what the kernel says, so a folder may be forgotten before what is in it.
    fn tidy(&mut self, mut number: u64) {
        while number >= self.fixed {
            let Some(node) = self.all.get(&number) else {
                return;
            };
            if node.lookups > 0 || !node.children.is_empty() || !node.open.is_empty() {
                return;
            }
            let node = self.all.remove(&number).unwrap();
            if !node.gone
                && let Some(parent) = self.all.get_mut(&node.parent)
            {
                parent.children.remove(&node.name);
            }
            number = node.parent;
        }
    }

    pub fn opened(&mut self, number: u64, handle: u64) {
        if let Some(node) = self.all.get_mut(&number) {
            node.open.push(handle);
        }
    }

    pub fn closed(&mut self, number: u64, handle: u64) {
        if let Some(node) = self.all.get_mut(&number) {
            node.open.retain(|h| *h != handle);
        }
        self.tidy(number);
    }

    /// One that is open of it, for a file that has no name any more.
    pub fn an_open_one(&self, number: u64) -> Option<u64> {
        self.all.get(&number)?.open.last().copied()
    }

    /// Whether a file still looks as it did when it was opened last. Notes how it looks now.
    pub fn looks_the_same(&mut self, number: u64, now: Looked) -> bool {
        let Some(node) = self.all.get_mut(&number) else {
            return false;
        };
        node.looked.replace(now) == Some(now)
    }

    /// Names in a folder that the app has used.
    pub fn used_names(&self, number: u64) -> Vec<OsString> {
        let node = self.all.get(&number);
        node.map_or(Vec::new(), |n| n.children.keys().cloned().collect())
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.all.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(ino: u64) -> Identity {
        Identity {
            dev: (0, 1),
            ino,
            born: (0, 0),
        }
    }

    #[test]
    fn numbers_come_and_go() {
        let mut nodes = Nodes::new(1);
        let empty = nodes.count();
        let (a, b) = (OsStr::new("a"), OsStr::new("b"));
        let folder = nodes.enter(HOME, a, Side::Owner, id(1));
        let file = nodes.enter(folder, b, Side::Owner, id(2));
        assert_eq!(nodes.enter(folder, b, Side::Owner, id(2)), file);
        let place = |nodes: &Nodes, n| match nodes.spot(n) {
            Ok(Spot::In(place)) => place.rel.to_str().unwrap().to_owned(),
            other => format!("{other:?}"),
        };
        assert_eq!(place(&nodes, file), "a/b");
        nodes.rename((HOME, a), (FIRST_OTHER, b), false);
        assert_eq!(place(&nodes, file), "b/b");

        // Another file has the name now. The old number leads nowhere.
        let other = nodes.enter(folder, b, Side::Owner, id(3));
        assert!(other != file && nodes.spot(file) == Err(Errno::STALE));

        // The folder first, then what is in it: two threads were at it.
        nodes.forget(folder, 1);
        nodes.forget(other, 1);
        nodes.forget(file, 2);
        assert_eq!(nodes.count(), empty);
    }
}
