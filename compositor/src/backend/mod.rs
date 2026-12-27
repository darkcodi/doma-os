//! Where pictures go, and where displays come from.
//!
//! A backend has three duties. It tells the compositor which displays there are ([`State::add_display`] and its siblings),
//! draws one of them when it is asked to, and hands over what a person does ([`State::input`]). It never decides *when* to
//! draw: [`crate::frame`] does.
//!
//! | Backend | Displays | Draws with |
//! | --- | --- | --- |
//! | [`headless`] | Any number, in memory | The processor |
//! | [`nested`] | Windows on another desktop | The graphics card that desktop uses, or the processor |
//! | [`drm`] | The real ones | The graphics card, or the processor where there is none |
//!
//! [`trial`] is the same for all of them: a new layout goes back by itself unless somebody confirms it.
//!
//! [`State::add_display`]: crate::state::State::add_display
//! [`State::input`]: crate::state::State::input

pub mod drm;
pub mod headless;
mod memory;
pub mod nested;
pub mod trial;

use std::any::Any;

use doma_desktop::Screen;
use doma_screens::protocol::Display;
use smithay::{
    backend::{
        allocator::{dmabuf::Dmabuf, format::FormatSet},
        renderer::element::RenderElementStates,
    },
    input::keyboard::LedState,
    output::Output,
};

use crate::{
    input::devices::Settings,
    options::{Mode, Options},
    picture::{Picture, PictureError},
    scene::View,
    state::State,
};

/// What came out of drawing a display.
#[derive(Debug)]
pub struct Drawing {
    /// What was visible. The damage tracker or the DRM compositor returns it.
    pub states: RenderElementStates,
    /// How many pixels were drawn again. `None` if nothing had changed, and then there is no new picture either.
    pub damaged: Option<u64>,
}

#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    #[error("{0}")]
    Start(String),
    #[error("The display \"{name}\" can't be like that: {why}.")]
    Display { name: String, why: String },
    #[error("There are two displays called \"{0}\". Each one needs a name of its own.")]
    Twice(String),
    #[error("{0} has no picture to draw into.")]
    Gone(String),
    #[error("{0}")]
    Trial(String),
    #[error("{0}")]
    Draw(String),
}

/// What a graphics card can read, for the apps that draw with it.
#[derive(Debug, Clone)]
pub struct Gpu {
    /// The device that apps should use, as `st_rdev` counts it.
    pub device: u64,
    /// The formats that work there.
    pub formats: FormatSet,
}

/// Shows pictures somewhere.
///
/// While one of these methods runs, [`State::backend`] is empty. Don't call [`State::picture`] from here.
///
/// [`State::backend`]: crate::state::State::backend
/// [`State::picture`]: crate::state::State::picture
pub trait Backend: Any {
    /// `headless`, `nested` or `drm`.
    fn name(&self) -> &'static str;

    /// Draws a display if anything on it has changed:
    ///
    /// 1. Take the list with `state.elements(renderer, &View::of(output))`.
    /// 2. Give it to the damage tracker, with [`State::backdrop`](crate::state::State::backdrop) behind it.
    /// 3. Put the result on the screen, unless there was no damage.
    ///
    /// Don't tell apps anything. That happens afterwards, from what is returned.
    fn draw(&mut self, state: &mut State, output: &Output) -> Result<Drawing, BackendError>;

    /// Whether this backend calls [`State::tick`](crate::state::State::tick) when a picture has reached the screen. Otherwise a
    /// timer does, once per picture.
    fn ticks(&self) -> bool {
        false
    }

    /// Draws a view somewhere else. [`crate::picture::take`] does it for any renderer.
    fn picture(&mut self, state: &mut State, view: &View) -> Result<Picture, PictureError>;

    /// Another layout. The list has every display that should be on. A display that isn't in it is switched off.
    ///
    /// Either all of it happens or nothing.
    fn set_displays(
        &mut self,
        state: &mut State,
        displays: Vec<Display>,
    ) -> Result<(), BackendError>;

    /// The layout from the profile, see [`State::prefer_displays`](crate::state::State::prefer_displays). Here for displays
    /// that exist only while the compositor runs: it changes the ones it names and leaves the others alone.
    fn prefer_displays(
        &mut self,
        state: &mut State,
        displays: Vec<Display>,
        off: Vec<String>,
    ) -> Result<(), BackendError> {
        let mut now = state.displays.described();
        for display in &mut now {
            if let Some(wanted) = displays.iter().find(|wanted| wanted.name == display.name) {
                *display = wanted.clone();
            }
        }
        if now.iter().any(|display| !off.contains(&display.name)) {
            now.retain(|display| !off.contains(&display.name));
        }
        self.set_displays(state, now)
    }

    /// Goes back to a layout after a trial. `off` was plugged in and off then.
    fn restore_displays(
        &mut self,
        state: &mut State,
        displays: Vec<Display>,
        off: Vec<String>,
    ) -> Result<(), BackendError> {
        let _ = off;
        self.set_displays(state, displays)
    }

    /// What is plugged in, whether it is on or not. Without real displays, any size is possible, and these are the usual ones.
    fn screens(&self, state: &State) -> Vec<Screen> {
        state.displays.outputs().map(pretended).collect()
    }

    /// Makes the displays warmer. Returns whether all of them can do it.
    fn set_warmth(&mut self, kelvin: Option<u32>) -> bool {
        let _ = kelvin;
        false
    }

    /// Switches all displays off or on, so that they get no signal. Nothing is drawn while they are off. The first picture
    /// after that switches them on.
    fn switch(&mut self, state: &mut State, on: bool) {
        let _ = (state, on);
    }

    /// Speed and direction of mice and touchpads.
    fn set_devices(&mut self, settings: &Settings) {
        let _ = settings;
    }

    /// Turns the touchpad on or off, or the other way round with `None`. Returns how it is then, and `None` without a touchpad.
    fn set_touchpad(&mut self, on: Option<bool>) -> Option<bool> {
        let _ = on;
        None
    }

    /// What apps can draw with. `None` if there is no graphics card, and then they draw into shared memory.
    fn gpu(&mut self) -> Option<Gpu> {
        None
    }

    /// What this display can show without the compositor drawing it again, for an app that fills the screen.
    fn direct(&mut self, output: &Output) -> Option<Gpu> {
        let _ = output;
        None
    }

    /// The device that knows when a picture is finished, for apps that say so themselves.
    fn sync_device(&mut self) -> Option<smithay::backend::drm::DrmDeviceFd> {
        None
    }

    /// Whether an app can use this picture that is in the memory of the graphics card.
    fn import(&mut self, picture: &Dmabuf) -> bool {
        let _ = picture;
        false
    }

    /// The lights on the keyboard.
    fn set_leds(&mut self, leds: LedState) {
        let _ = leds;
    }

    /// `Ctrl+Alt+F1` and so on.
    fn switch_console(&mut self, number: i32) {
        let _ = number;
    }

    /// Lets go of the displays and everything else. Nothing is drawn after this.
    fn stop(&mut self, state: &mut State) {
        let _ = state;
    }
}

/// Starts the backend that the options ask for, with its displays.
pub(crate) fn start(state: &mut State, options: &Options) -> Result<(), BackendError> {
    let nested = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty());
    let backend: Box<dyn Backend> = match options.mode {
        Mode::Headless => Box::new(headless::Headless::start(state, options)?),
        Mode::Nested => nested::start(state, options)?,
        Mode::Auto if nested => nested::start(state, options)?,
        Mode::Drm | Mode::Auto => drm::start(state, options)?,
    };
    tracing::info!("Drawing in the {} mode", backend.name());
    state.backend = Some(backend);
    Ok(())
}

/// Whether these displays can exist beside each other.
fn check(displays: &[Display]) -> Result<(), BackendError> {
    for (index, display) in displays.iter().enumerate() {
        if let Err(why) = crate::options::check_display(display) {
            let name = display.name.clone();
            return Err(BackendError::Display { name, why });
        }
        if displays[..index]
            .iter()
            .any(|other| other.name == display.name)
        {
            return Err(BackendError::Twice(display.name.clone()));
        }
    }
    Ok(())
}

/// What a display that isn't real could show.
fn pretended(output: &Output) -> Screen {
    let now = crate::displays::describe(output);
    let usual = [
        (5120, 2160),
        (3840, 2160),
        (2560, 1440),
        (1920, 1080),
        (1440, 900),
        (1280, 800),
    ];
    let size = (now.width, now.height);
    let others = usual.into_iter().filter(|other| *other != size);
    Screen {
        title: output.name(),
        name: now.name,
        modes: std::iter::once(size)
            .chain(others)
            .map(|(width, height)| doma_desktop::Mode {
                width,
                height,
                refresh: now.refresh,
            })
            .collect(),
    }
}

impl State {
    /// Changes size, scale, rotation and place of the displays, and adds and removes some in the headless mode. Either all of
    /// it happens or nothing. A layout that a person should confirm goes to [`State::try_displays`] instead.
    pub fn set_displays(&mut self, displays: Vec<Display>) -> Result<(), BackendError> {
        self.with_backend(|backend, state| {
            check(&displays)?;
            backend.set_displays(state, displays)
        })?;
        self.confirmed();
        Ok(())
    }

    /// Speed and direction of mice and touchpads, also of those that are plugged in later.
    pub fn set_devices(&mut self, settings: &Settings) {
        if let Some(backend) = &mut self.backend {
            backend.set_devices(settings);
        }
    }

    fn with_backend<T>(
        &mut self,
        work: impl FnOnce(&mut dyn Backend, &mut State) -> Result<T, BackendError>,
    ) -> Result<T, BackendError> {
        let Some(mut backend) = self.backend.take() else {
            return Err(BackendError::Draw(
                "The compositor is busy drawing. Try again.".into(),
            ));
        };
        let result = work(&mut *backend, self);
        self.put_back(backend);
        result
    }

    /// The backend, if it is of this kind. For the parts that only work with one of them.
    pub fn backend_as<B: Backend>(&mut self) -> Option<&mut B> {
        let backend: &mut dyn Any = self.backend.as_deref_mut()?;
        backend.downcast_mut()
    }

    /// Whoever takes [`State::backend`] out returns it with this.
    pub(crate) fn put_back(&mut self, backend: Box<dyn Backend>) {
        self.backend = Some(backend);
    }
}
