//! Displays that exist only in memory, drawn by the processor. For virtual screens, tests and agents.
//!
//! It needs no graphics card, no session and no device, and opens nothing. There can be any number of displays, and they can
//! come, go, turn and change their scale at any time, which is how hotplug is tested.
//!
//! There is one picture per display, and only what changed is drawn into it again.

use doma_screens::protocol::Display;
use smithay::{
    backend::renderer::{
        Bind, Renderer, TextureFilter,
        pixman::{PixmanError, PixmanRenderer},
    },
    output::{Output, PhysicalProperties, Subpixel},
    reexports::pixman,
    utils::{Buffer, Size},
};

use super::{Backend, BackendError, Drawing, memory::SharedPicture};
use crate::{
    displays::configure,
    options::Options,
    picture::{self, Picture, PictureError},
    scene::{Element, View},
    state::State,
    steady::{Pointer, Tracker},
};

type Image = pixman::Image<'static, 'static>;

struct Screen {
    output: Output,
    picture: SharedPicture,
    size: Size<i32, Buffer>,
    tracker: Tracker,
    /// It holds the picture before this one.
    drawn: bool,
}

pub struct Headless {
    renderer: PixmanRenderer,
    screens: Vec<Screen>,
    /// The displays get no signal.
    off: bool,
}

impl Headless {
    pub(super) fn start(state: &mut State, options: &Options) -> Result<Self, BackendError> {
        let no_renderer = |error: PixmanError| {
            BackendError::Start(format!(
                "Pictures can't be drawn with the processor: {error}"
            ))
        };
        let mut renderer = PixmanRenderer::new().map_err(no_renderer)?;
        // Smoothing takes colors from the pixels around. What was drawn bit by bit would then differ a little from what is
        // drawn at once, and the edges of a window would let through what is behind. Apps that know the scale draw for it, and
        // need no smoothing.
        let sharp = TextureFilter::Nearest;
        renderer.upscale_filter(sharp).map_err(no_renderer)?;
        renderer.downscale_filter(sharp).map_err(no_renderer)?;
        let mut headless = Headless {
            renderer,
            screens: Vec::new(),
            off: false,
        };
        let mut displays = options.displays.clone();
        crate::options::arrange(&mut displays);
        for display in &displays {
            crate::options::check_display(display).map_err(|why| BackendError::Display {
                name: display.name.clone(),
                why,
            })?;
        }
        headless.set_displays(state, displays)?;
        Ok(headless)
    }

    /// A display's picture is no more the compositor's own memory than a window's is an app's.
    fn sheet(size: Size<i32, Buffer>) -> Result<SharedPicture, BackendError> {
        SharedPicture::new("doma-display", (size.w, size.h))
            .map(|(picture, _)| picture)
            .map_err(|error| {
                BackendError::Draw(format!(
                    "There is no memory for a display of {} × {} pixels: {error}",
                    size.w, size.h
                ))
            })
    }

    /// What is on a display right now, as the panel shows it: turned, if the display is, and with the pointer. Not drawn again,
    /// so it also shows what was forgotten. One that is switched off is black.
    pub fn panel(&mut self, name: &str) -> Result<Picture, PictureError> {
        let screen = self
            .screens
            .iter_mut()
            .find(|screen| screen.output.name() == name)
            .ok_or_else(|| PictureError::NoDisplay(name.into()))?;
        let framebuffer = self
            .renderer
            .bind(&mut screen.picture.image)
            .map_err(|error| PictureError::Draw(error.to_string()))?;
        let mut picture = picture::copy(&mut self.renderer, &framebuffer, screen.size)?;
        if self.off {
            for pixel in picture.pixels.as_chunks_mut::<4>().0 {
                *pixel = [0, 0, 0, 255];
            }
        }
        Ok(picture)
    }
}

fn buffer_size(display: &Display) -> Size<i32, Buffer> {
    (display.width as i32, display.height as i32).into()
}

impl Backend for Headless {
    fn name(&self) -> &'static str {
        "headless"
    }

    fn draw(&mut self, state: &mut State, output: &Output) -> Result<Drawing, BackendError> {
        let screen = self
            .screens
            .iter_mut()
            .find(|screen| screen.output == *output)
            .ok_or_else(|| BackendError::Gone(output.name()))?;
        let elements: Vec<Element<PixmanRenderer>> =
            state.elements(&mut self.renderer, &View::of(output));
        let steady = &mut screen.tracker.steady;
        let elements = steady.place(elements, output, Pointer::InPicture);
        let failed = |error: String| BackendError::Draw(error);
        let mut framebuffer = self
            .renderer
            .bind(&mut screen.picture.image)
            .map_err(|error| failed(error.to_string()))?;
        // There is only one picture, so it always holds the last one.
        let age = usize::from(std::mem::replace(&mut screen.drawn, false));
        let result = screen
            .tracker
            .damage
            .render_output(
                &mut self.renderer,
                &mut framebuffer,
                age,
                &elements,
                state.backdrop(),
            )
            .map_err(|error| failed(error.to_string()))?;
        screen.drawn = true;
        Ok(Drawing {
            damaged: result.damage.map(|damage| {
                damage
                    .iter()
                    .map(|rect| rect.size.w as u64 * rect.size.h as u64)
                    .sum()
            }),
            states: result.states,
        })
    }

    fn picture(&mut self, state: &mut State, view: &View) -> Result<Picture, PictureError> {
        picture::take::<_, Image>(state, &mut self.renderer, view)
    }

    fn switch(&mut self, _: &mut State, on: bool) {
        self.off = !on;
    }

    fn set_displays(
        &mut self,
        state: &mut State,
        displays: Vec<Display>,
    ) -> Result<(), BackendError> {
        // First everything that can fail.
        let mut pictures = Vec::with_capacity(displays.len());
        for display in &displays {
            let size = buffer_size(display);
            let fits = self
                .screens
                .iter()
                .any(|screen| screen.output.name() == display.name && screen.size == size);
            pictures.push(match fits {
                true => None,
                false => Some(Self::sheet(size)?),
            });
        }

        let gone: Vec<Output> = self
            .screens
            .extract_if(.., |screen| {
                !displays
                    .iter()
                    .any(|display| display.name == screen.output.name())
            })
            .map(|screen| screen.output)
            .collect();
        for (display, picture) in displays.iter().zip(pictures) {
            let known = self
                .screens
                .iter_mut()
                .find(|screen| screen.output.name() == display.name);
            match (known, picture) {
                (Some(screen), picture) => {
                    let before = crate::displays::describe(&screen.output);
                    if let Some(picture) = picture {
                        screen.picture = picture;
                        screen.size = buffer_size(display);
                        screen.drawn = false;
                    }
                    if before != *display {
                        configure(&screen.output, display);
                        state.display_changed(&screen.output);
                    }
                }
                (None, Some(picture)) => {
                    let output = Output::new(
                        display.name.clone(),
                        PhysicalProperties {
                            size: (0, 0).into(),
                            subpixel: Subpixel::Unknown,
                            make: "Doma".into(),
                            model: "Virtual display".into(),
                            serial_number: display.name.clone(),
                        },
                    );
                    configure(&output, display);
                    if let Some(mode) = output.current_mode() {
                        output.set_preferred(mode);
                    }
                    self.screens.push(Screen {
                        tracker: Tracker::of(&output),
                        output: output.clone(),
                        picture,
                        size: buffer_size(display),
                        drawn: false,
                    });
                    state.add_display(output);
                }
                (None, None) => {}
            }
        }
        // Last, so that windows find the new displays when an old one goes.
        for output in gone {
            state.remove_display(&output);
        }
        Ok(())
    }
}
