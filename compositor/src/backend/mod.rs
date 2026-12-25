//! Where pictures go, and where displays come from.
//!
//! A backend has three duties. It tells the compositor which displays there are ([`State::add_display`] and its siblings),
//! draws one of them when it is asked to, and hands over what a person does ([`State::input`]). It never decides *when* to
//! draw: [`crate::frame`] does.
//!
//! | Backend | Displays | Draws with |
//! | --- | --- | --- |
//! | [`headless`] | Any number, in memory | The processor |
//! | [`nested`] | Windows on another desktop | |
//! | [`drm`] | The real ones | |
//!
//! [`State::add_display`]: crate::state::State::add_display
//! [`State::input`]: crate::state::State::input

pub mod drm;
pub mod headless;
pub mod nested;

use std::any::Any;

use doma_screens::protocol::Display;
use smithay::{
    backend::{allocator::dmabuf::Dmabuf, renderer::element::RenderElementStates},
    input::keyboard::LedState,
    output::Output,
};

use crate::{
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
    Draw(String),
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

impl State {
    /// Changes size, scale, rotation and place of the displays, and adds and removes some in the headless mode. Either all of
    /// it happens or nothing.
    pub fn set_displays(&mut self, displays: Vec<Display>) -> Result<(), BackendError> {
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
        let Some(mut backend) = self.backend.take() else {
            return Err(BackendError::Draw(
                "The compositor is busy drawing. Try again.".into(),
            ));
        };
        let result = backend.set_displays(self, displays);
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
