//! The pictures of a window, in memory that the compositor can read.

use smithay_client_toolkit::shm::{
    Shm,
    slot::{Buffer, SlotPool},
};
use wayland_client::protocol::wl_shm::Format;

use crate::geometry::{Rect, Region, Size};

/// At most two pictures of one window: the compositor reads one while the other is drawn.
pub(super) struct Buffers {
    pool: SlotPool,
    size: Size,
    format: Format,
    list: Vec<Kept>,
    /// The one the compositor got last.
    latest: usize,
}

struct Kept {
    buffer: Buffer,
    /// What has changed since this one was drawn.
    behind: Region,
}

impl Buffers {
    pub fn new(shm: &Shm, size: Size, format: Format) -> Option<Buffers> {
        let bytes = size.width as usize * size.height as usize * 4;
        let pool = SlotPool::new(bytes * 2, shm)
            .inspect_err(|error| tracing::error!("There is no memory for a window: {error}"))
            .ok()?;
        Some(Buffers {
            pool,
            size,
            format,
            list: Vec::new(),
            latest: 0,
        })
    }

    pub fn fits(&self, size: Size, format: Format) -> bool {
        self.size == size && self.format == format
    }

    pub fn is_new(&self) -> bool {
        self.list.is_empty()
    }

    /// A picture that nobody reads. `None` while the compositor has both.
    pub fn free(&mut self) -> Option<usize> {
        let free =
            (0..self.list.len()).find(|at| self.pool.canvas(&self.list[*at].buffer).is_some());
        if free.is_some() || self.list.len() >= 2 {
            return free;
        }
        let (width, height) = (self.size.width, self.size.height);
        let (buffer, _) = self
            .pool
            .create_buffer(width, height, width * 4, self.format)
            .inspect_err(|error| tracing::error!("There is no memory for a window: {error}"))
            .ok()?;
        self.list.push(Kept {
            buffer,
            behind: Region::of(Rect::from_size(self.size)),
        });
        Some(self.list.len() - 1)
    }

    /// The pixels of a free picture, and what they missed.
    pub fn canvas(&mut self, at: usize) -> Option<(&mut [u8], Region)> {
        let kept = self.list.get_mut(at)?;
        let behind = std::mem::take(&mut kept.behind);
        self.pool
            .canvas(&kept.buffer)
            .map(|pixels| (pixels, behind))
    }

    /// This one is shown from now on. The other one misses the difference.
    pub fn shown(&mut self, at: usize, damage: &Region) -> &Buffer {
        for (other, kept) in self.list.iter_mut().enumerate() {
            if other != at {
                kept.behind.add_all(damage);
            }
        }
        self.latest = at;
        &self.list[at].buffer
    }

    /// What the compositor shows, even while it reads it.
    pub fn latest(&mut self) -> Option<&[u8]> {
        let slot = self.list.get(self.latest)?.buffer.slot();
        let bytes = self.size.width as usize * self.size.height as usize * 4;
        self.pool.raw_data_mut(&slot).get(..bytes)
    }

    /// Gives back the memory of the picture that isn't shown.
    pub fn shrink(&mut self) {
        if self.list.len() > 1 {
            let kept = self.list.swap_remove(self.latest);
            self.list = vec![kept];
            self.latest = 0;
        }
    }
}
