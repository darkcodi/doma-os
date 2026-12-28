//! The properties of a service. Start, Stop and Restart count at once. How it starts is a change of the profile.

use crate::app::{Services, Sheet};
use crate::rows::{Key, Row, starts_word};
use crate::view::{megabytes, state};
use doma_bus::types::PendingState;
use doma_toolkit::*;
use doma_units::act::Act;
use doma_units::systemd::Starts;
use doma_units::table::Needs;

pub const WAYS: [(Starts, &str); 3] = [
    (Starts::ByItself, "service.starts.by-itself"),
    (Starts::WhenNeeded, "service.starts.when-needed"),
    (Starts::Never, "service.starts.never"),
];

pub fn window(key: &Key) -> String {
    format!("properties:{}", key.text())
}

pub fn spec(row: &Row) -> WindowSpec {
    let [width, height] = Look::built_in().size.open.service;
    let title = format!("{} Properties", row.name);
    let mut spec =
        WindowSpec::dialog(window(&row.key), title, crate::view::MAIN, width).icon("services");
    spec.size = Extent::Fixed(width, height);
    spec
}

pub(crate) fn view(app: &Services, sheet: &Sheet, cx: &ViewCx) -> Option<View> {
    let row = app.any(&sheet.key)?;
    let is_new = sheet
        .starts
        .is_some_and(|starts| starts != app.starts(&row));
    let tabs = [Choice::new("General").id("service.general")];
    Some(doma_toolkit::sheet(
        "service",
        0,
        tabs,
        general(app, sheet, &row, cx),
        sheet_buttons("service", is_new),
    ))
}

/// Where a change stands, as on every page of Control Panel.
fn stands(state: PendingState) -> &'static str {
    match state {
        PendingState::Waiting | PendingState::Built => "Not active yet.",
        PendingState::Building => "Not active yet. It is made ready right now.",
        PendingState::Failed => "That didn't work.",
        PendingState::NeedsRestart => "Active after a restart.",
        PendingState::NeedsSignIn => "Active after you sign in again.",
    }
}

fn general(app: &Services, sheet: &Sheet, one: &Row, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.services;
    let line = |words: &str, value: View| {
        row([
            text(words).width(sizes.label).rigid(),
            value.min_width(0.0).grow(),
        ])
        .gap(8.0)
        .align(Align::Start)
    };
    let sentence = |text: &str| format!("{}.", text.trim_end_matches('.'));
    let mut what = sentence(&one.about);
    // What its maker says, if nobody has better words.
    let makers = one
        .service
        .as_ref()
        .map(|service| service.about.as_str())
        .unwrap_or_default();
    if one.known.is_none() && !makers.is_empty() && makers != one.about {
        // There is room for two lines. All of it is one line of the list.
        let short = match makers.char_indices().nth(60) {
            Some((at, _)) => format!("{}...", makers[..at].trim_end()),
            None => sentence(makers),
        };
        what = format!("{short} {what}");
    }
    let mut now = state(one, cx.now());
    if let Some(memory) = app.memory.get(&one.key).filter(|_| one.is_on()) {
        now = format!("{now}, with {} of memory", megabytes(*memory));
    }

    let always = app.always(one);
    let chosen = sheet.starts.unwrap_or_else(|| app.starts(one));
    let ways = app.ways(one).into_iter().filter_map(|way| {
        let (_, id) = WAYS.iter().find(|(known, _)| *known == way)?;
        Some(radio(*id, starts_word(way), way == chosen).disabled(always.is_some()))
    });
    let is_live = one.known.is_some_and(|known| known.made_by_session);
    let is_new = sheet.starts.is_some_and(|starts| starts != app.starts(one));
    let more = match (always, app.pending(one)) {
        (Some(why), _) => paragraph(why).id("service.always"),
        (None, Some(state)) if !is_new => row([
            text(stands(state)).id("service.pending").rigid(),
            link("service.changes", "Your changes").rigid(),
        ])
        .gap(6.0),
        _ if is_live => paragraph(
            "Never forgets the names of your files, and Search doesn't find them any more.",
        ),
        _ if one.needs == Some(Needs::Base) => paragraph(
            "This computer can't start or be repaired without it, so Doma makes no version where that is different.",
        ),
        _ if one.service.is_none() => paragraph(
            "It isn't on this computer yet. What it takes is downloaded once, and then you activate it.",
        ),
        _ if one.starts == Starts::WhenNeeded => paragraph(
            "Stop ends it until something needs it again. Never keeps it off, and is a change to your setup.",
        ),
        _ => paragraph(
            "Stop ends it until the next restart. Never keeps it off, and is a change to your setup.",
        ),
    };

    let act = |act: Act, words: &str| {
        button(format!("service.{}", act.word()), words).disabled(!app.can(one, act))
    };
    let zone = cx.now().time_zone();
    let lines = sheet.lines.iter().flatten().map(|(at, words)| {
        let at = jiff::Timestamp::from_microsecond(*at)
            .unwrap_or_default()
            .to_zoned_datetime(zone.clone());
        let at = match at.date() == cx.now().date() {
            true => at.strftime("%H:%M:%S"),
            false => at.strftime("%-d %b"),
        };
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        row([
            text(at.to_string()).soft().width(sizes.time).rigid(),
            text(words.as_str())
                .tooltip(words.as_str())
                .cut_end()
                .grow(),
        ])
        .gap(6.0)
        .height(sizes.line)
    });
    let lines: Vec<View> = lines.collect();
    let is_empty = lines.is_empty() && sheet.lines.is_some();
    let last = column(
        lines
            .into_iter()
            .chain(is_empty.then(|| text("It hasn't written anything.").soft())),
    )
    .surface(Part::Sunk)
    .paddings(4.0, 6.0, 4.0, 6.0)
    .height(sizes.line * crate::outside::LINES as f32 + 10.0)
    .id("service.lines")
    .rigid();

    let mut parts = vec![
        row([
            icon("services", 32.0),
            column([
                text(one.name.as_str()).strong().cut_end(),
                text(one.key.unit.as_str()).soft().cut_end(),
            ])
            .min_width(0.0)
            .grow(),
        ])
        .gap(14.0)
        .align(Align::Center)
        .margins(0.0, 0.0, 8.0, 0.0),
        separator(),
        column([
            line("What it does:", paragraph(what).id("service.what")),
            line("State:", paragraph(now).id("service.state")),
            line("Starts:", radios("service.starts", "Starts", ways)),
        ])
        .gap(7.0)
        .margins(8.0, 0.0, 9.0, 0.0),
    ];
    if one.can_act() {
        parts.push(
            row([
                act(Act::Start, "Start"),
                act(Act::Stop, "Stop"),
                act(Act::Restart, "Restart"),
            ])
            .gap(6.0)
            .rigid(),
        );
    }
    parts.push(more.margins(8.0, 0.0, 8.0, 0.0));
    if one.can_act() {
        parts.extend([
            spacer(),
            separator(),
            row([
                text("Its last lines:"),
                spacer(),
                link("service.events", "All in Event Viewer"),
            ])
            .margins(8.0, 0.0, 4.0, 0.0),
            last,
        ]);
    }
    column(parts).grow()
}
