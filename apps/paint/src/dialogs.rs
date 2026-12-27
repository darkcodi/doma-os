//! The windows that ask something: whether to save, for a size, and for a color of one's own.

use std::sync::Arc;

use doma_toolkit::*;
use serde_json::json;

use crate::{
    image::{Pixel, is_possible},
    sheet::{Next, Sheet, stretched},
    tools::Tools,
};

#[derive(Debug, Clone, PartialEq)]
pub enum Dialog {
    /// Whether to save, before this.
    Unsaved(Next),
    /// Something didn't work.
    Problem { title: String, text: String },
    /// This kind of file has no place for what is see-through.
    SeeThrough {
        path: std::path::PathBuf,
        then: Option<Next>,
    },
    /// In percent.
    Stretch {
        across: f64,
        down: f64,
        together: bool,
    },
    /// In pixels.
    Size { width: f64, height: f64 },
    /// A color for the left or the right button, and its place among the others.
    Color {
        slot: usize,
        place: Option<usize>,
        mixed: Mixed,
        code: String,
    },
}

/// A color as people look for one: which, how much of it, and how light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mixed {
    /// All from 0 to 1.
    pub hue: f64,
    pub strength: f64,
    pub light: f64,
}

impl Mixed {
    pub fn of([r, g, b, _]: Pixel) -> Mixed {
        let [r, g, b] = [r, g, b].map(|part| f64::from(part) / 255.0);
        let (most, least) = (r.max(g).max(b), r.min(g).min(b));
        let (light, range) = ((most + least) / 2.0, most - least);
        if range == 0.0 {
            return Mixed {
                hue: 0.0,
                strength: 0.0,
                light,
            };
        }
        let hue = if most == r {
            (g - b) / range
        } else if most == g {
            (b - r) / range + 2.0
        } else {
            (r - g) / range + 4.0
        };
        Mixed {
            hue: (hue / 6.0).rem_euclid(1.0),
            strength: range / (1.0 - (2.0 * light - 1.0).abs()),
            light,
        }
    }

    pub fn color(self) -> Pixel {
        let wide = (1.0 - (2.0 * self.light - 1.0).abs()) * self.strength;
        let part = |shift: f64| {
            let at = (self.hue * 6.0 + shift).rem_euclid(6.0);
            let full = (2.0 - (at - 3.0).abs()).clamp(0.0, 1.0);
            // Around its own third of the circle, a color is there in full.
            let full = 1.0 - full;
            ((self.light + wide * (full - 0.5)) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        [part(0.0), part(4.0), part(2.0), 255]
    }
}

/// How a color is written on the web.
pub fn code([r, g, b, _]: Pixel) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

pub fn from_code(text: &str) -> Option<Pixel> {
    let digits = text.trim().trim_start_matches('#');
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let part = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?, 255])
}

/// What the app does after something in a dialog.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Stays,
    Closes,
    Save(Next),
    DontSave(Next),
    Stretch(f64, f64),
    Size(i32, i32),
    Color(usize, Option<usize>, Pixel),
    SaveAnyway(std::path::PathBuf, Option<Next>),
}

impl Dialog {
    pub fn color(slot: usize, place: Option<usize>, color: Pixel) -> Dialog {
        Dialog::Color {
            slot,
            place,
            mixed: Mixed::of(color),
            code: code(color),
        }
    }

    pub fn window(&self, key: String, parent: &str) -> WindowSpec {
        match self {
            Dialog::Unsaved(_) | Dialog::Problem { .. } | Dialog::SeeThrough { .. } => {
                let title = match self {
                    Dialog::Problem { title, .. } => title.as_str(),
                    _ => "Paint",
                };
                WindowSpec::alert(key, title, parent)
            }
            Dialog::Stretch { .. } => WindowSpec::dialog(key, "Stretch", parent, 300.0),
            Dialog::Size { .. } => WindowSpec::dialog(key, "Attributes", parent, 300.0),
            Dialog::Color { .. } => WindowSpec {
                size: Extent::Fit,
                ..WindowSpec::dialog(key, "Edit colors", parent, 0.0)
            },
        }
    }

    pub fn event(&mut self, id: &str, what: &What) -> Outcome {
        if matches!(what, What::Close | What::Cancel)
            || (id, what) == ("paint.cancel", &What::Activate)
        {
            return Outcome::Closes;
        }
        match (self, id, what) {
            (Dialog::Unsaved(next), "paint.ask.save", What::Activate) => {
                Outcome::Save(next.clone())
            }
            (Dialog::Unsaved(next), "paint.ask.dont-save", What::Activate) => {
                Outcome::DontSave(next.clone())
            }
            (Dialog::Problem { .. }, "paint.ok", What::Activate) => Outcome::Closes,
            (Dialog::SeeThrough { path, then }, "paint.ok", What::Activate) => {
                Outcome::SaveAnyway(path.clone(), then.clone())
            }
            (
                Dialog::Stretch {
                    across,
                    down,
                    together,
                },
                _,
                _,
            ) => {
                match (id, what) {
                    ("paint.stretch.across", What::Change(Value::Number(to))) => {
                        *across = *to;
                        if *together {
                            *down = *to;
                        }
                    }
                    ("paint.stretch.down", What::Change(Value::Number(to))) => {
                        *down = *to;
                        if *together {
                            *across = *to;
                        }
                    }
                    ("paint.stretch.together", What::Change(Value::Bool(on))) => {
                        *together = *on;
                        if *on {
                            *down = *across;
                        }
                    }
                    ("paint.ok", What::Activate) => return Outcome::Stretch(*across, *down),
                    _ => {}
                }
                Outcome::Stays
            }
            (Dialog::Size { width, height }, _, _) => {
                match (id, what) {
                    ("paint.size.width", What::Change(Value::Number(to))) => *width = *to,
                    ("paint.size.height", What::Change(Value::Number(to))) => *height = *to,
                    ("paint.ok", What::Activate) => {
                        return Outcome::Size(*width as i32, *height as i32);
                    }
                    _ => {}
                }
                Outcome::Stays
            }
            (
                Dialog::Color {
                    slot,
                    place,
                    mixed,
                    code: written,
                },
                _,
                _,
            ) => {
                let mut color = mixed.color();
                match (id, what) {
                    ("paint.ok", What::Activate) => return Outcome::Color(*slot, *place, color),
                    ("paint.mix", What::Custom(at)) => {
                        let part = |name: &str, own: f64| at[name].as_f64().unwrap_or(own);
                        mixed.hue = part("hue", mixed.hue);
                        mixed.strength = part("strength", mixed.strength);
                        mixed.light = part("light", mixed.light);
                        *written = code(mixed.color());
                    }
                    ("paint.mix.code", What::Change(Value::Text(text))) => {
                        *written = text.clone();
                        if let Some(color) = from_code(text) {
                            *mixed = Mixed::of(color);
                        }
                    }
                    (_, What::Change(Value::Number(to))) => {
                        let part = ["paint.mix.red", "paint.mix.green", "paint.mix.blue"];
                        if let Some(part) = part.iter().position(|part| *part == id) {
                            color[part] = to.clamp(0.0, 255.0) as u8;
                            *mixed = Mixed::of(color);
                            *written = code(color);
                        }
                    }
                    _ => {}
                }
                Outcome::Stays
            }
            _ => Outcome::Stays,
        }
    }

    pub fn view(&self, sheet: &Sheet, tools: &Tools, cx: &ViewCx) -> View {
        let cancel = || button("paint.cancel", "Cancel").on_escape();
        let pixels = |(width, height): (i32, i32)| match is_possible(
            width.max(0) as u32,
            height.max(0) as u32,
        ) {
            true => (true, format!("The picture gets {width} × {height} pixels.")),
            false => (false, "That is larger than Paint can work on.".to_string()),
        };
        match self {
            Dialog::Unsaved(next) => alert(
                "paint.ask",
                "warning",
                format!("Save the changes to {}?", sheet.name()),
                match next {
                    Next::Close => "They are lost if you close Paint without saving them.",
                    _ => "They are lost if you go on without saving them.",
                },
                [
                    button("paint.ask.save", "Save").on_return(),
                    button("paint.ask.dont-save", "Don't save"),
                    cancel(),
                ],
            ),
            Dialog::Problem { title, text } => alert(
                "paint.problem",
                "error",
                title.as_str(),
                text.as_str(),
                [button("paint.ok", "OK").on_return().on_escape()],
            ),
            Dialog::SeeThrough { path, .. } => alert(
                "paint.see-through",
                "warning",
                "A part of the picture is transparent, and becomes white in this file",
                format!(
                    "{} can't keep that. As PNG, everything stays as it is.",
                    crate::files::Form::of(path).unwrap_or_default().name()
                ),
                [button("paint.ok", "Save").on_return(), cancel()],
            ),
            Dialog::Stretch {
                across,
                down,
                together,
            } => {
                let own = sheet.selected_size();
                let to = stretched(own, (*across, *down));
                let (fits, words) = pixels(to);
                let words = match sheet.doc.selection() {
                    Some(_) if fits => format!("The selection gets {} × {} pixels.", to.0, to.1),
                    _ => words,
                };
                let percent = |id: &str, value: f64| {
                    let field = number_field(id, value, 1.0..=5000.0).step(10.0).width(64.0);
                    row([field, text("%")]).gap(6.0).align(Align::Center)
                };
                asked(
                    [
                        form([
                            line("Width", percent("paint.stretch.across", *across)),
                            line("Height", percent("paint.stretch.down", *down)),
                        ])
                        .label_width(Track::Is(Len::Px(70.0))),
                        check_box("paint.stretch.together", "Keep the shape", *together),
                        label("paint.stretch.size", words).soft(),
                    ],
                    [button("paint.ok", "OK").on_return().enabled(fits), cancel()],
                )
            }
            Dialog::Size { width, height } => {
                let (fits, words) = pixels((*width as i32, *height as i32));
                let field = |id: &str, value: f64| {
                    let field = number_field(id, value, 1.0..=30000.0).width(64.0);
                    row([field, text("pixels")]).gap(6.0).align(Align::Center)
                };
                let words = match fits {
                    true => "What is cut off is gone. New room gets the background color.".into(),
                    false => words,
                };
                asked(
                    [
                        form([
                            line("Width", field("paint.size.width", *width)),
                            line("Height", field("paint.size.height", *height)),
                        ])
                        .label_width(Track::Is(Len::Px(70.0))),
                        label("paint.size.note", words).wrapped().soft(),
                    ],
                    [button("paint.ok", "OK").on_return().enabled(fits), cancel()],
                )
            }
            Dialog::Color {
                mixed,
                code: written,
                slot,
                ..
            } => {
                let size = &cx.look().size.paint;
                let color = mixed.color();
                let part = |id: &str, name: &str, at: usize| {
                    let field = number_field(id, f64::from(color[at]), 0.0..=255.0);
                    line(name, field.width(52.0))
                };
                let mixer = View::of("paint.mix", Kit::ColorWell, Mixer { mixed: *mixed })
                    .name("All colors")
                    .value(code(color))
                    .size(size.mixer[0] + size.strip + GAP, size.mixer[1]);
                let beside = View::of(
                    "paint.mix.now",
                    Kit::ColorWell,
                    Plain {
                        now: color,
                        before: tools.colors[*slot],
                    },
                )
                .name("The new color above the one before")
                .value(code(color))
                .surface(Part::Sunk)
                .size(60.0, 44.0);
                let is_code = from_code(written).is_some();
                let fields = form([
                    part("paint.mix.red", "Red", 0),
                    part("paint.mix.green", "Green", 1),
                    part("paint.mix.blue", "Blue", 2),
                    line(
                        "Code",
                        text_field("paint.mix.code", written.as_str())
                            .invalid(!is_code)
                            .width(66.0),
                    ),
                ])
                .label_width(Track::Is(Len::Px(40.0)));
                asked(
                    [row([mixer, column([beside, fields]).gap(10.0)])
                        .gap(14.0)
                        .align(Align::Start)],
                    [
                        button("paint.ok", "OK").on_return().enabled(is_code),
                        cancel(),
                    ],
                )
            }
        }
    }
}

/// Between the mixer and the strip beside it.
const GAP: f32 = 10.0;

fn asked(content: impl IntoIterator<Item = View>, foot: impl IntoIterator<Item = View>) -> View {
    let content = column(content).gap(12.0).paddings(14.0, 14.0, 4.0, 14.0);
    column([content, buttons(foot).paddings(8.0, 14.0, 12.0, 14.0)])
}

/// A field with all colors, and a strip with one of them from dark to light.
#[derive(Debug, Clone, PartialEq)]
struct Mixer {
    mixed: Mixed,
}

#[derive(Default)]
struct Mixing {
    /// The field and the strip in this size, and the color of the strip.
    made: Option<(Size, Arc<Picture>)>,
    strip: Option<(Size, Mixed, Arc<Picture>)>,
    /// Which of the two the hand holds.
    held: Option<bool>,
}

impl Mixer {
    fn places(&self, rect: Rect, look: &Look, px: impl Fn(f32) -> i32) -> (Rect, Rect) {
        let strip = px(look.size.paint.strip);
        let field = rect.inset_by(0, 0, strip + px(GAP), 0);
        let strip = Rect::new(rect.right() - strip, rect.y, strip, rect.height);
        (field, strip)
    }
}

fn picture(size: Size, color: impl Fn(f64, f64) -> Pixel) -> Arc<Picture> {
    let part = |at: i32, all: i32| (f64::from(at) + 0.5) / f64::from(all);
    let row = |y: i32| (0..size.width).map(move |x| (x, y));
    let pixels = (0..size.height).flat_map(row);
    Arc::new(Picture {
        width: size.width as u32,
        height: size.height as u32,
        pixels: pixels
            .map(|(x, y)| color(part(x, size.width), part(y, size.height)))
            .collect(),
    })
}

impl Control for Mixer {
    fn draw(&self, cx: &mut DrawCx) {
        let scale = cx.scale();
        let (field, strip) = self.places(cx.rect(), cx.look, |logical| px(logical, scale));
        let line = cx.px(2.0);
        for place in [field, strip] {
            cx.surface(Part::Sunk, place);
        }
        let (field, strip) = (field.inset(line), strip.inset(line));
        let mixed = self.mixed;
        let made = &mut cx.state::<Mixing>().made;
        let all = match made {
            Some((size, picture)) if *size == field.size() => picture.clone(),
            _ => {
                let new = picture(field.size(), |hue, down| {
                    let strength = 1.0 - down;
                    Mixed {
                        hue,
                        strength,
                        light: 0.5,
                    }
                    .color()
                });
                *made = Some((field.size(), new.clone()));
                new
            }
        };
        cx.push(Op::Picture {
            picture: all,
            rect: field,
            opacity: 1.0,
        });
        let kept = &mut cx.state::<Mixing>().strip;
        let one = match kept {
            Some((size, of, picture)) if (*size, *of) == (strip.size(), mixed) => picture.clone(),
            _ => {
                let new = picture(strip.size(), |_, down| {
                    Mixed {
                        light: 1.0 - down,
                        ..mixed
                    }
                    .color()
                });
                *kept = Some((strip.size(), mixed, new.clone()));
                new
            }
        };
        cx.push(Op::Picture {
            picture: one,
            rect: strip,
            opacity: 1.0,
        });
        let at = |part: f64, from: i32, all: i32| from + (part * f64::from(all - 1)).round() as i32;
        let (x, y) = (
            at(mixed.hue, field.x, field.width),
            at(1.0 - mixed.strength, field.y, field.height),
        );
        let (one, ink, light) = (cx.px(1.0), cx.color(Paint::Ink), cx.color(Paint::Doc));
        cx.clip(cx.rect());
        for (long, wide, color) in [(6, 3, light), (5, 1, ink)] {
            let (long, half) = (cx.px(long as f32), one * wide / 2);
            cx.fill(
                Rect::new(x - long, y - half, long * 2 + one, one * wide).intersect(field),
                color,
            );
            cx.fill(
                Rect::new(x - half, y - long, one * wide, long * 2 + one).intersect(field),
                color,
            );
        }
        let y = at(1.0 - mixed.light, strip.y, strip.height);
        for (wide, color) in [(3, light), (1, ink)] {
            let line = Rect::new(strip.x, y - one * wide / 2, strip.width, one * wide);
            cx.fill(line.intersect(strip), color);
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let scale = cx.scale();
        let whole = Rect::from_size(cx.rect().size());
        let (field, strip) = self.places(whole, cx.look(), |logical| px(logical, scale));
        let at = match input {
            Input::Press {
                button: MouseButton::Left,
                at,
                ..
            } => {
                let on_strip = at.x >= strip.x - (strip.x - field.right()) / 2;
                cx.state::<Mixing>().held = Some(on_strip);
                *at
            }
            Input::Move { at } => *at,
            Input::Release { .. } | Input::Lost => {
                cx.state::<Mixing>().held = None;
                return true;
            }
            _ => return false,
        };
        let part = |at: i32, from: i32, all: i32| {
            (f64::from(at - from) / f64::from(all.max(1))).clamp(0.0, 1.0)
        };
        let told = match cx.state::<Mixing>().held {
            None => return false,
            Some(true) => json!({ "light": 1.0 - part(at.y, strip.y, strip.height) }),
            Some(false) => {
                let (hue, down) = (
                    part(at.x, field.x, field.width),
                    part(at.y, field.y, field.height),
                );
                // Whoever looks for a color in the field should see one, also if the last one was black or white.
                let light = match self.mixed.light {
                    light if (0.02..=0.98).contains(&light) => light,
                    _ => 0.5,
                };
                json!({ "hue": hue.min(0.9999), "strength": 1.0 - down, "light": light })
            }
        };
        cx.tell(What::Custom(told));
        true
    }

    fn interactive(&self) -> bool {
        true
    }

    fn cursor(&self) -> Cursor {
        Cursor::Cross
    }
}

/// The new color above the one before.
#[derive(Debug, Clone, PartialEq)]
struct Plain {
    now: Pixel,
    before: Pixel,
}

impl Control for Plain {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect().inset(cx.px(2.0));
        let color = |[r, g, b, a]: Pixel| Color::new(r, g, b, a);
        let half = place.height / 2;
        cx.fill(
            Rect::new(place.x, place.y, place.width, half),
            color(self.now),
        );
        cx.fill(place.inset_by(0, half, 0, 0), color(self.before));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_color_is_mixed_as_it_is() {
        for r in (0..=255).step_by(15) {
            for g in (0..=255).step_by(15) {
                for b in (0..=255).step_by(15) {
                    let color = [r as u8, g as u8, b as u8, 255];
                    assert_eq!(Mixed::of(color).color(), color);
                    assert_eq!(from_code(&code(color)), Some(color));
                }
            }
        }
        for wrong in ["", "#12345", "#12345g", "red", "äöü"] {
            assert_eq!(from_code(wrong), None);
        }
    }
}
