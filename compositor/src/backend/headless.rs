//! Displays that exist only in memory, drawn by the processor. For virtual screens, tests and agents.
//!
//! It needs no graphics card, no session and no device, and opens nothing. There can be any number of displays, and they can
//! come, go, turn and change their scale at any time, which is how hotplug is tested.
//!
//! There is one picture per display, and only what changed is drawn into it again.

use std::collections::BTreeMap;

use doma_desktop::Screen as Described;
use doma_profile::Projection;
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

use super::{
    Backend, BackendError, Drawing,
    drm::layout::{Mode, Placed, Plugged, Wish},
    memory::SharedPicture,
    pretended,
    same::{self, Sheet},
};
use crate::{
    displays::configure,
    options::Options,
    picture::{self, Picture, PictureError},
    scene::{Element, View},
    state::State,
    steady::{Pointer, Tracker},
};

type Image = pixman::Image<'static, 'static>;

// Smoothing takes colors from the pixels around. What was drawn bit by bit would then differ a little from what is
// drawn at once, and the edges of a window would let through what is behind. Apps that know the scale draw for it, and
// need no smoothing.
const SHARP: TextureFilter = TextureFilter::Nearest;

struct Screen {
    output: Output,
    picture: SharedPicture,
    size: Size<i32, Buffer>,
    tracker: Tracker,
    /// It holds the picture before this one.
    drawn: bool,
    /// The picture of the display that it shows the same as, if that has other pixels.
    sheet: Option<Sheet<SharedPicture>>,
}

pub struct Headless {
    renderer: PixmanRenderer,
    screens: Vec<Screen>,
    /// All displays, also those that are off, as they were plugged in.
    plugged: Vec<Display>,
    wish: Wish,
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
        let renderer = PixmanRenderer::new().map_err(no_renderer)?;
        let mut headless = Headless {
            renderer,
            screens: Vec::new(),
            plugged: Vec::new(),
            wish: Wish::default(),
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
        headless.plug(state, displays)?;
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
        let failed = |error: String| BackendError::Draw(error);
        let first = state.displays.shown_on(output);
        let place = same::place(&first, output);
        let mut behind = state.backdrop();
        let mut filter = SHARP;
        let elements: Vec<Element<PixmanRenderer>> = match place {
            _ if first != *output && (state.is_covered() || state.greeter) => Vec::new(),
            None => state.elements(&mut self.renderer, &View::of(&first)),
            Some(place) => {
                let sheet = Sheet::of(&mut screen.sheet, &first, Self::sheet)?;
                sheet.draw(state, &mut self.renderer, &first, |paper| &mut paper.image)?;
                let texture = sheet.paper.texture();
                let texture =
                    texture.ok_or_else(|| failed("There is no memory for a picture.".into()))?;
                (behind, filter) = (same::BESIDE, sheet.filter(place));
                vec![sheet.element(&self.renderer, texture, place)]
            }
        };
        smooth(&mut self.renderer, filter)?;
        let steady = &mut screen.tracker.steady;
        let elements = steady.place(elements, output, Pointer::InPicture);
        let mut framebuffer = self
            .renderer
            .bind(&mut screen.picture.image)
            .map_err(|error| failed(error.to_string()))?;
        // There is only one picture, so it always holds the last one.
        let age = usize::from(std::mem::replace(&mut screen.drawn, false));
        let result = screen
            .tracker
            .damage
            .render_output(&mut self.renderer, &mut framebuffer, age, &elements, behind)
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

    /// Also those that are off, as real ones say it.
    fn screens(&self, _: &State) -> Vec<Described> {
        let now = |display: &Display| {
            let known = self.wish.known(&display.name);
            pretended(known.unwrap_or(display).clone())
        };
        self.plugged.iter().map(now).collect()
    }

    fn switch(&mut self, _: &mut State, on: bool) {
        self.off = !on;
    }

    fn set_displays(
        &mut self,
        state: &mut State,
        displays: Vec<Display>,
    ) -> Result<(), BackendError> {
        for display in &displays {
            if !self.plugged.iter().any(|one| one.name == display.name) {
                self.plugged.push(display.clone());
            }
        }
        let dark = displays.is_empty();
        let plugged = self.plugged(state);
        self.arrange(state, dark, |wish| wish.set(&plugged, false, displays))
    }

    fn plug(&mut self, state: &mut State, displays: Vec<Display>) -> Result<(), BackendError> {
        let before = std::mem::replace(&mut self.plugged, displays.clone());
        let result = self.arrange(state, false, |wish| wish.change(displays, Vec::new(), None));
        if result.is_err() {
            self.plugged = before;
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
        self.arrange(state, false, |wish| wish.change(displays, off, together))
    }

    fn wish(&self) -> Wish {
        self.wish.clone()
    }

    fn restore_displays(
        &mut self,
        state: &mut State,
        displays: Vec<Display>,
        off: Vec<String>,
        before: &Wish,
    ) -> Result<(), BackendError> {
        let plugged = self.plugged(state);
        self.arrange(state, false, |wish| {
            wish.restore(&plugged, displays, off, before);
        })
    }

    fn projection(&self, state: &mut State) -> Option<Projection> {
        self.wish.projection(&self.plugged(state), false)
    }

    fn project(&mut self, state: &mut State, show: Projection) -> Result<(), BackendError> {
        let plugged = self.plugged(state);
        let mut enough = false;
        self.arrange(state, false, |wish| {
            enough = wish.project(&plugged, false, show)
        })?;
        enough.then_some(()).ok_or(BackendError::Alone)
    }
}

impl Headless {
    /// What is plugged in, as real displays say it. Each one can do what it does.
    fn plugged(&self, state: &mut State) -> Vec<Plugged> {
        let each = self.plugged.iter().map(|display| {
            let known = self.wish.known(&display.name);
            let mut modes: Vec<Mode> = Vec::new();
            for shown in [Some(display), known].into_iter().flatten() {
                modes.push(Mode {
                    width: shown.width,
                    height: shown.height,
                    refresh: shown.refresh,
                    preferred: modes.is_empty(),
                    interlaced: false,
                });
            }
            Plugged {
                name: display.name.clone(),
                built_in: display.name.starts_with("eDP"),
                size: (0, 0),
                modes,
            }
        });
        let mut plugged: Vec<Plugged> = each.collect();
        state.displays.in_order(&mut plugged);
        plugged
    }

    /// Makes the displays what somebody wishes for from now on. If that fails, the wish is as before.
    fn arrange(
        &mut self,
        state: &mut State,
        dark: bool,
        wish: impl FnOnce(&mut Wish),
    ) -> Result<(), BackendError> {
        let before = self.wish.clone();
        wish(&mut self.wish);
        let placed = self.wish.resolve_for(
            &self.plugged(state),
            false,
            dark,
            state.displays.main.as_deref(),
        );
        let result = self.show(state, placed);
        if result.is_err() {
            self.wish = before;
        }
        result
    }

    fn show(&mut self, state: &mut State, displays: Vec<Placed>) -> Result<(), BackendError> {
        // First everything that can fail.
        let mut pictures = Vec::with_capacity(displays.len());
        for Placed { display, .. } in &displays {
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

        self.screens.retain(|screen| {
            let name = screen.output.name();
            displays.iter().any(|placed| placed.display.name == name)
        });
        let mut now = Vec::with_capacity(displays.len());
        for (Placed { display, .. }, picture) in displays.iter().zip(pictures) {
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
                    }
                    now.push((screen.output.clone(), before != *display));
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
                        sheet: None,
                    });
                    now.push((output, true));
                }
                (None, None) => {}
            }
        }
        let named = |name: &String| {
            let mut screens = self.screens.iter();
            let screen = screens.find(|screen| screen.output.name() == *name)?;
            Some(screen.output.clone())
        };
        let same_as = displays.iter().map(|placed| placed.same_as.as_ref());
        let now = now.into_iter().zip(same_as);
        let now = now
            .map(|((output, changed), same_as)| (output, same_as.and_then(named), changed))
            .collect();
        state.displays_are(now);
        Ok(())
    }
}

fn smooth(renderer: &mut PixmanRenderer, filter: TextureFilter) -> Result<(), BackendError> {
    renderer
        .upscale_filter(filter)
        .and_then(|()| renderer.downscale_filter(filter))
        .map_err(|error| BackendError::Draw(error.to_string()))
}
