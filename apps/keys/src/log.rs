//! The log and **Allowed now**. The guard keeps both: only it knows who was behind a program. Names in there come from strangers, and the
//! guard has cleaned them.

use crate::app::{Keys, pieces};
use crate::rows;
use crate::view::{self, lower};
use crate::when;
use doma_guard::{Answer, Entry, Grant};
use doma_keys::{Kind, Row, entry_of, sentence, what_it_saw};
use doma_toolkit::*;
use jiff::ZonedDateTime;

pub const LOG: &str = "keys.log";
pub const ALLOWED: &str = "keys.allowed";
pub const TAKE_BACK: &str = "keys.take-back";
pub const TAKE_ALL_BACK: &str = "keys.take-all-back";
/// A link beside one of several, with its number behind.
pub const TAKE_ONE_BACK: &str = "keys.take-back.";
/// Goes to the entry of the chosen line.
pub const ENTRY: &str = "keys.log.entry";

pub fn columns() -> Columns {
    let [time, program, what, entry, answer] = Look::built_in().size.keys.log;
    Columns::new([
        Column::new("time", "Time", time),
        Column::new("program", "Program", program).unsorted(),
        Column::new("what", "What", what).unsorted(),
        Column::new("entry", "Entry", entry).unsorted(),
        Column::growing("answer", "Answer", answer).unsorted(),
    ])
    .sorted_backwards_by("time")
}

pub fn allowed_columns() -> Columns {
    let [program, may, entry, since, until] = Look::built_in().size.keys.allowed;
    Columns::new([
        Column::new("program", "Program", program).unsorted(),
        Column::new("may", "May", may).unsorted(),
        Column::new("entry", "Entry", entry).unsorted(),
        Column::new("since", "Since", since).unsorted(),
        Column::growing("until", "Until", until).unsorted(),
    ])
}

/// The entry that a line or a permission is about, as far as it is still there.
pub fn row_of<'a>(item: &str, rows: &'a [Row]) -> Option<&'a Row> {
    let (id, _) = entry_of(item)?;
    rows.iter().find(|row| row.id == id)
}

/// The column **Answer**, and its picture.
pub fn answer(entry: &Entry, now: &ZonedDateTime) -> (&'static str, String) {
    let words = match entry.answer {
        Answer::Once => ("ok", "Once"),
        Answer::Until => {
            let until = entry.until.map(|until| when::clock(until, now.time_zone()));
            let words =
                until.map_or_else(|| "For a while".into(), |until| format!("Until {until}"));
            return ("ok", words);
        }
        Answer::Always => ("ok", "Always"),
        Answer::Typed => ("keyboard", "You typed it"),
        Answer::Click => ("mouse", "Your click"),
        Answer::No => ("error", "You said no"),
        Answer::NotAllowed => ("error", "Not allowed"),
        Answer::Nobody => ("error", "Nobody answered"),
        Answer::Allowed | Answer::Other => ("error", "Unknown"),
    };
    (words.0, words.1.into())
}

/// Behind the time in the lower half: `allowed once`.
fn how(entry: &Entry, now: &ZonedDateTime) -> String {
    match entry.answer {
        Answer::Once => "allowed once".into(),
        Answer::Always => "allowed always".into(),
        Answer::Until => match entry.until {
            Some(until) => format!("allowed until {}", when::clock(until, now.time_zone())),
            None => "allowed for a while".into(),
        },
        _ => {
            let (_, words) = answer(entry, now);
            let mut letters = words.chars();
            let first = letters.next().map(|one| one.to_ascii_lowercase());
            first.into_iter().chain(letters).collect()
        }
    }
}

/// The picture of whoever did it.
fn face(name: &str) -> &'static str {
    match name {
        "Firefox" => "firefox",
        "Chromium" | "chromium" => "chromium",
        "Mail" => "mail",
        "You" => "person",
        "Terminal" | "Claude Code" | "Codex" => "terminal",
        _ => "programs",
    }
}

fn picture(entry: &Entry) -> &'static str {
    match entry.by.is_owner {
        true => face("You"),
        false => face(&entry.by.name),
    }
}

/// What stands in the place of the log and of **Allowed now** as long as nobody has read them. **Never that there is nothing:** the guard may
/// only be late, or gone.
fn not_read<'a>(app: &'a Keys, what: &'a str) -> Option<(&'a str, &'a str)> {
    match (&app.guarded, &app.guard_problem) {
        (Some(_), _) => None,
        (None, None) => Some(("Reading...", "")),
        (None, Some(why)) => Some((what, why)),
    }
}

const NO_LOG: &str = "Doma can't read the log";
const NOT_KNOWN: &str = "Doma can't say what is allowed";

/// `214 uses, 3 not allowed`
pub fn status(app: &Keys) -> String {
    let Some(guarded) = &app.guarded else {
        return not_read(app, NO_LOG).unwrap_or_default().0.into();
    };
    if app.is_finding() {
        return format!("{} of {} uses", app.log_rows.len(), guarded.log.len());
    }
    let refused = guarded
        .log
        .iter()
        .filter(|line| !line.answer.is_yes())
        .count();
    let uses = pieces(guarded.log.len(), "use");
    match refused {
        0 => uses,
        refused => format!("{uses}, {refused} not allowed"),
    }
}

pub fn list(app: &Keys, cx: &ViewCx) -> View {
    let lines = app.log();
    if app.log_rows.is_empty() {
        let (what, more) = match (not_read(app, NO_LOG), app.is_finding()) {
            (Some(why), _) => why,
            (_, true) => ("Nothing fits", ""),
            _ => (
                "Nothing yet",
                "Every use of an entry is a line here, with who it was and what you answered.",
            ),
        };
        return empty("keys.empty", what, more).surface(Part::Sunk);
    }
    let columns = app.columns.log.fit(cx, LOG);
    let now = cx.now();
    let list = List::new(LOG, app.log_rows.len())
        .name("Log")
        .columns(&columns)
        .selection(&Selection::maybe(app.log_at))
        .menu_on_rows();
    // The column has only the time. What isn't from today stands below its day.
    let days = app
        .log_rows
        .chunk_by(|a, b| when::is_same_day(lines[*a].at, lines[*b].at, now.time_zone()));
    let groups: Vec<Group> = days
        .map(|day| match when::day_name(lines[day[0]].at, now) {
            None => Group::new(day.len()),
            Some(name) => Group::titled(name, day.len()),
        })
        .collect();
    let is_today = groups.len() == 1 && when::day_name(lines[app.log_rows[0]].at, now).is_none();
    let list = if is_today { list } else { list.groups(groups) };
    list.show(cx, |at| {
        let line = &lines[app.log_rows[at]];
        let (picture, words) = answer(line, now);
        let cells = [
            text(when::clock(line.at, now.time_zone())),
            text(line.by.words()).cut_end(),
            text(line.program.as_str()).cut_end(),
            text(line.used.as_str()).cut_end(),
            row([icon(picture, 16.0), text(words.as_str()).cut_end()])
                .gap(4.0)
                .align(Align::Center),
        ];
        let name = sentence(line);
        columns
            .row(cx, cells)
            .id(format!("keys.log.{at}"))
            .name(name)
            .value(words)
            .with_menu()
    })
    .bar_when_needed()
    .surface(Part::Sunk)
    .first_focus()
}

fn facts<'a>(lines: impl IntoIterator<Item = (&'a str, String)>) -> View {
    let lines = lines.into_iter().filter(|(_, is)| !is.is_empty());
    let cells = lines.flat_map(|(what, is)| [text(what), paragraph(is)]);
    grid([Track::Fit, Track::Share(1.0, 0.0.into())], cells)
        .gap(12.0)
        .line_gap(3.0)
}

/// `PC, an SSH key. The program never saw it`, as in the picture.
fn what_was_used(line: &Entry, row: Option<&Row>) -> (&'static str, String) {
    let words = what_it_saw(line);
    let words = words.trim_end_matches('.');
    let Some(row) = row else {
        return ("Entry:", words.into());
    };
    let rest = words.strip_prefix(line.used.as_str()).unwrap_or(words);
    let label = match row.kind {
        Kind::SshKey | Kind::Token => "Key:",
        _ => "Entry:",
    };
    // To the window and to you, it is no program that has seen it.
    let rest = if line.by.is_owner { "" } else { rest };
    (
        label,
        format!("{}, {}{rest}", line.used, rows::a(&row.kind)),
    )
}

/// The lower half: what happened, in a sentence.
pub fn details(app: &Keys, cx: &ViewCx) -> View {
    let Some(line) = app.log_line() else {
        return lower::nothing();
    };
    let now = cx.now();
    let row = row_of(&line.item, &app.rows);
    let words = match row.map(|row| &row.kind) {
        Some(Kind::SshKey | Kind::Token) => "Show key",
        _ => "Show entry",
    };
    let is_there = row.is_some_and(|row| row.deleted.is_none());
    let head = lower::head(
        picture(line),
        sentence(line).trim_end_matches('.'),
        format!("{}, {}", when::last_with_time(line.at, now), how(line, now)),
        is_there.then(|| button(ENTRY, words)),
    );
    let (label, used) = what_was_used(line, row);
    let started = match line.by.line.contains('›') {
        true => line.by.line.clone(),
        false => String::new(),
    };
    let facts = facts([
        ("What:", line.what.clone()),
        (label, used),
        ("Started by:", started),
    ]);
    lower::sheet([head, lower::line(), facts])
}

// --- Allowed now --------------------------------------------------------------------------------------------------------------

/// `2 programs allowed`, in the status bar.
pub fn allowed_words(app: &Keys) -> String {
    if let Some((_, why)) = not_read(app, NOT_KNOWN) {
        // The list says why.
        return if why.is_empty() { "" } else { "Not known" }.into();
    }
    let mut programs: Vec<_> = app
        .allowed
        .iter()
        .map(|grant| (grant.pid, grant.by.words()))
        .collect();
    programs.sort();
    programs.dedup();
    match programs.len() {
        0 => "Nothing allowed".into(),
        count => format!("{} allowed", pieces(count, "program")),
    }
}

/// What it is about, in one word or two.
fn entry_name(grant: &Grant, rows: &[Row]) -> String {
    match (row_of(&grant.item, rows), grant.item.strip_prefix("app:")) {
        (Some(row), _) => doma_guard::clean(&row.title, 60),
        (None, Some(app)) => {
            let app = doma_keys::apps::people(app, app);
            format!("Passwords of {}", doma_guard::clean(&app, 60))
        }
        (None, None) => String::new(),
    }
}

pub fn allowed_list(app: &Keys, cx: &ViewCx) -> View {
    if app.allowed.is_empty() {
        let more =
            "If you allow something for 4 hours or always in a question, it is here until it ends.";
        let (what, more) =
            not_read(app, NOT_KNOWN).unwrap_or(("No program is allowed anything right now", more));
        return empty("keys.empty", what, more).surface(Part::Sunk);
    }
    let columns = app.columns.allowed.fit(cx, ALLOWED);
    let now = cx.now();
    List::new(ALLOWED, app.allowed.len())
        .name("Allowed now")
        .columns(&columns)
        .selection(&Selection::maybe(app.grant_at()))
        .menu_on_rows()
        .show(cx, |at| {
            let grant = &app.allowed[at];
            let cells = [
                text(grant.by.words()).cut_end(),
                text(grant.wants.as_str()).cut_end(),
                text(entry_name(grant, &app.rows)).cut_end(),
                text(if grant.always {
                    when::short_day(grant.since, now)
                } else {
                    when::in_a_log(grant.since, now)
                }),
                text(if grant.always {
                    "Always".into()
                } else {
                    when::until(grant.until, now)
                }),
            ];
            let name = format!("{} may {}", grant.by.words(), grant.wants);
            columns
                .row(cx, cells)
                .id(format!("keys.allowed.{}", grant.id))
                .name(name)
                .with_menu()
        })
        .bar_when_needed()
        .surface(Part::Sunk)
        .first_focus()
}

pub fn allowed_details(app: &Keys, cx: &ViewCx) -> View {
    let Some(grant) = app.grant() else {
        return lower::nothing();
    };

    let head = lower::head(
        face(&grant.by.name),
        &format!("{} may {}", grant.by.words(), grant.wants),
        match grant.always {
            true => "Always, until you take it back. Every program of yours can start it".into(),
            false => format!(
                "Until {}, with everything that it starts",
                when::until(grant.until, cx.now())
            ),
        },
        [button(TAKE_BACK, "Take back")],
    );
    let facts = facts([
        ("Entry:", entry_name(grant, &app.rows)),
        ("Allowed:", when::last_with_time(grant.since, cx.now())),
        (
            if grant.always {
                "Program:"
            } else {
                "Started by:"
            },
            grant.by.line.clone(),
        ),
    ]);
    lower::sheet([head, lower::line(), facts])
}

/// Those for one entry, below **Who may use it**.
pub fn grants_for(app: &Keys, row: &Row, cx: &ViewCx) -> View {
    if let Some((what, _)) = not_read(app, NOT_KNOWN) {
        return text(what).soft();
    }
    let own = app
        .allowed
        .iter()
        .filter(|grant| entry_of(&grant.item).is_some_and(|(id, _)| id == row.id));
    let lines: Vec<View> = own
        .map(|grant| {
            let (who, wants) = (grant.by.words(), &grant.wants);
            let words = match grant.always {
                true => format!("{who} may always {wants}"),
                false => format!(
                    "{who} may {wants} until {}",
                    when::until(grant.until, cx.now())
                ),
            };
            self::row([
                icon("ok", 16.0),
                text(words).cut_end().grow(),
                link(format!("{TAKE_ONE_BACK}{}", grant.id), "Take back").rigid(),
            ])
            .gap(6.0)
            .align(Align::Center)
        })
        .collect();
    match lines.is_empty() {
        true => text("No program is allowed to use it right now.").soft(),
        false => column(lines).align(Align::Stretch).gap(4.0),
    }
}

/// The page **Used** of an entry: the lines of the log about it.
pub fn used(app: &Keys, row: &Row, cx: &ViewCx) -> View {
    let own: Vec<usize> = lines_about(app, row);
    if own.is_empty() {
        let more = "The log goes back half a year, and each computer has its own.";
        let (what, more) = not_read(app, NO_LOG).unwrap_or(("Nothing has used it yet", more));
        return empty("keys.used.empty", what, more).surface(Part::Sunk);
    }
    let [_, program, what, _, answer_] = cx.look().size.keys.log;
    let columns = Columns::new([
        // The day is in there, too.
        Column::new("time", "Time", cx.look().size.keys.used_time).unsorted(),
        Column::new("program", "Program", program).unsorted(),
        Column::new("what", "What", what).unsorted(),
        Column::growing("answer", "Answer", answer_).unsorted(),
    ])
    .fit(cx, view::USED);
    let (log, now) = (app.log(), cx.now());
    List::new(view::USED, own.len())
        .name("Used")
        .columns(&columns)
        .selection(&Selection::maybe(app.used_at.filter(|at| *at < own.len())))
        .show(cx, |at| {
            let line = &log[own[at]];
            let (picture, words) = answer(line, now);
            let cells = [
                text(when::in_a_log(line.at, now)),
                text(line.by.words()).cut_end(),
                text(line.program.as_str()).cut_end(),
                self::row([icon(picture, 16.0), text(words).cut_end()])
                    .gap(4.0)
                    .align(Align::Center),
            ];
            columns
                .row(cx, cells)
                .id(format!("keys.used.{at}"))
                .name(sentence(line))
        })
        .bar_when_needed()
        .surface(Part::Sunk)
}

/// The places in the log of everything about this entry, the newest first.
pub fn lines_about(app: &Keys, row: &Row) -> Vec<usize> {
    let log = app.log();
    let about = |at: &usize| {
        let item = entry_of(&log[*at].item);
        item.is_some_and(|(id, _)| id == row.id)
    };
    (0..log.len()).filter(about).collect()
}
