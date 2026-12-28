//! Displays, and where they are.

use super::geometry::{Insets, Point, Rect, Size};

/// One display, as the profile describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    /// Maker, model and serial number, or the connector where a display has none. A window finds its way back by this name,
    /// so no two displays may have the same one. A second one is left out.
    pub name: String,
    /// Where its top left corner is, in logical pixels.
    pub x: i32,
    pub y: i32,
    /// What it shows, in its own pixels and before it is turned.
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    /// Degrees, clockwise: 0, 90, 180 or 270.
    pub rotation: u16,
    /// Room that new and maximized windows keep free along the edges, in logical pixels.
    pub reserved: Insets,
}

impl Display {
    /// A display in the top left corner that isn't scaled or turned.
    pub fn new(name: impl Into<String>, width: u32, height: u32) -> Self {
        Display {
            name: name.into(),
            x: 0,
            y: 0,
            width,
            height,
            scale: 1.0,
            rotation: 0,
            reserved: Insets::default(),
        }
    }

    /// Its size in logical pixels, after turning and scaling.
    pub fn size(&self) -> Size {
        let (width, height) = match self.rotation % 360 {
            90 | 270 => (self.height, self.width),
            _ => (self.width, self.height),
        };
        let scale = if self.scale.is_finite() && self.scale > 0.0 {
            self.scale
        } else {
            1.0
        };
        let side = |pixels: u32| (f64::from(pixels) / scale).round() as i32;
        Size::new(side(width), side(height))
            .limited()
            .max(Size::new(1, 1))
    }

    pub fn area(&self) -> Rect {
        Rect::at(Point::new(self.x, self.y).limited(), self.size())
    }

    /// What is left for windows after [`Display::reserved`].
    pub fn usable(&self) -> Rect {
        let area = self.area();
        let usable = area.shrunk(self.reserved.limited());
        // More reserved than there is: better to ignore that than to have no room for windows.
        if area.covers(usable) { usable } else { area }
    }
}

/// Where a window belongs: a spot on one display, and how large that display was at the time.
///
/// The place on screen is worked out from this whenever the displays change. It is never overwritten by such a change, only by
/// a person or by the app. That is why a window comes back when its display does, or when a new layout is taken back.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Spot {
    pub display: String,
    /// The content's corner, counted from the corner of the display.
    pub offset: Point,
    pub size: Size,
    /// The size of the display.
    pub area: Size,
}

/// From one display to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

/// The displays that are there. While there are none, it keeps the last ones, so that every window still has a place.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Layout {
    /// Never empty. The first one is the main one.
    displays: Vec<Display>,
    pub dark: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Layout {
            displays: vec![Display::new("", 1024, 768)],
            dark: true,
        }
    }
}

impl Layout {
    /// Takes the new list, except that a name counts only once.
    pub fn set(&mut self, displays: Vec<Display>) {
        self.dark = displays.is_empty();
        if self.dark {
            return;
        }
        self.displays.clear();
        for display in displays {
            if self.named(&display.name).is_none() {
                self.displays.push(display);
            }
        }
    }

    pub fn all(&self) -> &[Display] {
        &self.displays
    }

    pub fn main(&self) -> &Display {
        &self.displays[0]
    }

    pub fn named(&self, name: &str) -> Option<&Display> {
        self.displays.iter().find(|display| display.name == name)
    }

    pub fn named_mut(&mut self, name: &str) -> Option<&mut Display> {
        self.displays
            .iter_mut()
            .find(|display| display.name == name)
    }

    /// The display that shows most of it. The nearest one, if none shows any of it.
    pub fn showing(&self, rect: Rect) -> &Display {
        let mut best = self.main();
        for display in &self.displays[1..] {
            let (here, there) = (best.area(), display.area());
            let by_overlap = rect.overlap(there).cmp(&rect.overlap(here));
            let by_distance = distance(rect, here).cmp(&distance(rect, there));
            if by_overlap.then(by_distance).is_gt() {
                best = display;
            }
        }
        best
    }

    /// The display for a spot, and whether it is as it was when the window was put there.
    pub fn find(&self, spot: &Spot) -> (&Display, bool) {
        match self.named(&spot.display) {
            Some(display) => (display, display.size() == spot.area),
            None => (self.main(), false),
        }
    }

    /// The nearest display on this side of another one. One that is straight ahead comes before one that is only beyond a corner.
    /// Each is beside the other, so the opposite side leads back: a wide one above isn't on the right only because it is wider.
    pub fn beside(&self, from: &Display, side: Side) -> Option<&Display> {
        let here = from.area();
        self.displays
            .iter()
            .filter(|display| display.name != from.name)
            .filter_map(|display| {
                let there = display.area();
                let (left, right) = (here.x - there.right(), there.x - here.right());
                let (up, down) = (here.y - there.bottom(), there.y - here.bottom());
                let (across, along) = (left.max(right).max(0), up.max(down).max(0));
                let (ahead, aside, half) = match side {
                    Side::Left => (left, along, there.width.min(here.width) / 2),
                    Side::Right => (right, along, there.width.min(here.width) / 2),
                    Side::Up => (up, across, there.height.min(here.height) / 2),
                    Side::Down => (down, across, there.height.min(here.height) / 2),
                };
                // Rounded sizes can overlap by a pixel.
                (ahead > -half).then_some(((aside, ahead.abs()), display))
            })
            .min_by_key(|(way, _)| *way)
            .map(|(_, display)| display)
    }

    /// The spot of this content on the display that shows most of `outer`.
    pub fn spot(&self, content: Rect, outer: Rect) -> Spot {
        let display = self.showing(outer);
        Spot {
            display: display.name.clone(),
            offset: content.origin().minus(display.area().origin()).limited(),
            size: content.size(),
            area: display.size(),
        }
    }
}

fn distance(a: Rect, b: Rect) -> i64 {
    let x = (b.x - a.right()).max(a.x - b.right()).max(0);
    let y = (b.y - a.bottom()).max(a.y - b.bottom()).max(0);
    i64::from(x) + i64::from(y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_and_scaling_give_the_logical_size() {
        let mut display = Display::new("Dell", 3840, 2160);
        display.scale = 1.5;
        assert_eq!(display.size(), Size::new(2560, 1440));
        display.rotation = 90;
        assert_eq!(display.size(), Size::new(1440, 2560));
        display.rotation = 180;
        assert_eq!(display.size(), Size::new(2560, 1440));
        for broken in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            display.scale = broken;
            assert_eq!(display.size(), Size::new(3840, 2160), "scale {broken}");
        }
        assert_eq!(Display::new("none", 0, 0).size(), Size::new(1, 1));
    }

    #[test]
    fn reserving_more_than_there_is_reserves_nothing() {
        let mut display = Display::new("Dell", 800, 600);
        display.reserved = Insets::new(0, 0, 100, 0);
        assert_eq!(display.usable(), Rect::new(0, 0, 700, 600));
        display.reserved = Insets::new(5000, 0, 5000, 0);
        assert_eq!(display.usable(), display.area());
    }

    #[test]
    fn the_last_layout_stays_while_there_is_no_display() {
        let mut layout = Layout::default();
        assert!(layout.dark);
        layout.set(vec![
            Display::new("a", 800, 600),
            Display::new("a", 1, 1),
            Display::new("b", 640, 480),
        ]);
        assert_eq!(layout.all().len(), 2, "a name counts once");
        layout.set(Vec::new());
        assert!(layout.dark);
        assert_eq!(layout.main().name, "a");
    }

    #[test]
    fn the_display_on_a_side_is_the_one_straight_ahead() {
        let at = |name: &str, x: i32, y: i32, width: u32, height: u32| Display {
            x,
            y,
            ..Display::new(name, width, height)
        };
        let mut layout = Layout::default();
        layout.set(vec![
            at("panel", 0, 0, 1280, 720),
            // One pixel lies on the panel, as after rounding.
            at("dock", 1279, -400, 2560, 1440),
            at("above", 200, -1080, 1000, 1080),
            at("far", 3839, 0, 800, 600),
        ]);
        let beside = |from: &str, side| {
            let from = layout.named(from).unwrap();
            layout.beside(from, side).map(|display| &*display.name)
        };
        assert_eq!(beside("panel", Side::Right), Some("dock"));
        assert_eq!(beside("panel", Side::Up), Some("above"));
        assert_eq!(beside("panel", Side::Left), None);
        assert_eq!(beside("panel", Side::Down), None);
        assert_eq!(beside("dock", Side::Left), Some("panel"));
        assert_eq!(beside("dock", Side::Right), Some("far"));
        assert_eq!(beside("above", Side::Down), Some("panel"));
        assert_eq!(beside("above", Side::Right), Some("dock"));
        // A wide one above starts at the same edge, another one lies above and to the right, and a third one is really there.
        let mut above = Layout::default();
        let panel = at("panel", 0, 0, 1280, 720);
        above.set(vec![panel.clone(), at("wide", 0, -1440, 3440, 1440)]);
        let beside = |layout: &Layout, from: &str, side| {
            let display = layout.beside(layout.named(from).unwrap(), side);
            display.map(|display| display.name.clone())
        };
        assert_eq!(beside(&above, "panel", Side::Right), None);
        assert_eq!(beside(&above, "panel", Side::Up).as_deref(), Some("wide"));
        assert_eq!(beside(&above, "wide", Side::Down).as_deref(), Some("panel"));
        let corner = at("corner", 1000, -1440, 2560, 1440);
        above.set(vec![panel, corner, at("dock", 1280, 0, 1920, 1080)]);
        assert_eq!(
            beside(&above, "panel", Side::Right).as_deref(),
            Some("dock")
        );
        // Two that show the same are beside neither.
        let mut same = Layout::default();
        same.set(vec![at("one", 0, 0, 800, 600), at("two", 0, 0, 800, 600)]);
        for side in [Side::Left, Side::Right, Side::Up, Side::Down] {
            assert!(same.beside(same.main(), side).is_none());
        }
    }

    #[test]
    fn a_window_belongs_to_the_display_that_shows_most_of_it() {
        let mut layout = Layout::default();
        let mut right = Display::new("right", 800, 600);
        right.x = 800;
        layout.set(vec![Display::new("left", 800, 600), right]);
        assert_eq!(layout.showing(Rect::new(700, 0, 201, 100)).name, "right");
        assert_eq!(layout.showing(Rect::new(700, 0, 200, 100)).name, "left");
        assert_eq!(layout.showing(Rect::new(3000, 0, 10, 10)).name, "right");
        assert_eq!(layout.showing(Rect::new(-90, -90, 10, 10)).name, "left");
    }
}
