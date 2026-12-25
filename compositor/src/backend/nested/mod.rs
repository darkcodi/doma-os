//! Doma in windows of another desktop, for development and for watching a virtual screen.
//!
//! One window is one display. The window's size is the display's size, so pulling its edge is another resolution. It is a client
//! like any other: [`outer`] speaks Wayland with the desktop around it, and [`paper`] has the pictures. The drawing is the same
//! as everywhere.
//!
//! | Something | What follows |
//! | --- | --- |
//! | The outer desktop shows a picture | The tick of that display. No callback is asked for without a picture, so it rests |
//! | A window is hidden | It gets no tick and draws nothing, and the apps in it rest, too |
//! | A window gets another size | Another mode of the display. The pixels are the outer desktop's, so nothing is blurred |
//! | A window is closed | The display is unplugged. After the last one, the compositor stops |
//! | The window has the keyboard | **Every key goes to the desktop inside**, `Super` as well. `Ctrl` and `Alt` tapped together give the keys back, and a click takes them again |
//!
//! **Never test it on the owner's desktop.** The tests open it in a headless Doma.

mod outer;
mod paper;

use std::{
    os::{fd::AsFd, unix::net::UnixStream},
    path::Path,
    time::{Duration, Instant},
};

use doma_screens::protocol::Display;
use smithay::{
    backend::renderer::damage::OutputDamageTracker,
    output::{Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::{Interest, Mode, PostAction, generic::Generic},
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind,
    },
    utils::Transform,
};
use wayland_client::{Connection, EventQueue, backend::WaylandError, globals::registry_queue_init};

use self::{
    outer::{Event, Key, Outer, Window},
    paper::{Engine, Paper},
};
use super::{Backend, BackendError, Drawing};
use crate::{
    displays::{configure, describe, geometry},
    input::translate::Area,
    options::{Options, check_display},
    picture::{self, Picture, PictureError},
    scene::View,
    seat::Input,
    state::State,
};

/// How long the outer desktop may take to answer at the start.
const PATIENCE: Duration = Duration::from_secs(10);

/// A display and its window.
struct Pane {
    window: Window,
    output: Output,
    paper: Paper,
    tracker: OutputDamageTracker,
    /// Pixels of the outer display for each of its logical ones.
    scale: f64,
    /// The size that the outer desktop insisted on, in its logical pixels.
    given: Option<(i32, i32)>,
    /// It has had its first size. Before that it can't show anything.
    ready: bool,
}

struct Nested {
    panes: Vec<Pane>,
    engine: Engine,
    outer: Outer,
    queue: EventQueue<Outer>,
    connection: Connection,
    keys: Keys,
}

pub(super) fn start(
    state: &mut State,
    options: &Options,
) -> Result<Box<dyn Backend>, BackendError> {
    let failed = |error: &dyn std::fmt::Display| {
        BackendError::Start(format!(
            "No window can be opened on the desktop around it: {error}"
        ))
    };
    let connection = connect(options.outer.as_deref()).map_err(|error| {
        BackendError::Start(format!(
            "There is no desktop to open a window on: {error}. Start it with --backend headless, or from a terminal in a \
             desktop."
        ))
    })?;
    let (globals, mut queue) =
        registry_queue_init::<Outer>(&connection).map_err(|error| failed(&error))?;
    let mut outer = Outer::new(&globals, &queue.handle()).map_err(|error| failed(&error))?;
    let asked = outer.ask_for_feedback();
    let deadline = Instant::now() + PATIENCE;
    loop {
        queue
            .roundtrip(&mut outer)
            .map_err(|error| failed(&error))?;
        if !asked || outer.feedback.done || Instant::now() > deadline {
            break;
        }
    }
    let engine = Engine::new(&outer, options.renderer)?;
    tracing::info!("Drawing with {}", engine.describe());

    let mut displays = options.displays.clone();
    crate::options::arrange(&mut displays);
    for display in &displays {
        check_display(display).map_err(|why| BackendError::Display {
            name: display.name.clone(),
            why,
        })?;
    }
    let mut nested = Nested {
        panes: Vec::new(),
        engine,
        outer,
        queue,
        connection,
        keys: Keys::default(),
    };
    nested.set_displays(state, displays)?;

    let socket = nested
        .connection
        .as_fd()
        .try_clone_to_owned()
        .map_err(|error| failed(&error))?;
    let source = Generic::new(socket, Interest::READ, Mode::Level);
    state
        .loop_handle
        .insert_source(source, |_, _, state| {
            if read(state) {
                return Ok(PostAction::Continue);
            }
            tracing::info!("The desktop around it is gone");
            state.stop();
            Ok(PostAction::Remove)
        })
        .map_err(|error| failed(&error))?;
    Ok(Box::new(nested))
}

fn connect(outer: Option<&Path>) -> Result<Connection, String> {
    let Some(name) = outer else {
        return Connection::connect_to_env().map_err(|error| error.to_string());
    };
    // An absolute path replaces the folder.
    let folder = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default();
    let path = Path::new(&folder).join(name);
    let stream = UnixStream::connect(&path)
        .map_err(|error| format!("{} doesn't answer ({error})", path.display()))?;
    Connection::from_socket(stream).map_err(|error| error.to_string())
}

/// Reads what the outer desktop has to say. False once it is gone.
fn read(state: &mut State) -> bool {
    let Some(nested) = state.backend_as::<Nested>() else {
        return false;
    };
    if let Some(guard) = nested.queue.prepare_read() {
        match guard.read() {
            Ok(_) => {}
            Err(WaylandError::Io(error)) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => {
                tracing::debug!("The connection ended: {error}");
                return false;
            }
        }
    }
    if let Err(error) = nested.queue.dispatch_pending(&mut nested.outer) {
        tracing::error!("The desktop around it broke the connection: {error}");
        return false;
    }
    for event in std::mem::take(&mut nested.outer.events) {
        happened(state, event);
    }
    // Answers, such as that a size is accepted.
    state
        .backend_as::<Nested>()
        .is_none_or(|nested| nested.flush())
}

/// Does what follows from an event. The backend is in its place meanwhile, so input can do whatever it does.
fn happened(state: &mut State, event: Event) {
    let now = state.now();
    match event {
        Event::Configured(key, size) => with_pane(state, key, |state, pane, outer| {
            if size.is_some() {
                pane.given = size;
            }
            pane.fit(state, outer);
            if pane.ready {
                // Says that the size is accepted, also when it is the same as before.
                pane.window.surface.commit();
            } else {
                pane.ready = true;
                state.redraw(&pane.output);
            }
        }),
        Event::Scale(key, scale) => with_pane(state, key, |state, pane, outer| {
            pane.scale = if outer.can_scale() { scale } else { 1.0 };
            pane.fit(state, outer);
        }),
        Event::Shown(key) => with_pane(state, key, |state, pane, _| {
            state.tick(&pane.output, state.clock.now(), Kind::empty());
        }),
        Event::Closed(key) => close(state, key),
        Event::KeyboardLeft => {
            state.release_keys();
            if let Some(nested) = state.backend_as::<Nested>() {
                nested.keys = Keys::default();
            }
        }
        Event::PointerLeft => {
            state.cursor.visible = false;
            state.cursor.changed = true;
        }
        Event::Key { key, pressed } => {
            state.input(Input::Key {
                key,
                pressed,
                time: now,
            });
            if let Some(nested) = state.backend_as::<Nested>()
                && nested.keys.key(key, pressed)
            {
                nested.grab(false);
            }
        }
        Event::Pointer { window, at } => {
            if let Some(at) = find(state, window, at) {
                state.input(Input::MotionTo { at, time: now });
            }
        }
        Event::Button { button, pressed } => {
            if let Some(nested) = state.backend_as::<Nested>() {
                nested.keys.spoil();
                if pressed {
                    nested.grab(true);
                }
            }
            state.input(Input::Button {
                button,
                pressed,
                time: now,
            });
        }
        Event::Scroll(frame) => state.input(Input::Scroll(frame)),
        Event::FingerDown { window, finger, at } => {
            if let Some(at) = find(state, window, at) {
                state.input(Input::FingerDown {
                    finger,
                    at,
                    time: now,
                });
            }
        }
        Event::FingerMove { window, finger, at } => {
            if let Some(at) = find(state, window, at) {
                state.input(Input::FingerMove {
                    finger,
                    at,
                    time: now,
                });
            }
        }
        Event::FingerUp(finger) => state.input(Input::FingerUp { finger, time: now }),
        Event::FingerFrame => state.input(Input::FingerFrame),
        Event::FingerCancel => state.input(Input::FingerCancel),
        Event::Gesture(gesture) => state.input(Input::Gesture(gesture)),
    }
}

/// Runs something with one window. The window may be gone, because the outer desktop didn't know that yet.
fn with_pane(state: &mut State, key: Key, work: impl FnOnce(&mut State, &mut Pane, &mut Outer)) {
    let Some(mut backend) = state.backend.take() else {
        return;
    };
    let any: &mut dyn std::any::Any = &mut *backend;
    if let Some(nested) = any.downcast_mut::<Nested>()
        && let Some(pane) = nested.panes.iter_mut().find(|pane| pane.window.key == key)
    {
        work(state, pane, &mut nested.outer);
    }
    state.put_back(backend);
}

/// Where on the desktop a place in a window is.
fn find(
    state: &mut State,
    key: Key,
    part: (f64, f64),
) -> Option<smithay::utils::Point<f64, smithay::utils::Logical>> {
    let nested = state.backend_as::<Nested>()?;
    let pane = nested.panes.iter().find(|pane| pane.window.key == key)?;
    let area = Area {
        place: geometry(&pane.output),
        turned: pane.output.current_transform(),
    };
    Some(area.find(part))
}

fn close(state: &mut State, key: Key) {
    let Some(nested) = state.backend_as::<Nested>() else {
        return;
    };
    let Some(index) = nested.panes.iter().position(|pane| pane.window.key == key) else {
        return;
    };
    let pane = nested.panes.remove(index);
    nested.outer.close(pane.window);
    let last = nested.panes.is_empty();
    state.remove_display(&pane.output);
    if last {
        tracing::info!("The last window was closed");
        state.leave("sign-out");
    }
}

/// Watches for `Ctrl` and `Alt` tapped together, which gives the keys back to the outer desktop.
#[derive(Debug, Default, PartialEq)]
struct Keys {
    ctrl: bool,
    alt: bool,
    /// Both were down.
    both: bool,
    /// So was something else, so it is a shortcut of the desktop inside.
    spoiled: bool,
}

impl Keys {
    /// Returns true when they are let go of.
    fn key(&mut self, key: u32, pressed: bool) -> bool {
        match key {
            29 | 97 => self.ctrl = pressed,
            56 | 100 => self.alt = pressed,
            _ => self.spoiled = true,
        }
        self.both |= self.ctrl && self.alt;
        if self.ctrl || self.alt {
            return false;
        }
        let Keys { both, spoiled, .. } = std::mem::take(self);
        both && !spoiled
    }

    fn spoil(&mut self) {
        self.spoiled = self.ctrl || self.alt;
    }
}

impl Pane {
    /// Makes the display as large as the window, or the window as large as the display, whoever has a say.
    fn fit(&mut self, state: &mut State, outer: &mut Outer) {
        let mut display = describe(&self.output);
        if let Some((width, height)) = self.given {
            let pixels = |side: i32| (f64::from(side) * self.scale).round().max(1.0) as u32;
            (display.width, display.height) = (pixels(width), pixels(height));
            // A window can be too small or too large to be a display. Then it shows the last picture, stretched.
            if display != describe(&self.output) && check_display(&display).is_ok() {
                configure(&self.output, &display);
                state.display_changed(&self.output);
            }
        }
        let logical = |side: u32| (f64::from(side) / self.scale).round() as i32;
        let size = self
            .given
            .unwrap_or((logical(display.width), logical(display.height)));
        outer.resize(&self.window, size);
    }
}

impl Nested {
    fn grab(&mut self, on: bool) {
        for pane in &mut self.panes {
            self.outer.grab(&mut pane.window, on);
        }
        self.flush();
    }

    /// Sends what is waiting. False once nobody is there any more.
    fn flush(&self) -> bool {
        match self.connection.flush() {
            Ok(()) => true,
            // The other side is busy. It goes out with the next picture.
            Err(WaylandError::Io(error)) if error.kind() == std::io::ErrorKind::WouldBlock => true,
            Err(error) => {
                tracing::debug!("Nothing can be sent any more: {error}");
                false
            }
        }
    }

    fn open(&mut self, display: &Display) -> Pane {
        let output = Output::new(
            display.name.clone(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Doma".into(),
                model: "Window".into(),
                serial_number: display.name.clone(),
            },
        );
        configure(&output, display);
        let title = format!("Doma ({})", display.name);
        let mut window = self.outer.open(&title);
        self.outer.grab(&mut window, true);
        Pane {
            paper: Paper::new(&self.engine, (display.width as i32, display.height as i32)),
            tracker: OutputDamageTracker::from_output(&output),
            output,
            window,
            scale: 1.0,
            given: None,
            ready: false,
        }
    }
}

impl Backend for Nested {
    fn name(&self) -> &'static str {
        "nested"
    }

    fn draw(&mut self, state: &mut State, output: &Output) -> Result<Drawing, BackendError> {
        let pane = self
            .panes
            .iter_mut()
            .find(|pane| pane.output == *output)
            .ok_or_else(|| BackendError::Gone(output.name()))?;
        if !pane.ready {
            return Ok(Drawing {
                states: Default::default(),
                damaged: None,
            });
        }
        let size = output
            .current_mode()
            .map(|mode| (mode.size.w, mode.size.h))
            .unwrap_or_default();
        if pane.paper.size() != size {
            pane.paper = Paper::new(&self.engine, size);
            pane.tracker = OutputDamageTracker::from_output(output);
        }
        let drawn = pane.paper.draw(
            &mut self.engine,
            &self.outer,
            state,
            output,
            &mut pane.tracker,
        )?;
        let damaged = drawn.picture.map(|(buffer, damage)| {
            let surface = &pane.window.surface;
            surface.attach(Some(&buffer), 0, 0);
            let mut pixels = 0;
            for rect in &damage {
                pixels += rect.size.w as u64 * rect.size.h as u64;
            }
            if output.current_transform() == Transform::Normal {
                for rect in &damage {
                    surface.damage_buffer(rect.loc.x, rect.loc.y, rect.size.w, rect.size.h);
                }
            } else {
                // Counted on the turned desktop. All of it is simpler, and rare.
                surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
            }
            surface.frame(self.outer.handle(), pane.window.key);
            surface.commit();
            pixels
        });
        self.flush();
        Ok(Drawing {
            states: drawn.states,
            damaged,
        })
    }

    fn ticks(&self) -> bool {
        true
    }

    fn picture(&mut self, state: &mut State, view: &View) -> Result<Picture, PictureError> {
        match &mut self.engine {
            Engine::Cpu(renderer) => picture::take::<
                _,
                smithay::reexports::pixman::Image<'static, 'static>,
            >(state, renderer, view),
            Engine::Gpu { renderer, .. } => picture::take::<
                _,
                smithay::backend::renderer::gles::GlesTexture,
            >(state, renderer, view),
        }
    }

    fn set_displays(
        &mut self,
        state: &mut State,
        displays: Vec<Display>,
    ) -> Result<(), BackendError> {
        let gone: Vec<Pane> = self
            .panes
            .extract_if(.., |pane| {
                !displays
                    .iter()
                    .any(|display| display.name == pane.output.name())
            })
            .collect();
        for display in &displays {
            let known = self
                .panes
                .iter_mut()
                .find(|pane| pane.output.name() == display.name);
            if let Some(pane) = known {
                let before = describe(&pane.output);
                if before == *display {
                    continue;
                }
                configure(&pane.output, display);
                if (before.width, before.height) != (display.width, display.height) {
                    // The window follows, until the outer desktop says otherwise.
                    pane.given = None;
                }
                state.display_changed(&pane.output);
                pane.fit(state, &mut self.outer);
                continue;
            }
            let mut pane = self.open(display);
            if let Some(mode) = pane.output.current_mode() {
                pane.output.set_preferred(mode);
            }
            pane.fit(state, &mut self.outer);
            state.add_display(pane.output.clone());
            self.panes.push(pane);
        }
        // Last, so that windows find the new displays when an old one goes.
        for pane in gone {
            state.remove_display(&pane.output);
            self.outer.close(pane.window);
        }
        self.flush();
        Ok(())
    }

    fn gpu(&mut self) -> Option<super::Gpu> {
        use smithay::backend::renderer::ImportDma;

        let Engine::Gpu { renderer, .. } = &self.engine else {
            return None;
        };
        Some(super::Gpu {
            device: self.outer.feedback.device?,
            formats: renderer.dmabuf_formats(),
        })
    }

    fn import(&mut self, picture: &smithay::backend::allocator::dmabuf::Dmabuf) -> bool {
        use smithay::backend::renderer::ImportDma;

        match &mut self.engine {
            Engine::Cpu(_) => false,
            Engine::Gpu { renderer, .. } => renderer.import_dmabuf(picture, None).is_ok(),
        }
    }

    fn stop(&mut self, _: &mut State) {
        for pane in std::mem::take(&mut self.panes) {
            self.outer.close(pane.window);
        }
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: u32 = 29;
    const ALT: u32 = 56;

    /// What the last of these keys does.
    fn press(keys: &mut Keys, list: &[(u32, bool)]) -> bool {
        let mut last = false;
        for (key, pressed) in list {
            last = keys.key(*key, *pressed);
        }
        last
    }

    #[test]
    fn ctrl_and_alt_alone_give_the_keys_back() {
        let mut keys = Keys::default();
        assert!(press(
            &mut keys,
            &[(CTRL, true), (ALT, true), (CTRL, false), (ALT, false)]
        ));
        assert_eq!(keys, Keys::default());
        assert!(press(
            &mut keys,
            &[(100, true), (97, true), (97, false), (100, false)]
        ));
    }

    #[test]
    fn a_shortcut_with_ctrl_and_alt_belongs_to_the_desktop_inside() {
        let mut keys = Keys::default();
        let f2 = 60;
        assert!(!press(
            &mut keys,
            &[
                (CTRL, true),
                (ALT, true),
                (f2, true),
                (f2, false),
                (CTRL, false),
                (ALT, false)
            ]
        ));
        assert!(!press(&mut keys, &[(CTRL, true), (CTRL, false)]));
        press(&mut keys, &[(CTRL, true), (ALT, true)]);
        keys.spoil();
        assert!(!press(&mut keys, &[(CTRL, false), (ALT, false)]));
    }
}
