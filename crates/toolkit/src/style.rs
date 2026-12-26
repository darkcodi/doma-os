//! How a control is placed. Nothing here is a color or a picture: those come by name from the look.

/// A length. Numbers are logical pixels. Sizes of the design come from the look: `cx.look().size.pane.width`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Len {
    /// As large as the content needs.
    #[default]
    Auto,
    /// Logical pixels.
    Px(f32),
    /// A part of the parent, from 0 to 1.
    Part(f32),
}

impl From<f32> for Len {
    fn from(px: f32) -> Len {
        Len::Px(px)
    }
}

impl From<i32> for Len {
    fn from(px: i32) -> Len {
        Len::Px(px as f32)
    }
}

/// How children follow each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Flow {
    #[default]
    Column,
    Row,
    /// Row by row into the columns of [`Lay::columns`].
    Grid,
    /// All children fill the same place, the last one on top.
    Stack,
}

/// Where children sit across the direction they follow each other in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
    /// Text of different sizes stands on one line.
    Baseline,
}

/// Where children sit in the direction they follow each other in, if there is room left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Justify {
    Start,
    Center,
    End,
    Between,
}

/// A column of a grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Track {
    /// This wide.
    Is(Len),
    /// As wide as its widest cell.
    Fit,
    /// A share of what is left, at least this wide.
    Share(f32, Len),
}

/// Sizes and distances of one control and its children. What isn't set comes from the kind of control.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lay {
    pub flow: Option<Flow>,
    pub columns: Vec<Track>,
    pub width: Option<Len>,
    pub height: Option<Len>,
    pub min_width: Option<Len>,
    pub min_height: Option<Len>,
    pub max_width: Option<Len>,
    pub max_height: Option<Len>,
    pub grow: Option<f32>,
    pub shrink: Option<f32>,
    /// Top, right, bottom, left.
    pub padding: [Option<Len>; 4],
    /// Top, right, bottom, left.
    pub margin: [Option<Len>; 4],
    /// Between children, in the direction they follow each other in.
    pub gap: Option<Len>,
    /// Between rows of a grid, or lines of a wrapped row.
    pub line_gap: Option<Len>,
    pub align: Option<Align>,
    pub justify: Option<Justify>,
    /// Where this one control sits, whatever its parent says.
    pub align_self: Option<Align>,
    /// Children go on in a new line when one is full.
    pub wrap: Option<bool>,
    /// At this place in the parent, outside the flow: left, top, right, bottom. `Auto` leaves a side free.
    pub place: Option<[Len; 4]>,
    /// Cuts off what doesn't fit.
    pub clip: bool,
}

impl Lay {
    /// Fills in what isn't set from the kind of control.
    pub(crate) fn over(&self, base: Lay) -> Lay {
        let four = |own: &[Option<Len>; 4], base: &[Option<Len>; 4]| {
            std::array::from_fn(|side| own[side].or(base[side]))
        };
        Lay {
            flow: self.flow.or(base.flow),
            columns: if self.columns.is_empty() {
                base.columns
            } else {
                self.columns.clone()
            },
            width: self.width.or(base.width),
            height: self.height.or(base.height),
            min_width: self.min_width.or(base.min_width),
            min_height: self.min_height.or(base.min_height),
            max_width: self.max_width.or(base.max_width),
            max_height: self.max_height.or(base.max_height),
            grow: self.grow.or(base.grow),
            shrink: self.shrink.or(base.shrink),
            padding: four(&self.padding, &base.padding),
            margin: four(&self.margin, &base.margin),
            gap: self.gap.or(base.gap),
            line_gap: self.line_gap.or(base.line_gap),
            align: self.align.or(base.align),
            justify: self.justify.or(base.justify),
            align_self: self.align_self.or(base.align_self),
            wrap: self.wrap.or(base.wrap),
            place: self.place.or(base.place),
            clip: self.clip || base.clip,
        }
    }
}
