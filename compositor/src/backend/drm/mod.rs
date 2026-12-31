//! Doma on this computer's displays.
//!
//! # What happens when
//!
//! | Something | What follows |
//! | --- | --- |
//! | A display is plugged in or out | [`Card::scan`], then [`Drm::arrange`] makes the layout fit what is there |
//! | A new layout | [`Drm::arrange`]: all of it works, or all displays go back to what they showed |
//! | Another console, or another person signs in | [`Drm::pause`]. Nothing is drawn, no app is told to go on, no timer runs |
//! | Back again, and after sleeping | [`Drm::resume`], [`Drm::woken`]: look what is plugged in, set everything up again, draw |
//! | A picture is on the screen | [`vblank`], which is the tick of that display. Each one has its own refresh rate |
//! | The lid closes | The laptop's panel goes off. Without another display, all of them do, see `desktop/lid.rs` |
//! | Nobody is there | [`Drm::switch`]: every display loses its signal, and keeps its place in the layout. The first picture after that brings it back |
//!
//! The rest is in the files of this folder: [`layout`] decides which displays are on and in which mode, [`card`] talks to one
//! graphics card, [`way`] has the two ways to draw, [`names`] knows what a display is called, [`light`] makes it warmer,
//! [`rhythm`] knows when pictures come, and `stay` keeps a display from going dark between two programs. Everything that decides
//! something is plain code with tests. What talks to the kernel is tested in a virtual machine.
//!
//! **Never start it on the owner's computer**, because it would take over the displays.

mod card;
pub mod layout;
pub mod light;
pub mod names;
pub mod rhythm;
mod stay;
mod way;

use std::{
    any::Any,
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

use doma_desktop::Screen;
use doma_profile::Projection;
use doma_screens::protocol::Display;
use smithay::{
    backend::{
        allocator::{dmabuf::Dmabuf, gbm::GbmDevice},
        drm::{DrmDeviceFd, DrmEvent, DrmEventMetadata, DrmEventTime, DrmNode},
        egl::{EGLDevice, EGLDisplay},
        input::{
            ButtonState, InputEvent, KeyState, KeyboardKeyEvent as _, PointerButtonEvent as _,
            Switch, SwitchState, SwitchToggleEvent,
        },
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::pixman::PixmanRenderer,
        session::{
            Event as SessionEvent, Session,
            libseat::{LibSeatSession, LibSeatSessionNotifier},
        },
        udev::{self, UdevBackend, UdevEvent, primary_gpu},
    },
    input::{keyboard::LedState, tablet::TabletDescriptor},
    output::Output,
    reexports::{
        calloop::{
            EventLoop,
            timer::{TimeoutAction, Timer},
        },
        drm::control::crtc,
        input::{
            Device, DeviceCapability, Libinput,
            event::{
                EventTrait,
                keyboard::{KeyboardEventTrait, KeyboardKeyEvent},
            },
        },
        rustix::fs::OFlags,
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind,
    },
    utils::DeviceFd,
};

use self::{
    card::Card,
    layout::{Placed, Plugged, Wish},
    way::{Cards, Cpu, Gpu, Opened, Way},
};
use super::{Backend, BackendError, Drawing, same};
use crate::{
    displays::geometry,
    input::{
        devices::{Devices, Settings, is_made_up},
        translate::{Area, translate},
    },
    options::{Options, Renderer},
    picture::{self, Picture, PictureError},
    scene::View,
    seat::Input,
    state::State,
    thirdparty::tablet::Pen,
};

/// How long to wait until this session is the one in front. The greeter leaves in this time.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long to wait for the driver of a graphics card.
const DRIVER_PATIENCE: Duration = Duration::from_secs(3);

/// All displays of this computer.
struct Drm<W: Way> {
    // Dropped in this order: displays, then cards, then what draws, then the right to use any of it.
    cards: Vec<Card<W>>,
    engine: W::Engine,
    libinput: Libinput,
    session: LibSeatSession,
    devices: Devices,
    wish: Wish,
    /// A layout on trial may leave no display on.
    dark: bool,
    lid_closed: bool,
    /// Another session has the displays.
    paused: bool,
    /// All displays are off, because nobody is there. One that is plugged in meanwhile stays off as well.
    off: bool,
    warmth: Option<u32>,
}

/// What to do with a display that doesn't work as wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    /// Take everything back.
    Exactly,
    /// Try other modes, and go on without it if none works.
    Somehow,
}

/// One display and what it should show.
struct Target {
    card: usize,
    head: usize,
    wanted: Option<(Placed, crtc::Handle)>,
}

pub(super) fn start(
    state: &mut State,
    options: &Options,
) -> Result<Box<dyn Backend>, BackendError> {
    let failed = |sentence: String| BackendError::Start(sentence);
    let (mut session, mut notifier) = LibSeatSession::new().map_err(|error| {
        failed(format!(
            "Doma can't use the displays of this computer, because nobody is signed in at this terminal ({error}). Sign in at \
             the computer itself, or start Doma with --backend headless."
        ))
    })?;
    wait_for_session(&session, &mut notifier)?;
    let seat = session.seat();
    let find = || {
        UdevBackend::new(&seat)
            .map_err(|error| failed(format!("The graphics cards can't be found: {error}")))
    };
    let mut udev = find()?;
    if wait_for_driver(&mut udev) {
        udev = find()?;
    }

    let mut paths: Vec<_> = udev
        .device_list()
        .map(|(_, path)| path.to_owned())
        .collect();
    paths.sort();
    let mut opened = Vec::new();
    let mut last_error = None;
    for path in &paths {
        match open(&mut session, path, options.renderer) {
            Ok(card) => opened.push(card),
            Err(error) => {
                tracing::error!("{} can't be used: {error}", path.display());
                last_error = Some(error);
            }
        }
    }
    if opened.is_empty() {
        return Err(last_error.unwrap_or_else(|| {
            failed("No graphics card was found, so there is nothing to show Doma on.".into())
        }));
    }

    // Apps draw on the card with most displays, and otherwise on the one that the computer starts with.
    let first = primary_gpu(&seat)
        .ok()
        .flatten()
        .and_then(|path| DrmNode::from_path(path).ok());
    let main = opened
        .iter()
        .filter_map(|card| Some((card, card.gpu.as_ref()?.1)))
        .max_by_key(|(card, _)| (card.plugged(), Some(card.node) == first))
        .map(|(_, node)| node);
    // The main one comes first, because others may need its memory.
    opened.sort_by_key(|card| {
        let node = card.gpu.as_ref().map(|(_, node)| *node);
        (node != main, node.is_none())
    });
    match main {
        Some(main) => {
            let engine = Cards::new(main)?;
            Drm::<Gpu>::start(state, session, notifier, udev, engine, opened)
        }
        None => {
            let engine = PixmanRenderer::new().map_err(|error| {
                failed(format!(
                    "Pictures can't be drawn with the processor: {error}"
                ))
            })?;
            Drm::<Cpu>::start(state, session, notifier, udev, engine, opened)
        }
    }
}

/// Right after the start of the computer, there may be only the picture that the firmware left behind. The real driver comes a
/// moment later and takes it away. Returns whether something has changed.
fn wait_for_driver(udev: &mut UdevBackend) -> bool {
    const LEFTOVER: [&str; 4] = [
        "simple-framebuffer",
        "simpledrm",
        "efi-framebuffer",
        "vesa-framebuffer",
    ];
    let leftover = |device: u64| {
        udev::driver(device)
            .ok()
            .flatten()
            .is_some_and(|driver| LEFTOVER.iter().any(|name| driver == *name))
    };
    if !udev.device_list().all(|(device, _)| leftover(device)) {
        return false;
    }
    let deadline = Instant::now() + DRIVER_PATIENCE;
    let Ok(mut waiting) = EventLoop::<bool>::try_new() else {
        return false;
    };
    let watched = waiting.handle().insert_source(udev, |event, _, there| {
        *there |= matches!(event, UdevEvent::Added { .. });
    });
    let mut there = false;
    while watched.is_ok() && !there {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || waiting.dispatch(Some(left), &mut there).is_err() {
            break;
        }
    }
    there
}

/// The login service may still be on its way out.
fn wait_for_session(
    session: &LibSeatSession,
    notifier: &mut LibSeatSessionNotifier,
) -> Result<(), BackendError> {
    let failed = |error: &dyn std::fmt::Display| {
        BackendError::Start(format!("The session can't be watched: {error}"))
    };
    if session.is_active() {
        return Ok(());
    }
    let mut waiting: EventLoop<'_, bool> = EventLoop::try_new().map_err(|error| failed(&error))?;
    waiting
        .handle()
        .insert_source(notifier, |event, _, active| {
            *active = matches!(event, SessionEvent::ActivateSession);
        })
        .map_err(|error| failed(&error))?;
    let deadline = Instant::now() + PATIENCE;
    let mut active = false;
    while !active {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(BackendError::Start(
                "Another session has the displays. Switch to the console that Doma was started on, and start it again."
                    .into(),
            ));
        }
        waiting
            .dispatch(Some(left), &mut active)
            .map_err(|error| failed(&error))?;
    }
    Ok(())
}

fn open(
    session: &mut LibSeatSession,
    path: &Path,
    renderer: Renderer,
) -> Result<Opened, BackendError> {
    let failed = |error: &dyn std::fmt::Display| {
        BackendError::Start(format!(
            "The graphics card {} can't be opened: {error}",
            path.display()
        ))
    };
    let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
    let fd = session.open(path, flags).map_err(|error| failed(&error))?;
    let fd = DrmDeviceFd::new(DeviceFd::from(fd));
    let node = DrmNode::from_file(&fd).map_err(|error| failed(&error))?;
    let gpu = match renderer {
        Renderer::Pixman => None,
        Renderer::Auto | Renderer::Gles => match can_draw(&fd, node, renderer == Renderer::Gles) {
            Ok(gpu) => Some(gpu),
            Err(why) => {
                tracing::info!(
                    "{} shows pictures and can't draw them: {why}",
                    path.display()
                );
                None
            }
        },
    };
    Ok(Opened { node, fd, gpu })
}

/// Whether this card has a driver for OpenGL. One that only pretends is slower than drawing without it.
fn can_draw(
    fd: &DrmDeviceFd,
    node: DrmNode,
    pretended: bool,
) -> Result<(GbmDevice<DrmDeviceFd>, DrmNode), String> {
    let gbm = GbmDevice::new(fd.clone()).map_err(|error| error.to_string())?;
    // SAFETY: the device lives as long as the display, which holds a clone of it.
    let display = unsafe { EGLDisplay::new(gbm.clone()) }.map_err(|error| error.to_string())?;
    let device = EGLDevice::device_for_display(&display).map_err(|error| error.to_string())?;
    if device.is_software() && !pretended {
        return Err("its OpenGL is done by the processor".into());
    }
    let render = device.try_get_render_node().ok().flatten().unwrap_or(node);
    Ok((gbm, render))
}

/// Runs something with the backend, from an event that isn't drawing.
fn with<W: Way, T>(
    state: &mut State,
    work: impl FnOnce(&mut Drm<W>, &mut State) -> T,
) -> Option<T> {
    let mut backend = state.backend.take()?;
    let any: &mut dyn Any = &mut *backend;
    let result = any.downcast_mut::<Drm<W>>().map(|drm| work(drm, state));
    state.put_back(backend);
    result
}

impl<W: Way> Drm<W> {
    fn start(
        state: &mut State,
        session: LibSeatSession,
        notifier: LibSeatSessionNotifier,
        udev: UdevBackend,
        engine: W::Engine,
        opened: Vec<Opened>,
    ) -> Result<Box<dyn Backend>, BackendError> {
        let failed = |error: &dyn std::fmt::Display| {
            BackendError::Start(format!("The displays can't be watched: {error}"))
        };
        let seat = session.seat();
        let mut libinput = Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(
            session.clone().into(),
        );
        if libinput.udev_assign_seat(&seat).is_err() {
            return Err(BackendError::Start(
                "Mouse and keyboard can't be used, because the system doesn't say which ones there are."
                    .into(),
            ));
        }
        let mut drm = Drm::<W> {
            cards: Vec::new(),
            engine,
            libinput: libinput.clone(),
            session,
            devices: Devices::default(),
            wish: Wish::default(),
            dark: false,
            lid_closed: false,
            paused: false,
            off: false,
            warmth: None,
        };
        let mut last_error = None;
        for card in &opened {
            if let Err(error) = drm.add(state, card) {
                tracing::error!("{error}");
                last_error = Some(error);
            }
        }
        drop(opened);
        if drm.cards.is_empty()
            && let Some(error) = last_error
        {
            return Err(BackendError::Start(error.to_string()));
        }

        let handle = state.loop_handle.clone();
        handle
            .insert_source(notifier, |event, _, state| match event {
                SessionEvent::PauseSession => {
                    with::<W, _>(state, Drm::pause);
                }
                SessionEvent::ActivateSession => {
                    with::<W, _>(state, Drm::resume);
                }
            })
            .map_err(|error| failed(&error))?;
        handle
            .insert_source(udev, |event, _, state| {
                with::<W, _>(state, |drm, state| drm.changed(state, event));
            })
            .map_err(|error| failed(&error))?;
        handle
            .insert_source(LibinputInputBackend::new(libinput), |event, _, state| {
                happened::<W>(state, event);
            })
            .map_err(|error| failed(&error))?;
        rhythm::on_waking(state, |state| {
            // Before anything is drawn, and also while another session is in front.
            state.notice_sleep();
            with::<W, _>(state, Drm::woken);
        })
        .map_err(|error| failed(&error))?;

        drm.scan(state);
        drm.arrange(state, How::Somehow)?;
        state.wait_for_whole_pictures();
        if let Some(output) = state.displays.outputs().next() {
            // Not in a corner, where nobody finds it.
            let area = geometry(output).to_f64();
            let middle = area.loc + area.size.downscale(2.0).to_point();
            state.seat.pointer().set_location(middle);
        }
        tracing::info!(
            "Drawing with {} on {} displays",
            W::NAME,
            state.displays.outputs().count()
        );
        Ok(Box::new(drm))
    }

    fn add(&mut self, state: &State, opened: &Opened) -> Result<(), BackendError> {
        let node = opened.node;
        let others: Vec<_> = self.cards.iter().map(|card| &card.manager).collect();
        let card = Card::new(
            state,
            &mut self.engine,
            opened,
            &others,
            move |event, metadata, state| match event {
                DrmEvent::VBlank(crtc) => vblank::<W>(state, node, crtc, metadata.as_ref()),
                DrmEvent::Error(error) => tracing::error!("A graphics card is in trouble: {error}"),
            },
        )?;
        self.cards.push(card);
        Ok(())
    }

    /// Looks at every connector. Displays that are gone leave the desktop with the next [`Drm::arrange`].
    fn scan(&mut self, state: &mut State) {
        let mut gone = Vec::new();
        for card in &mut self.cards {
            gone.extend(card.scan());
        }
        // One that is on keeps its name until it is unplugged.
        let mut taken: Vec<String> = self
            .heads()
            .filter(|(_, _, head)| head.output.is_some())
            .map(|(_, _, head)| head.plugged.name.clone())
            .collect();
        for head in self.cards.iter_mut().flat_map(|card| &mut card.heads) {
            if head.output.is_none() {
                head.plugged.name = names::tell_apart(&head.identity.name, &head.label, &taken);
                taken.push(head.plugged.name.clone());
            }
        }
        for output in gone {
            state.remove_display(&output);
        }
    }

    fn heads(&self) -> impl Iterator<Item = (usize, usize, &card::Head<W>)> {
        self.cards.iter().enumerate().flat_map(|(index, card)| {
            card.heads
                .iter()
                .enumerate()
                .map(move |(place, head)| (index, place, head))
        })
    }

    /// In the order that they have in this session.
    fn plugged(&self, state: &mut State) -> Vec<Plugged> {
        let heads = self.heads();
        let mut plugged: Vec<Plugged> = heads.map(|(_, _, head)| head.plugged.clone()).collect();
        state.displays.in_order(&mut plugged);
        plugged
    }

    /// Makes the displays what [`Drm::wish`] says, as far as it goes with what is plugged in.
    fn arrange(&mut self, state: &mut State, how: How) -> Result<(), BackendError> {
        if self.paused {
            // The wish is remembered, and granted on the way back.
            return Ok(());
        }
        let plugged = self.plugged(state);
        let wanted = self.wish.resolve_for(
            &plugged,
            self.lid_closed,
            self.dark,
            state.displays.main.as_deref(),
        );
        let closed = self.lid_closed;
        let others = plugged.iter().filter(|one| !one.built_in);
        let sees_another = others
            .flat_map(|other| wanted.iter().filter(|one| one.display.name == other.name))
            .next()
            .is_some();
        // Not at once, because the backend is busy.
        state.after_turn.push(Box::new(move |state: &mut State| {
            state.lid_is(closed, closed && !sees_another);
        }));
        let mut result = self.show(&wanted, how);
        let all_dark = |drm: &Self| drm.heads().all(|(_, _, head)| head.lit.is_none());
        if how == How::Somehow && !wanted.is_empty() && all_dark(self) {
            // The only one that should be on doesn't work. Nobody has to sit in the dark for that.
            let any = Wish::default().resolve(&plugged, self.lid_closed, false);
            result = self.show(&any, how);
        }
        self.tell(state);
        result
    }

    fn show(&mut self, wanted: &[Placed], how: How) -> Result<(), BackendError> {
        let targets = self.targets(wanted, how)?;
        for (index, card) in self.cards.iter_mut().enumerate() {
            let mut pipes = vec![None; card.heads.len()];
            for target in targets.iter().filter(|target| target.card == index) {
                pipes[target.head] = target.wanted.as_ref().map(|(_, pipe)| *pipe);
            }
            card.go_on(&pipes);
        }
        self.apply(targets, how)
    }

    /// Finds a pipe for each display that should be on.
    fn targets(&self, wanted: &[Placed], how: How) -> Result<Vec<Target>, BackendError> {
        let mut targets = Vec::new();
        for (index, card) in self.cards.iter().enumerate() {
            let mut on: Vec<(usize, &Placed)> = card
                .heads
                .iter()
                .enumerate()
                .filter_map(|(place, head)| {
                    let placed = wanted
                        .iter()
                        .find(|placed| placed.display.name == head.plugged.name)?;
                    Some((place, placed))
                })
                .collect();
            let pipes = loop {
                let possible: Vec<_> = on
                    .iter()
                    .map(|(place, _)| {
                        let head = &card.heads[*place];
                        let now = head.lit.as_ref().map(|lit| lit.crtc);
                        (head.pipes.clone(), now.or(head.found))
                    })
                    .collect();
                if let Some(pipes) = layout::share_pipes(&possible) {
                    break pipes;
                }
                let sentence = format!(
                    "This graphics card can't show {} displays at once. Turn one of them off",
                    on.len()
                );
                match how {
                    How::Exactly => return Err(BackendError::Draw(format!("{sentence}."))),
                    How::Somehow => {
                        tracing::warn!("{sentence}. The last one stays dark");
                        on.pop();
                    }
                }
            };
            for place in 0..card.heads.len() {
                let wanted = on
                    .iter()
                    .zip(&pipes)
                    .find(|((other, _), _)| *other == place)
                    .map(|((_, placed), pipe)| ((*placed).clone(), *pipe));
                targets.push(Target {
                    card: index,
                    head: place,
                    wanted,
                });
            }
        }
        // First everything that goes dark, because that makes room for the others.
        targets.sort_by_key(|target| target.wanted.is_some());
        Ok(targets)
    }

    fn apply(&mut self, targets: Vec<Target>, how: How) -> Result<(), BackendError> {
        let mut done: Vec<Target> = Vec::new();
        for target in targets {
            let Target { card, head, .. } = target;
            let before = self.cards[card].heads[head]
                .lit
                .as_ref()
                .map(|lit| (lit.placed.clone(), lit.crtc));
            let result = self.light(card, head, target.wanted.clone());
            done.push(Target {
                card,
                head,
                wanted: before,
            });
            let Err(error) = result else {
                continue;
            };
            let name = self.cards[card].heads[head].plugged.name.clone();
            match how {
                How::Exactly => {
                    tracing::warn!("{name} can't be like that, so everything goes back: {error}");
                    done.sort_by_key(|target| target.wanted.is_some());
                    for target in done {
                        if let Err(error) = self.light(target.card, target.head, target.wanted) {
                            tracing::error!("A display stays dark: {error}");
                        }
                    }
                    return Err(BackendError::Display {
                        name,
                        why: "the graphics card or the cable can't do it. Choose a lower resolution or refresh rate"
                            .into(),
                    });
                }
                How::Somehow => {
                    tracing::warn!("{name} doesn't work as wanted: {error}");
                    self.find_a_mode(card, head, target.wanted);
                }
            }
        }
        Ok(())
    }

    /// Tries slower and smaller modes until one works.
    fn find_a_mode(&mut self, card: usize, head: usize, wanted: Option<(Placed, crtc::Handle)>) {
        let Some((placed, crtc)) = wanted else {
            return;
        };
        let plugged = self.cards[card].heads[head].plugged.clone();
        for index in layout::fallbacks(&plugged, placed.mode) {
            let mode = plugged.modes[index];
            let placed = Placed {
                display: Display {
                    width: mode.width,
                    height: mode.height,
                    refresh: mode.refresh,
                    ..placed.display.clone()
                },
                mode: index,
                same_as: placed.same_as.clone(),
            };
            // From nothing, because the last try may have left something behind.
            let _ = self.light(card, head, None);
            match self.light(card, head, Some((placed, crtc))) {
                Ok(()) => return,
                Err(error) => tracing::debug!("{mode:?} doesn't work either: {error}"),
            }
        }
        let _ = self.light(card, head, None);
        tracing::error!("{} stays dark, because no mode works", plugged.name);
    }

    fn light(
        &mut self,
        card: usize,
        head: usize,
        wanted: Option<(Placed, crtc::Handle)>,
    ) -> Result<(), BackendError> {
        self.cards[card].light(&mut self.engine, head, wanted, self.warmth, self.off)
    }

    /// Tells the rest of the compositor what came of it.
    fn tell(&mut self, state: &mut State) {
        let mut now = Vec::new();
        let mut named = Vec::new();
        for head in self.cards.iter_mut().flat_map(|card| &mut card.heads) {
            let Some(output) = &head.output else {
                continue;
            };
            let Some(lit) = &head.lit else {
                head.output = None;
                head.told = None;
                continue;
            };
            let display = lit.placed.display.clone();
            if head.told.is_some() {
                // What was on its way may never arrive.
                state.tick(output, state.clock.now(), Kind::empty());
            }
            named.push((display.name.clone(), output.clone()));
            let changed = head.told.as_ref() != Some(&display);
            now.push((output.clone(), lit.placed.same_as.clone(), changed));
            head.told = Some(display);
        }
        let named = |name: String| {
            let mut named = named.iter();
            let (_, output) = named.find(|(other, _)| *other == name)?;
            Some(output.clone())
        };
        let now = now.into_iter();
        let now = now.map(|(output, same_as, changed)| (output, same_as.and_then(named), changed));
        state.displays_are(now.collect());
    }

    /// Something was plugged in or out.
    fn changed(&mut self, state: &mut State, event: UdevEvent) {
        match event {
            UdevEvent::Added { path, .. } => {
                let renderer = match W::gpu(&mut self.engine) {
                    Some(_) => Renderer::Auto,
                    None => Renderer::Pixman,
                };
                let added = open(&mut self.session, &path, renderer)
                    .and_then(|opened| self.add(state, &opened));
                if let Err(error) = added {
                    tracing::error!("{} can't be used: {error}", path.display());
                }
            }
            UdevEvent::Changed { .. } => {}
            UdevEvent::Removed { device_id } => {
                let gone = |card: &Card<W>| card.node.dev_id() == device_id;
                for card in self.cards.extract_if(.., |card| gone(card)) {
                    tracing::info!("A graphics card is gone");
                    state.loop_handle.remove(card.events);
                    for head in &card.heads {
                        if let Some(output) = &head.output {
                            state.remove_display(output);
                        }
                    }
                    if let Some(node) = card.render {
                        W::forget(&mut self.engine, node);
                    }
                    let fd = card.manager.device().device_fd().device_fd();
                    drop(card);
                    if let Ok(fd) = fd.try_into()
                        && let Err(error) = self.session.close(fd)
                    {
                        tracing::debug!("The graphics card was gone already: {error}");
                    }
                }
            }
        }
        if self.paused {
            return;
        }
        self.scan(state);
        // Whatever was tried, it was tried with other displays.
        self.dark = false;
        self.arrange_somehow(state);
    }

    fn arrange_somehow(&mut self, state: &mut State) {
        if let Err(error) = self.arrange(state, How::Somehow) {
            tracing::error!("{error}");
        }
    }

    /// Another session is in front now.
    fn pause(&mut self, state: &mut State) {
        tracing::info!("Another session has the displays now");
        self.paused = true;
        state.is_in_front(false);
        self.libinput.suspend();
        for card in &mut self.cards {
            card.manager.pause();
        }
        state.cancel_input();
        state.release_keys();
        self.forget_ticks(state);
    }

    /// Nothing that is on its way will arrive.
    fn forget_ticks(&mut self, state: &mut State) {
        for head in self.cards.iter_mut().flat_map(|card| &mut card.heads) {
            if let Some(lit) = &mut head.lit
                && let Some(held) = lit.held.take()
            {
                state.loop_handle.remove(held);
            }
            if let Some(output) = &head.output {
                state.tick(output, state.clock.now(), Kind::empty());
            }
        }
    }

    /// This session is in front again.
    fn resume(&mut self, state: &mut State) {
        tracing::info!("This session has the displays again");
        // If it is closed, libinput says so once more. If somebody has opened it meanwhile, nobody says anything.
        self.lid_closed = false;
        if self.libinput.resume().is_err() {
            tracing::error!("Mouse and keyboard don't come back");
        }
        for card in &mut self.cards {
            if let Err(error) = card.manager.lock().activate(false) {
                tracing::error!("A graphics card doesn't come back: {error}");
            }
        }
        self.paused = false;
        state.is_in_front(true);
        self.look_again(state);
        somebody_came(state);
    }

    /// The computer slept. Displays may have been swapped, and pictures were lost.
    fn woken(&mut self, state: &mut State) {
        tracing::info!("The computer is awake again");
        if self.paused {
            return;
        }
        self.forget_ticks(state);
        self.look_again(state);
        somebody_came(state);
    }

    fn look_again(&mut self, state: &mut State) {
        self.scan(state);
        self.arrange_somehow(state);
        for card in &self.cards {
            card.show_warmth(self.warmth);
        }
        state.redraw_all();
    }

    /// Where on the desktop a touchscreen or a pen is.
    fn area(&self, state: &State, device: &Device) -> Option<Area> {
        let named = device.output_name();
        let lit = || {
            self.heads()
                .filter(|(_, _, head)| head.lit.is_some())
                .map(|(_, _, head)| head)
        };
        // The system may know which display it belongs to. Otherwise it is a laptop's own.
        let head = lit()
            .find(|head| named.as_deref() == Some(&*head.label))
            .or_else(|| lit().find(|head| head.plugged.built_in))
            .or_else(|| lit().next())?;
        let output = head.output.as_ref()?;
        Some(Area {
            place: same::reach(&state.displays.shown_on(output), output),
            turned: output.current_transform(),
        })
    }
}

/// Somebody came back to this session, woke the computer or opened its lid, and wants to see something. Not at once, because
/// the backend is busy.
fn somebody_came(state: &mut State) {
    state.after_turn.push(Box::new(State::somebody_is_there));
}

/// `KEY_WAKEUP` from the power button. The kernel presses it whenever the devices wake up, also if the computer couldn't sleep
/// because one of them refused. That is no reason to switch the displays on: nobody is there, and it would go on like that until
/// the battery is empty. After a real sleep, [`rhythm::on_waking`] says so. On a keyboard it is a key like any other, such as `Fn`.
fn is_said_by_the_kernel(event: &KeyboardKeyEvent) -> bool {
    const WAKEUP: u32 = 143;
    const SPACE: u32 = 57;
    event.key() == WAKEUP && event.device().keyboard_has_key(SPACE) == Ok(false)
}

/// Whether this could answer a question and comes from a device that a program has made. What was pressed before may still be let go.
fn answers_by_itself(event: &InputEvent<LibinputInputBackend>) -> bool {
    let device = match event {
        InputEvent::Keyboard { event } if event.state() == KeyState::Pressed => event.device(),
        InputEvent::PointerButton { event } if event.state() == ButtonState::Pressed => {
            event.device()
        }
        InputEvent::PointerMotion { event } => event.device(),
        InputEvent::PointerMotionAbsolute { event } => event.device(),
        InputEvent::TouchDown { event } => event.device(),
        InputEvent::TabletToolTip { event } => event.device(),
        InputEvent::TabletToolAxis { event } => event.device(),
        InputEvent::TabletToolProximity { event } => event.device(),
        _ => return false,
    };
    smithay::backend::input::Device::syspath(&device).is_some_and(|place| is_made_up(&place))
}

/// Something came from a mouse, a keyboard or another device.
fn happened<W: Way>(state: &mut State, event: InputEvent<LibinputInputBackend>) {
    let used = match &event {
        InputEvent::PointerMotion { event } => Some(event.device()),
        InputEvent::PointerButton { event } => Some(event.device()),
        _ => None,
    };
    if let Some(device) = used {
        with::<W, _>(state, |drm, _| drm.devices.used(&device));
    }
    match event {
        InputEvent::DeviceAdded { device } => {
            if device.has_capability(DeviceCapability::TabletTool) {
                let tablet = TabletDescriptor::from(&device);
                state.input(Input::Pen(Pen::Plugged(tablet)));
            }
            with::<W, _>(state, |drm, _| drm.devices.added(device));
        }
        InputEvent::DeviceRemoved { device } => {
            let pointer = with::<W, _>(state, |drm, _| {
                drm.devices.removed(&device);
                drm.devices.has_pointer()
            });
            if device.has_capability(DeviceCapability::Keyboard) {
                state.release_keys();
            }
            if device.has_capability(DeviceCapability::Touch) {
                state.input(Input::FingerCancel);
            }
            if device.has_capability(DeviceCapability::TabletTool) {
                let tablet = TabletDescriptor::from(&device);
                state.input(Input::Pen(Pen::Unplugged(tablet)));
            }
            if pointer == Some(false) && state.cursor.visible {
                state.cursor.visible = false;
                state.cursor.changed = true;
            }
        }
        InputEvent::SwitchToggle { event }
            if SwitchToggleEvent::switch(&event) == Some(Switch::Lid) =>
        {
            with::<W, _>(state, |drm, state| {
                drm.lid_closed = SwitchToggleEvent::state(&event) == SwitchState::On;
                if !drm.lid_closed {
                    somebody_came(state);
                }
                drm.arrange_somehow(state);
            });
        }
        InputEvent::Keyboard { event } if is_said_by_the_kernel(&event) => {}
        event if state.is_asking() && answers_by_itself(&event) => {}
        // Whoever uses a pen or a mouse that a program has made can still click beside it.
        event if state.is_answer_under_pointer(&event) && answers_by_itself(&event) => {}
        event => {
            if matches!(event, InputEvent::Keyboard { .. }) {
                state.next_key_is_by_program(answers_by_itself(&event));
            }
            let inputs = with::<W, _>(state, |drm, state| {
                translate(event, |device| drm.area(state, device))
            });
            for input in inputs.into_iter().flatten() {
                state.input(input);
            }
        }
    }
}

/// The card says that a picture is on the screen.
fn vblank<W: Way>(
    state: &mut State,
    node: DrmNode,
    crtc: crtc::Handle,
    metadata: Option<&DrmEventMetadata>,
) {
    let now = Duration::from(state.clock.now());
    let (time, flags) = match metadata.map(|metadata| metadata.time) {
        Some(DrmEventTime::Monotonic(time)) if !time.is_zero() => {
            (time, Kind::Vsync | Kind::HwClock | Kind::HwCompletion)
        }
        _ => (now, Kind::Vsync),
    };
    let handle = state.loop_handle.clone();
    let Some(drm) = state.backend_as::<Drm<W>>() else {
        return;
    };
    let Some(card) = drm.cards.iter_mut().find(|card| card.node == node) else {
        return;
    };
    let Some((output, lit)) = card.lit(crtc) else {
        return;
    };
    let refresh = output.current_mode().map_or(Duration::ZERO, |mode| {
        Duration::from_nanos(1_000_000_000_000 / mode.refresh.max(1_000) as u64)
    });
    if let Some(left) = lit.rhythm.early(time, refresh) {
        let timer = Timer::from_duration(left);
        let armed = handle.insert_source(timer, move |_, _, state| {
            let now = state.clock.now().into();
            shown::<W>(state, node, crtc, now, Kind::empty());
            TimeoutAction::Drop
        });
        match armed {
            Ok(token) => {
                if let Some(old) = lit.held.replace(token) {
                    handle.remove(old);
                }
                return;
            }
            Err(error) => tracing::warn!("A display has lost its rhythm: {error}"),
        }
    }
    shown::<W>(state, node, crtc, time, flags);
}

fn shown<W: Way>(
    state: &mut State,
    node: DrmNode,
    crtc: crtc::Handle,
    time: Duration,
    flags: Kind,
) {
    let Some(drm) = state.backend_as::<Drm<W>>() else {
        return;
    };
    let Some(card) = drm.cards.iter_mut().find(|card| card.node == node) else {
        return;
    };
    let Some((output, lit)) = card.lit(crtc) else {
        return;
    };
    lit.held = None;
    lit.rhythm.shown(time);
    if let Some(surface) = &mut lit.surface
        && let Err(error) = surface.frame_submitted()
    {
        tracing::warn!("A picture didn't make it to {}: {error}", output.name());
    }
    let output = output.clone();
    state.tick(&output, time.into(), flags);
}

impl<W: Way> Backend for Drm<W> {
    fn name(&self) -> &'static str {
        "drm"
    }

    fn draw(&mut self, state: &mut State, output: &Output) -> Result<Drawing, BackendError> {
        if self.paused {
            return Ok(card::nothing());
        }
        // The main one comes first.
        let memory = self
            .cards
            .first()
            .map(|card| card.manager.allocator().clone());
        let memory = memory.ok_or_else(|| BackendError::Gone(output.name()))?;
        let card = self
            .cards
            .iter_mut()
            .find(|card| {
                card.heads
                    .iter()
                    .any(|head| head.output.as_ref() == Some(output))
            })
            .ok_or_else(|| BackendError::Gone(output.name()))?;
        card.draw(&mut self.engine, &memory, state, output)
    }

    fn ticks(&self) -> bool {
        true
    }

    fn picture(&mut self, state: &mut State, view: &View) -> Result<Picture, PictureError> {
        let mut renderer = W::renderer(
            &mut self.engine,
            None,
            smithay::backend::allocator::Fourcc::Argb8888,
        )
        .map_err(|error| PictureError::Draw(error.to_string()))?;
        let renderer: &mut W::Renderer<'_> = std::borrow::BorrowMut::borrow_mut(&mut renderer);
        picture::take::<_, W::Canvas>(state, renderer, view)
    }

    fn set_displays(
        &mut self,
        state: &mut State,
        displays: Vec<Display>,
    ) -> Result<(), BackendError> {
        let plugged = self.plugged(state);
        for display in &displays {
            let why = match plugged.iter().find(|other| other.name == display.name) {
                Some(plugged) => layout::check(plugged, display).err(),
                None => Some("it isn't plugged in".into()),
            };
            if let Some(why) = why {
                let name = display.name.clone();
                return Err(BackendError::Display { name, why });
            }
        }
        let before = (self.wish.clone(), self.dark);
        self.dark = displays.is_empty();
        self.wish.set(&plugged, self.lid_closed, displays);
        let result = self.arrange(state, How::Exactly);
        if result.is_err() {
            (self.wish, self.dark) = before;
        }
        result
    }

    fn prefer_displays(
        &mut self,
        state: &mut State,
        displays: Vec<Display>,
        off: Vec<String>,
        together: Option<BTreeMap<String, Projection>>,
    ) -> Result<(), BackendError> {
        self.wish.replace(displays, off, together);
        self.dark = false;
        self.arrange(state, How::Somehow)
    }

    fn restore_displays(
        &mut self,
        state: &mut State,
        displays: Vec<Display>,
        off: Vec<String>,
        before: &Wish,
    ) -> Result<(), BackendError> {
        let plugged = self.plugged(state);
        self.wish.restore(&plugged, displays, off, before);
        self.dark = false;
        self.arrange(state, How::Somehow)
    }

    fn wish(&self) -> Wish {
        self.wish.clone()
    }

    fn projection(&self, state: &mut State) -> Option<Projection> {
        self.wish.projection(&self.plugged(state), self.lid_closed)
    }

    fn project(&mut self, state: &mut State, show: Projection) -> Result<(), BackendError> {
        let before = self.wish.clone();
        if !self
            .wish
            .project(&self.plugged(state), self.lid_closed, show)
        {
            return Err(BackendError::Alone);
        }
        self.dark = false;
        // Whoever asks for the others alone would see nothing if one of them doesn't work.
        let how = match show {
            Projection::OnlySecond => How::Exactly,
            _ => How::Somehow,
        };
        let result = self.arrange(state, how);
        if result.is_err() {
            self.wish = before;
        }
        result
    }

    fn screens(&self, _: &State) -> Vec<Screen> {
        let plugged: Vec<Plugged> = self
            .heads()
            .map(|(_, _, head)| head.plugged.clone())
            .collect();
        self.heads()
            .map(|(_, _, head)| {
                let mut modes: Vec<doma_desktop::Mode> = Vec::new();
                for mode in head.plugged.modes.iter().filter(|mode| !mode.interlaced) {
                    let mode = doma_desktop::Mode {
                        width: mode.width,
                        height: mode.height,
                        refresh: mode.refresh,
                    };
                    if !modes.contains(&mode) {
                        modes.push(mode);
                    }
                }
                Screen {
                    name: head.plugged.name.clone(),
                    title: head.identity.title.clone(),
                    modes,
                    built_in: head.plugged.built_in,
                    closed: layout::is_behind_the_lid(&head.plugged, &plugged, self.lid_closed),
                }
            })
            .collect()
    }

    fn set_warmth(&mut self, kelvin: Option<u32>) -> bool {
        self.warmth = kelvin;
        if self.paused {
            return true;
        }
        let mut all = true;
        for card in &self.cards {
            all &= card.show_warmth(kelvin);
        }
        all
    }

    fn switch(&mut self, state: &mut State, on: bool) {
        self.off = !on;
        if on {
            for card in &self.cards {
                card.show_warmth(self.warmth);
            }
            return;
        }
        // A picture that is on its way won't be confirmed.
        self.forget_ticks(state);
        for card in &mut self.cards {
            card.put_out();
        }
    }

    fn set_devices(&mut self, settings: &Settings) {
        self.devices.set(settings);
    }

    fn set_touchpad(&mut self, on: Option<bool>) -> Option<bool> {
        self.devices.set_touchpad(on)
    }

    fn gpu(&mut self) -> Option<super::Gpu> {
        W::gpu(&mut self.engine)
    }

    fn sync_device(&mut self) -> Option<DrmDeviceFd> {
        let main = W::gpu(&mut self.engine)?.device;
        self.cards
            .iter()
            .find(|card| card.render.is_some_and(|node| node.dev_id() == main))
            .map(|card| card.manager.device().device_fd().clone())
    }

    fn direct(&mut self, output: &Output) -> Option<super::Gpu> {
        let drawable = W::gpu(&mut self.engine)?;
        let (card, lit) = self.cards.iter().find_map(|card| {
            let head = card
                .heads
                .iter()
                .find(|head| head.output.as_ref() == Some(output))?;
            Some((card, head.lit.as_ref()?))
        })?;
        if card.render.map(|node| node.dev_id()) != Some(drawable.device) {
            // The picture would be on another card.
            return None;
        }
        let shown = lit
            .surface
            .as_ref()?
            .with_compositor(|compositor| compositor.surface().plane_info().formats.clone());
        Some(super::Gpu {
            device: card.node.dev_id(),
            // It has to be possible to draw it as well, because a menu can cover it at any time.
            formats: shown.intersection(&drawable.formats).copied().collect(),
        })
    }

    fn import(&mut self, picture: &Dmabuf) -> bool {
        W::import(&mut self.engine, picture)
    }

    fn set_leds(&mut self, leds: LedState) {
        self.devices.set_leds(leds);
    }

    fn switch_console(&mut self, number: i32) {
        if let Err(error) = self.session.change_vt(number) {
            tracing::warn!("Console {number} can't be shown: {error}");
        }
    }

    fn stop(&mut self, _: &mut State) {
        self.libinput.suspend();
        for card in &mut self.cards {
            card.leave();
        }
    }
}
