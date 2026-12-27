//! A month as a calendar, with the week from Monday to Sunday.

use doma_toolkit::{
    Align, Control, DrawCx, Input, InputCx, Key, Kit, Mood, Paint, Part, State, View, ViewCx, What,
    column, row, text,
};
use jiff::civil::Date;
use std::rc::Rc;

const DAY: &str = "settings.time.day.";

/// The ID of a day: `settings.time.day.2026-12-24`.
pub fn id(day: Date) -> String {
    format!("{DAY}{day}")
}

pub fn day_of(id: &str) -> Option<Date> {
    id.strip_prefix(DAY)?.parse().ok()
}

/// The month that begins with `first`. `lead` is the day that `Tab` leads to. Every month has six weeks, so that nothing below
/// it moves.
pub fn view(
    first: Date,
    today: Option<Date>,
    lead: Option<Date>,
    usable: bool,
    cx: &ViewCx,
) -> View {
    let high = cx.look().size.settings.day;
    let names = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
    let head = row(names.map(|name| {
        text(name)
            .ink(Paint::TitleInk)
            .text_center()
            .share(1.0)
            .min_width(0.0)
    }))
    .align(Align::Center)
    .height(high)
    .rigid();
    let head = View {
        control: Some(Rc::new(Band)),
        ..head
    };
    let before = i16::from(first.weekday().to_monday_zero_offset());
    let weeks = (0..6i16).map(|week| {
        let days = (0..7i16).map(|at| {
            let number = week * 7 + at - before + 1;
            let day = (today.is_some() && (1..=i16::from(first.days_in_month())).contains(&number))
                .then(|| Date::new(first.year(), first.month(), number as i8).ok())
                .flatten();
            let cell = match day {
                None => View::new(),
                Some(day) => {
                    let control = Day {
                        number: day.day(),
                        today: today == Some(day),
                        lead: lead == Some(day),
                        usable,
                    };
                    View::of(id(day), Kit::Button, control)
                        .name(crate::words::whole_date(day))
                        .selected(today == Some(day))
                        .disabled(!usable)
                }
            };
            cell.share(1.0).min_width(0.0)
        });
        row(days).align(Align::Stretch).height(high).rigid()
    });
    let whole = column([head].into_iter().chain(weeks))
        .role(Kit::Group)
        .rigid();
    match usable {
        true => whole.surface(Part::Sunk),
        // As large as with its edge, so that nothing moves when it can be used.
        false => whole.padding(2.0 * cx.px(1.0) as f32 / cx.scale()),
    }
}

/// The dark band behind the names of the days.
#[derive(Debug, PartialEq)]
struct Band;

impl Control for Band {
    fn draw(&self, cx: &mut DrawCx) {
        let shadow = cx.look.color(Paint::Shadow);
        cx.fill(cx.rect(), shadow);
    }
}

#[derive(Debug, PartialEq)]
struct Day {
    number: i8,
    today: bool,
    lead: bool,
    usable: bool,
}

impl Control for Day {
    fn draw(&self, cx: &mut DrawCx) {
        let mood: Mood = cx.mood();
        let rect = cx.rect();
        let ink = match (self.today, self.usable) {
            (false, _) => Paint::Ink,
            (true, true) if mood.active => {
                cx.surface_as(Part::ItemName, State::Selected, rect);
                Paint::SelectInk
            }
            (true, true) => {
                cx.surface_as(Part::ItemName, State::Idle, rect);
                Paint::Ink
            }
            // The grey of a selection can't be seen on the grey of the window.
            (true, false) => {
                let band = cx.look.color(Paint::Shadow);
                cx.fill(rect, band);
                Paint::TitleInk
            }
        };
        let ink = cx.look.color(ink);
        let number = cx.lay_out(&self.number.to_string());
        let place = rect.centered(number.size());
        cx.text_in(&number, place.origin(), ink);
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        if let Input::Key(press) = input
            && press.mods.is_none()
            && matches!(
                press.key,
                Key::Left
                    | Key::Right
                    | Key::Up
                    | Key::Down
                    | Key::PageUp
                    | Key::PageDown
                    | Key::Home
                    | Key::End
            )
        {
            cx.tell(What::Key(press.clone()));
            return true;
        }
        doma_toolkit::click(input, cx, |cx| cx.tell(What::Activate))
    }

    /// `Tab` goes to one of them, and the arrow keys to the others.
    fn focusable(&self) -> bool {
        self.lead
    }

    /// The arrow keys go on after a click, too. Today is navy already.
    fn always_shows_focus(&self) -> bool {
        !self.today
    }

    fn interactive(&self) -> bool {
        self.usable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_has_an_id_that_leads_back() {
        let day = jiff::civil::date(2026, 12, 4);
        assert_eq!(id(day), "settings.time.day.2026-12-04");
        assert_eq!(day_of(&id(day)), Some(day));
        assert_eq!(day_of("settings.time.date"), None);
    }

    #[test]
    fn the_day_that_the_arrow_keys_are_at_can_be_seen() {
        let day = |today| Day {
            number: 4,
            today,
            lead: true,
            usable: true,
        };
        assert!(day(false).always_shows_focus());
        assert!(!day(true).always_shows_focus());
    }
}
