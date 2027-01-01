//! How a notification looks: a balloon above its sign in the taskbar.

use crate::markup::Span;
use crate::model::{Notice, Urgency};
use crate::starts::ALLOW;
use doma_taskbar::app::BESIDE;
use doma_taskbar::view::{SIGN, cross};
use doma_toolkit::*;
use std::cell::Cell;
use std::fmt;
use std::rc::Rc;

/// The text is as wide as this at most. A short one makes a small balloon, but there is always room for the name of the app.
const WIDTH: f32 = 300.0;
/// With three buttons, so that those stand beside each other.
const WIDE: f32 = 320.0;
const LEAST: f32 = 190.0;
/// Longer text has a button that shows all of it.
const MOST_LINES: f32 = 5.0;
/// All of it takes at most this part of the display, and scrolls beyond that.
const MOST_OPEN: f32 = 0.6;

/// How much of a text shows.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Fold {
    /// How high the whole text is, once that is known.
    pub height: Option<f32>,
    /// The owner wants to read all of it.
    pub open: bool,
}

impl Fold {
    /// There is more than what shows at first.
    pub fn is_long(self, look: &Look) -> bool {
        self.height.is_some_and(|height| height > most(look) + 1.0)
    }
}

/// How high a text can be before some of it is left out.
fn most(look: &Look) -> f32 {
    look.text(Type::Body).line * MOST_LINES
}

/// Tells how high the text became.
#[derive(Clone)]
pub struct Height(Rc<dyn Fn(f32)>, Rc<Cell<f32>>);

impl Height {
    pub fn new(tell: impl Fn(f32) + 'static) -> Height {
        Height(Rc::new(tell), Rc::default())
    }
}

impl fmt::Debug for Height {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Height({})", self.1.get())
    }
}

impl PartialEq for Height {
    /// It looks the same whoever listens.
    fn eq(&self, _: &Height) -> bool {
        true
    }
}

impl Control for Height {
    fn draw(&self, cx: &mut DrawCx) {
        let height = cx.rect().height as f32 / cx.scale();
        if self.1.replace(height) != height {
            (self.0)(height);
        }
    }
}

/// The app and the message can each have a picture.
pub fn notice(
    notice: &Notice,
    app_icon: Option<View>,
    picture: Option<View>,
    text_height: Height,
    fold: Fold,
    cx: &ViewCx,
) -> View {
    let look = cx.look();
    let size = look.size.icon_small;
    let width = if notice.buttons.len() == 3 {
        WIDE
    } else {
        WIDTH
    };
    let title = label(
        format!("notifications.title.{}", notice.id),
        notice.title.as_str(),
    )
    .wrapped()
    .strong()
    .grow()
    .min_width(0.0)
    .clip();
    let title = match notice.urgency {
        Urgency::Critical => title.ink(Paint::No),
        _ => title,
    };
    // Who says it, unless it is Doma or has the name in the title.
    let close = cross(&format!("notifications.close.{}", notice.id), "Close");
    let is_domas = notice.app == "Doma" && notice.entry.is_none();
    let heading = !is_domas && !says(&notice.title, &notice.app);
    let letters = notice.title.chars().count() as f32 * 7.5;
    let room = (letters + 32.0).clamp(LEAST, width);
    let generic = || icon("app", size);
    let (drawing, mut lines) = if heading {
        let app = label(
            format!("notifications.app.{}", notice.id),
            notice.app.as_str(),
        )
        .wrapped()
        .grow();
        let name = notice.app.chars().count() as f32 * 7.0 + 32.0;
        let room = room.max(name.min(width));
        let head = row([app, close]).gap(look.size.balloon.gap).min_width(room);
        let mut sender = row([title]).margins(look.size.balloon.gap / 2.0, 0.0, 0.0, 0.0);
        if let Some(picture) = picture {
            // Put the contact under the app icon, even if the app name wraps.
            sender = sender.child(picture.at(-size - look.size.balloon.gap, 0.0));
        }
        (app_icon.unwrap_or_else(generic), vec![head, sender])
    } else {
        let first = row([title, close])
            .align(Align::Start)
            .gap(look.size.balloon.gap);
        (
            picture.or(app_icon).unwrap_or_else(generic),
            vec![first.min_width(room)],
        )
    };
    if !notice.text.is_empty() {
        let measured = View::of("", Role::None, text_height).pinned(0.0, 0.0, 0.0, 0.0);
        let text = column([measured, words(&notice.text)]).rigid();
        let room = (cx.display_size().1 * MOST_OPEN).max(most(look));
        let text = match fold {
            Fold {
                open: true,
                height: Some(height),
            } if height > room => {
                scroll(format!("notifications.text.{}", notice.id), text).height(room)
            }
            Fold { open: true, .. } => text,
            // It ends after a whole line, and the button below it says that there is more.
            _ => column([text])
                .max_height(most(look))
                .clip()
                .on_purpose(Flaw::Cut),
        };
        lines.push(text.margins(1.0, 0.0, 0.0, 0.0));
    }
    let more = (fold.is_long(look) && !fold.open)
        .then(|| button(format!("notifications.more.{}", notice.id), "Show all"));
    if more.is_some() || !notice.buttons.is_empty() {
        let own = notice.buttons.iter().map(|choice| {
            let id = format!("notifications.action.{}.{}", notice.id, choice.key);
            button(id, choice.text.as_str()).enabled(choice.key != ALLOW || !notice.is_fresh)
        });
        let buttons = more.into_iter().chain(own);
        lines.push(
            row(buttons)
                .wrap()
                .gap(look.size.button.between)
                .line_gap(look.size.button.between)
                .justify(Justify::End)
                .margins(8.0, 0.0, 1.0, 0.0),
        );
    }
    let lines = lines.into_iter().map(|line| line.max_width(width));
    let id = format!("notifications.item.{}", notice.id);
    let balloon = balloon_with(id, drawing, notice.title.as_str(), lines)
        .tail_at(SIGN - BESIDE)
        .value(match notice.urgency {
            Urgency::Low => "low",
            Urgency::Normal => "normal",
            Urgency::Critical => "critical",
        });
    row([balloon])
        .id(format!("notifications.around.{}", notice.id))
        .with_hover()
}

fn words(spans: &[Span]) -> View {
    let mut words = RichText::new();
    for span in spans {
        let style = span.bold.then_some(Type::Strong);
        words = words.piece(&span.text, style, None, span.underlined);
    }
    rich("", words).wrapped()
}

/// Whether these words name the app, and not only a word with the same letters in it. An app that is called `e` can't hide that way.
fn says(words: &str, app: &str) -> bool {
    let is_letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    app.chars().any(char::is_alphanumeric)
        && words.match_indices(app).any(|(at, _)| {
            let (before, after) = (&words[..at], &words[at + app.len()..]);
            !is_letter(before.chars().next_back()) && !is_letter(after.chars().next())
        })
}

#[cfg(test)]
mod tests {
    use super::says;

    #[test]
    fn a_balloon_names_its_app_unless_the_title_does() {
        assert!(says("Firefox couldn't read Documents", "Firefox"));
        assert!(says("New mail in Thunderbird", "Thunderbird"));
        for app in ["e", "Fire", ".", " ", ""] {
            assert!(!says("Firefox couldn't read Documents.", app), "{app:?}");
        }
    }
}
