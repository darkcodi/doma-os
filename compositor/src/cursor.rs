//! The pointer's picture: from a theme, from the app under it, or the plain arrow that is built in.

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
                .unwrap_or_else(|| vec![arrow(size)])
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

/// The outline of the arrow for a cursor of 24 pixels, clockwise from the tip.
const ARROW: [(f64, f64); 7] = [
    (1.0, 1.0),
    (12.5, 12.5),
    (7.8, 12.5),
    (10.6, 18.9),
    (7.9, 20.0),
    (5.2, 13.6),
    (1.0, 17.5),
];

/// A black arrow with a white edge. Not a design: it only makes sure that there is something to aim with.
fn arrow(size: u32) -> Image {
    const FINE: u32 = 4;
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
                if contains(point) {
                    inside += 1;
                } else if near(point, 1.0) {
                    edge += 1;
                }
            }
            let part = |count: u32| (count * 255 / (FINE * FINE)) as u8;
            let white = part(edge);
            bytes.extend([white, white, white, part(inside + edge)]);
        }
    }
    let tip = unit.round() as i32;
    Image {
        picture: MemoryRenderBuffer::from_slice(
            &bytes,
            Fourcc::Argb8888,
            (size as i32, size as i32),
            1,
            Transform::Normal,
            None,
        ),
        hotspot: (tip, tip).into(),
        delay: Duration::ZERO,
    }
}

fn sides() -> impl Iterator<Item = ((f64, f64), (f64, f64))> {
    (0..ARROW.len()).map(|index| (ARROW[index], ARROW[(index + 1) % ARROW.len()]))
}

fn contains((x, y): (f64, f64)) -> bool {
    sides().fold(false, |inside, ((x1, y1), (x2, y2))| {
        let crosses = (y1 > y) != (y2 > y) && x < (x2 - x1) * (y - y1) / (y2 - y1) + x1;
        inside ^ crosses
    })
}

fn near((x, y): (f64, f64), distance: f64) -> bool {
    sides().any(|((x1, y1), (x2, y2))| {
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
        assert!(contains((1.5, 3.0)));
        assert!(!contains((12.0, 3.0)));
        assert!(near((0.5, 0.5), 1.0));
        for size in [1, 24, 36, 48, 5000] {
            let image = arrow(size);
            assert!(image.hotspot.x >= 0 && image.hotspot.x < size.clamp(8, 512) as i32);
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
