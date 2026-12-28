//! The two ways to a picture on a real display.
//!
//! | | [`Gpu`] | [`Cpu`] |
//! | --- | --- | --- |
//! | Draws with | OpenGL ES on the graphics card | The processor |
//! | Memory from | GBM | Dumb buffers, which every driver has |
//! | Shows a window directly | Yes, if it fills the screen and the card can | No |
//! | Cursor of its own | Yes, if the card has one | No |
//!
//! The second one is for virtual machines and for graphics cards without a driver. All cards take the same way, because one app
//! can be on displays of two cards. Everything else in this folder is written once, for a [`Way`].

use std::{borrow::BorrowMut, fmt::Debug};

use smithay::{
    backend::{
        allocator::{
            Allocator, Buffer, Fourcc, Modifier,
            dmabuf::{AsDmabuf, Dmabuf},
            dumb::{DumbAllocator, DumbBuffer},
            gbm::{GbmAllocator, GbmBuffer, GbmBufferFlags, GbmDevice},
        },
        drm::{
            DrmDevice, DrmDeviceFd, DrmNode, Framebuffer,
            compositor::FrameFlags,
            dumb::DumbFramebuffer,
            exporter::{ExportFramebuffer, gbm::GbmFramebufferExporter},
            gbm::GbmFramebuffer,
            output::{DrmOutput, DrmOutputManager},
        },
        egl::context::ContextPriority,
        renderer::{
            Bind, ExportMem, ImportAll, ImportDma, ImportMem, Offscreen, Renderer, Texture,
            gles::{GlesRenderer, GlesTexture},
            multigpu::{self, GpuManager, MultiRenderer, MultiTexture, gbm::GbmGlesBackend},
            pixman::{PixmanError, PixmanRenderer, PixmanTexture},
        },
    },
    reexports::{drm::control::Device as _, pixman},
    utils::{Buffer as BufferPixels, Size},
};

use crate::backend::{self, BackendError, memory::SharedPicture};

/// Drives all displays of one card.
pub(super) type Manager<W> =
    DrmOutputManager<<W as Way>::Allocator, <W as Way>::Exporter, (), DrmDeviceFd>;
/// Drives one display.
pub(super) type Surface<W> =
    DrmOutput<<W as Way>::Allocator, <W as Way>::Exporter, (), DrmDeviceFd>;

/// Eight bits for each color. The first one that a display has is taken.
const FORMATS: [Fourcc; 2] = [Fourcc::Argb8888, Fourcc::Xrgb8888];

/// How pictures are drawn and where their memory is from.
pub(super) trait Way: Sized + 'static {
    const NAME: &'static str;
    /// What may go on the screen without being drawn first.
    const FLAGS: FrameFlags;

    type Buffer: Buffer + AsDmabuf<Error: Send + Sync + 'static> + 'static;
    type Allocator: Allocator<Buffer = Self::Buffer, Error: Send + Sync + 'static>
        + Clone
        + Debug
        + 'static;
    type Framebuffer: Framebuffer + Debug + Send + Sync + 'static;
    type Exporter: ExportFramebuffer<
            Self::Buffer,
            Framebuffer = Self::Framebuffer,
            Error: Send + Sync + 'static,
        > + Clone
        + 'static;

    /// All renderers there are.
    type Engine;
    /// A window's picture, as the renderer keeps it.
    type Texture: Texture + Clone + Send + 'static;
    type Error: std::error::Error + Send + Sync + 'static;
    /// The one for a display.
    type Renderer<'a>: Renderer<TextureId = Self::Texture, Error = Self::Error>
        + ImportAll
        + ImportMem
        + ExportMem
        + Bind<Dmabuf>
        + Offscreen<Self::Canvas>
        + Bind<Self::Canvas>
        + Bind<Self::Target>;
    type Handle<'a>: BorrowMut<Self::Renderer<'a>>;
    /// What a picture that isn't for a display is drawn into.
    type Canvas;
    /// What the picture of one display is drawn into, to show it on another one with other pixels.
    type Paper: 'static;
    /// The part of it that the renderer draws into.
    type Target;

    /// Takes over a card. `others` are the cards that are there already.
    fn manage(
        engine: &mut Self::Engine,
        card: &Opened,
        device: DrmDevice,
        others: &[&Manager<Self>],
    ) -> Result<Manager<Self>, BackendError>;

    /// Paper of this size, from the memory of the main card.
    fn paper(
        renderer: &mut Self::Renderer<'_>,
        allocator: &Self::Allocator,
        size: Size<i32, BufferPixels>,
    ) -> Result<Self::Paper, BackendError>;

    fn target(paper: &mut Self::Paper) -> &mut Self::Target;

    /// What is on the paper, for drawing it.
    fn texture(
        renderer: &mut Self::Renderer<'_>,
        paper: &Self::Paper,
    ) -> Result<Self::Texture, BackendError>;

    /// A card is gone.
    fn forget(engine: &mut Self::Engine, node: DrmNode);

    /// The renderer for the displays of a card, whose own renderer is `node`. `None` is the main card, and so is a card that
    /// can only show pictures.
    fn renderer(
        engine: &mut Self::Engine,
        node: Option<DrmNode>,
        format: Fourcc,
    ) -> Result<Self::Handle<'_>, BackendError>;

    /// What apps can draw with.
    fn gpu(engine: &mut Self::Engine) -> Option<backend::Gpu>;

    fn import(engine: &mut Self::Engine, picture: &Dmabuf) -> bool;
}

/// A graphics card that was opened, before anything is shown on it.
pub(super) struct Opened {
    /// The device that displays hang on.
    pub node: DrmNode,
    pub fd: DrmDeviceFd,
    /// If it can draw: how to reach it, and the device to draw with.
    pub gpu: Option<(GbmDevice<DrmDeviceFd>, DrmNode)>,
}

impl Opened {
    /// How many displays are plugged in, as far as the driver knows without looking again.
    pub fn plugged(&self) -> usize {
        let connectors = match self.fd.resource_handles() {
            Ok(resources) => resources.connectors().to_vec(),
            Err(_) => return 0,
        };
        let state = |connector| {
            self.fd.get_connector(connector, false).is_ok_and(|info| {
                info.state() == smithay::reexports::drm::control::connector::State::Connected
            })
        };
        connectors
            .into_iter()
            .filter(|connector| state(*connector))
            .count()
    }
}

fn wrong(what: &str, error: impl std::fmt::Display) -> BackendError {
    BackendError::Draw(format!("{what}: {error}"))
}

/// Draws with the graphics card.
pub(super) struct Gpu;

type GlesCards = GbmGlesBackend<GlesRenderer, DrmDeviceFd>;

/// All graphics cards that can draw.
pub(super) struct Cards {
    list: GpuManager<GlesCards>,
    /// Draws the windows. Other cards get copies, because an app's picture may be of a kind that only this one can read.
    main: DrmNode,
}

impl Cards {
    pub fn new(main: DrmNode) -> Result<Self, BackendError> {
        // The compositor's pictures go before those of apps, so that a game can't hold up the pointer.
        let backend = GbmGlesBackend::with_context_priority(ContextPriority::High);
        Ok(Cards {
            list: GpuManager::new(backend)
                .map_err(|error| wrong("The graphics card can't draw", error))?,
            main,
        })
    }
}

impl Way for Gpu {
    const NAME: &'static str = "the graphics card";
    // Planes on top of the picture save little, and many drivers get them wrong.
    const FLAGS: FrameFlags = FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT
        .union(FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT_ANY)
        .union(FrameFlags::ALLOW_CURSOR_PLANE_SCANOUT);

    type Buffer = GbmBuffer;
    type Allocator = GbmAllocator<DrmDeviceFd>;
    type Framebuffer = GbmFramebuffer;
    type Exporter = GbmFramebufferExporter<DrmDeviceFd>;
    type Engine = Cards;
    type Texture = MultiTexture;
    type Error = multigpu::Error<GlesCards, GlesCards>;
    type Renderer<'a> = MultiRenderer<'a, 'a, GlesCards, GlesCards>;
    type Handle<'a> = Self::Renderer<'a>;
    type Canvas = GlesTexture;
    type Paper = Dmabuf;
    type Target = Dmabuf;

    fn manage(
        cards: &mut Cards,
        card: &Opened,
        device: DrmDevice,
        others: &[&Manager<Self>],
    ) -> Result<Manager<Self>, BackendError> {
        let flags = GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT;
        let (gbm, allocator, node) = match &card.gpu {
            Some((gbm, node)) => {
                cards
                    .list
                    .as_mut()
                    .add_node(*node, gbm.clone())
                    .map_err(|error| wrong("A graphics card can't draw", error))?;
                (
                    gbm.clone(),
                    GbmAllocator::new(gbm.clone(), flags),
                    Some(*node),
                )
            }
            // It only shows what another one has drawn.
            None => {
                let gbm = GbmDevice::new(card.fd.clone())
                    .map_err(|error| wrong("A graphics card has no memory for pictures", error))?;
                let allocator = others
                    .first()
                    .map(|other| other.allocator().clone())
                    .ok_or_else(|| {
                        BackendError::Draw("No graphics card can draw for another one.".into())
                    })?;
                (gbm, allocator, None)
            }
        };
        let main = cards.main;
        let renderer = cards
            .list
            .single_renderer(&node.unwrap_or(main))
            .map_err(|error| wrong("The graphics card can't draw", error))?;
        let formats: Vec<_> = AsRef::<GlesRenderer>::as_ref(&renderer)
            .egl_context()
            .dmabuf_render_formats()
            .iter()
            .filter(|format| node.is_some() || format.modifier == Modifier::Linear)
            .copied()
            .collect();
        Ok(DrmOutputManager::new(
            device,
            allocator,
            GbmFramebufferExporter::new(gbm.clone(), node.into()),
            Some(gbm),
            FORMATS,
            formats,
        ))
    }

    fn paper(
        renderer: &mut Self::Renderer<'_>,
        allocator: &Self::Allocator,
        size: Size<i32, BufferPixels>,
    ) -> Result<Dmabuf, BackendError> {
        let device: &GbmDevice<DrmDeviceFd> = allocator.as_ref();
        let mut allocator = GbmAllocator::new(device.clone(), GbmBufferFlags::RENDERING);
        let drawable = Bind::<Dmabuf>::supported_formats(renderer).unwrap_or_default();
        let readable = renderer.dmabuf_formats();
        let both = drawable.intersection(&readable);
        let modifiers: Vec<Modifier> = both
            .filter(|format| format.code == Fourcc::Argb8888)
            .map(|format| format.modifier)
            .collect();
        let (width, height) = (size.w.max(1) as u32, size.h.max(1) as u32);
        let mut last = "it has no picture that can be drawn and read".to_owned();
        // In the best way for this card, and otherwise in the one that every card knows.
        for modifiers in [&modifiers[..], &[Modifier::Linear]] {
            let made = allocator
                .create_buffer(width, height, Fourcc::Argb8888, modifiers)
                .map_err(|error| error.to_string())
                .and_then(|buffer| buffer.export().map_err(|error| error.to_string()));
            match made {
                Ok(paper) => return Ok(paper),
                Err(error) => last = error,
            }
        }
        Err(wrong(
            "The graphics card has no memory for the picture of another display",
            last,
        ))
    }

    fn target(paper: &mut Dmabuf) -> &mut Dmabuf {
        paper
    }

    fn texture(
        renderer: &mut Self::Renderer<'_>,
        paper: &Dmabuf,
    ) -> Result<MultiTexture, BackendError> {
        renderer
            .import_dmabuf(paper, None)
            .map_err(|error| wrong("The picture of a display can't be read", error))
    }

    fn forget(cards: &mut Cards, node: DrmNode) {
        cards.list.as_mut().remove_node(&node);
    }

    fn renderer(
        cards: &mut Cards,
        node: Option<DrmNode>,
        format: Fourcc,
    ) -> Result<Self::Handle<'_>, BackendError> {
        let main = cards.main;
        match node {
            Some(node) if node != main => cards.list.renderer(&main, &node, format),
            _ => cards.list.single_renderer(&main),
        }
        .map_err(|error| wrong("The graphics card is gone", error))
    }

    fn gpu(cards: &mut Cards) -> Option<backend::Gpu> {
        let main = cards.main;
        let renderer = cards.list.single_renderer(&main).ok()?;
        Some(backend::Gpu {
            device: main.dev_id(),
            formats: renderer.dmabuf_formats(),
        })
    }

    fn import(cards: &mut Cards, picture: &Dmabuf) -> bool {
        let main = cards.main;
        let done = cards
            .list
            .single_renderer(&main)
            .is_ok_and(|mut renderer| renderer.import_dmabuf(picture, None).is_ok());
        if done && picture.node().is_none() {
            picture.set_node(main);
        }
        done
    }
}

/// Draws with the processor.
pub(super) struct Cpu;

impl Way for Cpu {
    const NAME: &'static str = "the processor";
    const FLAGS: FrameFlags = FrameFlags::empty();

    type Buffer = DumbBuffer;
    type Allocator = DumbAllocator;
    type Framebuffer = DumbFramebuffer;
    type Exporter = DrmDeviceFd;
    type Engine = PixmanRenderer;
    type Texture = PixmanTexture;
    type Error = PixmanError;
    type Renderer<'a> = PixmanRenderer;
    type Handle<'a> = &'a mut PixmanRenderer;
    type Canvas = pixman::Image<'static, 'static>;
    type Paper = SharedPicture;
    type Target = pixman::Image<'static, 'static>;

    fn manage(
        renderer: &mut PixmanRenderer,
        card: &Opened,
        device: DrmDevice,
        _: &[&Manager<Self>],
    ) -> Result<Manager<Self>, BackendError> {
        let formats = Bind::<Dmabuf>::supported_formats(renderer).unwrap_or_default();
        Ok(DrmOutputManager::new(
            device,
            DumbAllocator::new(card.fd.clone()),
            card.fd.clone(),
            None,
            FORMATS,
            formats,
        ))
    }

    fn paper(
        _: &mut PixmanRenderer,
        _: &DumbAllocator,
        size: Size<i32, BufferPixels>,
    ) -> Result<SharedPicture, BackendError> {
        SharedPicture::new("doma-copy", (size.w, size.h))
            .map(|(picture, _)| picture)
            .map_err(|error| wrong("There is no memory for the picture of a display", error))
    }

    fn target(paper: &mut SharedPicture) -> &mut Self::Target {
        &mut paper.image
    }

    fn texture(
        _: &mut PixmanRenderer,
        paper: &SharedPicture,
    ) -> Result<PixmanTexture, BackendError> {
        let texture = paper.texture();
        texture.ok_or_else(|| BackendError::Draw("The picture of a display can't be read.".into()))
    }

    fn forget(_: &mut PixmanRenderer, _: DrmNode) {}

    fn renderer(
        renderer: &mut PixmanRenderer,
        _: Option<DrmNode>,
        _: Fourcc,
    ) -> Result<Self::Handle<'_>, BackendError> {
        Ok(renderer)
    }

    fn gpu(_: &mut PixmanRenderer) -> Option<backend::Gpu> {
        None
    }

    fn import(_: &mut PixmanRenderer, _: &Dmabuf) -> bool {
        false
    }
}
