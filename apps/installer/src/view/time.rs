//! The time zone for the installed computer. The live desktop keeps its own clock.
use super::*;
use std::time::Duration;

pub(super) fn page(model: &Model, cx: &ViewCx) -> (View, Vec<View>) {
    let key = model.time_zone.as_deref();
    let from_profile = key.is_some() && key == model.saved_zone();
    let above = banner(
        "time",
        "Choose your time zone",
        if key.is_none()
            && model
                .saved_zone()
                .is_some_and(|key| jiff::tz::TimeZone::get(key).is_err())
        {
            "Choose a city to replace the unavailable time zone in your profile."
        } else if from_profile {
            "This is the time zone in your profile. Choose Next to keep it."
        } else {
            "Choose a city in your time zone."
        },
    );
    let chosen = model.zone_row();
    let list = if model.zone_rows.is_empty() {
        let words = if model.zones.is_none() {
            "Reading time zones…"
        } else {
            "No matching time zones."
        };
        column([text(words)]).padding(6.).surface(Part::Sunk).grow()
    } else {
        List::new(ids::ZONE_LIST, model.zone_rows.len())
            .name("Time zone")
            .selection(&Selection::maybe(chosen))
            .show(cx, |at| {
                let Some(zone) = model.zone_at(at) else {
                    return View::new();
                };
                let offset = zones::difference(zone.offset);
                row([
                    text(zone.city.as_str()).share(3.),
                    text(zone.area.as_str()).soft().share(2.),
                    text(offset.as_str()).text_right().width(66.).rigid(),
                ])
                .gap(8.)
                .paddings(0., 6., 0., 6.)
                .id(format!("{}.{}", ids::ZONE_LIST, zone.key))
                .name(zone.place())
                .value(offset)
                .checked(chosen == Some(at))
            })
            .surface(Part::Sunk)
            .bar_when_needed()
            .min_height(0.)
            .grow()
    };
    let search = search_field(ids::ZONE_FIND, model.zone_query.as_str())
        .name("City, country or abbreviation");
    let body = column([text("City, country or abbreviation:"), search, list])
        .gap(4.)
        .min_height(0.)
        .grow();
    let field = View::of("installer.zone", Kit::Group, Walk)
        .name("Choose a time zone")
        .child(body)
        .min_height(0.)
        .grow();
    let place = key.map(|key| {
        model
            .zones
            .as_ref()
            .and_then(|zones| zones.get(key))
            .map_or_else(|| key.to_owned(), zones::Zone::place)
    });
    let now = key
        .and_then(|key| jiff::tz::TimeZone::get(key).ok())
        .map(|zone| cx.now().timestamp().to_zoned_datetime(zone));
    let date = now
        .as_ref()
        .map(|now| now.strftime("%A, %-d %B %Y, %H:%M").to_string());
    let preview = row([
        dial::dial(now.map(|n| n.time()), 66.).id("installer.zone.clock"),
        column([
            label(
                ids::ZONE_PLACE,
                place.unwrap_or_else(|| "Choose a time zone.".into()),
            )
            .strong(),
            text(date.as_deref().unwrap_or_default()),
        ])
        .gap(5.)
        .grow(),
    ])
    .gap(14.)
    .align(Align::Center)
    .rigid();
    (above, vec![field, preview])
}

#[derive(Debug, PartialEq)]
struct Walk;
impl Control for Walk {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            flow: Some(Flow::Column),
            align: Some(Align::Stretch),
            ..Default::default()
        }
    }
    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        if let Input::Key(key) = input
            && key.is(Key::Down)
        {
            cx.focus_on(ids::ZONE_LIST);
            cx.tell(What::Submit);
            return true;
        }
        false
    }
}

impl Installer {
    pub(super) fn follow_zone(&mut self, cx: &mut Cx<News>) {
        if self.model.page() != Page::TimeZone {
            return;
        }
        if let Some(at) = self.model.zone_row() {
            cx.reveal(MAIN, ids::ZONE_LIST, at);
        }
        if !self.minute_pending && self.model.time_zone.is_some() {
            let now = cx.now().timestamp().as_millisecond();
            cx.after(
                Duration::from_millis((60000 - now.rem_euclid(60000)) as u64),
                News::Minute,
            );
            self.minute_pending = true;
        }
    }

    pub(super) fn in_zones(&mut self, event: &Event, cx: &mut Cx<News>) -> bool {
        if self.model.page() != Page::TimeZone {
            return false;
        }
        let at = match (event.id.as_str(), &event.what) {
            (ids::ZONE_FIND, What::Change(Value::Text(query))) => {
                self.act(Act::FindZone(query.clone()), cx);
                if !self.model.zone_rows.is_empty() {
                    cx.reveal(MAIN, ids::ZONE_LIST, 0);
                }
                return true;
            }
            (ids::ZONE_FIND, What::Submit) if self.model.time_zone.is_some() => {
                self.act(Act::Next, cx);
                return true;
            }
            ("installer.zone", What::Submit) => self.model.zone_row().or(Some(0)),
            (ids::ZONE_FIND, What::Submit) if !self.model.zone_query.trim().is_empty() => Some(0),
            (ids::ZONE_LIST, What::Select(rows)) => rows.single(),
            (ids::ZONE_LIST, What::Open(_)) => {
                self.act(Act::Next, cx);
                return true;
            }
            _ => return false,
        };
        if let Some(zone) = at.and_then(|at| self.model.zone_at(at)) {
            self.act(Act::TimeZone(zone.key.clone()), cx);
        }
        true
    }
}
