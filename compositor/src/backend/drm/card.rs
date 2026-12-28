//! One graphics card and the displays that are plugged into it.

use smithay::{
    backend::{
        allocator::Fourcc,
        drm::{
            DrmDevice, DrmError, DrmEvent, DrmNode,
            compositor::{FrameError, FrameFlags, PrimaryPlaneElement, RenderFrameError},
            output::DrmOutputRenderElements,
        },
        renderer::{Color32F, Renderer as _, TextureFilter, element::RenderElementStates},
    },
    output::{Output, PhysicalProperties},
    reexports::{
        calloop::RegistrationToken,
        drm::control::{self, Device as _, ModeFlags, ModeTypeFlags, connector, crtc},
    },
    utils::{Physical, Rectangle},
};
use smithay_drm_extras::drm_scanner::ConnectorScanner;

use super::{
    layout::{Mode, Placed, Plugged},
    light,
    names::{Identity, identify},
    rhythm::Rhythm,
    stay,
    way::{Manager, Opened, Surface, Way},
};
use crate::{
    backend::{
        BackendError, Drawing,
        same::{self, Sheet},
    },
    displays::configure,
    scene::{Element, View},
    state::State,
    steady::{Pointer, Tracker},
};
use doma_screens::protocol::Display;

/// A graphics card.
pub(super) struct Card<W: Way> {
    /// The device that displays hang on.
    pub node: DrmNode,
    /// The device that draws, if this card can.
    pub render: Option<DrmNode>,
    // Before the manager, because each of them is a part of it.
    pub heads: Vec<Head<W>>,
    pub manager: Manager<W>,
    connectors: ConnectorScanner,
    pub events: RegistrationToken,
    /// Nothing on it was changed yet.
    is_new: bool,
}

/// A display that is plugged in, on or off.
pub(super) struct Head<W: Way> {
    connector: connector::Handle,
    /// `DP-1`
    pub label: String,
    pub identity: Identity,
    pub plugged: Plugged,
    /// The same modes in the same order, as the kernel wants them.
    modes: Vec<smithay::reexports::drm::control::Mode>,
    subpixel: smithay::output::Subpixel,
    /// The pipes it can use.
    pub pipes: Vec<crtc::Handle>,
    /// The pipe that shows the picture of whoever had this display before, as long as that goes on.
    pub found: Option<crtc::Handle>,
    pub lit: Option<Lit<W>>,
    /// What apps know it as. It stays while a layout is tried and taken back, so that they notice nothing.
    pub output: Option<Output>,
    /// What the rest of the compositor was told last.
    pub told: Option<Display>,
}

/// A display that shows pictures.
pub(super) struct Lit<W: Way> {
    /// `None` as long as the display shows the picture of whoever had it before. The first own one makes it.
    pub surface: Option<Surface<W>>,
    pub crtc: crtc::Handle,
    pub placed: Placed,
    /// Only counts what changed.
    tracker: Tracker,
    pub rhythm: Rhythm,
    /// The tick that is held back.
    pub held: Option<RegistrationToken>,
    /// The picture of the display that it shows the same as, if that has other pixels.
    sheet: Option<Sheet<W::Paper>>,
}

/// Why there is no picture.
enum Failure {
    /// Another session has the displays.
    Away,
    /// Somebody else has changed something about the card.
    Confused(String),
    Other(String),
}

impl From<Failure> for BackendError {
    fn from(failure: Failure) -> Self {
        BackendError::Draw(match failure {
            Failure::Away => "Another session has the displays.".into(),
            Failure::Confused(why) | Failure::Other(why) => why,
        })
    }
}

fn from_drm(error: &DrmError) -> Failure {
    match error {
        DrmError::DeviceInactive => Failure::Away,
        DrmError::Access(access)
            if access.source.kind() == std::io::ErrorKind::PermissionDenied =>
        {
            Failure::Away
        }
        DrmError::TestFailed(_) => Failure::Confused(error.to_string()),
        _ => Failure::Other(error.to_string()),
    }
}

fn from_frame<A, B, F>(error: FrameError<A, B, F>) -> Failure
where
    A: std::error::Error + Send + Sync + 'static,
    B: std::error::Error + Send + Sync + 'static,
    F: std::error::Error + Send + Sync + 'static,
{
    match &error {
        FrameError::DrmError(error) => from_drm(error),
        _ => Failure::Other(error.to_string()),
    }
}

fn from_render<A, B, F, R>(error: RenderFrameError<A, B, F, R>) -> Failure
where
    A: std::error::Error + Send + Sync + 'static,
    B: std::error::Error + Send + Sync + 'static,
    F: std::error::Error + Send + Sync + 'static,
    R: std::error::Error,
{
    match error {
        RenderFrameError::PrepareFrame(error) => from_frame(error),
        RenderFrameError::RenderFrame(error) => Failure::Other(error.to_string()),
    }
}

/// Nothing new, and nobody has seen anything, so apps wait until the displays are back.
pub(super) fn nothing() -> Drawing {
    Drawing {
        states: RenderElementStates::default(),
        damaged: None,
    }
}

impl<W: Way> Card<W> {
    /// Takes over a card. Whatever it shows stays for now, see [`Card::go_on`].
    pub fn new(
        state: &State,
        engine: &mut W::Engine,
        opened: &Opened,
        others: &[&Manager<W>],
        event: impl FnMut(DrmEvent, &mut Option<smithay::backend::drm::DrmEventMetadata>, &mut State)
        + 'static,
    ) -> Result<Self, BackendError> {
        let failed = |error: &dyn std::fmt::Display| {
            BackendError::Draw(format!("A graphics card can't be used: {error}"))
        };
        let (device, notifier) =
            DrmDevice::new(opened.fd.clone(), false).map_err(|error| failed(&error))?;
        let manager = W::manage(engine, opened, device, others)?;
        let events = state
            .loop_handle
            .insert_source(notifier, event)
            .map_err(|error| failed(&error))?;
        Ok(Card {
            node: opened.node,
            render: opened.gpu.as_ref().map(|(_, node)| *node),
            heads: Vec::new(),
            manager,
            connectors: ConnectorScanner::new(),
            events,
            is_new: true,
        })
    }

    /// Looks which displays are plugged in now. Returns the outputs of the ones that are gone.
    pub fn scan(&mut self) -> Vec<Output> {
        let device = self.manager.device();
        let found = match self.connectors.scan(device) {
            Ok(found) => found,
            Err(error) => {
                tracing::error!("It isn't known which displays are plugged in: {error}");
                return Vec::new();
            }
        };
        let mut gone = Vec::new();
        // A display with other modes than before is another display. So is one that was swapped while the computer slept.
        let leaving: Vec<_> = found
            .disconnected
            .iter()
            .chain(&found.changed)
            .map(|info| info.handle())
            .collect();
        self.heads.retain_mut(|head| {
            let stays = !leaving.contains(&head.connector);
            if !stays {
                tracing::info!("{} is unplugged from {}", head.identity.name, head.label);
                head.lit = None;
                gone.extend(head.output.take());
            }
            stays
        });
        for info in found.connected.iter().chain(&found.changed) {
            if let Some(head) = Head::new(self.manager.device(), info) {
                tracing::info!(
                    "{} is plugged into {}, with {} modes",
                    head.identity.name,
                    head.label,
                    head.modes.len()
                );
                self.heads.push(head);
            }
        }
        // The same order every time, whatever order they came in.
        self.heads.sort_by(|one, other| {
            let place = |head: &Head<W>| (!head.plugged.built_in, u32::from(head.connector));
            place(one).cmp(&place(other))
        });
        if self.is_new {
            let shown = stay::shown(self.manager.device());
            for head in &mut self.heads {
                let same = |(connector, _): &&(_, _)| *connector == head.connector;
                head.found = shown.iter().find(same).map(|(_, pipe)| *pipe);
            }
        }
        gone
    }

    /// Before anything is changed for the first time: `wanted` has the pipe for each of [`Card::heads`]. Displays that stay on
    /// theirs go on showing what they show. If anything else would have to change, all of them start from nothing, because the
    /// kernel takes no pipe that another display still has.
    pub fn go_on(&mut self, wanted: &[Option<crtc::Handle>]) {
        if !std::mem::take(&mut self.is_new) {
            return;
        }
        let device = self.manager.device();
        let stays = |(connector, pipe): &(connector::Handle, crtc::Handle)| {
            let mut heads = self.heads.iter().zip(wanted);
            heads.any(|(head, wanted)| head.connector == *connector && *wanted == Some(*pipe))
        };
        let result = match stay::shown(device).iter().all(stays) {
            true => stay::only_pictures(device),
            false => Err(std::io::Error::other("they are connected in another way")),
        };
        if let Err(why) = result {
            tracing::info!("The displays are set up from nothing: {why}");
            for head in &mut self.heads {
                head.found = None;
            }
            if let Err(error) = self.manager.device_mut().reset_state() {
                tracing::warn!("A graphics card doesn't forget what it showed: {error}");
            }
        }
    }

    /// This program ends. The displays keep their pictures until somebody else has another one.
    pub fn leave(&mut self) {
        if self.manager.device().is_active() {
            stay::leave(self.manager.device());
        }
        self.manager.pause();
    }

    /// Takes the signal away from every display. Each one stays what it is, and the next picture begins from nothing.
    pub fn put_out(&mut self) {
        let device = self.manager.device();
        if !device.is_active() {
            // Another session has them.
            return;
        }
        for head in &mut self.heads {
            let Some(mut lit) = head.lit.take() else {
                continue;
            };
            // Letting go of it switches the pipe and the display off.
            if lit.surface.take().is_none() {
                switch_off(device, lit.crtc, &head.identity.name);
            }
            if let Some(output) = &head.output {
                lit.tracker = Tracker::of(output);
            }
            lit.rhythm = Rhythm::default();
            head.lit = Some(lit);
        }
    }

    /// Puts a display into a mode, or turns it off. With `stays_off`, it gets its signal with the next picture and not before.
    /// The compositor isn't told yet.
    pub fn light(
        &mut self,
        engine: &mut W::Engine,
        index: usize,
        wanted: Option<(Placed, crtc::Handle)>,
        warmth: Option<u32>,
        stays_off: bool,
    ) -> Result<(), BackendError> {
        let Some(head) = self.heads.get_mut(index) else {
            return Ok(());
        };
        let device = self.manager.device();
        let Some((placed, crtc)) = wanted else {
            head.darken(device);
            return Ok(());
        };
        let Some(mode) = head.modes.get(placed.mode).copied() else {
            return Err(BackendError::Draw(format!(
                "{} has lost a mode.",
                head.identity.name
            )));
        };
        if head.lit.as_ref().is_some_and(|lit| lit.crtc != crtc) {
            head.darken(device);
        }
        let output = head.output.get_or_insert_with(|| {
            let (width, height) = head.plugged.size;
            Output::new(
                head.plugged.name.clone(),
                PhysicalProperties {
                    size: (width as i32, height as i32).into(),
                    subpixel: head.subpixel,
                    make: head.identity.make.clone(),
                    model: head.identity.model.clone(),
                    serial_number: head.identity.serial.clone(),
                },
            )
        });

        // Not yet, if the display goes on as it is.
        let mut is_same = head.found.take() == Some(crtc) && stay::has_mode(device, crtc, &mode);
        if let Some(lit) = &mut head.lit {
            if lit.placed.mode != placed.mode
                && let Some(surface) = &mut lit.surface
            {
                let mut renderer = W::renderer(engine, self.render, surface.format())?;
                let renderer: &mut W::Renderer<'_> =
                    std::borrow::BorrowMut::borrow_mut(&mut renderer);
                let elements = DrmOutputRenderElements::<_, Element<W::Renderer<'_>>>::new();
                surface
                    .use_mode(mode, renderer, &elements)
                    .map_err(|error| BackendError::Draw(error.to_string()))?;
                configure(output, &placed.display);
                // Before it can fail, because the display is in this mode from here on, and has to be taken out of it.
                lit.placed = placed;
                // Now, and not with the next picture, so that a layout that doesn't work can be taken back.
                commit::<W>(surface, renderer)?;
                return Ok(());
            }
            is_same |= lit.placed.mode == placed.mode;
            if is_same {
                configure(output, &placed.display);
                lit.placed = placed;
                return Ok(());
            }
        }

        configure(output, &placed.display);
        if let Some(mode) = output.current_mode() {
            output.set_preferred(mode);
        }
        let surface = if is_same || stays_off {
            None
        } else {
            let mut renderer = W::renderer(engine, self.render, Fourcc::Argb8888)?;
            let renderer: &mut W::Renderer<'_> = std::borrow::BorrowMut::borrow_mut(&mut renderer);
            let nothing = Vec::<Element<W::Renderer<'_>>>::new();
            let on = (head.connector, crtc, mode);
            let manager = &mut self.manager;
            Some(begin::<W>(manager, renderer, on, output, nothing, desk())?)
        };
        head.lit = Some(Lit {
            surface,
            crtc,
            placed,
            tracker: Tracker::of(output),
            rhythm: Rhythm::default(),
            held: None,
            sheet: None,
        });
        // Whoever had the display before may have left it warmer.
        light::show(self.manager.device(), crtc, warmth);
        Ok(())
    }

    /// Draws a display and sends the picture on its way. `memory` is that of the main card.
    pub fn draw(
        &mut self,
        engine: &mut W::Engine,
        memory: &W::Allocator,
        state: &mut State,
        output: &Output,
    ) -> Result<Drawing, BackendError> {
        let gone = || BackendError::Gone(output.name());
        let head = self
            .heads
            .iter_mut()
            .find(|head| head.output.as_ref() == Some(output))
            .ok_or_else(gone)?;
        let lit = head.lit.as_mut().ok_or_else(gone)?;
        let first_display = state.displays.shown_on(output);
        if !state.may_replace(&first_display, lit.surface.is_some()) {
            return Ok(nothing());
        }
        let hide_copy = first_display != *output && (state.is_covered() || state.greeter);
        let place = same::place(&first_display, output).filter(|_| !hide_copy);
        let mut copied: Option<Copied<W>> = None;
        if let Some(place) = place {
            let mut renderer = W::renderer(engine, None, Fourcc::Argb8888)?;
            let renderer: &mut W::Renderer<'_> = std::borrow::BorrowMut::borrow_mut(&mut renderer);
            let sheet = Sheet::of(&mut lit.sheet, &first_display, |size| {
                W::paper(renderer, memory, size)
            })?;
            sheet.draw(state, renderer, &first_display, W::target)?;
            copied = Some((&*sheet, place));
        }
        let view = View::of(&first_display);
        let format = lit
            .surface
            .as_ref()
            .map_or(Fourcc::Argb8888, Surface::<W>::format);
        let mut renderer = W::renderer(engine, self.render, format)?;
        let renderer: &mut W::Renderer<'_> = std::borrow::BorrowMut::borrow_mut(&mut renderer);
        let behind = match copied {
            Some(_) => same::BESIDE,
            None => state.backdrop(),
        };
        smooth::<W>(renderer, copied.map(|(sheet, place)| sheet.filter(place)))?;
        let surface = match &mut lit.surface {
            Some(surface) => surface,
            none => {
                let mode = head.modes[lit.placed.mode];
                let on = (head.connector, lit.crtc, mode);
                let manager = &mut self.manager;
                let mut first = |manager: &mut Manager<W>| {
                    let elements = if hide_copy {
                        Vec::new()
                    } else {
                        content::<W>(state, renderer, &view, copied)?
                    };
                    begin::<W>(manager, renderer, on, output, elements, behind)
                };
                let surface = first(manager).or_else(|error| {
                    tracing::info!("The displays are set up from nothing: {error}");
                    let reset = manager.device_mut().reset_state();
                    reset.map_err(|error| BackendError::Draw(error.to_string()))?;
                    first(manager)
                })?;
                none.insert(surface)
            }
        };
        let elements: Vec<Element<W::Renderer<'_>>> = if hide_copy {
            Vec::new()
        } else {
            content::<W>(state, renderer, &view, copied)?
        };
        let pointer = match W::FLAGS.contains(FrameFlags::ALLOW_CURSOR_PLANE_SCANOUT) {
            true => Pointer::Apart,
            false => Pointer::InPicture,
        };
        let elements = lit.tracker.steady.place(elements, output, pointer);
        let drawing = match frame::<W>(surface, &mut lit.tracker, renderer, &elements, behind) {
            Ok(drawing) => Ok(drawing),
            Err(Failure::Away) => Ok(nothing()),
            Err(Failure::Confused(why)) => {
                // Another program had the displays and left them in a state that doesn't fit. Starting from nothing helps.
                tracing::info!("The displays are set up again: {why}");
                self.manager
                    .device_mut()
                    .reset_state()
                    .map_err(|error| BackendError::Draw(error.to_string()))?;
                match frame::<W>(surface, &mut lit.tracker, renderer, &elements, behind) {
                    Ok(drawing) => Ok(drawing),
                    Err(Failure::Away) => Ok(nothing()),
                    Err(failure) => Err(failure.into()),
                }
            }
            Err(failure) => Err(failure.into()),
        };
        smooth::<W>(renderer, None)?;
        drawing
    }

    pub fn show_warmth(&self, warmth: Option<u32>) -> bool {
        let mut all = true;
        for lit in self.heads.iter().filter_map(|head| head.lit.as_ref()) {
            all &= light::show(self.manager.device(), lit.crtc, warmth);
        }
        all
    }

    pub fn lit(&mut self, crtc: crtc::Handle) -> Option<(&Output, &mut Lit<W>)> {
        self.heads.iter_mut().find_map(|head| {
            let lit = head.lit.as_mut().filter(|lit| lit.crtc == crtc)?;
            Some((head.output.as_ref()?, lit))
        })
    }
}

/// The picture of another display, and where it goes.
type Copied<'a, W> = (&'a Sheet<<W as Way>::Paper>, Rectangle<i32, Physical>);

/// Everything on a display, or the picture of another one that it shows, and where.
fn content<'a, W: Way>(
    state: &mut State,
    renderer: &mut W::Renderer<'a>,
    view: &View,
    copied: Option<Copied<W>>,
) -> Result<Vec<Element<W::Renderer<'a>>>, BackendError> {
    let Some((sheet, place)) = copied else {
        return Ok(state.elements(renderer, view));
    };
    let texture = W::texture(renderer, &sheet.paper)?;
    Ok(vec![sheet.element(renderer, texture, place)])
}

/// How pixels are made larger or smaller. `None` is the usual way, for windows that don't draw at the scale of the display.
fn smooth<W: Way>(
    renderer: &mut W::Renderer<'_>,
    filter: Option<TextureFilter>,
) -> Result<(), BackendError> {
    let filter = filter.unwrap_or(TextureFilter::Linear);
    renderer
        .upscale_filter(filter)
        .and_then(|()| renderer.downscale_filter(filter))
        .map_err(|error| BackendError::Draw(error.to_string()))
}

/// Takes the signal away from a pipe that shows no picture of this program.
fn switch_off(device: &DrmDevice, crtc: crtc::Handle, name: &str) {
    if let Err(error) = device.set_crtc(crtc, None, (0, 0), &[], None) {
        tracing::warn!("{name} doesn't go off: {error}");
    }
}

/// Makes a display show the first picture of this program. Whoever leaves that to Smithay gets a black one first.
fn begin<'a, W: Way>(
    manager: &mut Manager<W>,
    renderer: &mut W::Renderer<'a>,
    (connector, crtc, mode): (connector::Handle, crtc::Handle, control::Mode),
    output: &Output,
    elements: Vec<Element<W::Renderer<'a>>>,
    behind: Color32F,
) -> Result<Surface<W>, BackendError> {
    let mut first = DrmOutputRenderElements::new();
    first.add_output(&crtc, behind, elements);
    manager
        .lock()
        .initialize_output(crtc, mode, &[connector], output, None, renderer, &first)
        .map_err(|error| BackendError::Draw(error.to_string()))
}

/// The color of the desktop, for a display that has nothing else yet.
fn desk() -> Color32F {
    let [red, green, blue] = crate::options::desk();
    Color32F::new(red, green, blue, 1.0)
}

fn frame<'a, W: Way>(
    surface: &mut Surface<W>,
    tracker: &mut Tracker,
    renderer: &mut W::Renderer<'a>,
    elements: &[Element<W::Renderer<'a>>],
    behind: Color32F,
) -> Result<Drawing, Failure> {
    let result = surface
        .render_frame(renderer, elements, behind, W::FLAGS)
        .map_err(from_render)?;
    if result.is_empty {
        return Ok(Drawing {
            states: result.states,
            damaged: None,
        });
    }
    if result.needs_sync()
        && let PrimaryPlaneElement::Swapchain(element) = &result.primary_element
        && let Err(error) = element.sync.wait()
    {
        tracing::debug!("A picture may show before it is done: {error}");
    }
    let damaged = result
        .damage_from_age(&mut tracker.damage, 1, [])
        .ok()
        .and_then(|(damage, _)| damage)
        .map_or(0, |damage| {
            damage
                .iter()
                .map(|rect| rect.size.w as u64 * rect.size.h as u64)
                .sum()
        });
    let states = result.states.clone();
    // It holds the picture, which has to be free before it can be sent.
    drop(result);
    surface.queue_frame(()).map_err(from_frame)?;
    Ok(Drawing {
        states,
        damaged: Some(damaged),
    })
}

/// Shows nothing but the color of the desktop at once, and waits until it shows.
fn commit<W: Way>(
    surface: &mut Surface<W>,
    renderer: &mut W::Renderer<'_>,
) -> Result<(), BackendError> {
    let nothing: &[Element<W::Renderer<'_>>] = &[];
    let result = surface
        .render_frame(renderer, nothing, desk(), FrameFlags::empty())
        .map_err(from_render)?;
    if let PrimaryPlaneElement::Swapchain(element) = &result.primary_element {
        let _ = element.sync.wait();
    }
    drop(result);
    match surface.commit_frame() {
        Ok(()) | Err(FrameError::EmptyFrame) => Ok(()),
        Err(error) => Err(from_frame(error).into()),
    }
}

impl<W: Way> Head<W> {
    /// Turns it off, also if this program hasn't shown anything on it yet.
    fn darken(&mut self, device: &DrmDevice) {
        if let Some(lit) = self.lit.take()
            && lit.surface.is_none()
        {
            switch_off(device, lit.crtc, &self.identity.name);
        }
    }

    /// `None` for a headset, which an app drives by itself.
    fn new(device: &DrmDevice, info: &connector::Info) -> Option<Self> {
        let connector = info.handle();
        let label = info.to_string();
        if is_headset(device, connector) {
            tracing::info!("{label} is a headset and shows no windows");
            return None;
        }
        let identity = identify(device, connector, &label);
        let modes: Vec<_> = info
            .modes()
            .iter()
            .filter(|mode| !mode.flags().contains(ModeFlags::DBLSCAN))
            .copied()
            .collect();
        let resources = device.resource_handles().ok()?;
        let mut pipes = Vec::new();
        for encoder in info.encoders() {
            let Ok(encoder) = device.get_encoder(*encoder) else {
                continue;
            };
            for crtc in resources.filter_crtcs(encoder.possible_crtcs()) {
                if !pipes.contains(&crtc) {
                    pipes.push(crtc);
                }
            }
        }
        Some(Head {
            connector,
            plugged: Plugged {
                name: identity.name.clone(),
                built_in: matches!(
                    info.interface(),
                    connector::Interface::EmbeddedDisplayPort
                        | connector::Interface::LVDS
                        | connector::Interface::DSI
                ),
                size: info.size().unwrap_or_default(),
                modes: modes
                    .iter()
                    .map(|mode| Mode {
                        width: mode.size().0.into(),
                        height: mode.size().1.into(),
                        refresh: smithay::output::Mode::from(*mode).refresh.max(0) as u32,
                        preferred: mode.mode_type().contains(ModeTypeFlags::PREFERRED),
                        interlaced: mode.flags().contains(ModeFlags::INTERLACE),
                    })
                    .collect(),
            },
            label,
            identity,
            modes,
            subpixel: info.subpixel().into(),
            pipes,
            found: None,
            lit: None,
            output: None,
            told: None,
        })
    }
}

fn is_headset(device: &DrmDevice, connector: connector::Handle) -> bool {
    let Ok(properties) = device.get_properties(connector) else {
        return false;
    };
    properties.into_iter().any(|(property, value)| {
        value == 1
            && device
                .get_property(property)
                .is_ok_and(|info| info.name().to_str() == Ok("non-desktop"))
    })
}
