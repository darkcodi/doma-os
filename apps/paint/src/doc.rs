//! The picture with what is selected in it, and the way back.

use std::{collections::VecDeque, sync::Arc};

use kurbo::{BezPath, Point};

use crate::{
    image::{Flat, Image, Pixel, over},
    raster::cover,
};

/// So much memory may be used to take things back, beside the picture itself. The oldest steps go first.
const MOST_BYTES: usize = 256 << 20;
const MOST_STEPS: usize = 500;

/// A part of the picture. As soon as it is moved, it is taken out of the picture and lies above it.
#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// Which pixels belong to it, if it isn't a whole box.
    shape: Option<Arc<Vec<bool>>>,
    /// What was taken out, as it was, and in the size that it has now.
    lifted: Option<(Arc<Flat>, Arc<Flat>)>,
}

impl Selection {
    pub fn is_lifted(&self) -> bool {
        self.lifted.is_some()
    }

    /// What was taken out, in the size that it has now.
    pub fn lifted(&self) -> Option<&Arc<Flat>> {
        self.lifted.as_ref().map(|(_, shown)| shown)
    }

    pub fn frame(&self) -> [f64; 4] {
        [self.x, self.y, self.x + self.width, self.y + self.height].map(f64::from)
    }

    /// Something from outside, such as from the clipboard.
    pub fn above(flat: Flat, x: i32, y: i32) -> Selection {
        let flat = Arc::new(flat);
        Selection {
            x,
            y,
            width: flat.width,
            height: flat.height,
            shape: None,
            lifted: Some((flat.clone(), flat)),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct State {
    image: Image,
    selection: Option<Selection>,
    /// Another number for each state that somebody could save.
    id: u64,
}

#[derive(Debug)]
pub struct Document {
    now: State,
    /// With how much memory each of them needs that the next one doesn't.
    before: VecDeque<(State, usize)>,
    after: Vec<State>,
    last_id: u64,
    saved: u64,
}

impl Document {
    pub fn new(image: Image) -> Document {
        Document {
            now: State {
                image,
                selection: None,
                id: 0,
            },
            before: VecDeque::new(),
            after: Vec::new(),
            last_id: 0,
            saved: 0,
        }
    }

    pub fn image(&self) -> &Image {
        &self.now.image
    }

    /// To draw on, after [`step`](Document::step).
    pub fn image_mut(&mut self) -> &mut Image {
        &mut self.now.image
    }

    pub fn selection(&self) -> Option<&Selection> {
        self.now.selection.as_ref()
    }

    /// The picture as it shows and as it is saved: with what lies above it. `without` is the color that is see-through there.
    pub fn whole(&self, without: Option<Pixel>) -> Image {
        let mut image = self.now.image.clone();
        if let Some(selection) = &self.now.selection
            && let Some((_, flat)) = &selection.lifted
        {
            image.lay(flat, selection.x, selection.y, without);
        }
        image
    }

    /// Remembers how everything is. The next change can be taken back to here.
    pub fn step(&mut self) {
        self.after.clear();
        // Only now it is known what has changed since the step before.
        if let Some((before, bytes)) = self.before.back_mut() {
            *bytes = own_bytes(before, &self.now);
        }
        self.before.push_back((self.now.clone(), 0));
        self.last_id += 1;
        self.now.id = self.last_id;
        let mut all: usize = self.before.iter().map(|(_, bytes)| bytes).sum();
        while self.before.len() > 1 && (all > MOST_BYTES || self.before.len() > MOST_STEPS) {
            all -= self.before.pop_front().map_or(0, |(_, bytes)| bytes);
        }
    }

    /// Takes the last step back as if it had never been.
    pub fn forget_step(&mut self) {
        if let Some((state, _)) = self.before.pop_back() {
            self.now = state;
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.before.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.after.is_empty()
    }

    pub fn undo(&mut self) {
        if let Some((state, _)) = self.before.pop_back() {
            self.after.push(std::mem::replace(&mut self.now, state));
        }
    }

    pub fn redo(&mut self) {
        if let Some(state) = self.after.pop() {
            let bytes = own_bytes(&self.now, &state);
            let before = std::mem::replace(&mut self.now, state);
            self.before.push_back((before, bytes));
        }
    }

    pub fn is_changed(&self) -> bool {
        self.now.id != self.saved
    }

    /// Nothing was ever done here.
    pub fn is_untouched(&self) -> bool {
        self.now.id == 0 && self.saved == 0
    }

    /// The number of what is here now, to say later that exactly this was saved.
    pub fn id(&self) -> u64 {
        self.now.id
    }

    pub fn is_saved(&mut self, id: u64) {
        self.saved = id;
    }

    /// It comes from a draft, so no file has it.
    pub fn was_never_saved(&mut self) {
        self.saved = u64::MAX;
    }

    /// Selects a box, as far as it is on the picture.
    pub fn select(&mut self, x0: i32, y0: i32, x1: i32, y1: i32) {
        let image = &self.now.image;
        let (left, top) = (x0.min(x1).max(0), y0.min(y1).max(0));
        let (right, bottom) = (
            x0.max(x1).min(image.width()),
            y0.max(y1).min(image.height()),
        );
        self.now.selection = (left < right && top < bottom).then_some(Selection {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
            shape: None,
            lifted: None,
        });
    }

    pub fn select_all(&mut self) {
        self.select(0, 0, i32::MAX, i32::MAX);
    }

    /// Selects what this line goes around.
    pub fn select_within(&mut self, way: &[Point]) {
        let mut path = BezPath::new();
        for (at, place) in way.iter().enumerate() {
            match at {
                0 => path.move_to(*place),
                _ => path.line_to(*place),
            }
        }
        path.close_path();
        let size = (self.now.image.width(), self.now.image.height());
        let mut rows = Vec::new();
        cover(&path, size, |y, from, to, part| {
            if part >= 128 {
                rows.push((y, from, to));
            }
        });
        let left = rows.iter().map(|(_, from, _)| *from).min();
        let right = rows.iter().map(|(.., to)| *to).max();
        let (Some(x), Some(right), Some((y, ..)), Some((last, ..))) =
            (left, right, rows.first().copied(), rows.last().copied())
        else {
            self.now.selection = None;
            return;
        };
        let (width, height) = (right - x, last + 1 - y);
        let mut shape = vec![false; (width * height) as usize];
        for (row, from, to) in rows {
            let start = (row - y) * width - x;
            shape[(start + from) as usize..(start + to) as usize].fill(true);
        }
        self.now.selection = Some(Selection {
            x,
            y,
            width,
            height,
            shape: Some(Arc::new(shape)),
            lifted: None,
        });
    }

    /// What is selected. Pixels that don't belong to it are see-through.
    pub fn selected(&self) -> Option<Flat> {
        let selection = self.now.selection.as_ref()?;
        if let Some((_, flat)) = &selection.lifted {
            return Some(Flat::clone(flat));
        }
        let Selection {
            x,
            y,
            width,
            height,
            ..
        } = *selection;
        let mut flat = self.now.image.flat(x, y, width, height);
        if let Some(shape) = &selection.shape {
            for (pixel, inside) in flat.pixels.iter_mut().zip(shape.iter()) {
                if !inside {
                    *pixel = [0; 4];
                }
            }
        }
        Some(flat)
    }

    /// Takes what is selected out of the picture, and leaves `color` there. With `copy`, the picture stays as it is. Call
    /// [`step`](Document::step) before.
    pub fn lift(&mut self, color: Pixel, copy: bool) {
        if let Some(own) = &self.now.selection
            && own.is_lifted()
        {
            if copy {
                let own = own.clone();
                self.lay(&own, None);
            }
            return;
        }
        let Some(flat) = self.selected() else { return };
        if !copy {
            self.empty(color);
        }
        if let Some(selection) = &mut self.now.selection {
            let flat = Arc::new(flat);
            selection.lifted = Some((flat.clone(), flat));
            selection.shape = None;
        }
    }

    /// Fills the place of what is selected.
    fn empty(&mut self, color: Pixel) {
        let Some(selection) = &self.now.selection else {
            return;
        };
        let Selection { x, y, width, .. } = *selection;
        for row in 0..selection.height {
            let shape = selection.shape.as_ref();
            self.now.image.row(y + row, x, x + width, |at, pixels| {
                let from = (row * width + at - x) as usize;
                for (pixel, at) in pixels.iter_mut().zip(from..) {
                    if shape.is_none_or(|shape| shape[at]) {
                        *pixel = color;
                    }
                }
            });
        }
    }

    fn lay(&mut self, selection: &Selection, without: Option<Pixel>) {
        if let Some((_, flat)) = &selection.lifted {
            self.now.image.lay(flat, selection.x, selection.y, without);
        }
    }

    /// Puts what was taken out down again where it is now. Nothing is selected any more. What shows stays the same, so this is
    /// no step of its own.
    pub fn settle(&mut self, without: Option<Pixel>) {
        if let Some(selection) = self.now.selection.take() {
            self.lay(&selection, without);
        }
    }

    /// Puts something above the picture. Call [`step`](Document::step) before.
    pub fn put_above(&mut self, selection: Selection) {
        self.now.selection = Some(selection);
    }

    pub fn move_to(&mut self, x: i32, y: i32) {
        if let Some(selection) = &mut self.now.selection {
            (selection.x, selection.y) = (x, y);
        }
    }

    /// Gives what was taken out another place and size.
    pub fn stretch_to(&mut self, x: i32, y: i32, width: i32, height: i32) {
        if let Some(selection) = &mut self.now.selection
            && let Some((own, shown)) = &mut selection.lifted
        {
            (selection.x, selection.y) = (x, y);
            if (selection.width, selection.height) != (width, height) {
                (selection.width, selection.height) = (width, height);
                *shown = Arc::new(own.stretched(width, height));
            }
        }
    }

    /// Changes what is selected, or the whole picture if nothing is. Makes the step by itself.
    pub fn change(&mut self, color: Pixel, change: impl Fn(&Flat) -> Flat) {
        self.step();
        if self.now.selection.is_none() {
            self.now.image = Image::from_flat(&change(&self.now.image.all()));
            return;
        }
        self.lift(color, false);
        if let Some(selection) = &mut self.now.selection
            && let Some((_, shown)) = &selection.lifted
        {
            let flat = Arc::new(change(shown));
            // Its middle stays where it is.
            selection.x += (selection.width - flat.width) / 2;
            selection.y += (selection.height - flat.height) / 2;
            (selection.width, selection.height) = (flat.width, flat.height);
            selection.lifted = Some((flat.clone(), flat));
        }
    }

    /// Removes what is selected.
    pub fn clear_selected(&mut self, color: Pixel) {
        let Some(selection) = &self.now.selection else {
            return;
        };
        let is_lifted = selection.is_lifted();
        self.step();
        if !is_lifted {
            self.empty(color);
        }
        self.now.selection = None;
    }

    /// Only what is selected stays. Places in its box that aren't selected get this color.
    pub fn crop(&mut self, color: Pixel, without: Option<Pixel>) {
        let Some(selection) = &self.now.selection else {
            return;
        };
        let image = if selection.is_lifted() {
            // What lies above the picture may reach out of it, and all of it stays.
            let Selection {
                x,
                y,
                width,
                height,
                ..
            } = *selection;
            Image::from_flat(&self.whole(without).flat(x, y, width, height))
        } else {
            let mut flat = self.selected().expect("something is selected");
            if let Some(shape) = &selection.shape {
                for (pixel, inside) in flat.pixels.iter_mut().zip(shape.iter()) {
                    if !inside {
                        *pixel = color;
                    }
                }
            }
            Image::from_flat(&flat)
        };
        self.step();
        self.now.image = image;
        self.now.selection = None;
    }

    pub fn replace(&mut self, image: Image) {
        self.step();
        self.now.image = image;
        self.now.selection = None;
    }

    pub fn resize(&mut self, width: i32, height: i32, color: Pixel) {
        self.step();
        self.now.image = self.now.image.resized(width, height, color);
    }
}

fn own_bytes(state: &State, other: &State) -> usize {
    let lifted = |state: &State| {
        let selection = state.selection.as_ref()?;
        let (own, _) = selection.lifted.as_ref()?;
        Some(own.clone())
    };
    let flat = match (lifted(state), lifted(other)) {
        (Some(a), Some(b)) if Arc::ptr_eq(&a, &b) => 0,
        (Some(a), _) => a.pixels.len() * 4,
        _ => 0,
    };
    state.image.own_bytes(&other.image) + flat
}

/// The opposite of each color.
pub fn inverted(flat: &Flat) -> Flat {
    let one = |[r, g, b, a]: &Pixel| match a {
        0 => [0; 4],
        _ => [255 - r, 255 - g, 255 - b, *a],
    };
    Flat {
        pixels: flat.pixels.iter().map(one).collect(),
        ..*flat
    }
}

/// Nothing shines through any more: this color is behind it.
pub fn on_ground(flat: &mut Flat, color: Pixel) {
    for pixel in &mut flat.pixels {
        if pixel[3] < 255 {
            *pixel = over(color, *pixel, 255);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Pixel = [255, 0, 0, 255];
    const BLUE: Pixel = [0, 0, 255, 255];
    const WHITE: Pixel = [255; 4];

    /// White, with a red box from 10 to 20.
    fn boxed() -> Document {
        let mut image = Image::plain(100, 80, WHITE);
        image.fill(10, 10, 10, 10, RED);
        Document::new(image)
    }

    #[test]
    fn everything_can_be_taken_back_and_done_again() {
        let mut doc = boxed();
        let mut seen = vec![doc.image().clone()];
        for at in 0..50 {
            doc.step();
            doc.image_mut().set(at, 40, BLUE);
            seen.push(doc.image().clone());
        }
        assert!(doc.is_changed());
        for image in seen.iter().rev().skip(1) {
            doc.undo();
            assert_eq!(doc.image(), image);
        }
        assert!(!doc.can_undo() && !doc.is_changed());
        for image in &seen[1..] {
            doc.redo();
            assert_eq!(doc.image(), image);
        }
        doc.undo();
        doc.step();
        assert!(!doc.can_redo(), "another way was taken");
    }

    #[test]
    fn a_saved_picture_is_changed_after_one_step_back() {
        let mut doc = boxed();
        doc.step();
        doc.image_mut().set(1, 1, RED);
        doc.is_saved(doc.id());
        assert!(!doc.is_changed());
        doc.undo();
        assert!(doc.is_changed());
        doc.redo();
        assert!(!doc.is_changed());
    }

    #[test]
    fn the_memory_for_steps_has_a_limit() {
        let mut doc = Document::new(Image::plain(4000, 3000, WHITE));
        for at in 0..12u8 {
            doc.step();
            doc.image_mut().fill(0, 0, 4000, 3000, [at, 0, 0, 255]);
        }
        // Each of them has 48 MB.
        assert!((4..=6).contains(&doc.before.len()), "{}", doc.before.len());
        doc.undo();
        assert_eq!(doc.image().get(0, 0), Some([10, 0, 0, 255]));
    }

    #[test]
    fn what_is_selected_moves_and_leaves_the_background() {
        let mut doc = boxed();
        doc.select(8, 8, 22, 22);
        doc.step();
        doc.lift(BLUE, false);
        doc.move_to(50, 50);
        assert_eq!(doc.image().get(12, 12), Some(BLUE));
        assert_eq!(doc.whole(None).get(54, 54), Some(RED));
        assert_eq!(doc.whole(None).get(50, 50), Some(WHITE));
        let shown = doc.whole(None).all();
        doc.settle(None);
        assert_eq!(doc.image().all(), shown);
        doc.undo();
        assert_eq!(doc.image().all(), boxed().image().all());
    }

    #[test]
    fn the_background_color_can_be_see_through() {
        let mut doc = boxed();
        doc.image_mut().fill(50, 50, 20, 20, BLUE);
        doc.select(5, 5, 25, 25);
        doc.step();
        doc.lift(WHITE, true);
        doc.move_to(48, 48);
        assert_eq!(
            doc.image().get(12, 12),
            Some(RED),
            "a copy leaves everything there"
        );
        assert_eq!(doc.whole(Some(WHITE)).get(51, 51), Some(BLUE));
        assert_eq!(doc.whole(None).get(51, 51), Some(WHITE));
        assert_eq!(doc.whole(Some(WHITE)).get(55, 55), Some(RED));
    }

    #[test]
    fn cropping_leaves_exactly_what_is_selected() {
        let mut doc = boxed();
        doc.select(25, 19, 9, 9);
        doc.crop(BLUE, None);
        assert_eq!((doc.image().width(), doc.image().height()), (16, 10));
        assert_eq!(doc.image().get(0, 0), Some(WHITE));
        assert_eq!(doc.image().get(1, 1), Some(RED));
        // In a triangle, only the pixels in it stay.
        let mut doc = boxed();
        doc.select_within(&[
            Point::new(10.0, 10.0),
            Point::new(20.0, 10.0),
            Point::new(10.0, 20.0),
        ]);
        assert_eq!(doc.selection().unwrap().frame(), [10.0, 10.0, 20.0, 20.0]);
        doc.crop(BLUE, None);
        assert_eq!(doc.image().get(1, 1), Some(RED));
        assert_eq!(doc.image().get(8, 8), Some(BLUE));
    }

    #[test]
    fn turning_a_part_turns_only_that() {
        let mut doc = boxed();
        doc.select(10, 10, 30, 20);
        doc.change(WHITE, |flat| flat.turned(crate::image::Turn::Across));
        assert_eq!(doc.whole(None).get(12, 12), Some(WHITE));
        assert_eq!(doc.whole(None).get(28, 12), Some(RED));
        doc.change(WHITE, inverted);
        assert_eq!(doc.whole(None).get(28, 12), Some([0, 255, 255, 255]));
        assert_eq!(doc.whole(None).get(50, 50), Some(WHITE));
    }
}
