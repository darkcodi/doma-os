//! What the greeter and the lock screen look like: the wallpaper, a large clock and one small window.

use crate::card::{CAPS_LOCK, Card};
use crate::clock::Clock;
use crate::field::{hidden_field, open_field};
use crate::layouts::Layouts;
use doma_toolkit::{
    Align, Color, Control, DrawCx, Icon, Kit, Lay, Len, MeasureCx, Op, Paint, Part, Picture, Point,
    RichText, Size, Space, TextSpec, Type, View, ViewCx, button, column, icon_as, label, rich, row,
    spacer, stack,
};
use std::sync::Arc;

/// The words that are different on the greeter and on the lock screen.
#[derive(Debug, Clone, Copy)]
pub struct Words {
    /// All IDs begin with it: `lock`.
    pub app: &'static str,
    /// On the tab of the window.
    pub title: &'static str,
    /// The name of an icon.
    pub icon: &'static str,
    /// The button.
    pub submit: &'static str,
    /// The part of the button's ID behind the dot.
    pub submit_id: &'static str,
}

impl Words {
    pub fn id(&self, name: &str) -> String {
        format!("{}.{name}", self.app)
    }
}

/// A whole display.
pub struct Cover {
    pub words: Words,
    /// `None` until it is drawn.
    pub wallpaper: Option<Arc<Picture>>,
    pub clock: Clock,
    /// The window in the middle. Only on the display that has the keyboard, or it would seem to be on all of them.
    pub window: Option<View>,
    /// At the lower left: `Your windows are still open`.
    pub remark: String,
    /// At the lower right.
    pub corner: Vec<View>,
}

impl Cover {
    pub fn view(self, cx: &ViewCx) -> View {
        let (width, height) = cx.window_size();
        let sizes = &cx.look().size;
        let (cover, tab) = (&sizes.cover, &sizes.tab);
        let [own_width, own_height] = cover.window;
        // Whole pixels, so that every line of the window stays sharp.
        let top = ((height - own_height) / 2.0).round();
        let left = ((width - own_width) / 2.0).round().max(0.0);
        let window_top = (top + cover.window_below - tab.height + tab.overlap).max(0.0);
        let words = self.words;
        let clock = column([
            on_wallpaper(words.id("clock"), self.clock.time, Type::CoverClock),
            on_wallpaper(words.id("date"), self.clock.date, Type::CoverDate),
        ])
        .align(Align::Center)
        .pinned(0, (top - cover.clock_above).max(0.0), 0, Len::Auto);
        let window = self
            .window
            .map(|window| window.width(own_width).at(left, window_top));
        let remark = on_wallpaper(words.id("remark"), self.remark, Type::Body).pinned(
            cover.who[0],
            Len::Auto,
            Len::Auto,
            cover.who[1],
        );
        let corner =
            row(self.corner)
                .gap(8)
                .pinned(Len::Auto, Len::Auto, cover.corner[0], cover.corner[1]);
        let backdrop = Backdrop {
            picture: self.wallpaper,
        };
        let backdrop = View::of("", Kit::Image, backdrop).pinned(0, 0, 0, 0);
        stack([backdrop, clock, remark, corner].into_iter().chain(window))
            .size(Len::Part(1.0), Len::Part(1.0))
    }
}

/// What stands in the small window.
pub struct Window<'a> {
    pub words: Words,
    /// Above the field: who signs in, or a way to say it.
    pub who: Vec<View>,
    pub card: &'a Card,
    /// The line below the field, if it isn't the one of the card.
    pub note: Option<crate::card::Note>,
    /// Whether anything can be typed: always, until the password was right.
    pub open: bool,
    pub caps_lock: bool,
}

impl Window<'_> {
    pub fn view(self, cx: &ViewCx) -> View {
        let words = self.words;
        let sizes = &cx.look().size;
        let id = words.id("password");
        let field = if self.card.is_hidden() {
            hidden_field(id, self.card.question(), self.card.typed())
        } else {
            open_field(id, self.card.question(), self.card.typed().expose())
        };
        let mut body = self.who;
        body.push(field.first_focus().disabled(!self.open));
        body.extend(self.note.map(|note| {
            label(words.id("message"), note.text)
                .wrapped()
                .value(if note.wrong { "wrong" } else { "busy" })
                .ink(if note.wrong {
                    Paint::No
                } else {
                    Paint::InkSoft
                })
                .margins(6, 0, 0, 0)
        }));
        body.push(spacer().min_height(4));
        let caps_lock = label(words.id("caps-lock"), CAPS_LOCK).ink(Paint::Warn);
        let submit = button(words.id(words.submit_id), words.submit)
            .on_return()
            .disabled(!self.open || !self.card.can_submit());
        body.push(
            row(self
                .caps_lock
                .then_some(caps_lock)
                .into_iter()
                .chain([spacer(), submit]))
            .gap(sizes.button.between),
        );
        framed(cx, words.title, words.icon, column(body))
    }
}

/// `Ana on desktop`
pub fn who(id: String, name: &str, computer: Option<&str>) -> View {
    let mut text = RichText::new().styled(name, Type::Lead);
    if let Some(computer) = computer {
        text = text.soft(&format!(" on {computer}"));
    }
    rich(id, text).margins(0, 0, 9, 0)
}

/// A button with the keyboard layout in use, where there is more than one. It goes on to the next one, because nothing can open
/// a menu over a lock screen.
pub fn layout_button(words: Words, layouts: &Layouts) -> Option<View> {
    let name = layouts.choice()?;
    Some(button(words.id("keyboard"), name))
}

/// A window as the compositor draws them, for a screen where it draws none.
fn framed(cx: &ViewCx, title: &str, icon: &str, body: View) -> View {
    let sizes = &cx.look().size;
    let [top, right, bottom, left] = sizes.alert.body;
    let picture = icon_as(Icon {
        name: icon.into(),
        size: sizes.icon,
        temporary: false,
        dims: false,
    });
    let strip = View::new()
        .surface(Part::AlertStrip)
        .width(sizes.alert.strip)
        .rigid()
        .child(picture.at(sizes.alert.icon_left, sizes.alert.icon_top));
    let inside = row([strip, body.paddings(top, right, bottom, left).grow()])
        .align(Align::Stretch)
        .surface(Part::WellFront)
        .grow();
    let tab = &sizes.tab;
    let frame = column([inside])
        .surface(Part::FrameFront)
        .padding(sizes.window.frame)
        .min_height(sizes.cover.window[1])
        .margins(tab.height - tab.overlap, 0, 0, 0);
    let tab = row([label("", title)])
        .surface(Part::TabFront)
        .height(tab.height)
        .paddings(
            0,
            sizes.cover.tab_padding,
            tab.padding_bottom,
            sizes.cover.tab_padding,
        )
        .at(0, 0);
    // The tab comes last, because it hides the line of the frame below it.
    column([frame, tab]).role(Kit::Dialog).name(title)
}

/// The wallpaper, or the color of the desk until there is one.
#[derive(Debug, Clone, PartialEq)]
struct Backdrop {
    picture: Option<Arc<Picture>>,
}

impl Control for Backdrop {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        let desk = cx.color(Paint::Desk);
        cx.fill(place, desk);
        if let Some(picture) = &self.picture {
            cx.picture(picture.clone(), place);
        }
    }
}

/// White words with a shadow, so that they can be read on any picture.
#[derive(Debug, Clone, PartialEq)]
struct OnWallpaper;

#[track_caller]
fn on_wallpaper(id: String, text: String, style: Type) -> View {
    View::of(id, Kit::Label, OnWallpaper)
        .name(text)
        .text(style)
        .ink(Paint::InkDesk)
}

impl Control for OnWallpaper {
    fn lay(&self, _: &View, _: &doma_toolkit::Look) -> Lay {
        Lay {
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn measure(&self, view: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let spec = TextSpec::new(view.name.as_str(), cx.text_style());
        cx.text(&spec).size()
    }

    fn draw(&self, cx: &mut DrawCx) {
        let name = cx.view().name.clone();
        let text = cx.lay_out(&name);
        let at = Point::new(cx.inner().x, cx.inner().y);
        let mut shades = vec![(0.0, 1.0, 95)];
        if matches!(cx.text_style(), Type::CoverClock | Type::CoverDate) {
            // Large words also get a soft glow. A few faint copies around them look the same as a blur.
            for (radius, alpha) in [(2.0f32, 7), (5.0, 5), (8.0, 3)] {
                shades.extend((0..8).map(|turn| {
                    let (y, x) = (turn as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                    (x * radius, y * radius, alpha)
                }));
            }
        }
        for (x, y, alpha) in shades {
            let by = |length: f32| (length * cx.scale()).round() as i32;
            cx.push(Op::Text {
                text: text.clone(),
                at: at.offset(by(x), by(y)),
                ink: Color {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: alpha,
                },
                tones: Vec::new(),
            });
        }
        let ink = cx.ink();
        cx.text_in(&text, at, ink);
    }
}
