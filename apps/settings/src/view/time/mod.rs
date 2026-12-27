//! Date and time: a calendar and a round clock, and the time zones below them.

mod calendar;
mod dial;
mod properties;

use super::parts;
use crate::desk::Desk;
use crate::page::Cx;
use crate::pages::time::{AUTOMATIC, CLOCK, DateAndTime, FIND, Msg, ZONE, zones};
use doma_toolkit::{
    Align, Control, Event, Input, InputCx, Key, Kit, List, Part, Value, View, ViewCx, What,
    check_box, column, heading, label, row, search_field, spacer, text, text_field,
};

pub use calendar::id as day_id;

const MONTH: &str = "settings.time.month";
const YEAR: &str = "settings.time.year";
const WALK: &str = "settings.time.zones";
/// How wide the difference to UTC is, `UTC+12:45`, and how wide a time of day.
const OFFSET: f32 = 66.0;
const HOURS: f32 = 58.0;

pub fn view(page: &DateAndTime, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
    let problem = page.problem(desk);
    let problem = problem.map(|words| parts::warning("settings.time.problem", &words).rigid());
    let content = match tab {
        0 => properties::view(page, desk, cx),
        _ => zones(page, desk, cx),
    };
    column(
        [content]
            .into_iter()
            .chain(problem)
            .chain(parts::scope("time", &page.scope, desk)),
    )
}

/// Where the time comes from.
fn internet(page: &DateAndTime, desk: &Desk) -> View {
    let on = page.automatic(desk);
    check_box(
        AUTOMATIC,
        "Set the time from the internet",
        on.unwrap_or(false),
    )
    .disabled(on.is_none())
    .profile_key("system.automatic-time")
}

/// What the clock says: words while it comes from the internet, a field while it is set by hand.
fn clock(shown: String, by_hand: bool, wrong: bool) -> View {
    if by_hand {
        return text_field(CLOCK, shown)
            .name("Time")
            .invalid(wrong)
            .click_selects_all()
            .tells_leave();
    }
    label(CLOCK, shown.as_str()).value(shown)
}

/// The zone that counts, and the list to choose another one.
fn zones(page: &DateAndTime, desk: &Desk, cx: &ViewCx) -> View {
    let above = row([
        heading("Time zone"),
        spacer(),
        label("settings.time.zone-now", page.zone_words(desk)),
    ])
    .gap(12.0)
    .rigid();
    let field = search_field(FIND, page.typed()).hint("City, country or abbreviation");
    let chosen = page.selection(desk);
    let list = match page.count() {
        Some(0) => nothing(format!("Nothing is called “{}”", page.typed().trim())),
        None => nothing("Getting the time zones".into()),
        Some(count) => List::new(ZONE, count)
            .name("Time zone")
            .selection(&chosen)
            .typing()
            .show(cx, |at| {
                let counts = chosen.single() == Some(at);
                page.row(at)
                    .map_or_else(View::new, |zone| line(zone, counts))
            })
            .surface(Part::Sunk)
            .enabled(desk.setup().is_some())
            .min_height(0.0)
            .bar_when_needed()
            .value(page.zone(desk).map(zones::Zone::place).unwrap_or_default()),
    };
    let choose = View::of(WALK, Kit::Group, Walk)
        .name("Choose a time zone")
        .child(column([field, list]).gap(3.0).grow());
    column([above, choose.min_height(0.0).grow()])
        .gap(4.0)
        .min_height(0.0)
        .grow()
}

fn line(zone: &zones::Zone, counts: bool) -> View {
    let offset = zones::difference(zone.offset);
    row([
        text(zone.city.as_str()).share(3.0),
        text(zone.area.as_str()).share(2.0).soft(),
        text(offset.as_str()).text_right().width(OFFSET).rigid(),
    ])
    .gap(8.0)
    .paddings(0.0, 6.0, 0.0, 6.0)
    .id(format!("{ZONE}.{}", zone.key))
    .name(zone.place())
    .value(offset)
    .checked(counts)
    .profile_key("system.time-zone")
}

fn nothing(words: String) -> View {
    column([label("settings.time.nothing", words)])
        .paddings(3.0, 6.0, 3.0, 6.0)
        .surface(Part::Sunk)
        .min_height(0.0)
        .grow()
}

/// Around the field and the list below it. `Down` in the field leads into the list, and `Return` comes here from a list in
/// which nothing is chosen.
#[derive(Debug, PartialEq)]
struct Walk;

impl Control for Walk {
    fn lay(&self, _: &View, _: &doma_toolkit::Look) -> doma_toolkit::Lay {
        doma_toolkit::Lay {
            flow: Some(doma_toolkit::Flow::Column),
            align: Some(Align::Stretch),
            ..Default::default()
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let Input::Key(press) = input else {
            return false;
        };
        if press.is(Key::Down) {
            cx.focus_on(ZONE);
            return true;
        }
        let chooses = press.is(Key::Return) && !press.repeat;
        if chooses {
            cx.tell(What::Submit);
        }
        chooses
    }
}

pub fn event(page: &mut DateAndTime, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    let id = event.id.as_str();
    if let Some(reach) = parts::scope_choice(id, &event.what) {
        return page.count_for(reach, desk, cx);
    }
    if let Some(day) = calendar::day_of(id) {
        return match &event.what {
            What::Activate => page.set_date(day, desk, cx),
            What::Key(press) => {
                if let Some(day) = crate::pages::time::day_after(press.key, day) {
                    page.go_to_day(day, cx);
                }
            }
            _ => {}
        };
    }
    let month = page.month(desk).unwrap_or_default();
    match (id, &event.what) {
        (AUTOMATIC, What::Change(Value::Bool(on))) => page.set_automatic(*on, desk, cx),
        (FIND, What::Change(Value::Text(text))) => page.search(text.clone(), desk, cx),
        (FIND, What::Submit) => page.choose_first(desk, cx),
        (WALK, What::Submit) => page.choose_pointed(desk, cx),
        (FIND, What::Cancel) => page.search(String::new(), desk, cx),
        (ZONE, What::Select(selection)) => {
            if let Some(at) = selection.single() {
                page.choose(at, desk, cx);
            }
        }
        (ZONE, What::Open(at)) => page.choose(*at, desk, cx),
        (ZONE, What::Typed(typed)) => page.point_to(typed, desk, cx),
        (CLOCK, What::Change(Value::Text(text))) => page.type_clock(text.clone()),
        (CLOCK, What::Submit | What::Leave) => page.typing_ends(desk, cx),
        (CLOCK, What::Cancel) => page.forget_typed(),
        (MONTH, What::Change(Value::Choice(at))) => {
            page.turn_to_month(month.year(), i8::try_from(at + 1).unwrap_or(1));
        }
        (YEAR, What::Change(Value::Number(year))) => {
            page.turn_to_month(*year as i16, month.month());
        }
        ("settings.same-as-others", What::Activate) => page.same_as_others(desk, cx),
        _ => {}
    }
}
