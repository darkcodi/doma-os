//! What a window's pictures are drawn on, and handed to the outer desktop with.
//!
//! Without a graphics card that is shared memory, drawn by the processor. With one it is memory of the card, which the outer
//! desktop reads without a copy. Either way there are a few sheets, because the desktop still reads the last one while the next
//! one is drawn.

use std::{
    os::fd::{AsFd, OwnedFd},
    path::Path,
    sync::{Arc, atomic::Ordering},
};

use rustix::{
    fs::{MemfdFlags, OFlags, SealFlags},
    mm::{MapFlags, ProtFlags},
};
use smithay::{
    backend::{
        allocator::{
            Format, Fourcc, Modifier, Slot, Swapchain,
            dmabuf::AsDmabuf,
            gbm::{GbmAllocator, GbmBuffer, GbmBufferFlags, GbmDevice},
        },
        drm::{DrmNode, NodeType},
        egl::{EGLContext, EGLDevice, EGLDisplay},
        renderer::{
            Bind, ImportAll, ImportMem, Renderer, RendererSuper, TextureFilter,
            damage::OutputDamageTracker,
            element::RenderElementStates,
            gles::GlesRenderer,
            pixman::{PixmanError, PixmanRenderer},
        },
    },
    output::Output,
    reexports::pixman,
    utils::{DeviceFd, Physical, Rectangle},
};
use wayland_client::protocol::{wl_buffer::WlBuffer, wl_shm};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::Flags;

use super::outer::{Busy, Outer};
use crate::{
    backend::BackendError,
    options::Renderer as Wanted,
    scene::{Element, View},
    state::State,
};

/// While one is on the screen, one is on its way and one is drawn. More than that means that the other side forgot some.
const SHEETS: usize = 4;

fn failed(what: &str, error: impl std::fmt::Display) -> BackendError {
    BackendError::Draw(format!("{what}: {error}"))
}

/// Draws the pictures of all windows.
#[expect(clippy::large_enum_variant, reason = "there is only one")]
pub enum Engine {
    Cpu(PixmanRenderer),
    Gpu {
        renderer: GlesRenderer,
        allocator: GbmAllocator<DeviceFd>,
        modifiers: Vec<Modifier>,
    },
}

impl Engine {
    pub fn new(outer: &Outer, wanted: Wanted) -> Result<Self, BackendError> {
        if wanted != Wanted::Pixman {
            match gpu(outer, wanted == Wanted::Gles) {
                Ok(engine) => return Ok(engine),
                Err(why) if wanted == Wanted::Gles => {
                    return Err(BackendError::Start(format!(
                        "Pictures can't be drawn with the graphics card: {why}. Start it with --renderer pixman."
                    )));
                }
                Err(why) => tracing::info!("Drawing without the graphics card: {why}"),
            }
        }
        let no_renderer =
            |error: PixmanError| failed("Pictures can't be drawn with the processor", error);
        let mut renderer = PixmanRenderer::new().map_err(no_renderer)?;
        // For the same reason as in the headless mode: what is drawn bit by bit has to look like what is drawn at once.
        let sharp = TextureFilter::Nearest;
        renderer.upscale_filter(sharp).map_err(no_renderer)?;
        renderer.downscale_filter(sharp).map_err(no_renderer)?;
        Ok(Engine::Cpu(renderer))
    }

    pub fn describe(&self) -> &'static str {
        match self {
            Engine::Cpu(_) => "the processor",
            Engine::Gpu { .. } => "the graphics card",
        }
    }
}

/// The graphics card that the outer desktop uses, if both sides know a kind of picture that works.
fn gpu(outer: &Outer, pretended: bool) -> Result<Engine, String> {
    let feedback = &outer.feedback;
    let device = feedback
        .device
        .ok_or("the desktop around it doesn't share one")?;
    let node = DrmNode::from_dev_id(device).map_err(|error| error.to_string())?;
    let path = node
        .dev_path_with_type(NodeType::Render)
        .or_else(|| node.dev_path())
        .ok_or("it has no device")?;
    let file =
        open(&path).map_err(|error| format!("{} can't be opened: {error}", path.display()))?;
    let gbm = GbmDevice::new(DeviceFd::from(file)).map_err(|error| error.to_string())?;
    // SAFETY: the display holds a clone of the device, so the device lives as long.
    let display = unsafe { EGLDisplay::new(gbm.clone()) }.map_err(|error| error.to_string())?;
    let software = EGLDevice::device_for_display(&display).is_ok_and(|device| device.is_software());
    if software && !pretended {
        return Err("its OpenGL is done by the processor".into());
    }
    let context = EGLContext::new(&display).map_err(|error| error.to_string())?;
    let drawable = context.dmabuf_render_formats().clone();
    // SAFETY: the context isn't used by anybody else.
    let renderer = unsafe { GlesRenderer::new(context) }.map_err(|error| error.to_string())?;
    let modifiers: Vec<Modifier> = feedback
        .formats
        .iter()
        .filter(|format| format.code == Fourcc::Xrgb8888)
        .map(|format| format.modifier)
        .filter(|modifier| {
            let format = |code| Format {
                code,
                modifier: *modifier,
            };
            drawable.contains(&format(Fourcc::Xrgb8888))
                || drawable.contains(&format(Fourcc::Argb8888))
        })
        .collect();
    if modifiers.is_empty() {
        return Err("there is no kind of picture that both can use".into());
    }
    Ok(Engine::Gpu {
        renderer,
        allocator: GbmAllocator::new(gbm, GbmBufferFlags::RENDERING),
        modifiers,
    })
}

fn open(path: &Path) -> rustix::io::Result<OwnedFd> {
    rustix::fs::open(
        path,
        OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY,
        rustix::fs::Mode::empty(),
    )
}

/// The sheets of one window.
pub enum Paper {
    Shared {
        size: (i32, i32),
        sheets: Vec<Sheet>,
        /// Counts the pictures.
        count: u64,
    },
    Card {
        size: (i32, i32),
        chain: Swapchain<GbmAllocator<DeviceFd>>,
        /// The desktop reads these.
        lent: Vec<(Slot<GbmBuffer>, Busy)>,
    },
}

/// One sheet in shared memory.
pub struct Sheet {
    // Before the memory it is in.
    image: pixman::Image<'static, 'static>,
    _memory: Memory,
    buffer: WlBuffer,
    busy: Busy,
    /// When it was drawn, as the pictures are counted.
    drawn: Option<u64>,
}

impl Drop for Sheet {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

/// Memory that both sides see.
struct Memory {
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

/// A new picture for the outer desktop.
pub struct Drawn {
    pub states: RenderElementStates,
    /// `None` if nothing has changed.
    pub picture: Option<(WlBuffer, Vec<Rectangle<i32, Physical>>)>,
}

impl Paper {
    pub fn new(engine: &Engine, size: (i32, i32)) -> Self {
        match engine {
            Engine::Cpu(_) => Paper::Shared {
                size,
                sheets: Vec::new(),
                count: 0,
            },
            Engine::Gpu {
                allocator,
                modifiers,
                ..
            } => Paper::Card {
                size,
                chain: Swapchain::new(
                    allocator.clone(),
                    size.0 as u32,
                    size.1 as u32,
                    Fourcc::Xrgb8888,
                    modifiers.clone(),
                ),
                lent: Vec::new(),
            },
        }
    }

    pub fn size(&self) -> (i32, i32) {
        match self {
            Paper::Shared { size, .. } | Paper::Card { size, .. } => *size,
        }
    }

    pub fn draw(
        &mut self,
        engine: &mut Engine,
        outer: &Outer,
        state: &mut State,
        output: &Output,
        tracker: &mut OutputDamageTracker,
    ) -> Result<Drawn, BackendError> {
        match (self, engine) {
            (
                Paper::Shared {
                    size,
                    sheets,
                    count,
                },
                Engine::Cpu(renderer),
            ) => {
                let free = sheets
                    .iter()
                    .position(|sheet| !sheet.busy.load(Ordering::Relaxed));
                let index = match free {
                    Some(index) => index,
                    None if sheets.len() < SHEETS => {
                        sheets.push(Sheet::new(outer, *size)?);
                        sheets.len() - 1
                    }
                    None => return Err(no_paper()),
                };
                let sheet = &mut sheets[index];
                let age = sheet
                    .drawn
                    .take()
                    .map_or(0, |drawn| (*count - drawn + 1) as usize);
                let elements = state.elements(renderer, &View::of(output));
                let mut target = renderer
                    .bind(&mut sheet.image)
                    .map_err(|error| failed("There is nothing to draw on", error))?;
                let (states, damage) =
                    paint(state, renderer, &mut target, tracker, age, &elements)?;
                drop(target);
                let Some(damage) = damage else {
                    // It is still the picture from then.
                    sheet.drawn = (age > 0).then(|| *count + 1 - age as u64);
                    return Ok(Drawn {
                        states,
                        picture: None,
                    });
                };
                *count += 1;
                sheet.drawn = Some(*count);
                sheet.busy.store(true, Ordering::Relaxed);
                Ok(Drawn {
                    states,
                    picture: Some((sheet.buffer.clone(), damage)),
                })
            }
            (Paper::Card { chain, lent, .. }, Engine::Gpu { renderer, .. }) => {
                lent.retain(|(_, busy)| busy.load(Ordering::Relaxed));
                let slot = chain
                    .acquire()
                    .map_err(|error| failed("The graphics card has no memory left", error))?
                    .ok_or_else(no_paper)?;
                let mut picture = slot
                    .export()
                    .map_err(|error| failed("A picture can't be shared", error))?;
                let elements = state.elements(renderer, &View::of(output));
                let mut target = renderer
                    .bind(&mut picture)
                    .map_err(|error| failed("There is nothing to draw on", error))?;
                let age = usize::from(slot.age());
                let (states, damage) =
                    paint(state, renderer, &mut target, tracker, age, &elements)?;
                drop(target);
                let Some(damage) = damage else {
                    return Ok(Drawn {
                        states,
                        picture: None,
                    });
                };
                let shared = slot
                    .userdata()
                    .get_or_insert(|| share(outer, &picture))
                    .clone();
                let (buffer, busy) =
                    shared.ok_or_else(|| failed("A picture can't be shared", "no protocol"))?;
                busy.store(true, Ordering::Relaxed);
                chain.submitted(&slot);
                lent.push((slot, busy));
                Ok(Drawn {
                    states,
                    picture: Some((buffer, damage)),
                })
            }
            _ => Err(failed(
                "There is nothing to draw on",
                "the renderer changed",
            )),
        }
    }
}

fn no_paper() -> BackendError {
    BackendError::Draw("The desktop around it doesn't give pictures back.".into())
}

type Painted = (RenderElementStates, Option<Vec<Rectangle<i32, Physical>>>);

/// Draws what changed since this sheet was used last.
fn paint<R>(
    state: &State,
    renderer: &mut R,
    target: &mut R::Framebuffer<'_>,
    tracker: &mut OutputDamageTracker,
    age: usize,
    elements: &[Element<R>],
) -> Result<Painted, BackendError>
where
    R: Renderer + ImportAll + ImportMem,
    <R as RendererSuper>::TextureId: Clone + Send + 'static,
{
    let result = tracker
        .render_output(renderer, target, age, elements, state.backdrop())
        .map_err(|error| BackendError::Draw(error.to_string()))?;
    let damage = result.damage.cloned();
    let (states, sync) = (result.states, result.sync);
    // The other side doesn't wait for the graphics card everywhere.
    if let Err(error) = sync.wait() {
        tracing::debug!("A picture may show before it is done: {error}");
    }
    Ok((states, damage))
}

impl Sheet {
    fn new(outer: &Outer, (width, height): (i32, i32)) -> Result<Self, BackendError> {
        let no_memory = |error: rustix::io::Errno| {
            failed(
                &format!("There is no memory for a window of {width} × {height} pixels"),
                error,
            )
        };
        let stride = width as usize * 4;
        let length = stride * height as usize;
        let file = rustix::fs::memfd_create(
            "doma-window",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )
        .map_err(no_memory)?;
        rustix::fs::ftruncate(&file, length as u64).map_err(no_memory)?;
        // So the other side knows that its memory can't vanish.
        rustix::fs::fcntl_add_seals(&file, SealFlags::SHRINK | SealFlags::SEAL)
            .map_err(no_memory)?;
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
        }
        .map_err(no_memory)?;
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
        .map_err(|_| no_memory(rustix::io::Errno::INVAL))?;
        let busy = Busy::default();
        let handle = outer.handle();
        let pool = outer
            .shm
            .create_pool(file.as_fd(), length as i32, handle, ());
        let buffer = pool.create_buffer(
            0,
            width,
            height,
            stride as i32,
            wl_shm::Format::Xrgb8888,
            handle,
            Arc::clone(&busy),
        );
        pool.destroy();
        Ok(Sheet {
            image,
            _memory: memory,
            buffer,
            busy,
            drawn: None,
        })
    }
}

/// Tells the outer desktop about a picture in the memory of the graphics card.
fn share(
    outer: &Outer,
    picture: &smithay::backend::allocator::dmabuf::Dmabuf,
) -> Option<(WlBuffer, Busy)> {
    use smithay::backend::allocator::Buffer;

    let handle = outer.handle();
    let params = outer.dmabuf.as_ref()?.create_params(handle, ());
    let modifier = u64::from(picture.format().modifier);
    let planes = picture
        .handles()
        .zip(picture.offsets().zip(picture.strides()));
    for (index, (file, (offset, stride))) in planes.enumerate() {
        params.add(
            file,
            index as u32,
            offset,
            stride,
            (modifier >> 32) as u32,
            modifier as u32,
        );
    }
    let busy = Busy::default();
    let size = picture.size();
    let buffer = params.create_immed(
        size.w,
        size.h,
        picture.format().code as u32,
        Flags::empty(),
        handle,
        Arc::clone(&busy),
    );
    params.destroy();
    Some((buffer, busy))
}
