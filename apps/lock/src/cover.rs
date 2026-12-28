//! What the greeter and the lock screen look like: a display in the blue of the desktop, and one dialog in the middle of it.
//!
//! The dialog that asks for the passphrase of the disk (`nix/splash`) has the same size and stands at the same place, so that
//! one goes over into the other without a jump.

use crate::card::{CAPS_LOCK, Card, Note, PASSWORD};
use crate::clock::Clock;
use crate::face::{self, face};
use crate::field::{hidden_field, open_field};
use crate::layouts::Layouts;
use doma_profile::Portrait;
use doma_toolkit::{
    Align, Control, DrawCx, Input, InputCx, Kit, Len, MeasureCx, Paint, Part, Point, Rect, Size,
    Space, State, TextSpec, Track, Type, View, ViewCx, What, balloon, button, buttons, click,
    column, form, label, line, row, separator, spacer, stack, tall_banner, text,
};

/// The words that are different on the greeter and on the lock screen.
#[derive(Debug, Clone, Copy)]
pub struct Words {
    /// All IDs begin with it: `lock`.
    pub app: &'static str,
    /// In the title of the dialog.
    pub title: &'static str,
    /// The button.
    pub submit: &'static str,
    /// The part of the button's ID behind the dot.
    pub submit_id: &'static str,
    /// What a balloon begins with when the reason is a long one.
    pub failed: &'static str,
}

impl Words {
    pub fn id(&self, name: &str) -> String {
        format!("{}.{name}", self.app)
    }
}

/// The line below the name of Doma, if this is a release.
pub fn version(release: Option<&str>) -> String {
    release.map_or_else(String::new, |release| format!("Version {release}"))
}

/// The dialog.
pub struct Dialog<'a> {
    pub words: Words,
    /// `Version 1.0`
    pub version: &'a str,
    /// At the right of the banner, where somebody looks at the time.
    pub clock: Option<&'a Clock>,
    /// Beside all of it, if they have chosen one.
    pub picture: Option<Portrait>,
    /// Beside **Name**: who it is, or a way to say it.
    pub who: View,
    pub computer: Option<&'a str>,
    pub card: &'a Card,
    /// What is going on or went wrong.
    pub note: Option<Note>,
    /// Whether anything can be typed: always, until the password was right.
    pub open: bool,
    pub layouts: &'a Layouts,
    /// Buttons beside the first one.
    pub more: Vec<View>,
}

/// A whole display. Only the one with the keyboard has the dialog, or it would seem to be on all of them. `over` hides it.
pub fn cover(words: Words, dialog: Option<Dialog>, over: Option<View>, cx: &ViewCx) -> View {
    let dialog = dialog.into_iter().flat_map(|dialog| dialog.view(cx));
    cover_with(words, dialog.chain(over))
}

/// A display with something else on it.
pub fn cover_with(words: Words, what: impl IntoIterator<Item = View>) -> View {
    stack(std::iter::once(ground()).chain(what))
        .id(words.id("cover"))
        .role(Kit::Pane)
        .name(words.title)
        .size(Len::Part(1.0), Len::Part(1.0))
}

/// A display with nothing on it.
pub fn ground() -> View {
    View::of("", Kit::Image, Ground).pinned(0, 0, 0, 0)
}

/// The blue of the desktop.
#[derive(Debug, PartialEq)]
struct Ground;

impl Control for Ground {
    fn draw(&self, cx: &mut DrawCx) {
        cx.fill(cx.rect(), cx.color(Paint::Desk));
    }
}

impl Dialog<'_> {
    /// The window, and the balloon in front of it.
    pub(crate) fn view(self, cx: &ViewCx) -> Vec<View> {
        let look = cx.look();
        let (frame, sizes) = (&look.size.window, &look.size.sign_in);
        let title = frame.title + frame.title_below;
        let (width, height) = (
            sizes.window[0] + 2.0 * frame.frame,
            sizes.window[1] + 2.0 * frame.frame + title,
        );
        let room = cx.window_size();
        let left = ((room.0 - width) / 2.0).max(0.0);
        let top = ((room.1 - height) / 2.0).max(0.0);
        let balloon = self.balloon(cx).map(|balloon| {
            let [above, _, _, side] = sizes.padding;
            // Its tail ends in the field for the password, on the second line of the form.
            let field = title + sizes.banner + above + look.size.field.height + sizes.line_gap;
            let before = match self.picture {
                Some(_) => face::size(look) + sizes.picture_gap + sizes.label_beside,
                None => sizes.label,
            };
            balloon.width(sizes.window[0] - 2.0 * side - before).at(
                left + frame.frame + side + before,
                top + frame.frame + field + look.size.field.height - 4.0,
            )
        });
        let words = self.words;
        let window = column([
            row([text(words.title)])
                .surface(Part::Title)
                .selected(true)
                .height(frame.title)
                .paddings(0.0, 0.0, 0.0, 2.0 * frame.title_left)
                .margins(0.0, 0.0, frame.title_below, 0.0),
            self.content(cx).grow(),
        ])
        .surface(Part::Window)
        .padding(frame.frame)
        .role(Kit::Dialog)
        .name(words.title)
        .size(width, height)
        .at(left, top);
        std::iter::once(window).chain(balloon).collect()
    }

    fn content(self, cx: &ViewCx) -> View {
        let words = self.words;
        let sizes = &cx.look().size.sign_in;
        let [above, right, below, left] = sizes.padding;
        let clock = self.clock.map(|clock| {
            column([
                label(words.id("clock"), clock.time.as_str()).text(Type::Heading),
                label(words.id("date"), clock.date.as_str()),
            ])
            .align(Align::End)
            .pinned(Len::Auto, 37.0, right, Len::Auto)
        });
        let banner = stack(std::iter::once(tall_banner("Doma", self.version)).chain(clock));

        // Whoever checks the password may want to know something else, and then a balloon says what.
        let question = self.card.question();
        let what = if question == PASSWORD {
            PASSWORD
        } else {
            "Answer"
        };
        let id = words.id("password");
        let field = if self.card.is_hidden() {
            hidden_field(id, question, self.card.typed())
        } else {
            open_field(id, question, self.card.typed().expose())
        };
        let busy = self.note.filter(|note| !note.wrong).map(|note| {
            label(words.id("message"), note.text)
                .value("busy")
                .soft()
                .rigid()
        });
        let computer = self.computer.map(|computer| {
            label(words.id("computer"), computer)
                .cut_middle()
                .paddings(0.0, 0.0, 0.0, 1.0)
        });
        let about = row(computer.into_iter().chain([spacer()]).chain(busy))
            .gap(8.0)
            .height(20.0)
            .grow();
        let says = |what: &str| text(what).paddings(0.0, 0.0, 0.0, 1.0);
        let field = field.first_focus().disabled(!self.open);
        let of = if self.computer.is_some() {
            "Computer"
        } else {
            ""
        };
        let form = form([
            line(says("Name"), self.who.grow()),
            line(says(what), field.grow()),
            line(says(of), about),
        ])
        .gap(0.0)
        .line_gap(sizes.line_gap);
        let form = match self.picture {
            None => form,
            Some(_) => {
                let form = form.label_width(Track::Is(Len::Px(sizes.label_beside)));
                let face = face(words.id("picture-of"), self.picture, cx.look());
                row([face, form.grow()])
                    .align(Align::Start)
                    .gap(sizes.picture_gap)
            }
        };

        let submit = button(words.id(words.submit_id), words.submit)
            .on_return()
            .disabled(!self.open || !self.card.can_submit());
        let all = std::iter::once(submit).chain(self.more);
        let foot = row([
            keyboard(words, self.layouts).unwrap_or_else(spacer).grow(),
            buttons(all.map(|button| button.width(sizes.button).paddings(0.0, 4.0, 0.0, 4.0))),
        ])
        .gap(8.0)
        .margins(11.0, 0.0, 0.0, 0.0);
        column([
            banner,
            column([form, spacer(), separator(), foot])
                .paddings(above, right, below, left)
                .grow(),
        ])
    }

    /// What somebody has to know before they go on typing.
    fn balloon(&self, cx: &ViewCx) -> Option<View> {
        let words = self.words;
        let caps_lock = cx.caps_lock() && self.open;
        let wrong = self.note.as_ref().filter(|note| note.wrong);
        let question = self.card.question();
        let view = match wrong {
            Some(note) => {
                let (title, more) = parts(&note.text, words.failed);
                let more = match caps_lock {
                    true => format!("{more} {CAPS_LOCK}."),
                    false => more.to_owned(),
                };
                balloon(words.id("message"), "warning", title, more.trim_start())
                    .name(note.text.as_str())
                    .value("wrong")
            }
            None if question != PASSWORD && self.note.is_none() => {
                balloon(words.id("question"), "info", question, "")
            }
            None if caps_lock => balloon(
                words.id("caps-lock"),
                "warning",
                CAPS_LOCK,
                "Small letters come out as capital ones.",
            ),
            None => return None,
        };
        Some(view.tail_up_at(14.0).paddings(19.0, 10.0, 7.0, 10.0))
    }
}

/// Longer sentences than this don't fit into the first line of a balloon.
const TITLE: usize = 36;

/// The first sentence, which stands in bold letters, and what follows it.
fn parts<'a>(text: &'a str, otherwise: &'a str) -> (&'a str, &'a str) {
    let (first, rest) = text.split_once(". ").unwrap_or((text, ""));
    if first.chars().count() > TITLE {
        return (otherwise, text);
    }
    (first.trim_end_matches('.'), rest)
}

/// The keyboard layout in use. Where there is more than one, a click goes on to the next, because nothing can open a menu over
/// a lock screen.
fn keyboard(words: Words, layouts: &Layouts) -> Option<View> {
    let name = layouts.name()?;
    let sign = Keyboard {
        short: layouts.short(),
        more: layouts.is_choice(),
    };
    let role = if sign.more { Kit::Button } else { Kit::Label };
    let view = View::of(words.id("keyboard"), role, sign).name(name);
    Some(match layouts.is_choice() {
        true => view.tooltip("Next keyboard layout"),
        false => view,
    })
}

/// The same in a window of the session, where the taskbar is the place to change it.
pub fn layout_in_use(id: impl Into<String>, layouts: &Layouts) -> Option<View> {
    let sign = Keyboard {
        short: layouts.short(),
        more: false,
    };
    Some(View::of(id, Kit::Label, sign).name(layouts.name()?))
}

/// `EN` on blue, and the name beside it.
#[derive(Debug, PartialEq)]
struct Keyboard {
    short: String,
    more: bool,
}

/// From the sign to the name.
const SIGN_GAP: f32 = 7.0;

impl Control for Keyboard {
    fn measure(&self, view: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let [across, down] = cx.look.size.sign_in.language;
        let name = cx.text(&TextSpec::new(view.name.as_str(), Type::Control));
        let width = cx.px(across) + cx.px(SIGN_GAP) + name.size().width;
        Size::new(width, cx.px(down).max(name.size().height))
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let [across, down] = cx.look.size.sign_in.language;
        let (across, down) = (cx.px(across), cx.px(down));
        let sign = Rect::new(rect.x, rect.y + (rect.height - down) / 2, across, down);
        let name = cx.view().name.clone();
        let left = sign.right() + cx.px(SIGN_GAP);
        let room = rect.right() - left;
        let name = cx.lay_out_as(&TextSpec::new(name, Type::Control).within(room.max(0)));
        let mood = cx.mood();
        if self.more && (mood.hover || mood.pressed) {
            let edge = Rect::from_edges(
                sign.x - cx.px(3.0),
                sign.y - cx.px(3.0),
                left + name.size().width + cx.px(4.0),
                sign.bottom() + cx.px(3.0),
            );
            let state = if mood.pressed {
                State::Pressed
            } else {
                State::Hover
            };
            cx.surface_as(Part::Tool, state, edge);
        }
        let (ground, ink) = (cx.color(Paint::Select), cx.color(Paint::SelectInk));
        cx.fill(sign, ground);
        let short = cx.lay_out_as(&TextSpec::new(self.short.as_str(), Type::Sign));
        let at = Point::new(
            sign.x + (sign.width + cx.px(1.0) - short.size().width).div_euclid(2),
            cx.middle(sign, &short),
        );
        cx.text_in(&short, at, ink);
        cx.text(&name, Point::new(left, cx.middle(rect, &name)));
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        self.more && click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn focusable(&self) -> bool {
        self.more
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_balloon_begins_with_what_is_wrong() {
        assert_eq!(
            parts("That password isn't right. Try again.", "No"),
            ("That password isn't right", "Try again.")
        );
        assert_eq!(
            parts("There is no checker.", "No"),
            ("There is no checker", "")
        );
        let long = "The program that checks passwords can't be started: no such file.";
        assert_eq!(parts(long, "No"), ("No", long));
    }
}
