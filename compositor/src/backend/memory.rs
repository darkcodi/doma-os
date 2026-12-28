//! Pictures that the processor draws in shared memory, so that another program can have them too, and so that they count as
//! pictures and not as what the compositor keeps for itself.

use std::os::fd::OwnedFd;

use rustix::{
    fs::{MemfdFlags, SealFlags},
    io::Errno,
    mm::{MapFlags, ProtFlags},
};
use smithay::{backend::renderer::pixman::PixmanTexture, reexports::pixman};

/// A mapping that ends with this.
pub(super) struct Memory {
    start: *mut std::ffi::c_void,
    length: usize,
}

impl Drop for Memory {
    fn drop(&mut self) {
        // SAFETY: it was mapped with this length, and the only one who uses it is gone.
        if let Err(error) = unsafe { rustix::mm::munmap(self.start, self.length) } {
            tracing::debug!("Memory wasn't given back: {error}");
        }
    }
}

/// A picture, four bytes per pixel and without opacity.
pub(super) struct SharedPicture {
    // Before the memory it is in.
    pub image: pixman::Image<'static, 'static>,
    memory: Memory,
}

impl SharedPicture {
    /// The same pixels once more, to draw them somewhere else.
    pub fn texture(&self) -> Option<PixmanTexture> {
        let (width, height) = (self.image.width(), self.image.height());
        // SAFETY: as in [`SharedPicture::new`]. Nobody keeps a texture longer than it takes to draw a display, and the picture
        // belongs to that display.
        let image = unsafe {
            pixman::Image::from_raw_mut(
                pixman::FormatCode::X8R8G8B8,
                width,
                height,
                self.memory.start.cast(),
                width * 4,
                false,
            )
        };
        image.ok().map(PixmanTexture::from)
    }

    /// A black one. The file is its memory, for another program. It can't get smaller.
    pub fn new(name: &str, (width, height): (i32, i32)) -> Result<(Self, OwnedFd), Errno> {
        let stride = width as usize * 4;
        let length = stride * height as usize;
        let file = rustix::fs::memfd_create(name, MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING)?;
        rustix::fs::ftruncate(&file, length as u64)?;
        // So the other side knows that its memory can't vanish.
        rustix::fs::fcntl_add_seals(&file, SealFlags::SHRINK | SealFlags::SEAL)?;
        // SAFETY: a new mapping, and nobody else in this program knows it.
        let start = unsafe {
            rustix::mm::mmap(
                std::ptr::null_mut(),
                length,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                &file,
                0,
            )
        }?;
        let memory = Memory { start, length };
        // SAFETY: the memory is as large as the picture and lives longer, see the order of the fields.
        let image = unsafe {
            pixman::Image::from_raw_mut(
                pixman::FormatCode::X8R8G8B8,
                width as usize,
                height as usize,
                start.cast(),
                stride,
                false,
            )
        }
        .map_err(|_| Errno::INVAL)?;
        let picture = SharedPicture {
            image,
            memory: memory,
        };
        Ok((picture, file))
    }
}
