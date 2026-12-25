//! The pictures of a window, in memory that the compositor can read.

use rustix::mm::{Advice, madvise};
use smithay_client_toolkit::shm::{
    Shm,
    slot::{Buffer, Slot, SlotPool},
};
use wayland_client::protocol::wl_shm::Format;

use crate::geometry::{Rect, Region, Size};

/// At most two pictures of one window: the compositor reads one while the other is drawn.
///
/// Both keep their memory while the window changes its size. The kernel has to clear new memory before anybody gets it,
/// and for a large window that takes many times longer than drawing it.
pub(super) struct Buffers {
    pool: SlotPool,
    size: Size,
    format: Format,
    /// How many bytes each picture can grow to.
    room: usize,
    list: Vec<Kept>,
    /// The one the compositor got last.
    latest: usize,
    /// Nothing of this size was shown yet.
    is_new: bool,
}

struct Kept {
    slot: Slot,
    /// None after the size has changed, until it is drawn again.
    buffer: Option<Buffer>,
    /// What has changed since this one was drawn.
    behind: Region,
    /// How many bytes were written at most, so how much memory it takes.
    touched: usize,
}

/// Memory comes in pieces of this size.
const PAGE: usize = 4096;

impl Buffers {
    pub fn new(shm: &Shm, size: Size, format: Format) -> Option<Buffers> {
        // Room that nobody writes to costs nothing, and lets the window grow. The protocol counts to 2^31.
        let bytes = bytes(size);
        let room = (bytes * 2).min(1 << 29).max(bytes).next_multiple_of(PAGE);
        let pool = SlotPool::new(room * 2, shm)
            .inspect_err(|error| tracing::error!("There is no memory for a window: {error}"))
            .ok()?;
        Some(Buffers {
            pool,
            size,
            format,
            room,
            list: Vec::new(),
            latest: 0,
            is_new: true,
        })
    }

    pub fn fits(&self, size: Size, format: Format) -> bool {
        self.size == size && self.format == format
    }

    /// Pictures of another size from now on. False if there is no room for them.
    pub fn resize(&mut self, size: Size, format: Format) -> bool {
        if bytes(size) > self.room {
            return false;
        }
        self.size = size;
        self.format = format;
        self.is_new = true;
        for kept in &mut self.list {
            // The compositor may still show it. Its memory is free once it says so.
            kept.buffer = None;
            kept.behind = Region::of(Rect::from_size(size));
        }
        true
    }

    /// Whether nothing of this size was shown yet.
    pub fn is_new(&self) -> bool {
        self.is_new
    }

    /// A picture that nobody reads. `None` while the compositor has both.
    pub fn free(&mut self) -> Option<usize> {
        let free = self
            .list
            .iter()
            .position(|kept| !kept.slot.has_active_buffers());
        if free.is_some() || self.list.len() >= 2 {
            return free;
        }
        let slot = self
            .pool
            .new_slot(self.room)
            .inspect_err(|error| tracing::error!("There is no memory for a window: {error}"))
            .ok()?;
        self.list.push(Kept {
            slot,
            buffer: None,
            behind: Region::of(Rect::from_size(self.size)),
            touched: 0,
        });
        Some(self.list.len() - 1)
    }

    /// The pixels of a free picture, and what they missed.
    pub fn canvas(&mut self, at: usize) -> Option<(&mut [u8], Region)> {
        let kept = self.list.get_mut(at)?;
        let bytes = bytes(self.size);
        if kept.buffer.is_none() {
            let (width, height) = (self.size.width, self.size.height);
            kept.buffer = self
                .pool
                .create_buffer_in(&kept.slot, width, height, width * 4, self.format)
                .inspect_err(|error| tracing::error!("There is no memory for a window: {error}"))
                .ok();
        }
        kept.buffer.as_ref()?;
        let behind = std::mem::take(&mut kept.behind);
        let pixels = self.pool.raw_data_mut(&kept.slot);
        if kept.touched > bytes * 2 {
            // The window was much larger. Something left over at the end does no harm, but takes memory.
            give_back(pixels.get_mut(bytes.next_multiple_of(PAGE)..)?);
            kept.touched = 0;
        }
        kept.touched = kept.touched.max(bytes);
        pixels.get_mut(..bytes).map(|pixels| (pixels, behind))
    }

    /// This one is shown from now on. The other one misses the difference.
    pub fn shown(&mut self, at: usize, damage: &Region) -> Option<&Buffer> {
        for (other, kept) in self.list.iter_mut().enumerate() {
            if other != at {
                kept.behind.add_all(damage);
            }
        }
        self.latest = at;
        self.is_new = false;
        self.list.get(at)?.buffer.as_ref()
    }

    /// What the compositor shows, even while it reads it.
    pub fn latest(&mut self) -> Option<&[u8]> {
        let kept = self.list.get(self.latest)?;
        kept.buffer.as_ref()?;
        self.pool.raw_data_mut(&kept.slot).get(..bytes(self.size))
    }

    /// Gives back the memory of the picture that isn't shown.
    pub fn shrink(&mut self) {
        let latest = self.latest;
        for (at, kept) in self.list.iter_mut().enumerate() {
            if at != latest && kept.touched > 0 && !kept.slot.has_active_buffers() {
                give_back(self.pool.raw_data_mut(&kept.slot));
                kept.touched = 0;
                kept.behind = Region::of(Rect::from_size(self.size));
            }
        }
    }
}

fn bytes(size: Size) -> usize {
    size.width.max(0) as usize * size.height.max(0) as usize * 4
}

/// The memory reads as zeros afterwards, and takes no room until somebody writes to it. `part` begins on a page.
fn give_back(part: &mut [u8]) {
    let whole = part.len() / PAGE * PAGE;
    let start = part.as_mut_ptr();
    if whole == 0 || !start.addr().is_multiple_of(PAGE) {
        return;
    }
    // SAFETY: These are whole pages of our own picture, borrowed for writing, so nobody here reads them meanwhile. They
    // stay mapped. Only the compositor maps them too, and it isn't reading: the slot has no active buffer.
    let done = unsafe { madvise(start.cast(), whole, Advice::LinuxRemove) };
    if let Err(error) = done {
        tracing::debug!("the memory of a picture stays: {error}");
    }
}
