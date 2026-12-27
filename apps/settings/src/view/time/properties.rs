//! The upper half, after "Date/Time Properties" of Windows 2000: a calendar, and a round clock.

use super::{HOURS, MONTH, YEAR, calendar, clock, dial::dial, internet};
use crate::desk::Desk;
use crate::pages::time::{DATE, DateAndTime};
use crate::view::parts;
use crate::words;
use doma_toolkit::{
    Align, Choice, Justify, Type, View, ViewCx, column, drop_down, group, label, number_field, row,
};

pub fn view(page: &DateAndTime, desk: &Desk, cx: &ViewCx) -> View {
    let by_hand = page.by_hand(desk);
    let sizes = &cx.look().size.settings;
    let now = page.now(desk);
    let month = page.month(desk).unwrap_or_default();
    let above = match by_hand {
        true => {
            let months = words::MONTHS
                .map(|month| Choice::new(month).id(format!("{MONTH}.{}", month.to_lowercase())));
            let chosen = usize::try_from(month.month() - 1).ok();
            row([
                drop_down(MONTH, chosen, months).name("Month").share(1.0),
                number_field(YEAR, f64::from(month.year()), 2000.0..=2099.0)
                    .name("Year")
                    .width(52.0)
                    .rigid(),
            ])
            .gap(6.0)
        }
        false => {
            let title = match &now {
                Some(_) => format!("{} {}", words::month(month), month.year()),
                None => String::new(),
            };
            row([label("settings.time.month-now", title).text(Type::Strong)])
                .justify(Justify::Center)
        }
    };
    let today = now.as_ref().map(|now| now.date());
    let days = calendar::view(month, today, page.day(desk), by_hand, cx);
    let date = group(
        "settings.time.calendar",
        "Date",
        [
            above.height(cx.look().size.field.height).rigid(),
            days.id(DATE)
                .name("Date")
                .value(page.date_words(desk))
                .margins(6.0, 0.0, 0.0, 0.0),
        ],
    )
    .share(1.0);

    let shown = page.clock_words(desk);
    let clock_problem = page.clock_problem(desk);
    let face = dial(now.as_ref().map(|now| now.time()), sizes.dial);
    let clock = clock(shown, by_hand, clock_problem.is_some());
    let clock = match by_hand {
        true => clock.width(HOURS),
        false => clock.text(Type::Strong),
    };
    let time = group(
        "settings.time.now",
        "Time",
        [column([
            row([face]).justify(Justify::Center).grow(),
            row([clock.rigid()])
                .align(Align::Center)
                .justify(Justify::Center)
                .height(cx.look().size.field.height)
                .rigid(),
        ])
        .gap(6.0)
        .grow()],
    )
    .share(1.0);
    let both = row([date, time]).align(Align::Stretch).gap(10.0).rigid();
    let problem = clock_problem.map(|words| parts::warning("settings.time.clock-problem", &words));
    // Below the clock, and not beside the switch as if it were about that.
    let below = row(problem).justify(Justify::Center);
    let internet = row([internet(page, desk).share(1.0), below.share(1.0)]).gap(10.0);
    column([both, internet]).gap(9.0).rigid()
}
