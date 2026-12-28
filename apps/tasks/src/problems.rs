//! What Doma has noticed about programs, why, what it did, and the way back. The watcher (`services/watcher`) knows all of it.

use crate::app::{Sheet, TaskManager};
use crate::view::panel;
use crate::words::{few, gigabytes, megabytes};
use doma_bus::types::{Deed, Noticed, Sign, Trouble, Watched};
use doma_taskbar::model::apps::Icon;
use doma_toolkit::*;
use jiff::{Timestamp, ToSpan, ZonedDateTime};

pub const LIST: &str = "tasks.problems";

pub fn columns() -> Columns {
    let sizes = &Look::built_in().size.tasks;
    Columns::new([
        Column::new("when", "When", sizes.when).unsorted(),
        Column::growing("program", "Program", sizes.name).unsorted(),
        Column::new("what", "What", sizes.what).unsorted(),
    ])
}

/// What to ask of the watcher.
#[derive(Debug, Clone, PartialEq)]
pub enum Order {
    Lower(bool),
    PutBack(u32),
    LeaveAlone { app: String, name: String, on: bool },
    Clear,
}

/// The title of the page, with how many programs are stuck right now.
pub fn title(watched: Option<&Watched>) -> String {
    let now = watched.map_or(0, |watched| {
        let all = watched.noticed.iter();
        all.filter(|noticed| !noticed.over).count()
    });
    match now {
        0 => "Problems".into(),
        now => format!("Problems ({now})"),
    }
}

pub fn view(app: &TaskManager, cx: &ViewCx) -> View {
    let Some(watched) = &app.watched else {
        return paragraph(
            "Doma can't say anything about problems now, because its watcher doesn't answer.",
        );
    };
    let chosen = app.problem();
    let at = chosen.and_then(|noticed| watched.noticed.iter().position(|one| one.id == noticed.id));
    let columns = app.problems.fit(cx, LIST);
    let list = List::new(LIST, watched.noticed.len())
        .name("Problems")
        .selection(&Selection::maybe(at))
        .columns(&columns)
        .show(cx, |at| {
            let noticed = &watched.noticed[at];
            let icon = app.icon(&icon_of(app, noticed), 16.0);
            let name = name(noticed);
            let cells = [
                text(when(noticed.did.first().map_or(0, |did| did.at), cx.now())),
                named_with(icon, name.as_str()).cut_end(),
                text(what(noticed)),
            ];
            columns
                .row(cx, cells)
                .id(format!("tasks.problem.{}", noticed.id))
                .name(name)
        })
        .surface(Part::Sunk)
        .share(1.0);
    let about = match chosen {
        Some(noticed) => panel(
            "about-it",
            &about(noticed),
            scroll(
                "tasks.reasons",
                column([
                    signs(noticed, false),
                    rich(
                        "tasks.did",
                        RichText::new()
                            .strong("Doma: ")
                            .plain(&did(noticed, cx.now())),
                    )
                    .wrapped(),
                ])
                .gap(6.0),
            )
            .bar_when_needed(),
        )
        .share(1.0),
        None if watched.lowers => paragraph(
            "Doma hasn't noticed anything. If an app hangs and keeps a processor busy, Doma lets everything else go first, \
             and says so here and in a balloon.",
        ),
        None => paragraph(
            "Doma hasn't noticed anything. If an app hangs and keeps a processor busy, Doma says so here and in a balloon.",
        ),
    };
    let tick = check_box(
        "tasks.by-itself",
        "Lower the priority of what is stuck. It never ends anything by itself",
        watched.lowers,
    );
    let mut foot = Vec::new();
    match chosen {
        Some(noticed) if !noticed.over => foot.extend([
            button("tasks.put-back", "Put priority back").enabled(noticed.lowered),
            button("tasks.why", "Properties"),
            button("tasks.end-it", "End it…"),
        ]),
        Some(noticed) => foot.extend([
            leave_alone("tasks.leave-alone", watched, noticed),
            button("tasks.clear", "Clear list"),
        ]),
        None => {}
    }
    column([list, about, tick.rigid(), buttons(foot)]).gap(9.0)
}

fn icon_of(app: &TaskManager, noticed: &Noticed) -> Icon {
    app.app_icon(&noticed.app)
}

fn leave_alone(id: &str, watched: &Watched, noticed: &Noticed) -> View {
    let is_alone = watched.left_alone.contains_key(&noticed.app);
    button(
        id,
        match is_alone {
            true => format!("Watch {} again", noticed.name),
            false => format!("Never for {}", noticed.name),
        },
    )
}

/// The page of the properties of a process that may be stuck.
pub(crate) fn sheet(app: &TaskManager, sheet: &Sheet, cx: &ViewCx) -> View {
    let (Some(watched), Some(noticed)) = (&app.watched, app.noticed_about(sheet.key)) else {
        return View::new();
    };
    let sizes = &Look::built_in().size.tasks;
    let against = noticed.signs.iter().filter(|sign| speaks(sign));
    let verdict = match (noticed.what, noticed.over) {
        (Trouble::Stuck, false) if noticed.signs.contains(&Sign::Silent) => {
            "Stuck, almost certainly"
        }
        (Trouble::Stuck, false) => "Probably stuck",
        (Trouble::Stuck, true) => "It was stuck",
        _ => "It holds a lot of memory",
    };
    let count = format!(
        "{} of {} signs speak for it.",
        few(against.count()),
        few(noticed.signs.len()).to_lowercase()
    );
    let deeds = noticed.did.iter().map(|did| {
        row([
            text(when(did.at, cx.now())).width(sizes.when).rigid(),
            paragraph(deed(did.what)).grow(),
        ])
    });
    column([
        row([
            icon("warning", 32.0),
            column([text(verdict).strong(), text(count).soft()]).grow(),
        ])
        .gap(10.0)
        .align(Align::Center)
        .rigid(),
        separator().rigid(),
        scroll(
            "process.signs-of-it",
            column([
                signs(noticed, true),
                separator(),
                text("What Doma did").strong(),
                column(deeds).gap(2.0),
            ])
            .gap(8.0)
            .padding(2.0),
        )
        .bar_when_needed(),
        row([
            button("process.put-back", "Put priority back").enabled(noticed.lowered),
            leave_alone("process.leave-alone", watched, noticed),
        ])
        .gap(6.0)
        .rigid(),
    ])
    .gap(8.0)
}

/// Whether it speaks for being stuck. If not, it is only worth knowing.
fn speaks(sign: &Sign) -> bool {
    matches!(
        sign,
        Sign::Silent
            | Sign::Busy { .. }
            | Sign::Pauses { .. }
            | Sign::NothingRead
            | Sign::Holds { .. }
    )
}

/// Each with a picture, and with what is usual if there is room.
fn signs(noticed: &Noticed, with_usual: bool) -> View {
    let one = |(at, sign): (usize, &Sign)| {
        let (words, usual) = in_words(sign)?;
        let picture = if speaks(sign) { "warning" } else { "info" };
        let mut lines = vec![paragraph(words)];
        if with_usual && !usual.is_empty() {
            lines.push(text(usual).soft());
        }
        let line = row([icon(picture, 16.0).rigid(), column(lines).grow()]).align(Align::Start);
        Some(line.gap(7.0).id(format!("sign.{at}")))
    };
    column(noticed.signs.iter().enumerate().filter_map(one)).gap(if with_usual { 6.0 } else { 4.0 })
}

/// The sign, and what is usual. `None` for one of a newer version.
fn in_words(sign: &Sign) -> Option<(String, &'static str)> {
    Some(match sign {
        Sign::Silent => (
            "Its window doesn't answer.".into(),
            "Usually within a blink.",
        ),
        Sign::Busy { seconds } => (
            format!("It has been busy for {} without a break.", time(*seconds)),
            "Usually for seconds.",
        ),
        Sign::Pauses { a_minute: 0 } => (
            "It waits for nothing: no pause in a minute.".into(),
            "Usually more than a thousand.",
        ),
        Sign::Pauses { a_minute } => (
            format!("It waits for nearly nothing: {a_minute} pauses in a minute."),
            "Usually more than a thousand.",
        ),
        Sign::NothingRead => ("It doesn't read or write anything.".into(), ""),
        Sign::Memory { from, to } if *to > from + from / 20 => (
            format!(
                "It has grown from {} to {}.",
                megabytes(*from),
                megabytes(*to)
            ),
            "",
        ),
        Sign::Memory { to, .. } => (
            format!("It holds {}, and that doesn't change.", megabytes(*to)),
            "",
        ),
        // With what is compressed, it can be more than there is.
        Sign::Holds { bytes, of } if bytes > of => (
            format!("It holds {}, more than any other app.", gigabytes(*bytes)),
            "",
        ),
        Sign::Holds { bytes, of } => (
            format!(
                "It holds {} of {}, more than any other app.",
                gigabytes(*bytes),
                gigabytes(*of)
            ),
            "",
        ),
        Sign::Unknown => return None,
    })
}

fn time(seconds: u32) -> String {
    match seconds {
        0..120 => format!("{seconds} seconds"),
        _ => format!("{} minutes", seconds / 60),
    }
}

fn name(noticed: &Noticed) -> String {
    let (name, part) = (&noticed.name, &noticed.part);
    match part.is_empty() || part.eq_ignore_ascii_case(name) {
        true => name.clone(),
        false => format!("{name}: {part}"),
    }
}

fn what(noticed: &Noticed) -> &'static str {
    match (noticed.what, noticed.over) {
        (Trouble::Stuck, false) => "Stuck",
        (Trouble::Stuck, true) => "Was stuck",
        (Trouble::Memory, _) => "Too much memory",
        (Trouble::Unknown, _) => "",
    }
}

fn about(noticed: &Noticed) -> String {
    match (noticed.what, noticed.over) {
        (Trouble::Stuck, false) => "Why Doma thinks that it is stuck".into(),
        (Trouble::Stuck, true) => "Why Doma thought that it was stuck".into(),
        _ => format!("About {}", noticed.name),
    }
}

/// One sentence about all that Doma did.
fn did(noticed: &Noticed, now: &ZonedDateTime) -> String {
    let at = |wanted: Deed| {
        let found = noticed.did.iter().rfind(|did| did.what == wanted)?;
        Some(clock(found.at, now))
    };
    let back = match noticed.did.last().map(|did| did.what) {
        Some(Deed::BackByItself) => "because it isn't stuck any more",
        Some(Deed::BackAsked) => "because you wanted that",
        Some(Deed::BackInFront) => "because you use it",
        Some(Deed::BackAtEnd) => "because the session ended",
        Some(Deed::Gone) => "It has ended.",
        _ => "",
    };
    match (at(Deed::Lowered), noticed.lowered) {
        (Some(time), true) if noticed.signs.contains(&Sign::Silent) => {
            format!("Priority lowered at {time}, until it answers again.")
        }
        (Some(time), true) => format!("Priority lowered at {time}, until it stops or you use it."),
        (Some(time), false) if back.starts_with("It") => {
            format!("Priority lowered at {time}. {back}")
        }
        (Some(time), false) => {
            let since = noticed.did.last().map(|did| clock(did.at, now));
            format!(
                "Priority lowered at {time}, and back at {}, {back}.",
                since.unwrap_or_default()
            )
        }
        (None, _) => "Changed nothing.".into(),
    }
}

fn deed(deed: Deed) -> &'static str {
    match deed {
        Deed::Noticed => "Noticed it, and looked closer for a while",
        Deed::Told => "Told you in a balloon",
        Deed::Lowered => "Lowered its priority",
        Deed::BackByItself => "Priority as before, because it isn't stuck any more",
        Deed::BackAsked => "Priority as before, because you wanted that",
        Deed::BackInFront => "Priority as before, because you use it",
        Deed::BackAtEnd => "Priority as before, because the session ended",
        Deed::Gone => "It has ended",
        Deed::Unknown => "",
    }
}

fn zoned(at: i64, now: &ZonedDateTime) -> ZonedDateTime {
    let at = Timestamp::from_second(at).unwrap_or(Timestamp::UNIX_EPOCH);
    at.to_zoned_datetime(now.time_zone().clone())
}

fn clock(at: i64, now: &ZonedDateTime) -> String {
    zoned(at, now).strftime("%H:%M").to_string()
}

/// `Today 14:02`, `Yesterday 21:17`, `23 Dec 09:30`.
fn when(at: i64, now: &ZonedDateTime) -> String {
    let at = zoned(at, now);
    let yesterday = now.date().saturating_sub(1.day());
    let day = match at.date() {
        day if day == now.date() => "Today".to_owned(),
        day if day == yesterday => "Yesterday".to_owned(),
        _ => at.strftime("%-d %b").to_string(),
    };
    format!("{day} {}", at.strftime("%H:%M"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_bus::types::Did;

    fn now() -> ZonedDateTime {
        "2026-12-24T14:05:00+01:00[Europe/Berlin]".parse().unwrap()
    }

    #[test]
    fn days_are_told_as_people_say_them() {
        let now = now();
        let at = |hours: i64| when(now.timestamp().as_second() - hours * 3600, &now);
        assert_eq!(at(0), "Today 14:05");
        assert_eq!(at(15), "Yesterday 23:05");
        assert_eq!(at(24 + 15), "22 Dec 23:05");
    }

    #[test]
    fn one_sentence_says_what_doma_did() {
        let now = now();
        let at = |minutes: i64, what| Did {
            at: now.timestamp().as_second() - minutes * 60,
            what,
        };
        let mut noticed = Noticed {
            signs: vec![Sign::Silent],
            did: vec![
                at(3, Deed::Noticed),
                at(2, Deed::Lowered),
                at(2, Deed::Told),
            ],
            lowered: true,
            ..Noticed::default()
        };
        assert_eq!(
            did(&noticed, &now),
            "Priority lowered at 14:03, until it answers again."
        );
        noticed.lowered = false;
        noticed.did.push(at(0, Deed::BackByItself));
        assert_eq!(
            did(&noticed, &now),
            "Priority lowered at 14:03, and back at 14:05, because it isn't stuck any more."
        );
        noticed.did.pop();
        noticed.did.push(at(0, Deed::Gone));
        assert_eq!(
            did(&noticed, &now),
            "Priority lowered at 14:03. It has ended."
        );
        noticed.did = vec![at(3, Deed::Noticed), at(3, Deed::Told)];
        assert_eq!(did(&noticed, &now), "Changed nothing.");
    }
}
