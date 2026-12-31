//! Text: which fonts there are, how a text is laid out, and a memory of what was laid out before.
//!
//! Only the fonts that come with Doma are used, so that the same text looks the same on every computer.

use std::{
    borrow::Cow,
    collections::HashMap,
    hash::{Hash, Hasher},
    ops::Range,
    sync::Arc,
};

use doma_look::{Family, FontFile, LookPlace, TextStyle};
use parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, FontFamilyName, FontFeature,
    FontFeatures, FontStyle, FontWeight, FontWidth, LayoutContext, LineHeight, OverflowWrap,
    PositionedLayoutItem, StyleProperty,
    fontique::{
        Blob, Collection, CollectionOptions, FontInfoOverride, Language, SourceCache, SourceKind,
    },
    setting::Tag,
};

use crate::{
    cells::CellLetters,
    fallback::{self, Fallbacks},
    fitting,
    geometry::{Rect, Size},
    look::{Look, Paint, Type},
    strikes,
};

/// The color of a piece of text. `None` is the color of the place it is drawn in.
pub type Ink = Option<Paint>;

/// What to do with text that is too wide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Overflow {
    /// One line that ends in an ellipsis.
    #[default]
    Ellipsis,
    /// One line with the ellipsis in the middle, so that the end of a file name stays.
    Middle,
    /// One line that goes on beyond the edge.
    Clip,
    /// As many lines as it takes.
    Wrap,
    /// Two lines at most, and the second one ends in an ellipsis. For names below icons.
    Two,
}

impl Overflow {
    /// Whether the text goes on in another line.
    pub fn wraps(self) -> bool {
        matches!(self, Overflow::Wrap | Overflow::Two)
    }
}

/// Where lines sit if there is room beside them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
}

/// A tab goes on at the next of the places that are this many spaces apart.
pub(crate) const TAB: usize = 8;

/// A piece of the text that looks different.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Span {
    /// In bytes of the text.
    pub range: Range<usize>,
    pub style: Option<Type>,
    pub ink: Ink,
    pub underline: bool,
}

/// A text and how it should look.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TextSpec {
    pub text: Arc<str>,
    pub style: Type,
    /// How large the letters are, in logical pixels, if not as large as the style has them. The lines grow with them.
    pub letters: Option<u16>,
    pub spans: Vec<Span>,
    pub overflow: Overflow,
    pub align: TextAlign,
    /// The width there is, in physical pixels.
    pub width: Option<i32>,
}

impl TextSpec {
    /// One line, as wide as it wants.
    pub fn new(text: impl Into<Arc<str>>, style: Type) -> TextSpec {
        TextSpec {
            text: text.into(),
            style,
            letters: None,
            spans: Vec::new(),
            overflow: Overflow::Ellipsis,
            align: TextAlign::Start,
            width: None,
        }
    }

    /// The style, with letters of the size that was asked for.
    fn styled(&self, look: &Look) -> TextStyle {
        resized(look.text(self.style), self.letters)
    }

    pub fn within(mut self, width: i32) -> TextSpec {
        self.width = Some(width);
        self
    }

    pub fn wrapped(mut self, width: i32) -> TextSpec {
        self.width = Some(width);
        self.overflow = Overflow::Wrap;
        self
    }
}

/// A style of the look with letters of another size.
pub(crate) fn resized(style: TextStyle, letters: Option<u16>) -> TextStyle {
    let Some(letters) = letters.map(f32::from) else {
        return style;
    };
    TextStyle {
        size: letters,
        line: (style.line * letters / style.size).round(),
        ..style
    }
}

/// A text with its glyphs in place. Cheap to clone.
#[derive(Clone)]
pub struct TextLayout(Arc<Laid>);

struct Laid {
    /// The same for the same text, style, width and scale.
    key: u64,
    /// All of it, also what an ellipsis stands for.
    said: Arc<str>,
    layout: parley::Layout<Ink>,
    size: Size,
    cut: bool,
    snap: bool,
    times: u8,
    /// How much lower than Parley puts it the text stands, so that it is as high as in the design.
    lower: i32,
}

impl PartialEq for TextLayout {
    fn eq(&self, other: &TextLayout) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.key == other.0.key
    }
}

impl std::fmt::Debug for TextLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TextLayout({:016x}, {:?})", self.0.key, self.0.size)
    }
}

impl TextLayout {
    /// In physical pixels, with nothing cut off.
    pub fn size(&self) -> Size {
        self.0.size
    }

    /// From the top to the line the first letters stand on.
    pub fn baseline(&self) -> i32 {
        self.0
            .layout
            .first_baseline()
            .map_or(0, |baseline| baseline.round() as i32 + self.0.lower)
    }

    /// Add this to the places of Parley's lines before drawing.
    pub(crate) fn lower(&self) -> i32 {
        self.0.lower
    }

    /// The words, also those that an ellipsis stands for.
    pub(crate) fn said(&self) -> &str {
        &self.0.said
    }

    /// How many letters show, without counting an ellipsis.
    pub fn letters(&self) -> usize {
        let shown = self
            .0
            .layout
            .lines()
            .flat_map(|line| line.runs().collect::<Vec<_>>());
        let letters: usize = shown.map(|run| run.clusters().count()).sum();
        letters.saturating_sub(usize::from(self.is_cut()))
    }

    /// How large its first letters are, in physical pixels.
    pub(crate) fn letter_size(&self) -> f32 {
        let line = self.0.layout.lines().next();
        line.and_then(|line| line.runs().next())
            .map_or(0.0, |run| run.font_size())
    }

    /// Whether an ellipsis stands for a part of it.
    pub fn is_cut(&self) -> bool {
        self.0.cut
    }

    /// Lines, clusters and cursors, for controls that edit or select text.
    pub fn parley(&self) -> &parley::Layout<Ink> {
        &self.0.layout
    }

    /// Moves by one word in visual order, falling back to reading order if the cursor cycles.
    /// Parley's visual word walk can revisit a cursor at a change of direction.
    /// Check at doubling intervals so a cycle costs no extra storage, even on a long line.
    pub fn visual_word(&self, start: parley::Cursor, rightward: bool) -> parley::Cursor {
        let letters = self.parley();
        let mut cursor = start;
        let mut checkpoint = start;
        for step in 1usize.. {
            let next = if rightward {
                cursor.next_visual(letters)
            } else {
                cursor.previous_visual(letters)
            };
            if next == cursor {
                return cursor;
            }
            if next == checkpoint {
                return if rightward {
                    start.next_logical_word(letters)
                } else {
                    start.previous_logical_word(letters)
                };
            }
            if step.is_power_of_two() {
                checkpoint = next;
            }
            cursor = next;
            let [Some(left), Some(right)] = cursor.visual_clusters(letters) else {
                return cursor;
            };
            let boundary = match (rightward, left.is_rtl()) {
                (true, true) => left.is_word_boundary() && !left.is_space_or_nbsp(),
                (true, false) => right.is_word_boundary() && !left.is_space_or_nbsp(),
                (false, true) => {
                    left.is_word_boundary()
                        && (left.is_space_or_nbsp()
                            || (right.is_word_boundary() && !right.is_space_or_nbsp()))
                }
                (false, false) => right.is_word_boundary() && !right.is_space_or_nbsp(),
            };
            if boundary {
                return cursor;
            }
        }
        cursor
    }

    /// Whether glyphs stand on whole pixels.
    pub(crate) fn snaps(&self) -> bool {
        self.0.snap
    }

    /// How many pixels of the screen a pixel of a pixel letter is wide and high. 0 where all letters are smooth.
    pub(crate) fn times(&self) -> u8 {
        self.0.times
    }

    /// The colors that parts of it have of their own.
    pub(crate) fn paints(&self) -> Vec<Paint> {
        let mut paints = Vec::new();
        for style in self.0.layout.styles() {
            if let Some(paint) = style.brush
                && !paints.contains(&paint)
            {
                paints.push(paint);
            }
        }
        paints
    }

    /// The pixels its glyphs can touch, from its top left corner. Letters can reach out of their line.
    pub(crate) fn ink(&self) -> Rect {
        let (mut top, mut bottom) = (0.0f32, self.0.size.height as f32);
        for line in self.0.layout.lines() {
            for item in line.items() {
                if let PositionedLayoutItem::GlyphRun(run) = item {
                    let metrics = run.run().font_metrics();
                    top = top.min(run.baseline() - metrics.ascent);
                    bottom = bottom.max(run.baseline() + metrics.descent);
                }
            }
        }
        let more = i32::from(self.0.times.max(1));
        Rect::from_edges(
            -2 * more,
            top.floor() as i32 - more + self.0.lower.min(0),
            self.0.size.width + 3 * more,
            bottom.ceil() as i32 + more + self.0.lower.max(0),
        )
    }
}

/// Texts that are kept in any case. Each takes one or two kilobytes.
const MOST_TEXTS: usize = 1500;

/// Lays out text and remembers it.
pub struct TextEngine {
    fonts: FontContext,
    layouts: LayoutContext<Ink>,
    /// The family that stands in for a font at one size, with letters that are whole pixels wide.
    fitted: HashMap<(String, Fit, u16), Option<String>>,
    /// How far below the top of its line a style stands at a scale, for the font of the interface.
    baselines: HashMap<(Type, Option<u16>, u32), i32>,
    fallbacks: Fallbacks,
    cache: HashMap<u64, Remembered>,
    pub(crate) cells: CellLetters,
    /// Look for texts to forget once there are more than this.
    most: usize,
    round: u32,
    /// How many texts were really laid out. Asking again for the same text doesn't count.
    pub(crate) laid_out: u64,
}

struct Remembered {
    layout: TextLayout,
    used: u32,
}

/// How wide the letters of a font are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Fit {
    /// As in its pixel letters of this size, at any whole scale.
    Pixels(u32),
    /// The nearest whole number of pixels, at a size in parts of a pixel.
    Rounded(u32),
}

/// Sizes are kept in these parts of a pixel.
const PARTS: f32 = 64.0;

/// Below this scale, letters are fitted to whole pixels, as in the approved design. Above it pixels are small enough
/// for letters to stand where they belong.
const FREE_FROM: f32 = 1.5;

/// Letters that aren't fitted may be so much wider than a whole number of pixels without needing another one.
const LAST_BIT: f32 = 0.01;

/// A font that comes with Doma isn't there.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("The font \"{0}\" is missing. It comes with Doma, in the folder fonts beside look.toml.")]
pub struct MissingFont(pub String);

impl TextEngine {
    /// With the fonts of the look and no others. Files are mapped, so programs share their memory.
    pub fn new(place: &LookPlace, look: &Look) -> Result<TextEngine, MissingFont> {
        let mut collection = Collection::new(CollectionOptions {
            shared: false,
            system_fonts: false,
        });
        for font in place.fonts(look) {
            match font {
                FontFile::Path(path) => collection.load_fonts_from_paths([path]),
                FontFile::Bytes(bytes) => {
                    collection.register_fonts(Blob::new(Arc::new(bytes)), None);
                }
            }
        }
        for family in [&look.font.ui, &look.font.mono] {
            if collection.family_id(family).is_none() {
                return Err(MissingFont(family.clone()));
            }
        }
        let fallbacks = Fallbacks::new(&mut collection, look);
        Ok(TextEngine {
            fonts: FontContext {
                collection,
                source_cache: SourceCache::default(),
            },
            layouts: LayoutContext::new(),
            fitted: HashMap::new(),
            baselines: HashMap::new(),
            fallbacks,
            cache: HashMap::new(),
            cells: CellLetters::default(),
            most: MOST_TEXTS,
            round: 0,
            laid_out: 0,
        })
    }

    /// The names of all families there are.
    pub fn families(&mut self) -> Vec<String> {
        self.fonts
            .collection
            .family_names()
            .map(str::to_string)
            .collect()
    }

    /// For controls that edit text with Parley themselves.
    pub fn parley(&mut self) -> (&mut FontContext, &mut LayoutContext<Ink>) {
        (&mut self.fonts, &mut self.layouts)
    }

    /// Gets fonts for letters that the look has none for, and says the language they are in.
    pub(crate) fn fonts_for(&mut self, text: &str, look: &Look) -> Option<Language> {
        self.fallbacks
            .prepare(text, &mut self.fonts.collection, look)
    }

    /// How many texts are kept.
    pub(crate) fn kept(&self) -> usize {
        self.cache.len()
    }

    /// Call it after each picture: forgets texts that nobody asked for lately, once there are many. Scrolling through a
    /// long list makes more than a hundred new ones for each picture.
    pub fn next_round(&mut self) {
        /// A window that something changes in again and again asks for all of its texts each time.
        const LATELY: u32 = 8;
        self.round += 1;
        if self.cache.len() > self.most {
            let since = self.round.saturating_sub(LATELY);
            self.cache.retain(|_, known| known.used >= since);
            // With so many in use, looking through them after every picture would be in vain.
            self.most = (self.cache.len() * 2).max(MOST_TEXTS);
        }
    }

    /// What Parley needs to know for a named style at this scale. For controls that edit text with Parley themselves.
    pub fn properties(
        &mut self,
        style: TextStyle,
        look: &Look,
        scale: f32,
    ) -> Vec<StyleProperty<'static, Ink>> {
        let family = match style.family {
            Family::Ui => &look.font.ui,
            Family::Mono => &look.font.mono,
        };
        let mut families = vec![FontFamilyName::Named(Cow::Owned(family.clone()))];
        if let Some(fitted) = self.pixel_family(&style, look, scale).or_else(|| {
            let pixels = Fit::Rounded((style.size * scale * PARTS).round() as u32);
            (scale < FREE_FROM)
                .then(|| self.fit(family, pixels, style.weight))
                .flatten()
        }) {
            families.insert(0, FontFamilyName::Named(Cow::Owned(fitted)));
        }
        if let Some(rest) = fallback::for_the_rest(look) {
            families.push(FontFamilyName::Named(Cow::Owned(rest.to_string())));
        }
        let mut properties = vec![
            StyleProperty::FontFamily(FontFamily::List(Cow::Owned(families))),
            StyleProperty::FontSize(style.size),
            StyleProperty::FontWeight(FontWeight::new(f32::from(style.weight))),
            StyleProperty::LineHeight(LineHeight::Absolute((style.line * scale).round() / scale)),
        ];
        let mut features = Vec::new();
        if style.family == Family::Ui {
            // No letters are joined. Doma's Tahoma does that only for whoever asks, but other fonts do it by themselves: those
            // for other writings, and any that look.toml may name.
            features.push(FontFeature::new(Tag::new(b"liga"), 0));
        }
        if style.even_digits {
            features.push(FontFeature::new(Tag::new(b"tnum"), 1));
        }
        properties.push(StyleProperty::FontFeatures(FontFeatures::List(Cow::Owned(
            features,
        ))));
        properties
    }

    /// The family with the widths of the pixel letters, if a style is drawn with them at this scale.
    fn pixel_family(&mut self, style: &TextStyle, look: &Look, scale: f32) -> Option<String> {
        strikes::times(scale)?;
        let pixels = Fit::Pixels((style.size * PARTS).round() as u32);
        (style.family == Family::Ui)
            .then(|| self.fit(&look.font.ui, pixels, style.weight))
            .flatten()
    }

    /// The text, laid out for this look and scale.
    pub fn layout(&mut self, spec: &TextSpec, look: &Look, scale: f32) -> TextLayout {
        let key = {
            let mut hasher = std::hash::DefaultHasher::new();
            spec.hash(&mut hasher);
            scale.to_bits().hash(&mut hasher);
            hasher.finish()
        };
        if let Some(known) = self.cache.get_mut(&key) {
            known.used = self.round;
            return known.layout.clone();
        }
        self.laid_out += 1;
        let layout = TextLayout(Arc::new(self.lay_out(spec, look, scale, key)));
        self.cache.insert(
            key,
            Remembered {
                layout: layout.clone(),
                used: self.round,
            },
        );
        layout
    }

    fn lay_out(&mut self, spec: &TextSpec, look: &Look, scale: f32, key: u64) -> Laid {
        let one_line = !spec.overflow.wraps();
        let baseline = self.baseline(spec, look, scale);
        let whole = self.build(&spec.text, &spec.spans, spec, look, scale);
        let style = spec.styled(look);
        let snap = scale < FREE_FROM || self.pixel_family(&style, look, scale).is_some();
        let done = |mut layout: parley::Layout<Ink>, cut: bool| {
            // Fitted letters add up to whole pixels but for tiny errors, which are no reason for another line. Neither is what
            // the width of the others leaves out below. In the middle or at the right, more room would also move them.
            let is_from_left = spec.align == TextAlign::Start && !layout.is_rtl();
            let more = match snap {
                true => 0.2,
                false if is_from_left => LAST_BIT,
                false => 0.0,
            };
            let room = spec.width.map(|width| width as f32 + more);
            if !one_line && spec.align != TextAlign::Start {
                let align = match spec.align {
                    TextAlign::Center => Alignment::Center,
                    _ => Alignment::End,
                };
                // Counts for the lines that are broken after this.
                layout.set_alignment(align, AlignmentOptions::default());
            }
            layout.break_all_lines(room.filter(|_| !one_line));
            // Of letters that aren't fitted, the last bit may not be cut off.
            let width = if snap {
                layout.width().round()
            } else {
                (layout.width() - LAST_BIT).ceil()
            };
            // Lines in the middle or at the right stand in all of the room, as soon as there are several.
            let room = spec
                .width
                .filter(|_| !one_line && spec.align != TextAlign::Start && layout.len() > 1);
            let width = room.map_or(width, |room| width.max(room as f32));
            // What is written from the right stands at the right end of the room, however short it is.
            let from_right = spec.width.filter(|_| !one_line && layout.is_rtl());
            let width = from_right.map_or(width, |room| width.max(room as f32));
            let size = Size::new(width as i32, layout.height().round() as i32);
            let own = layout.first_baseline().map(|own| own.round() as i32);
            Laid {
                lower: own.map_or(0, |own| baseline - own),
                key,
                said: spec.text.clone(),
                layout,
                size,
                cut,
                snap,
                times: strikes::times(scale).unwrap_or(0),
            }
        };
        let mut laid = done(whole, false);
        // A word may stand out as far as the air beside a name goes. Only a longer one is broken.
        let mut breaks = spec.clone();
        if spec.overflow == Overflow::Two
            && spec.width.is_some_and(|room| {
                room > 0 && laid.size.width > room + (4.0 * scale).round() as i32
            })
        {
            breaks.overflow = Overflow::Wrap;
            let broken = self.build(&spec.text, &spec.spans, &breaks, look, scale);
            laid = done(broken, false);
        }
        if spec.overflow == Overflow::Two && laid.layout.len() > 2 {
            let mut end = laid.layout.get(1).map_or(0, |line| line.text_range().end);
            loop {
                let text = format!("{}…", spec.text[..end].trim_end());
                let short = done(self.build(&text, &[], &breaks, look, scale), true);
                if short.layout.len() <= 2 || end == 0 {
                    return short;
                }
                // The dots need room as well.
                let last = spec.text[..end].char_indices().next_back();
                end = last.map_or(0, |(at, _)| at);
            }
        }
        let Some(room) = spec.width.filter(|room| {
            laid.size.width > *room
                && matches!(spec.overflow, Overflow::Ellipsis | Overflow::Middle)
        }) else {
            return laid;
        };
        let dots = done(self.build("…", &[], spec, look, scale), false)
            .size
            .width;
        let (start, end) = cut(&laid.layout, (room - dots) as f32, spec.overflow);
        let text = format!(
            "{}…{}",
            spec.text[..start].trim_end(),
            spec.text[end..].trim_start()
        );
        let kept = spec.text[..start].trim_end().len();
        let spans: Vec<Span> = spec
            .spans
            .iter()
            .filter(|span| span.range.start < kept)
            .map(|span| Span {
                range: span.range.start..span.range.end.min(kept),
                ..span.clone()
            })
            .collect();
        done(self.build(&text, &spans, spec, look, scale), true)
    }

    /// Where text of this style stands. Another font in the text doesn't move it.
    fn baseline(&mut self, spec: &TextSpec, look: &Look, scale: f32) -> i32 {
        let key = (spec.style, spec.letters, scale.to_bits());
        if let Some(known) = self.baselines.get(&key) {
            return *known;
        }
        let plain = TextSpec {
            letters: spec.letters,
            ..TextSpec::new("x", spec.style)
        };
        let mut sample = self.build("x", &[], &plain, look, scale);
        sample.break_all_lines(None);
        let line = sample.lines().next();
        let run = line.and_then(|line| line.runs().next());
        let baseline = run.map_or(0, |run| {
            let (metrics, size) = (run.font_metrics(), run.font_size());
            let (ascent, descent) = (metrics.ascent / size, metrics.descent / size);
            spec.styled(look).baseline(ascent, descent, scale) as i32
        });
        self.baselines.insert(key, baseline);
        baseline
    }

    fn build(
        &mut self,
        text: &str,
        spans: &[Span],
        spec: &TextSpec,
        look: &Look,
        scale: f32,
    ) -> parley::Layout<Ink> {
        if !text.contains('\t') {
            return self.build_with(text, spans, &[], spec, look, scale);
        }
        // No font has a tab. A space as wide as it takes to the next stop is in its place, so that every byte stays
        // where it is.
        let tabs: Vec<usize> = text.match_indices('\t').map(|(at, _)| at).collect();
        let text = text.replace('\t', " ");
        let mut plain = self.build_with(&text, spans, &[], spec, look, scale);
        plain.break_all_lines(None);
        let mut space = self.build_with(" ", &[], &[], spec, look, scale);
        space.break_all_lines(None);
        let space = space.full_width();
        let stop = space * TAB as f32;
        let mut wider = Vec::new();
        // What the tabs before it in the same line have added.
        let (mut line, mut added) = (0, 0.0);
        for at in tabs {
            let Some(cluster) = parley::Cluster::from_byte_index(&plain, at) else {
                continue;
            };
            let own = cluster.path().line_index();
            if own != line {
                (line, added) = (own, 0.0);
            }
            let from = cluster.visual_offset().unwrap_or_default() + added;
            // Less than a pixel is no gap.
            let to = ((from + 1.0) / stop).floor() * stop + stop;
            let more = to - from - space;
            added += more;
            wider.push((at, more / scale));
        }
        self.build_with(&text, spans, &wider, spec, look, scale)
    }

    /// `wider` says how much wider the letters at these places are, in logical pixels.
    fn build_with(
        &mut self,
        text: &str,
        spans: &[Span],
        wider: &[(usize, f32)],
        spec: &TextSpec,
        look: &Look,
        scale: f32,
    ) -> parley::Layout<Ink> {
        let defaults = self.properties(spec.styled(look), look, scale);
        let own: Vec<_> = spans
            .iter()
            .map(|span| {
                let mut own = span
                    .style
                    .map(|style| self.properties(look.text(style), look, scale))
                    .unwrap_or_default();
                own.push(StyleProperty::Brush(span.ink));
                own.push(StyleProperty::Underline(span.underline));
                (span.range.clone(), own)
            })
            .collect();
        let text: Cow<str> = if !spec.overflow.wraps() && text.contains(['\n', '\r']) {
            Cow::Owned(text.replace(['\n', '\r'], " "))
        } else {
            Cow::Borrowed(text)
        };
        let language = self
            .fallbacks
            .prepare(&text, &mut self.fonts.collection, look);
        let mut builder = self
            .layouts
            .ranged_builder(&mut self.fonts, &text, scale, true);
        for property in defaults {
            builder.push_default(property);
        }
        if language.is_some() {
            builder.push_default(StyleProperty::Locale(language));
        }
        if spec.overflow == Overflow::Wrap && spec.width != Some(0) {
            // A word that is wider than the room, such as a path, goes on in the next line and not beyond the edge.
            builder.push_default(StyleProperty::OverflowWrap(OverflowWrap::BreakWord));
        }
        for (range, own) in own {
            let range = range.start.min(text.len())..range.end.min(text.len());
            if !range.is_empty()
                && text.is_char_boundary(range.start)
                && text.is_char_boundary(range.end)
            {
                for property in own {
                    builder.push(property, range.clone());
                }
            }
        }
        for (at, more) in wider {
            builder.push(StyleProperty::LetterSpacing(*more), *at..*at + 1);
        }
        builder.build(&*text)
    }

    /// The name of a family with the one font asked for, changed so that every letter is a whole number of pixels
    /// wide at this size. `None` if the font isn't there, or has no pixel letters and should.
    fn fit(&mut self, family: &str, fit: Fit, weight: u16) -> Option<String> {
        let key = (family.to_string(), fit, weight);
        if let Some(known) = self.fitted.get(&key) {
            return known.clone();
        }
        let made = self.make_fitted(family, fit, weight);
        self.fitted.insert(key, made.clone());
        made
    }

    fn make_fitted(&mut self, family: &str, fit: Fit, weight: u16) -> Option<String> {
        let wanted = FontWeight::new(f32::from(weight));
        let info = self.fonts.collection.family_by_name(family)?;
        let font = info
            .match_font(FontWidth::NORMAL, FontStyle::Normal, wanted, false)?
            .clone();
        let bytes = match font.source().kind() {
            SourceKind::Memory(blob) => blob.data().to_vec(),
            SourceKind::Path(path) => std::fs::read(path).ok()?,
        };
        let bytes = match fit {
            Fit::Pixels(size) => fitting::pixel_letters(bytes, size as f32 / PARTS)?,
            Fit::Rounded(size) => fitting::whole_pixels(bytes, size as f32 / PARTS)?,
        };
        let name = format!("{family} {fit:?}, {weight}");
        let added = self.fonts.collection.register_fonts(
            Blob::new(Arc::new(bytes)),
            Some(FontInfoOverride {
                family_name: Some(&name),
                ..FontInfoOverride::default()
            }),
        );
        (!added.is_empty()).then_some(name)
    }
}

/// Where to cut a line so that the rest and an ellipsis fit: the text up to the first and from the second place stays.
fn cut(layout: &parley::Layout<Ink>, room: f32, overflow: Overflow) -> (usize, usize) {
    let clusters: Vec<(Range<usize>, f32)> = layout
        .lines()
        .flat_map(|line| line.runs().collect::<Vec<_>>())
        .flat_map(|run| run.clusters().collect::<Vec<_>>())
        .map(|cluster| (cluster.text_range(), cluster.advance()))
        .collect();
    let len = clusters.last().map_or(0, |(range, _)| range.end);
    let (mut front, mut back) = match overflow {
        Overflow::Middle => (room * 0.6, room * 0.4),
        _ => (room, 0.0),
    };
    let mut end = len;
    for (range, advance) in clusters.iter().rev() {
        if *advance > back {
            break;
        }
        back -= advance;
        end = range.start;
    }
    front += if overflow == Overflow::Middle {
        back
    } else {
        0.0
    };
    let mut start = 0;
    for (range, advance) in &clusters {
        if *advance > front || range.end > end {
            break;
        }
        front -= advance;
        start = range.end;
    }
    (start, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> (TextEngine, Arc<Look>) {
        let place = LookPlace::find();
        let (look, _) = place.load();
        (
            TextEngine::new(&place, &look).expect("the fonts of the look"),
            look,
        )
    }

    /// Letters that no font has.
    fn boxes(text: &TextLayout) -> usize {
        let lines = text.parley().lines();
        let glyphs = lines.flat_map(|line| {
            line.items()
                .filter_map(|item| match item {
                    PositionedLayoutItem::GlyphRun(run) => Some(run.glyphs().collect::<Vec<_>>()),
                    PositionedLayoutItem::InlineBox(_) => None,
                })
                .flatten()
                .collect::<Vec<_>>()
        });
        glyphs.filter(|glyph| glyph.id == 0).count()
    }

    #[test]
    fn text_stands_as_high_as_in_the_design_at_every_scale() {
        let (mut engine, look) = engine();
        for scale in [1.0, 1.5, 2.0] {
            for style in Type::ALL {
                let latin = engine.layout(&TextSpec::new("Kept 14:05", *style), &look, scale);
                // How far this font reaches above and below, in parts of its size.
                let rule = look.text(*style);
                if rule.family == Family::Ui {
                    let wanted = rule.baseline(2049.0 / 2048.0, 423.0 / 2048.0, scale);
                    assert_eq!(latin.baseline() as f32, wanted, "{style:?} at {scale}");
                }
                let arabic = engine.layout(&TextSpec::new("العربية", *style), &look, scale);
                assert_eq!(arabic.baseline(), latin.baseline(), "{style:?} at {scale}");
            }
        }
    }

    #[test]
    fn writing_with_a_font_of_its_own_comes_with_doma() {
        let (mut engine, look) = engine();
        for text in [
            "Čeština",
            "Русский",
            "Ελληνικά",
            "العربية",
            "עברית",
            "ไทย",
            "हिन्दी",
        ] {
            let laid = engine.layout(&TextSpec::new(text, Type::Body), &look, 1.0);
            assert_eq!(boxes(&laid), 0, "{text}");
        }
    }

    /// These fonts are the system's. Without them there is nothing to try.
    #[test]
    fn chinese_japanese_and_korean_come_from_the_system() {
        let (mut engine, look) = engine();
        for text in ["中文", "日本語のテキスト", "한국어"] {
            let laid = engine.layout(&TextSpec::new(text, Type::Body), &look, 1.0);
            let families = engine.families();
            if families
                .iter()
                .any(|family| family.starts_with("Noto Sans CJK"))
            {
                assert_eq!(boxes(&laid), 0, "{text}");
            } else {
                eprintln!("Noto Sans CJK isn't on this computer");
            }
        }
    }
}
