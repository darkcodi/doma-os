//! The pointer's picture: from a theme, from the app under it, or one of the plain ones that are built in.

use std::{collections::HashMap, time::Duration};

use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    input::pointer::{CursorIcon, CursorImageStatus},
    utils::{Physical, Point, Transform},
};

use crate::options::CursorTheme;

/// One picture of a cursor, in the pixels of the display.
#[derive(Debug, Clone)]
pub struct Image {
    pub picture: MemoryRenderBuffer,
    /// The pixel that points.
    pub hotspot: Point<i32, Physical>,
    delay: Duration,
}

/// What the pointer looks like right now, and all pictures loaded so far.
pub struct Cursor {
    settings: CursorTheme,
    theme: Option<xcursor::CursorTheme>,
    loaded: HashMap<(CursorIcon, u32), Vec<Image>>,
    /// What the app under the pointer asked for.
    pub wanted: CursorImageStatus,
    /// It has to be drawn again.
    pub(crate) changed: bool,
    /// Takes precedence over the app: the tab under the pointer, or a drag.
    pub forced: Option<CursorIcon>,
    /// Hidden until there is a pointer, and while a finger is used instead.
    pub visible: bool,
}

impl Cursor {
    pub fn new(settings: CursorTheme) -> Self {
        Cursor {
            theme: settings.name.as_deref().map(xcursor::CursorTheme::load),
            settings,
            loaded: HashMap::new(),
            wanted: CursorImageStatus::default_named(),
            changed: false,
            forced: None,
            visible: false,
        }
    }

    /// Changes the theme or its size. The next frame shows it.
    pub fn set_theme(&mut self, settings: CursorTheme) {
        if settings != self.settings {
            self.theme = settings.name.as_deref().map(xcursor::CursorTheme::load);
            self.settings = settings;
            self.loaded.clear();
            self.changed = true;
        }
    }

    pub fn theme(&self) -> &CursorTheme {
        &self.settings
    }

    /// What to show, after everything that has a say in it.
    pub fn status(&self) -> CursorImageStatus {
        if !self.visible {
            return CursorImageStatus::Hidden;
        }
        match self.forced {
            Some(icon) => CursorImageStatus::Named(icon),
            None => self.wanted.clone(),
        }
    }

    /// The picture for this moment, and how long it stays if the cursor moves by itself.
    pub fn image(
        &mut self,
        icon: CursorIcon,
        scale: f64,
        now: Duration,
    ) -> (Image, Option<Duration>) {
        let size = (f64::from(self.settings.size) * scale).round().max(1.0) as u32;
        let theme = self.theme.as_ref();
        let images = self.loaded.entry((icon, size)).or_insert_with(|| {
            theme
                .and_then(|theme| load(theme, icon, size))
                .unwrap_or_else(|| vec![drawn(icon, size)])
        });
        let (index, rest) = moment(images.iter().map(|image| image.delay), now);
        (images[index].clone(), rest)
    }
}

/// Which picture of an animation shows at this time, and for how long. `None` if it never changes.
fn moment(
    delays: impl ExactSizeIterator<Item = Duration> + Clone,
    now: Duration,
) -> (usize, Option<Duration>) {
    let total: Duration = delays.clone().sum();
    if delays.len() < 2 || total.is_zero() {
        return (0, None);
    }
    let mut left = Duration::from_nanos((now.as_nanos() % total.as_nanos()) as u64);
    for (index, delay) in delays.enumerate() {
        if left < delay {
            return (index, Some(delay - left));
        }
        left -= delay;
    }
    (0, None)
}

fn load(theme: &xcursor::CursorTheme, icon: CursorIcon, size: u32) -> Option<Vec<Image>> {
    let path = std::iter::once(icon.name())
        .chain(icon.alt_names().iter().copied())
        .chain(["default", "left_ptr"])
        .find_map(|name| theme.load_icon(name))?;
    let content = std::fs::read(&path)
        .inspect_err(|error| tracing::warn!("The cursor {} can't be read: {error}", path.display()))
        .ok()?;
    let images = xcursor::parser::parse_xcursor(&content)?;
    let nearest = images
        .iter()
        .map(|image| image.size)
        .min_by_key(|nominal| (nominal.abs_diff(size), std::cmp::Reverse(*nominal)))?;
    let images: Vec<Image> = images
        .iter()
        .filter(|image| image.size == nearest)
        .filter(|image| {
            let pixels = u64::from(image.width) * u64::from(image.height);
            pixels > 0 && pixels <= 1 << 22 && image.pixels_rgba.len() as u64 == pixels * 4
        })
        .map(|image| Image {
            // The bytes in the file are a little-endian ARGB word, which is what this format means.
            picture: MemoryRenderBuffer::from_slice(
                &image.pixels_rgba,
                Fourcc::Argb8888,
                (image.width as i32, image.height as i32),
                1,
                Transform::Normal,
                None,
            ),
            hotspot: (
                image.xhot.min(image.width) as i32,
                image.yhot.min(image.height) as i32,
            )
                .into(),
            delay: Duration::from_millis(u64::from(image.delay)),
        })
        .collect();
    (!images.is_empty()).then_some(images)
}

type Corner = (f64, f64);

/// The outline of the arrow for a cursor of 24 pixels, clockwise from the tip.
const ARROW: &[Corner] = &[
    (1.0, 1.0),
    (12.5, 12.5),
    (7.8, 12.5),
    (10.6, 18.9),
    (7.9, 20.0),
    (5.2, 13.6),
    (1.0, 17.5),
];

/// An arrow with two tips, for edges that can be dragged. Around the middle, so that it can be turned.
const BOTH_WAYS: &[Corner] = &[
    (-10.0, 0.0),
    (-5.0, -5.0),
    (-5.0, -1.5),
    (5.0, -1.5),
    (5.0, -5.0),
    (10.0, 0.0),
    (5.0, 5.0),
    (5.0, 1.5),
    (-5.0, 1.5),
    (-5.0, 5.0),
];

/// Between letters.
const TEXT: &[Corner] = &[
    (-3.5, -8.5),
    (-0.75, -7.5),
    (0.75, -7.5),
    (3.5, -8.5),
    (3.5, -7.0),
    (0.75, -6.0),
    (0.75, 6.0),
    (3.5, 7.0),
    (3.5, 8.5),
    (0.75, 7.5),
    (-0.75, 7.5),
    (-3.5, 8.5),
    (-3.5, 7.0),
    (-0.75, 6.0),
    (-0.75, -6.0),
    (-3.5, -7.0),
];

/// A hand whose finger points at a link.
const HAND: &[Corner] = &[
    (8.0, 2.5),
    (9.5, 1.5),
    (11.0, 2.5),
    (11.0, 9.0),
    (13.0, 8.6),
    (14.5, 9.6),
    (16.0, 9.4),
    (17.3, 10.6),
    (18.8, 10.6),
    (20.0, 12.0),
    (20.0, 16.5),
    (18.0, 20.0),
    (18.0, 22.0),
    (9.5, 22.0),
    (9.5, 20.5),
    (5.0, 15.5),
    (3.6, 12.6),
    (4.6, 11.6),
    (6.2, 12.2),
    (8.0, 14.0),
];

/// The outline of a cursor and the point it points with, for a size of 24 pixels.
fn outline(icon: CursorIcon) -> (Vec<Corner>, Corner) {
    const MIDDLE: Corner = (12.0, 12.0);
    let turned = |shape: &[Corner], degrees: f64| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let turn = |(x, y): &Corner| (12.0 + x * cos - y * sin, 12.0 + x * sin + y * cos);
        (shape.iter().map(turn).collect(), MIDDLE)
    };
    match icon {
        CursorIcon::EwResize
        | CursorIcon::EResize
        | CursorIcon::WResize
        | CursorIcon::ColResize => turned(BOTH_WAYS, 0.0),
        CursorIcon::NsResize
        | CursorIcon::NResize
        | CursorIcon::SResize
        | CursorIcon::RowResize => turned(BOTH_WAYS, 90.0),
        CursorIcon::NwseResize | CursorIcon::NwResize | CursorIcon::SeResize => {
            turned(BOTH_WAYS, 45.0)
        }
        CursorIcon::NeswResize | CursorIcon::NeResize | CursorIcon::SwResize => {
            turned(BOTH_WAYS, -45.0)
        }
        CursorIcon::Text => turned(TEXT, 0.0),
        CursorIcon::VerticalText => turned(TEXT, 90.0),
        CursorIcon::Pointer => (HAND.to_vec(), (9.5, 2.0)),
        _ => (ARROW.to_vec(), (1.0, 1.0)),
    }
}

/// Black with a white edge. What there is without a theme: enough to aim with, and to see what a drag would do.
fn drawn(icon: CursorIcon, size: u32) -> Image {
    const FINE: u32 = 4;
    let (outline, tip) = outline(icon);
    let size = size.clamp(8, 512);
    let unit = f64::from(size) / 24.0;
    let mut bytes = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (mut inside, mut edge) = (0, 0);
            for sub in 0..FINE * FINE {
                let point = (
                    (f64::from(x) + (f64::from(sub % FINE) + 0.5) / f64::from(FINE)) / unit,
                    (f64::from(y) + (f64::from(sub / FINE) + 0.5) / f64::from(FINE)) / unit,
                );
                if contains(&outline, point) {
                    inside += 1;
                } else if near(&outline, point, 1.0) {
                    edge += 1;
                }
            }
            let part = |count: u32| (count * 255 / (FINE * FINE)) as u8;
            let white = part(edge);
            bytes.extend([white, white, white, part(inside + edge)]);
        }
    }
    let hotspot = ((tip.0 * unit).round() as i32, (tip.1 * unit).round() as i32);
    Image {
        picture: MemoryRenderBuffer::from_slice(
            &bytes,
            Fourcc::Argb8888,
            (size as i32, size as i32),
            1,
            Transform::Normal,
            None,
        ),
        hotspot: hotspot.into(),
        delay: Duration::ZERO,
    }
}

fn sides(outline: &[Corner]) -> impl Iterator<Item = (Corner, Corner)> {
    (0..outline.len()).map(|index| (outline[index], outline[(index + 1) % outline.len()]))
}

fn contains(outline: &[Corner], (x, y): Corner) -> bool {
    sides(outline).fold(false, |inside, ((x1, y1), (x2, y2))| {
        let crosses = (y1 > y) != (y2 > y) && x < (x2 - x1) * (y - y1) / (y2 - y1) + x1;
        inside ^ crosses
    })
}

fn near(outline: &[Corner], (x, y): Corner, distance: f64) -> bool {
    sides(outline).any(|((x1, y1), (x2, y2))| {
        let (dx, dy) = (x2 - x1, y2 - y1);
        let along = (((x - x1) * dx + (y - y1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        let (ex, ey) = (x - (x1 + along * dx), y - (y1 + along * dy));
        ex * ex + ey * ey <= distance * distance
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn a_still_cursor_never_asks_for_time() {
        assert_eq!(moment([MS(50)].into_iter(), MS(1234)), (0, None));
        assert_eq!(moment([MS(0), MS(0)].into_iter(), MS(1234)), (0, None));
    }

    #[test]
    fn an_animation_says_when_it_goes_on() {
        let delays = [MS(100), MS(50)];
        assert_eq!(moment(delays.into_iter(), MS(0)), (0, Some(MS(100))));
        assert_eq!(moment(delays.into_iter(), MS(99)), (0, Some(MS(1))));
        assert_eq!(moment(delays.into_iter(), MS(100)), (1, Some(MS(50))));
        assert_eq!(moment(delays.into_iter(), MS(150)), (0, Some(MS(100))));
    }

    #[test]
    fn the_arrow_points_at_its_hotspot() {
        assert!(contains(ARROW, (1.5, 3.0)));
        assert!(!contains(ARROW, (12.0, 3.0)));
        assert!(near(ARROW, (0.5, 0.5), 1.0));
        for icon in [CursorIcon::Default, CursorIcon::Text, CursorIcon::Pointer] {
            for size in [1, 24, 36, 48, 5000] {
                let at = drawn(icon, size).hotspot;
                let inside = 0..size.clamp(8, 512) as i32;
                assert!(inside.contains(&at.x) && inside.contains(&at.y));
            }
        }
    }

    #[test]
    fn an_edge_has_an_arrow_in_its_direction() {
        let covers = |icon, point| contains(&outline(icon).0, point);
        assert!(covers(CursorIcon::EwResize, (3.0, 12.0)));
        assert!(!covers(CursorIcon::EwResize, (12.0, 3.0)));
        assert!(covers(CursorIcon::NsResize, (12.0, 21.0)));
        assert!(covers(CursorIcon::NwseResize, (6.0, 6.0)));
        assert!(covers(CursorIcon::NwseResize, (18.0, 18.0)));
        assert!(!covers(CursorIcon::NwseResize, (18.0, 6.0)));
        assert!(covers(CursorIcon::NeswResize, (18.0, 6.0)));
        for (corners, tip) in [CursorIcon::Text, CursorIcon::Pointer].map(outline) {
            assert!(contains(&corners, tip) || near(&corners, tip, 0.1));
        }
    }

    #[test]
    fn hidden_until_there_is_a_pointer() {
        let mut cursor = Cursor::new(CursorTheme::default());
        assert_eq!(cursor.status(), CursorImageStatus::Hidden);
        cursor.visible = true;
        assert_eq!(cursor.status(), CursorImageStatus::default_named());
        cursor.forced = Some(CursorIcon::Grab);
        assert_eq!(cursor.status(), CursorImageStatus::Named(CursorIcon::Grab));
    }

    #[test]
    fn a_theme_that_does_not_exist_leaves_the_arrow() {
        let mut cursor = Cursor::new(CursorTheme {
            name: Some("no such theme anywhere".into()),
            size: 24,
        });
        let (_, rest) = cursor.image(CursorIcon::Wait, 1.5, MS(0));
        assert_eq!(rest, None);
    }
}
