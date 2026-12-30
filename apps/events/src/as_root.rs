//! **As root**: what has become root, and who allowed it. The guard keeps this list (`services/guard`), and not the journal, because
//! only the guard knows who was behind a command. Above the list stands what is allowed right now, with a way to take it back.

use crate::app::{Filter, Viewer};
use crate::journal::Journal;
use crate::view::{self, LIST, ROW, events};
use doma_guard::{Answer, Entry, Grant, Guard, Kind};
use doma_toolkit::*;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan, ZonedDateTime};

/// What the guard says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Said {
    /// The newest first.
    pub entries: Vec<Entry>,
    pub allowed: Vec<Grant>,
}

pub struct AsRoot {
    /// `None` until the guard has answered.
    pub said: Option<Said>,
    /// The entries that fit the filter, in the order in which they show.
    pub rows: Vec<usize>,
    pub row: Option<usize>,
    pub columns: Columns,
}

/// Asks the guard. A virtual screen shows made-up entries, as it does with the journal.
pub async fn read(journal: Journal, now: ZonedDateTime) -> Result<Said, String> {
    if let Journal::Pretended = journal {
        return Ok(pretended(&now));
    }
    let said = |error: doma_bus::Error| error.to_string();
    let guard = Guard::system().await.map_err(said)?;
    Ok(Said {
        entries: guard.log(Some(Kind::Root)).await.map_err(said)?,
        allowed: guard.allowed().await.map_err(said)?,
    })
}

pub async fn take_back(journal: Journal, id: u64) -> Result<(), String> {
    if let Journal::Pretended = journal {
        return Ok(());
    }
    let taken = async { Guard::system().await?.take_back(id).await };
    taken
        .await
        .map_err(|error: doma_bus::Error| error.to_string())
}

pub fn columns() -> Columns {
    let sizes = &Look::built_in().size.events;
    let column = |id: &str, title: &str, width: f32| Column::new(id, title, width);
    Columns::new([
        column("time", "Time", sizes.root_time),
        column("program", "Program", sizes.root_program).unsorted(),
        Column::growing("command", "Command", sizes.message).unsorted(),
        column("by", "Started by", sizes.root_by).unsorted(),
        column("answer", "Answer", sizes.root_answer).unsorted(),
    ])
    .sorted_backwards_by("time")
}

impl Default for AsRoot {
    fn default() -> AsRoot {
        AsRoot {
            said: None,
            rows: Vec::new(),
            row: None,
            columns: columns(),
        }
    }
}

impl AsRoot {
    /// Works out what shows. `now` is for the choices of the filter.
    pub fn arrange(&mut self, filter: &Filter, now: &ZonedDateTime) {
        let selected = self.entry().cloned();
        let entries = self.said.as_ref().map(|said| said.entries.as_slice());
        let entries = entries.unwrap_or_default();
        let day = |ago: i64| {
            let day = now.date().checked_sub(ago.days()).ok()?;
            Some(
                day.to_zoned_datetime(now.time_zone().clone())
                    .ok()?
                    .timestamp(),
            )
        };
        let hour = now.timestamp().checked_sub(1.hour()).ok();
        // The last start isn't known here, so that choice shows today.
        let since = match filter.from {
            1 => day(7),
            2 => day(1),
            3 | 4 => day(0),
            5 => hour,
            _ => None,
        };
        let until = match filter.to {
            1 => day(0),
            2 => day(1),
            _ => None,
        };
        let words = filter.words.trim().to_lowercase();
        let fits = |entry: &&Entry| {
            let all = format!("{} {} {}", entry.program, entry.what, entry.by.words());
            since.is_none_or(|since| entry.at >= since)
                && until.is_none_or(|until| entry.at < until)
                && all.to_lowercase().contains(&words)
        };
        let mut rows: Vec<usize> = (0..entries.len())
            .filter(|at| fits(&&entries[*at]))
            .collect();
        if self.columns.sort().is_some_and(|(_, backwards)| !backwards) {
            rows.reverse();
        }
        self.row = rows
            .iter()
            .position(|at| Some(&entries[*at]) == selected.as_ref());
        self.rows = rows;
    }

    pub fn at(&self, row: usize) -> Option<&Entry> {
        self.said.as_ref()?.entries.get(*self.rows.get(row)?)
    }

    pub fn entry(&self) -> Option<&Entry> {
        self.at(self.row?)
    }
}

/// What the list and the properties call an answer, and its picture.
pub fn answer(entry: &Entry, zone: &TimeZone) -> (&'static str, String) {
    let until = entry.until.map(|until| {
        let until = until
            .to_zoned_datetime(zone.clone())
            .strftime("%H:%M")
            .to_string();
        format!("Until {until}")
    });
    let (picture, words) = match entry.answer {
        Answer::Once => ("ok", "Allowed once"),
        Answer::Always => ("ok", "From now on"),
        Answer::Until => return ("ok", until.unwrap_or_else(|| "Allowed".into())),
        Answer::Typed => ("keyboard", "Typed"),
        Answer::Click => ("mouse", "Your click"),
        Answer::No => ("error", "No"),
        Answer::NotAllowed => ("error", "Not allowed"),
        Answer::Nobody => ("error", "Nobody answered"),
        Answer::Other => ("error", "Unknown"),
    };
    (picture, words.into())
}

/// `14:02` for today, and with the day for the rest.
fn time(at: Timestamp, now: &ZonedDateTime) -> String {
    let at = at.to_zoned_datetime(now.time_zone().clone());
    let form = if at.date() == now.date() {
        "%H:%M"
    } else if at.year() == now.year() {
        "%-d %b, %H:%M"
    } else {
        "%Y-%m-%d"
    };
    at.strftime(form).to_string()
}

pub fn as_row(entry: &Entry, zone: &TimeZone) -> String {
    let when = entry.at.to_zoned_datetime(zone.clone());
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}",
        when.strftime("%Y-%m-%d\t%H:%M:%S"),
        entry.program,
        entry.what.replace(['\n', '\t'], " "),
        entry.folder,
        entry.by.words(),
        answer(entry, zone).1
    )
}

/// The first line of the file that **Save** writes.
pub const HEADS: &str = "Date\tTime\tProgram\tCommand\tFolder\tStarted by\tAnswer";

/// What **Copy** puts on the clipboard.
pub fn as_text(entry: &Entry, zone: &TimeZone) -> String {
    let lines: String = facts(entry, zone)
        .iter()
        .map(|(name, value)| format!("{name} {value}\n"))
        .collect();
    format!("{lines}Command:\n{}\n", command(entry))
}

fn command(entry: &Entry) -> String {
    format!("{} {}", entry.program, entry.what)
        .trim_end()
        .into()
}

fn facts(entry: &Entry, zone: &TimeZone) -> Vec<(&'static str, String)> {
    let when = entry.at.to_zoned_datetime(zone.clone());
    let mut facts = vec![
        ("Date:", when.strftime("%A, %-d %B %Y").to_string()),
        ("Time:", when.strftime("%H:%M:%S").to_string()),
        ("Folder:", entry.folder.clone()),
        ("Started by:", entry.by.words()),
        ("In detail:", entry.by.line.clone()),
        ("Answer:", answer(entry, zone).1),
    ];
    facts.retain(|(_, value)| !value.is_empty());
    facts
}

// --- The window ---------------------------------------------------------------------------------------------------------

/// What may become root right now, one line each, and a link that ends it.
pub fn strips(root: &AsRoot, cx: &ViewCx, strip: impl Fn(Vec<View>) -> View) -> Vec<View> {
    let allowed = root.said.iter().flat_map(|said| &said.allowed);
    let allowed = allowed.filter(|grant| grant.kind == Kind::Root);
    let zone = cx.now().time_zone();
    allowed
        .map(|grant| {
            let until = grant
                .until
                .to_zoned_datetime(zone.clone())
                .strftime("%H:%M");
            let words = format!(
                "Until {until}, everything that {} starts may be root.",
                grant.by.words()
            );
            strip(vec![
                paragraph(words).id("events.allowed").grow(),
                link(format!("events.take-back.{}", grant.id), "Take back").rigid(),
            ])
        })
        .collect()
}

pub fn list(app: &Viewer, root: &AsRoot, cx: &ViewCx) -> View {
    if root.rows.is_empty() {
        let what = match &root.said {
            None => "Reading...",
            Some(_) if app.filter != Filter::default() => "Nothing fits the filter",
            Some(_) => "Nothing has become root yet",
        };
        return empty("events.empty", what, "").surface(Part::Sunk);
    }
    let columns = root.columns.fit(cx, LIST);
    let now = cx.now();
    List::new(LIST, root.rows.len())
        .name("Events")
        .columns(&columns)
        .selection(&Selection::maybe(root.row))
        .menu_on_rows()
        .show(cx, |at| {
            let Some(entry) = root.at(at) else {
                return View::new();
            };
            let (picture, answer) = answer(entry, now.time_zone());
            columns
                .row(
                    cx,
                    [
                        text(time(entry.at, now)),
                        text(entry.program.as_str()).cut_middle(),
                        text(entry.what.as_str()).cut_end(),
                        text(entry.by.words()).cut_end(),
                        named(picture, answer.as_str(), false),
                    ],
                )
                .id(format!("{ROW}{at}"))
                .name(command(entry))
                .value(answer)
                .with_menu()
        })
        .bar_when_needed()
        .surface(Part::Sunk)
        .first_focus()
}

pub fn status(root: &AsRoot) -> String {
    match &root.said {
        Some(_) => events(root.rows.len()),
        None => "Reading...".into(),
    }
}

pub fn properties(root: &AsRoot, cx: &ViewCx) -> View {
    let (Some(entry), Some(at)) = (root.entry(), root.row) else {
        return View::new();
    };
    let facts = facts(entry, cx.now().time_zone());
    let facts = facts
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    view::event_sheet(
        cx,
        facts,
        "Command:",
        &command(entry),
        (at == 0, at + 1 >= root.rows.len()),
    )
}

// --- For tests and virtual screens ----------------------------------------------------------------------------------------

/// A day of a made-up person, as in the approved picture.
pub fn pretended(now: &ZonedDateTime) -> Said {
    type Line = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Answer,
    );
    const LINES: [Line; 9] = [
        (
            "14:02",
            "systemctl",
            "restart tailscaled",
            "Claude Code in doma-os",
            Answer::Once,
        ),
        (
            "13:58",
            "dd",
            "if=/dev/nvme0n1 of=disk.img",
            "Codex in shop",
            Answer::No,
        ),
        (
            "13:41",
            "journalctl",
            "-u tailscaled --since 13:30",
            "Claude Code in doma-os",
            Answer::Once,
        ),
        ("12:26", "mount", "/dev/sda1 /mnt", "", Answer::Typed),
        (
            "11:20",
            "tee",
            "/etc/resolv.conf",
            "Codex in shop",
            Answer::No,
        ),
        (
            "10:47",
            "chown",
            "-R postgres /srv/shop-db",
            "Codex in shop",
            Answer::Once,
        ),
        (
            "10:44",
            "podman",
            "run -p 443:443 shop-web",
            "Codex in shop",
            Answer::No,
        ),
        (
            "09:12",
            "nixos-rebuild",
            "switch --flake .#laptop",
            "",
            Answer::Typed,
        ),
        ("08:55", "fwupdmgr", "update", "", Answer::Typed),
    ];
    let entries = LINES.map(|(at, program, what, by, answer)| {
        let time: jiff::civil::Time = at.parse().unwrap_or_default();
        let at = now.date().to_datetime(time);
        let at = at.to_zoned_datetime(now.time_zone().clone());
        let (name, place) = by.split_once(" in ").unwrap_or_default();
        let line = match name {
            "Claude Code" => "claude › bash › sudo",
            "Codex" => "codex › bash › sudo",
            _ => "bash › sudo",
        };
        Entry {
            at: at.map(|at| at.timestamp()).unwrap_or_default(),
            kind: Kind::Root,
            program: program.into(),
            what: what.into(),
            folder: if place.is_empty() {
                "~".into()
            } else {
                format!("~/Projects/{place}")
            },
            by: doma_guard::By {
                name: name.into(),
                place: place.into(),
                line: line.into(),
                is_owner: name.is_empty(),
            },
            answer,
            ..Entry::default()
        }
    });
    Said {
        entries: entries.into(),
        allowed: Vec::new(),
    }
}
