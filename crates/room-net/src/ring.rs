//! Bytes on their way into the room. They stay until the app has said that it has them.

use std::cell::Cell;
use std::io::{IoSlice, IoSliceMut};

const SMALL: usize = 16 * 1024;
const LARGE: usize = 512 * 1024;
/// All large ones of a room together. When that is used up, each connection still has a small one.
const TOGETHER: usize = 64 * 1024 * 1024;

#[derive(Default)]
pub struct Ring {
    bytes: Vec<u8>,
    start: usize,
    length: usize,
}

/// What the rings of a room take together.
#[derive(Default)]
pub struct Budget(Cell<usize>);

impl Ring {
    pub fn len(&self) -> usize {
        self.length
    }

    /// Room for more. It takes memory only when there is something to put into it, and more when that wasn't enough.
    pub fn space(&mut self, budget: &Budget) -> [IoSliceMut<'_>; 2] {
        if self.length == self.bytes.len() {
            self.grow(budget);
        }
        let end = self.start + self.length;
        let size = self.bytes.len();
        if end >= size {
            let free = &mut self.bytes[end - size..self.start];
            return [IoSliceMut::new(free), IoSliceMut::new(&mut [])];
        }
        let (front, back) = self.bytes.split_at_mut(end);
        [
            IoSliceMut::new(back),
            IoSliceMut::new(&mut front[..self.start]),
        ]
    }

    pub fn is_full(&self, budget: &Budget) -> bool {
        self.length > 0 && self.length == self.bytes.len() && self.next_size(budget).is_none()
    }

    fn next_size(&self, budget: &Budget) -> Option<usize> {
        match self.bytes.len() {
            0 => Some(SMALL),
            LARGE => None,
            _ => (budget.0.get() + LARGE <= TOGETHER).then_some(LARGE),
        }
    }

    fn grow(&mut self, budget: &Budget) {
        let Some(size) = self.next_size(budget) else {
            return;
        };
        let mut larger = vec![0; size];
        let [a, b] = self.piece(0, self.length);
        larger[..a.len()].copy_from_slice(a);
        larger[a.len()..a.len() + b.len()].copy_from_slice(b);
        if size == LARGE {
            budget.0.set(budget.0.get() + LARGE);
        }
        self.bytes = larger;
        self.start = 0;
    }

    pub fn added(&mut self, count: usize) {
        self.length = (self.length + count).min(self.bytes.len());
    }

    /// A piece in the middle, which may go over the end of the memory.
    pub fn piece(&self, from: usize, count: usize) -> [&[u8]; 2] {
        let from = from.min(self.length);
        let count = count.min(self.length - from);
        let size = self.bytes.len();
        if count == 0 {
            return [&[], &[]];
        }
        let at = (self.start + from) % size;
        let first = count.min(size - at);
        [&self.bytes[at..at + first], &self.bytes[..count - first]]
    }

    pub fn drop_front(&mut self, count: usize) {
        let count = count.min(self.length);
        self.length -= count;
        self.start = match self.length {
            0 => 0,
            _ => (self.start + count) % self.bytes.len(),
        };
    }

    /// Gives the memory back. A connection at rest has none.
    pub fn release(&mut self, budget: &Budget) {
        if self.bytes.len() == LARGE {
            budget.0.set(budget.0.get() - LARGE);
        }
        *self = Ring::default();
    }
}

/// For `writev`-like calls with a piece.
pub fn slices<'a>(piece: [&'a [u8]; 2]) -> [IoSlice<'a>; 2] {
    piece.map(IoSlice::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn what_goes_in_comes_out() {
        let (budget, mut ring) = (Budget::default(), Ring::default());
        let (mut next_in, mut next_out) = (0u32, 0u32);
        for round in 0..3000usize {
            let mut new: Vec<u8> = Vec::new();
            for _ in 0..(round * 7919) % 9000 {
                new.push((next_in % 251) as u8);
                next_in += 1;
            }
            let mut from = &new[..];
            while !from.is_empty() && !ring.is_full(&budget) {
                let count = from.read_vectored(&mut ring.space(&budget)).unwrap();
                ring.added(count);
            }
            next_in -= from.len() as u32;
            let count = ring.len().min((round * 5077) % 9500);
            for byte in ring.piece(0, count).concat() {
                assert_eq!(byte, (next_out % 251) as u8);
                next_out += 1;
            }
            ring.drop_front(count);
        }
        assert!(next_out > 1_000_000);
        ring.release(&budget);
        assert_eq!(budget.0.get(), 0);
    }
}
