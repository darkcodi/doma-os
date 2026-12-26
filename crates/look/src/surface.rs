use std::fmt;

use serde::{Deserialize, Deserializer, de};

use crate::{Color, Picture, Type};

/// How a box looks, from the bottom up: shadow, outer lines, rings, border, fill, pattern, inner lines, dots.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Surface {
    pub shadow: Vec<Shadow>,
    /// Lines of one pixel just outside the border: the box itself, moved by one pixel up and left in the color of
    /// `top` and `left`, and down and right in the color of `bottom` and `right`.
    pub outer: Sides,
    pub ring: Vec<Ring>,
    /// The outermost line of the box, one pixel wide. In all lines, `right` and `bottom` win where they meet the others.
    pub border: Sides,
    /// The border is made of short dashes.
    pub dashed: bool,
    pub fill: Fill,
    pub pattern: Pattern,
    /// Lines of one pixel just inside the border.
    pub inner: Sides,
    /// Lines of one pixel just inside `inner`.
    pub core: Sides,
    /// The dotted line around what has the keyboard.
    pub dots: Option<Dots>,
    pub radius: f32,
    /// The color of text on it.
    pub ink: Color,
    pub text: Type,
}

impl Surface {
    /// How many lines the box has on each side. What is in it begins after them: top, right, bottom, left.
    pub fn lines(&self) -> [f32; 4] {
        let count = |side: fn(&Sides) -> Option<Color>| {
            let all = [&self.border, &self.inner, &self.core];
            all.iter()
                .rposition(|sides| side(sides).is_some())
                .map_or(0.0, |at| (at + 1) as f32)
        };
        [
            count(|s| s.top),
            count(|s| s.right),
            count(|s| s.bottom),
            count(|s| s.left),
        ]
    }
}

/// A line of single pixels, every second one, all around.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dots {
    pub color: Color,
    /// How far inside the box it is.
    #[serde(default)]
    pub inset: f32,
}

/// A color for each side, or none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Sides {
    pub top: Option<Color>,
    pub right: Option<Color>,
    pub bottom: Option<Color>,
    pub left: Option<Color>,
}

impl Sides {
    pub const NONE: Sides = Sides::pair(None, None);

    pub const fn all(color: Color) -> Sides {
        Sides::pair(Some(color), Some(color))
    }

    /// `start` is above and to the left, where the light comes from.
    pub const fn pair(start: Option<Color>, end: Option<Color>) -> Sides {
        Sides {
            top: start,
            left: start,
            right: end,
            bottom: end,
        }
    }

    pub fn is_none(&self) -> bool {
        *self == Sides::NONE
    }
}

/// Lines all around a box, outside its border.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ring {
    pub color: Color,
    pub width: f32,
    /// The distance between border and ring. Less than nothing puts it inside.
    #[serde(default)]
    pub gap: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub color: Color,
}

/// A color and its place in a gradient, from 0 to 1.
pub type Stop = (Color, f32);

/// What is inside the border.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Fill {
    #[default]
    None,
    Solid(Color),
    /// From the top to the bottom.
    Down(Vec<Stop>),
    /// From left to right.
    Right(Vec<Stop>),
    /// From the upper left to the lower right corner.
    Corner(Vec<Stop>),
}

impl Fill {
    /// The color at a place, from 0 to 1 in the direction of the fill.
    pub fn at(&self, place: f32) -> Color {
        let stops = match self {
            Fill::None => return Color::TRANSPARENT,
            Fill::Solid(color) => return *color,
            Fill::Down(stops) | Fill::Right(stops) | Fill::Corner(stops) => stops,
        };
        let after = stops
            .iter()
            .position(|s| s.1 > place)
            .unwrap_or(stops.len());
        match (
            after.checked_sub(1).and_then(|i| stops.get(i)),
            stops.get(after),
        ) {
            (Some(a), Some(b)) => {
                let t = (place - a.1) / (b.1 - a.1);
                let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
                Color::new(
                    mix(a.0.r, b.0.r),
                    mix(a.0.g, b.0.g),
                    mix(a.0.b, b.0.b),
                    mix(a.0.a, b.0.a),
                )
            }
            (Some(one), None) | (None, Some(one)) => one.0,
            (None, None) => Color::TRANSPARENT,
        }
    }
}

/// Drawn over the fill, again and again from the upper left corner of the surface.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Pattern {
    #[default]
    None,
    /// Thin lines that rise to the right, this far apart. Doma's sign for what won't last.
    Diagonal { step: f32, color: Color },
    /// Broad stripes that rise to the right, as wide as the gaps between them.
    Stripes { width: f32, color: Color },
    /// A chessboard. Its first square stays empty.
    Checks { size: f32, color: Color },
    /// Lines across and down, this far apart.
    Grid { step: f32, color: Color },
}

impl Pattern {
    /// One piece of the pattern in physical pixels, to be repeated in both directions. `None` if there is nothing
    /// to draw.
    pub fn tile(&self, scale: f32) -> Option<Picture> {
        let whole = |size: f32, least: u32| ((size * scale).round() as u32).max(least);
        type Opaque = Box<dyn Fn(u32, u32) -> f32>;
        let (size, color, opaque): (u32, Color, Opaque) = match *self {
            Pattern::None => return None,
            Pattern::Diagonal { step, color } => {
                let (size, line) = (whole(step, 2), whole(1.0, 1));
                (
                    size,
                    color,
                    Box::new(move |x, y| f32::from((x + y) % size >= size - line)),
                )
            }
            Pattern::Stripes { width, color } => {
                // Measured across the stripes, so along a row they are √2 as wide.
                let size = whole(width * 2.0 * std::f32::consts::SQRT_2, 2);
                let at = move |x: u32, y: u32| {
                    // How much of a pixel lies beyond the slanted line where across and down add up to `line`.
                    let beyond = |line: f32| match ((x + y) % size) as f32 - line {
                        d if d >= 0.0 => 1.0,
                        d if d <= -2.0 => 0.0,
                        d if d > -1.0 => 1.0 - d * d / 2.0,
                        d => (d + 2.0) * (d + 2.0) / 2.0,
                    };
                    beyond(size as f32 / 2.0) - beyond(size as f32)
                };
                (size, color, Box::new(at))
            }
            Pattern::Checks { size, color } => {
                let square = whole(size, 1);
                (
                    square * 2,
                    color,
                    Box::new(move |x, y| f32::from((x / square + y / square) % 2 == 1)),
                )
            }
            Pattern::Grid { step, color } => {
                let (size, line) = (whole(step, 2), whole(1.0, 1));
                (
                    size,
                    color,
                    Box::new(move |x, y| f32::from(x >= size - line || y >= size - line)),
                )
            }
        };
        let pixels = (0..size * size)
            .map(|i| color.faded(opaque(i % size, i / size)).premultiplied())
            .collect();
        Some(Picture {
            width: size,
            height: size,
            pixels,
        })
    }
}

/// A surface as `look.toml` has it: only what differs from the one it is like, or from its state at rest.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) struct Changes {
    pub shadow: Option<Vec<Shadow>>,
    pub outer: Option<Sides>,
    pub ring: Option<Vec<Ring>>,
    pub border: Option<Sides>,
    pub dashed: Option<bool>,
    pub fill: Option<Fill>,
    pub pattern: Option<Pattern>,
    pub inner: Option<Sides>,
    pub core: Option<Sides>,
    pub dots: Option<Dots>,
    pub radius: Option<f32>,
    pub ink: Option<Color>,
    pub text: Option<Type>,
}

impl Changes {
    /// These changes on top of others.
    pub fn over(&self, below: &Changes) -> Changes {
        macro_rules! first { ($($field:ident),*) => { Changes { $($field: self.$field.clone().or_else(|| below.$field.clone())),* } } }
        first!(
            shadow, outer, ring, border, dashed, fill, pattern, inner, core, dots, radius, ink,
            text
        )
    }

    pub fn finish(self, ink: Color) -> Surface {
        Surface {
            shadow: self.shadow.unwrap_or_default(),
            outer: self.outer.unwrap_or_default(),
            ring: self.ring.unwrap_or_default(),
            border: self.border.unwrap_or_default(),
            dashed: self.dashed.unwrap_or_default(),
            fill: self.fill.unwrap_or_default(),
            pattern: self.pattern.unwrap_or_default(),
            inner: self.inner.unwrap_or_default(),
            core: self.core.unwrap_or_default(),
            dots: self.dots,
            radius: self.radius.unwrap_or_default(),
            ink: self.ink.unwrap_or(ink),
            text: self.text.unwrap_or_default(),
        }
    }
}

impl<'de> Deserialize<'de> for Type {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Type, D::Error> {
        let name = String::deserialize(d)?;
        Type::from_name(&name)
            .ok_or_else(|| de::Error::custom(format!("[text] has no style \"{name}\"")))
    }
}

/// Reads either one color, or a table.
struct ColorOr<T>(std::marker::PhantomData<T>, &'static str);

impl<'de, T: From<Color> + Deserialize<'de>> de::Visitor<'de> for ColorOr<T> {
    type Value = T;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a color such as \"@face\", or {}", self.1)
    }
    fn visit_str<E: de::Error>(self, text: &str) -> Result<T, E> {
        text.parse::<Color>().map(T::from).map_err(E::custom)
    }
    fn visit_map<A: de::MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
        T::deserialize(de::value::MapAccessDeserializer::new(map))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SidesTable {
    start: Option<Color>,
    end: Option<Color>,
    top: Option<Color>,
    right: Option<Color>,
    bottom: Option<Color>,
    left: Option<Color>,
}

struct SidesFrom(Sides);
impl From<Color> for SidesFrom {
    fn from(color: Color) -> Self {
        SidesFrom(Sides::all(color))
    }
}
impl<'de> Deserialize<'de> for SidesFrom {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let t = SidesTable::deserialize(d)?;
        Ok(SidesFrom(Sides {
            top: t.top.or(t.start),
            left: t.left.or(t.start),
            right: t.right.or(t.end),
            bottom: t.bottom.or(t.end),
        }))
    }
}
impl<'de> Deserialize<'de> for Sides {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let words = "a table with top, right, bottom, left, start or end";
        d.deserialize_any(ColorOr::<SidesFrom>(Default::default(), words))
            .map(|s| s.0)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum FillTable {
    Down(Vec<Stop>),
    Right(Vec<Stop>),
    Corner(Vec<Stop>),
}
struct FillFrom(Fill);
impl From<Color> for FillFrom {
    fn from(color: Color) -> Self {
        FillFrom(Fill::Solid(color))
    }
}
impl<'de> Deserialize<'de> for FillFrom {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let table = FillTable::deserialize(d)?;
        let (FillTable::Down(stops) | FillTable::Right(stops) | FillTable::Corner(stops)) = &table;
        if stops.len() < 2 {
            return Err(de::Error::custom(
                "colors that change need at least two places",
            ));
        }
        if !stops.iter().all(|s| (0.0..=1.0).contains(&s.1))
            || !stops.is_sorted_by(|a, b| a.1 < b.1)
        {
            return Err(de::Error::custom(
                "the places of the colors go up from 0 to 1",
            ));
        }
        Ok(FillFrom(match table {
            FillTable::Down(stops) => Fill::Down(stops),
            FillTable::Right(stops) => Fill::Right(stops),
            FillTable::Corner(stops) => Fill::Corner(stops),
        }))
    }
}
impl<'de> Deserialize<'de> for Fill {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let words = "a table with down, right or corner";
        d.deserialize_any(ColorOr::<FillFrom>(Default::default(), words))
            .map(|f| f.0)
    }
}

impl<'de> Deserialize<'de> for Pattern {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Table {
            diagonal: Option<f32>,
            stripes: Option<f32>,
            checks: Option<f32>,
            grid: Option<f32>,
            color: Option<Color>,
        }
        let t = Table::deserialize(d)?;
        let size = t.diagonal.or(t.stripes).or(t.checks).or(t.grid);
        // An empty table takes the pattern away.
        let (size, color) = match (size, t.color) {
            (None, None) => return Ok(Pattern::None),
            (Some(size), Some(color)) if (1.0..=64.0).contains(&size) => (size, color),
            (Some(_), Some(_)) => {
                return Err(de::Error::custom("a pattern repeats after 1 to 64 pixels"));
            }
            _ => {
                return Err(de::Error::custom(
                    "a pattern needs a color, and one of diagonal, stripes, checks and grid",
                ));
            }
        };
        match [t.diagonal, t.stripes, t.checks, t.grid].map(|p| p.is_some()) {
            [true, false, false, false] => Ok(Pattern::Diagonal { step: size, color }),
            [false, true, false, false] => Ok(Pattern::Stripes { width: size, color }),
            [false, false, true, false] => Ok(Pattern::Checks { size, color }),
            [false, false, false, true] => Ok(Pattern::Grid { step: size, color }),
            _ => Err(de::Error::custom("a surface has only one pattern")),
        }
    }
}
