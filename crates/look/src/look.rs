use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::LazyLock;

use serde::Deserialize;
use toml::Spanned;
use toml::de::{DeTable, DeValue};

use crate::size::Sizes;
use crate::surface::Changes;
use crate::{Color, Paint, Part, State, Surface, Type};

/// Everything `look.toml` says, checked and with every reference followed.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub font: Fonts,
    pub icon: IconRules,
    pub size: Sizes,
    colors: Vec<Color>,
    texts: Vec<TextStyle>,
    /// For every part one per state.
    surfaces: Vec<Surface>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fonts {
    /// The family for the interface.
    pub ui: String,
    /// The family where all characters are equally wide.
    pub mono: String,
    pub files: Vec<String>,
    /// For writing the other two don't have, by script, such as `Arab`.
    pub fallback: BTreeMap<String, Fallback>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fallback {
    pub family: String,
    /// Empty if the family doesn't come with Doma, because it is too big. The system then has it.
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Family {
    #[default]
    Ui,
    Mono,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(try_from = "TextTable")]
pub struct TextStyle {
    pub family: Family,
    pub size: f32,
    /// The height of a line.
    pub line: f32,
    pub weight: u16,
    /// All digits are equally wide, so that numbers below each other line up and a clock doesn't jump.
    pub even_digits: bool,
}

impl TextStyle {
    /// How far below the top of its line the text stands, in whole physical pixels. `ascent` and `descent` are how far
    /// the font reaches above and below that, in parts of its size. This is the rule of the browser that shows the
    /// design, so text in Doma is as high as there.
    pub fn baseline(&self, ascent: f32, descent: f32, scale: f32) -> f32 {
        // Both are rounded up, but not for less than a 64th of a pixel.
        let whole = |part: f32| ((part * self.size * 64.0).round() / 64.0).ceil();
        let baseline = ((self.line + whole(ascent) - whole(descent)) / 2.0).round();
        (baseline * scale).round()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextTable {
    #[serde(default)]
    family: Family,
    size: f32,
    line: f32,
    weight: u16,
    digits: Option<String>,
}

impl TryFrom<TextTable> for TextStyle {
    type Error = String;

    fn try_from(t: TextTable) -> Result<TextStyle, String> {
        if !(4.0..=400.0).contains(&t.size) || !(t.size * 0.8..=t.size * 4.0).contains(&t.line) {
            return Err("text has a size from 4 to 400, and a line at least about as high".into());
        }
        if !(100..=900).contains(&t.weight) {
            return Err("a weight goes from 100 to 900".into());
        }
        Ok(TextStyle {
            family: t.family,
            size: t.size,
            line: t.line,
            weight: t.weight,
            even_digits: match t.digits.as_deref() {
                None => false,
                Some("even") => true,
                Some(_) => return Err("digits can only be \"even\"".into()),
            },
        })
    }
}

/// How icons are drawn at each size and in each state.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct IconRules {
    /// The outline for icons up to a size, in units of the drawing.
    pub outline: Vec<(f32, f32)>,
    /// Icons from this size on have a shadow on the ground.
    pub shadow_from: f32,
    pub temporary: Pale,
    /// How bright a selected icon still is.
    pub selected: f32,
    pub selected_on_desk: f32,
    /// How opaque a glyph is while its thing is off.
    pub off: f32,
    /// Other names for icons.
    pub same: BTreeMap<String, String>,
}

/// How something is drawn that won't last.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pale {
    pub saturation: f32,
    pub brightness: f32,
    pub outline: Color,
    pub dash: [f32; 2],
}

/// What is wrong with a look file, one sentence each, with the place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LookError {
    pub problems: Vec<String>,
}

impl fmt::Display for LookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.problems.join("\n"))
    }
}

impl std::error::Error for LookError {}

impl LookError {
    pub(crate) fn one(problem: String) -> LookError {
        LookError {
            problems: vec![problem],
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    color: BTreeMap<Spanned<String>, Color>,
    font: Fonts,
    text: BTreeMap<Spanned<String>, TextStyle>,
    icon: IconRules,
    surface: BTreeMap<Spanned<String>, SurfaceTable>,
    size: Sizes,
}

/// `Changes` once more, because serde can't refuse unknown keys in a flattened struct.
#[derive(Clone, Deserialize)]
#[serde(from = "RawSurface")]
struct SurfaceTable {
    like: Option<String>,
    rest: Changes,
    states: [Changes; 5],
}

macro_rules! raw_surface {
    ($($field:ident: $kind:ty),*) => {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawSurface {
            like: Option<String>,
            #[serde(default)] hover: Changes,
            #[serde(default)] pressed: Changes,
            #[serde(default)] selected: Changes,
            #[serde(default)] disabled: Changes,
            #[serde(default)] focus: Changes,
            $($field: Option<$kind>),*
        }
        impl From<RawSurface> for SurfaceTable {
            fn from(raw: RawSurface) -> SurfaceTable {
                SurfaceTable {
                    like: raw.like,
                    rest: Changes { $($field: raw.$field),* },
                    states: [raw.hover, raw.pressed, raw.selected, raw.disabled, raw.focus],
                }
            }
        }
    };
}
raw_surface!(
    shadow: Vec<crate::Shadow>, outer: crate::Sides, ring: Vec<crate::Ring>, border: crate::Sides, dashed: bool,
    fill: crate::Fill, pattern: crate::Pattern, inner: crate::Sides, radius: f32, ink: Color, text: Type
);

const STATES: usize = State::ALL.len();

impl Look {
    /// The look that is compiled in.
    pub fn built_in() -> &'static Look {
        static LOOK: LazyLock<Look> = LazyLock::new(|| {
            // A test reads the same file, so this can't fail in a program that was built.
            Look::parse(crate::place::LOOK, "look.toml")
                .unwrap_or_else(|e| panic!("the look that comes with Doma is broken:\n{e}"))
        });
        &LOOK
    }

    /// Reads and checks a look. `name` stands in front of every problem.
    pub fn parse(text: &str, name: &str) -> Result<Look, LookError> {
        let at = |offset: usize| {
            let line = text.as_bytes()[..offset.min(text.len())]
                .iter()
                .filter(|b| **b == b'\n')
                .count()
                + 1;
            format!("{name}:{line}")
        };
        let told = |e: toml::de::Error| {
            let message = e.message().trim().replace('\n', ", ");
            LookError::one(format!(
                "{}: {message}",
                e.span().map_or(name.to_owned(), |s| at(s.start))
            ))
        };

        let mut table = DeTable::parse(text).map_err(told)?;
        let mut problems = follow_references(table.get_mut(), &at);
        if !problems.is_empty() {
            return Err(LookError { problems });
        }
        let file = File::deserialize(toml::Deserializer::from(table)).map_err(told)?;

        let colors = every(
            Paint::ALL,
            Paint::name,
            file.color,
            "color",
            &at,
            &mut problems,
        );
        let texts = every(Type::ALL, Type::name, file.text, "text", &at, &mut problems);
        let tables = every(
            Part::ALL,
            Part::name,
            file.surface,
            "surface",
            &at,
            &mut problems,
        );
        let mut surfaces = Vec::with_capacity(tables.len() * STATES);
        if problems.is_empty() {
            for part in Part::ALL {
                match states(*part, &tables) {
                    Ok(states) => surfaces.extend(
                        states
                            .into_iter()
                            .map(|s| s.finish(colors[Paint::Ink as usize])),
                    ),
                    Err(problem) => problems.push(format!("{name}: {problem}")),
                }
            }
        }

        file.size.each("size", &mut |path, value| {
            if !(0.0..=10_000.0).contains(&value) {
                problems.push(format!(
                    "{name}: {path} is {value}. Sizes go from 0 to 10000"
                ));
            }
        });
        let icon = &file.icon;
        if icon.outline.is_empty() || !icon.outline.is_sorted_by(|a, b| a.0 < b.0) {
            problems.push(format!("{name}: icon.outline needs sizes that go up"));
        }
        let light = [icon.selected, icon.selected_on_desk, icon.off];
        if light.iter().any(|l| !(0.0..=1.0).contains(l)) {
            problems.push(format!(
                "{name}: selected, selected-on-desk and off in [icon] go from 0 to 1"
            ));
        }
        for file in file
            .font
            .files
            .iter()
            .chain(file.font.fallback.values().flat_map(|f| &f.files))
        {
            if file.contains('/') || file.starts_with('.') {
                problems.push(format!(
                    "{name}: \"{file}\" isn't the name of a file in the folder fonts"
                ));
            }
        }
        if !problems.is_empty() {
            return Err(LookError { problems });
        }
        Ok(Look {
            font: file.font,
            icon: file.icon,
            size: file.size,
            colors,
            texts,
            surfaces,
        })
    }

    pub fn color(&self, paint: Paint) -> Color {
        self.colors[paint as usize]
    }

    pub fn text(&self, style: Type) -> TextStyle {
        self.texts[style as usize]
    }

    /// The family of a style, by its name.
    pub fn family(&self, style: Type) -> &str {
        match self.text(style).family {
            Family::Ui => &self.font.ui,
            Family::Mono => &self.font.mono,
        }
    }

    /// How a part looks. A state the look says nothing about is the same as [`State::Rest`].
    pub fn surface(&self, part: Part, state: State) -> &Surface {
        &self.surfaces[part as usize * STATES + state as usize]
    }
}

/// Replaces `"@name"` everywhere outside `[color]` with the color of that name.
fn follow_references(root: &mut DeTable<'_>, at: &dyn Fn(usize) -> String) -> Vec<String> {
    let colors: BTreeMap<String, String> = root
        .get("color")
        .and_then(|c| c.get_ref().as_table())
        .map(|table| {
            table.iter().filter_map(|(k, v)| {
                Some((k.get_ref().to_string(), v.get_ref().as_str()?.to_owned()))
            })
        })
        .into_iter()
        .flatten()
        .collect();
    fn walk(
        value: &mut Spanned<DeValue<'_>>,
        colors: &BTreeMap<String, String>,
        wrong: &mut dyn FnMut(usize, &str),
    ) {
        let start = value.span().start;
        match value.get_mut() {
            DeValue::String(text) => {
                if let Some(name) = text.strip_prefix('@') {
                    match colors.get(name) {
                        Some(color) => *text = Cow::Owned(color.clone()),
                        None => wrong(start, name),
                    }
                }
            }
            DeValue::Array(values) => values.iter_mut().for_each(|v| walk(v, colors, wrong)),
            DeValue::Table(values) => values.iter_mut().for_each(|(_, v)| walk(v, colors, wrong)),
            _ => {}
        }
    }
    let mut problems = Vec::new();
    for (key, value) in root.iter_mut() {
        if key.get_ref() != "color" {
            walk(value, &colors, &mut |offset, name| {
                problems.push(format!("{}: [color] has no \"{name}\"", at(offset)))
            });
        }
    }
    problems
}

/// One value for every name, in their order. Notes names that are missing or that nobody knows.
fn every<N: Copy, T>(
    all: &[N],
    name: fn(N) -> &'static str,
    mut found: BTreeMap<Spanned<String>, T>,
    table: &str,
    at: &dyn Fn(usize) -> String,
    problems: &mut Vec<String>,
) -> Vec<T> {
    let mut values = Vec::with_capacity(all.len());
    for one in all {
        match found.remove(&Spanned::new(0..0, name(*one).to_owned())) {
            Some(value) => values.push(value),
            None => problems.push(format!("[{table}] lacks \"{}\"", name(*one))),
        }
    }
    problems.extend(found.keys().map(|key| {
        format!(
            "{}: nothing uses \"{}\" in [{table}]",
            at(key.span().start),
            key.get_ref()
        )
    }));
    values
}

/// A part in all its states, with everything it takes over from others.
fn states(part: Part, tables: &[SurfaceTable]) -> Result<[Changes; STATES], String> {
    let mut chain = vec![part];
    while let Some(like) = &tables[chain[chain.len() - 1] as usize].like {
        let next = Part::from_name(like).ok_or_else(|| {
            format!(
                "surface.{} is like \"{like}\", which doesn't exist",
                part.name()
            )
        })?;
        if chain.contains(&next) {
            return Err(format!("surface.{} is like itself in the end", part.name()));
        }
        chain.push(next);
    }
    // From the one it all starts with to the part itself.
    let (mut rest, mut states) = (Changes::default(), [const { None::<Changes> }; 5]);
    for part in chain.iter().rev() {
        let table = &tables[*part as usize];
        rest = table.rest.over(&rest);
        for (state, more) in states.iter_mut().zip(&table.states) {
            *state = Some(more.over(&state.take().unwrap_or_default()));
        }
    }
    let [hover, pressed, selected, disabled, focus] =
        states.map(|s| s.unwrap_or_default().over(&rest));
    Ok([rest, hover, pressed, selected, disabled, focus])
}
