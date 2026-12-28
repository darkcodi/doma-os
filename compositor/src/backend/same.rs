//! The picture of one display on another one, for [`Projection::Duplicate`].
//!
//! There is one desktop, one display that it is on, and others that show what that one shows. Programs know nothing of the others,
//! so there is one taskbar, one lock screen, and one picture for whoever shares the screen. [`State::displays_are`] is where the
//! compositor hears of them.
//!
//! | The other display has | What it shows |
//! | --- | --- |
//! | As many pixels | The same list of windows, drawn once more. So it can have the pointer in a plane of its own, and a film without drawing it at all |
//! | More, fewer, or another shape | A [`Sheet`]: the picture of the first display, as large as it is there, then made to fit, with black beside it |
//!
//! It has its own refresh rate, and draws when the first display has something new and not otherwise.
//!
//! [`Projection::Duplicate`]: doma_profile::Projection::Duplicate
//! [`State::displays_are`]: crate::state::State::displays_are

use smithay::{
    backend::renderer::{
        Bind, Color32F, ImportAll, ImportMem, Renderer, RendererSuper, TextureFilter,
        damage::OutputDamageTracker,
        element::{Id, Kind, texture::TextureRenderElement},
        utils::DamageBag,
    },
    output::Output,
    utils::{Buffer, Logical, Physical, Rectangle, Size, Transform},
};

use super::BackendError;
use crate::{
    displays::geometry,
    scene::{Element, Exact, View},
    state::State,
    steady::{Pointer, Steady, Tracker},
};

/// How far a pixel reaches when the picture is made larger or smaller.
const BLUR: i32 = 2;

/// Beside a picture of another shape.
pub(super) const BESIDE: Color32F = Color32F::BLACK;

/// The pixels of a display, as somebody in front of it counts them.
fn pixels(output: &Output) -> Size<i32, Physical> {
    let mode = output.current_mode().map(|mode| mode.size);
    let size = mode.unwrap_or_default();
    output.current_transform().transform_size(size)
}

/// Where the picture of `first` goes on another display. `None` if both have the same pixels, so that nothing has to fit.
pub(super) fn place(first: &Output, output: &Output) -> Option<Rectangle<i32, Physical>> {
    let (from, to) = (pixels(first), pixels(output));
    (from != to && !from.is_empty() && !to.is_empty()).then(|| fit(from, to))
}

/// What a finger or a pen on the whole glass of a display reaches of the desktop. Beside the picture, that is beside the display.
pub(super) fn reach(first: &Output, output: &Output) -> Rectangle<i32, Logical> {
    let desktop = geometry(first);
    let Some(place) = place(first, output) else {
        return desktop;
    };
    let glass = pixels(output);
    let each = f64::from(desktop.size.w) / f64::from(place.size.w);
    let long = |pixels: i32| (f64::from(pixels) * each).round() as i32;
    let corner = (
        desktop.loc.x - long(place.loc.x),
        desktop.loc.y - long(place.loc.y),
    );
    Rectangle::new(corner.into(), (long(glass.w), long(glass.h)).into())
}

/// As large as possible, in the middle.
fn fit(from: Size<i32, Physical>, to: Size<i32, Physical>) -> Rectangle<i32, Physical> {
    let factor = (f64::from(to.w) / f64::from(from.w)).min(f64::from(to.h) / f64::from(from.h));
    let along = |length: i32, most: i32| {
        ((f64::from(length) * factor).round() as i32).clamp(1, most.max(1))
    };
    let size = Size::from((along(from.w, to.w), along(from.h, to.h)));
    let corner = ((to.w - size.w) / 2, (to.h - size.h) / 2);
    Rectangle::new(corner.into(), size)
}

/// The picture of a display before it is made to fit another one.
pub(super) struct Sheet<P> {
    pub paper: P,
    size: Size<i32, Physical>,
    scale: f64,
    tracker: Tracker,
    /// It holds the last picture.
    drawn: bool,
    id: Id,
    damage: DamageBag<i32, Buffer>,
}

impl<P> Sheet<P> {
    /// The one that is there, if it is as large as the display is now. Otherwise a new one.
    pub fn of<'a>(
        old: &'a mut Option<Self>,
        first: &Output,
        new: impl FnOnce(Size<i32, Buffer>) -> Result<P, BackendError>,
    ) -> Result<&'a mut Self, BackendError> {
        let size = pixels(first);
        let scale = first.current_scale().fractional_scale();
        if old
            .as_ref()
            .is_some_and(|old| (old.size, old.scale) != (size, scale))
        {
            *old = None;
        }
        Ok(match old {
            Some(sheet) => sheet,
            none => none.insert(Sheet {
                paper: new((size.w, size.h).into())?,
                size,
                scale,
                tracker: Tracker {
                    damage: OutputDamageTracker::new(size, scale, Transform::Normal),
                    steady: Steady::default(),
                },
                drawn: false,
                id: Id::new(),
                damage: DamageBag::new(4),
            }),
        })
    }

    /// Draws what is new on the first display. `target` is where the renderer draws in the paper.
    pub fn draw<R, T>(
        &mut self,
        state: &mut State,
        renderer: &mut R,
        first: &Output,
        target: impl FnOnce(&mut P) -> &mut T,
    ) -> Result<(), BackendError>
    where
        R: Renderer + ImportAll + ImportMem + Bind<T>,
        <R as RendererSuper>::TextureId: Clone + Send + 'static,
    {
        let failed = |error: String| BackendError::Draw(error);
        let elements: Vec<Element<R>> = state.elements(renderer, &View::of(first));
        let elements = self
            .tracker
            .steady
            .place(elements, first, Pointer::InPicture);
        let mut framebuffer = renderer
            .bind(target(&mut self.paper))
            .map_err(|error| failed(error.to_string()))?;
        let age = usize::from(std::mem::take(&mut self.drawn));
        let result = self
            .tracker
            .damage
            .render_output(renderer, &mut framebuffer, age, &elements, state.backdrop())
            .map_err(|error| failed(error.to_string()))?;
        renderer
            .wait(&result.sync)
            .map_err(|error| failed(error.to_string()))?;
        self.drawn = true;
        let whole = Rectangle::from_size(Size::from((self.size.w, self.size.h)));
        let changed = result.damage.into_iter().flatten().filter_map(|part| {
            let corner = (part.loc.x - BLUR, part.loc.y - BLUR);
            let size = (part.size.w + 2 * BLUR, part.size.h + 2 * BLUR);
            Rectangle::new(corner.into(), size.into()).intersection(whole)
        });
        let changed: Vec<Rectangle<i32, Buffer>> = changed.collect();
        if !changed.is_empty() {
            self.damage.add(changed);
        }
        Ok(())
    }

    /// What to draw on the other display. `texture` has the paper in it.
    pub fn element<R>(
        &self,
        renderer: &R,
        texture: R::TextureId,
        place: Rectangle<i32, Physical>,
    ) -> Element<R>
    where
        R: Renderer + ImportAll + ImportMem,
        <R as RendererSuper>::TextureId: Clone + Send + 'static,
    {
        let pixels = Size::<i32, Logical>::from((self.size.w, self.size.h));
        let whole = Rectangle::from_size((self.size.w, self.size.h).into());
        let element = TextureRenderElement::from_texture_with_damage(
            self.id.clone(),
            renderer.context_id(),
            place.loc.to_f64(),
            texture,
            1,
            Transform::Normal,
            None,
            Some(Rectangle::from_size(pixels.to_f64())),
            Some((place.size.w, place.size.h).into()),
            Some(vec![whole]),
            self.damage.snapshot(),
            Kind::Unspecified,
        );
        Element::Sheet(Exact::new(element, self.id.clone()))
    }

    /// One pixel becomes two or three whole ones, or it has to be smoothed.
    pub fn filter(&self, place: Rectangle<i32, Physical>) -> TextureFilter {
        let whole = |to: i32, from: i32| to % from.max(1) == 0;
        match whole(place.size.w, self.size.w) && whole(place.size.h, self.size.h) {
            true => TextureFilter::Nearest,
            false => TextureFilter::Linear,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_as_large_as_it_can_be_and_in_the_middle() {
        for (from, to, place) in [
            // A projector with another shape has black above and below, and a wide display beside it.
            ((1920, 1080), (1024, 768), (0, 96, 1024, 576)),
            ((1920, 1080), (5120, 2160), (640, 0, 3840, 2160)),
            ((1920, 1080), (3840, 2160), (0, 0, 3840, 2160)),
            ((1080, 1920), (1920, 1080), (656, 0, 608, 1080)),
            ((3000, 2000), (1, 1), (0, 0, 1, 1)),
        ] {
            let (x, y, w, h) = place;
            let place = Rectangle::new((x, y).into(), (w, h).into());
            assert_eq!(fit(from.into(), to.into()), place, "{from:?} on {to:?}");
        }
    }
}
