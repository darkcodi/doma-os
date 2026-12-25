//! Keeps what is far behind in its place in the list while something in front of it comes or goes.
//!
//! Smithay draws a part again when its number in the list has changed, counted from the front. So a pointer that appears, or
//! a menu that opens, would have the wallpaper and every window drawn again: on a display with 5120 × 2160 pixels, that is
//! all 11 million of them for a menu of a few thousand. To prevent that, some numbers in front of everything large stay
//! free. They are taken by dots of one transparent pixel, and there are fewer dots when there is more in front.

use std::collections::HashMap;

use smithay::{
    backend::renderer::{
        ImportAll, ImportMem, Renderer, RendererSuper,
        damage::OutputDamageTracker,
        element::{Element as _, Id, Kind, solid::SolidColorRenderElement},
        utils::CommitCounter,
    },
    output::Output,
    utils::{Physical, Point, Rectangle, Size},
};

use crate::scene::Element;

/// How many numbers are free in front of something large that is drawn anyway. A menu with its submenu, a hint and the
/// pointer need fewer.
const FREE: usize = 8;
/// With more dots than this in front of it, drawing it again is better than keeping its place.
const MOST: usize = 24;
/// Large is what covers one part in this many of the display. Anything smaller is drawn again quickly.
const PART: i64 = 64;

/// What is remembered of the last picture of a display. It belongs to the tracker that compares the pictures.
#[derive(Debug, Default)]
pub struct Steady {
    numbers: HashMap<Id, usize>,
    dots: Vec<Id>,
}

/// Knows what has changed on a display since the last pictures.
#[derive(Debug)]
pub struct Tracker {
    pub damage: OutputDamageTracker,
    pub steady: Steady,
}

impl Tracker {
    pub fn of(output: &Output) -> Self {
        Tracker {
            damage: OutputDamageTracker::from_output(output),
            steady: Steady::default(),
        }
    }
}

/// Where the pointer is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    /// Into the picture, like everything else.
    InPicture,
    /// By the display itself, so it has no number.
    Apart,
}

impl Steady {
    /// Adds the dots to what shows on this display, from front to back.
    pub fn place<R>(
        &mut self,
        elements: Vec<Element<R>>,
        output: &Output,
        pointer: Pointer,
    ) -> Vec<Element<R>>
    where
        R: Renderer + ImportAll + ImportMem,
        <R as RendererSuper>::TextureId: Clone + Send + 'static,
    {
        let Some(mode) = output.current_mode() else {
            return elements;
        };
        let size: Size<i32, Physical> = output.current_transform().transform_size(mode.size);
        let display = Rectangle::from_size(size);
        let large = area(&display) / PART;
        let scale = output.current_scale().fractional_scale().into();

        let mut placed = Vec::with_capacity(elements.len() + MOST);
        let mut numbers = HashMap::with_capacity(self.numbers.len());
        let mut opaque: Vec<Rectangle<i32, Physical>> = Vec::new();
        let (mut number, mut dots) = (0, 0);
        let mut alone = true;
        for element in elements {
            let whole = element.geometry(scale);
            // What can't be seen gets no number.
            let seen = whole.intersection(display).and_then(|part| {
                let parts =
                    Rectangle::subtract_rects_many_in_place(vec![part], opaque.iter().copied());
                parts.into_iter().find(|part| !part.is_empty())
            });
            let is_pointer = element.kind() == Kind::Cursor;
            let Some(seen) = seen.filter(|_| !is_pointer || pointer == Pointer::InPicture) else {
                placed.push(element);
                continue;
            };
            // A window that has a display for itself may go there without being drawn at all. A dot would prevent that.
            if area(&whole) >= large && !(alone && whole.contains_rect(display)) {
                let before = self.numbers.get(element.id()).copied();
                let wanted = before
                    .filter(|before| (number..=number + MOST).contains(before))
                    .unwrap_or(number + FREE);
                while number < wanted {
                    placed.push(Element::Fill(self.dot(dots, seen.loc)));
                    (number, dots) = (number + 1, dots + 1);
                }
            }
            alone &= is_pointer;
            let regions = element.opaque_regions(scale).into_iter();
            opaque.extend(regions.filter_map(|mut region| {
                region.loc += whole.loc;
                region.intersection(display)
            }));
            numbers.insert(element.id().clone(), number);
            number += 1;
            placed.push(element);
        }
        self.numbers = numbers;
        self.dots.truncate(dots);
        placed
    }

    fn dot(&mut self, index: usize, at: Point<i32, Physical>) -> SolidColorRenderElement {
        if self.dots.len() <= index {
            self.dots.push(Id::new());
        }
        SolidColorRenderElement::new(
            self.dots[index].clone(),
            Rectangle::new(at, (1, 1).into()),
            CommitCounter::default(),
            [0.0; 4],
            Kind::Unspecified,
        )
    }
}

fn area(rect: &Rectangle<i32, Physical>) -> i64 {
    i64::from(rect.size.w) * i64::from(rect.size.h)
}
