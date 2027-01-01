//! **As root**: what has become root, and who allowed it. **Protected files**: what programs were allowed and refused, and the owner's answers. The
//! guard keeps these lists (`services/guard`), and not the journal, because only the guard knows who was behind a program. Above each list
//! stands what is allowed right now, with a way to take it back.

use crate::app::{Filter, Viewer};
use crate::journal::Journal;
use crate::view::{self, LIST, ROW, events};
use doma_guard::files::{Files, Refused};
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
    /// What the guard still knows of the refusals. Only these can be allowed: what is older is only in its log.
    pub refused: Vec<Refused>,
}

pub struct AsRoot {
    /// [`Kind::Root`] or [`Kind::File`].
    pub kind: Kind,
    /// `None` until the guard has answered.
    pub said: Option<Said>,
    /// The entries that fit the filter, in the order in which they show.
    pub rows: Vec<usize>,
    pub row: Option<usize>,
    pub columns: Columns,
}

/// A virtual screen shows made-up entries, as it does with the journal. But its guard is the real one and knows what was refused there.
fn is_made_up(journal: Journal, kind: Kind) -> bool {
    let is_on_a_screen = || std::env::var_os("DOMA_SCREEN").is_some_and(|name| !name.is_empty());
    matches!(journal, Journal::Pretended) && !(kind == Kind::File && is_on_a_screen())
}

/// Asks the guard.
pub async fn read(journal: Journal, kind: Kind, now: ZonedDateTime) -> Result<Said, String> {
    if is_made_up(journal, kind) {
        return Ok(match kind {
            Kind::File => pretended_files(&now),
            _ => pretended(&now),
        });
    }
    let said = |error: doma_bus::Error| error.sentence();
    let guard = Guard::system().await.map_err(said)?;
    let refused = async {
        match kind {
            Kind::File => Files::system().await?.refused().await,
            _ => Ok(Vec::new()),
        }
    };
    Ok(Said {
        entries: guard.log(Some(kind)).await.map_err(said)?,
        allowed: guard.allowed().await.map_err(said)?,
        // Without it, the list is still worth reading.
        refused: refused.await.unwrap_or_default(),
    })
}

/// **Allow…**: the guard asks how far that goes, in a window of its own. This waits for the answer.
pub async fn allow(journal: Journal, id: u64) -> Result<(), String> {
    if is_made_up(journal, Kind::File) {
        return Ok(());
    }
    let asked = async { Files::system().await?.allow(id).await };
    let said = |error: doma_bus::Error| error.sentence();
    asked.await.map(drop).map_err(said)
}

pub async fn take_back(journal: Journal, kind: Kind, id: u64) -> Result<(), String> {
    if is_made_up(journal, kind) {
        return Ok(());
    }
    let taken = async { Guard::system().await?.take_back(id).await };
    taken
        .await
        .map_err(|error: doma_bus::Error| error.sentence())
}

pub fn columns(kind: Kind) -> Columns {
    let sizes = &Look::built_in().size.events;
    let column = |id: &str, title: &str, width: f32| Column::new(id, title, width);
    Columns::new([
        column("time", "Time", sizes.root_time),
        column("program", "Program", sizes.root_program).unsorted(),
        Column::growing("command", what(kind).0, sizes.message).unsorted(),
        column("by", "Started by", sizes.root_by).unsorted(),
        column("answer", "Answer", sizes.root_answer).unsorted(),
    ])
    .sorted_backwards_by("time")
}

/// What the third column has, and what stands above it in the properties.
fn what(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::File => ("File", "File:"),
        _ => ("Command", "Command:"),
    }
}

impl AsRoot {
    pub fn of(kind: Kind) -> AsRoot {
        AsRoot {
            kind,
            said: None,
            rows: Vec::new(),
            row: None,
            columns: columns(kind),
        }
    }

    /// Something new from the guard. The same entry stays selected, wherever it is now.
    pub fn hears(&mut self, said: Said, filter: &Filter, now: &ZonedDateTime) {
        let selected = self.entry().cloned();
        self.said = Some(said);
        self.arrange_with(selected, filter, now);
    }

    /// Works out what shows. `now` is for the choices of the filter.
    pub fn arrange(&mut self, filter: &Filter, now: &ZonedDateTime) {
        let selected = self.entry().cloned();
        self.arrange_with(selected, filter, now);
    }

    fn arrange_with(&mut self, selected: Option<Entry>, filter: &Filter, now: &ZonedDateTime) {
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
            if since.is_some_and(|since| entry.at < since)
                || until.is_some_and(|until| entry.at >= until)
            {
                return false;
            }
            if words.is_empty() {
                return true;
            }
            let all = format!(
                "{} {} {} {} {} {}",
                entry.program,
                entry.what,
                entry.by.words(),
                entry.by.line,
                entry.used,
                answer(entry, now.time_zone()).1
            );
            all.to_lowercase().contains(&words)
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

    /// The refusal that the selected line is about, if the owner can still allow it. Many bring no balloon, and there is no other way for them.
    pub fn can_allow(&self) -> Option<u64> {
        let entry = self.entry()?;
        let is_it = |one: &&Refused| {
            one.can_allow
                && one.thing == entry.item
                && one.file == entry.what
                && one.who == entry.program
        };
        let mut refused = self.said.as_ref()?.refused.iter();
        let known = refused.find(is_it)?;
        (entry.answer == Answer::NotAllowed).then_some(known.id)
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
        Answer::Allowed => {
            let words = match entry.times {
                0 | 1 => "Allowed".into(),
                times => format!("Allowed {times} times"),
            };
            return ("ok", words);
        }
        Answer::No => ("error", "No"),
        Answer::NotAllowed if entry.kind == Kind::File => {
            let words = match entry.times {
                0 | 1 => "Refused".into(),
                times => format!("Refused {times} times"),
            };
            return ("error", words);
        }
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
    let mut row = format!(
        "{}\t{}\t{}\t{}\t{}\t{}",
        when.strftime("%Y-%m-%d\t%H:%M:%S"),
        entry.program,
        entry.what.replace(['\n', '\t'], " "),
        entry.folder,
        entry.by.words(),
        answer(entry, zone).1
    );
    if entry.kind == Kind::File {
        row.push_str(&format!("\t{}\t{}", entry.by.line, entry.used));
    }
    row
}

/// The first line of the file that **Save** writes.
pub fn heads(kind: Kind) -> String {
    let mut title = format!(
        "Date\tTime\tProgram\t{}\tFolder\tStarted by\tAnswer",
        what(kind).0
    );
    if kind == Kind::File {
        title.push_str("\tIn detail\tWhy");
    }
    title
}

/// What **Copy** puts on the clipboard.
pub fn as_text(entry: &Entry, zone: &TimeZone) -> String {
    let lines: String = facts(entry, zone)
        .iter()
        .map(|(name, value)| format!("{name} {value}\n"))
        .collect();
    format!("{lines}{}\n{}\n", what(entry.kind).1, command(entry))
}

fn command(entry: &Entry) -> String {
    if entry.kind == Kind::File {
        return entry.what.clone();
    }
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
    if entry.kind == Kind::File {
        // What the kernel allowed and why, or why a program on the list was refused.
        facts.push(("Why:", entry.used.clone()));
        facts.insert(2, ("Program:", entry.program.clone()));
    }
    facts.retain(|(_, value)| !value.is_empty());
    facts
}

// --- The window ---------------------------------------------------------------------------------------------------------

/// What may become root or open something protected right now, one line each, and a link that ends it.
pub fn strips(root: &AsRoot, cx: &ViewCx, strip: impl Fn(Vec<View>) -> View) -> Vec<View> {
    let allowed = root.said.iter().flat_map(|said| &said.allowed);
    let allowed = allowed.filter(|grant| grant.kind == root.kind);
    let zone = cx.now().time_zone();
    allowed
        .map(|grant| {
            let until = grant
                .until
                .to_zoned_datetime(zone.clone())
                .strftime("%H:%M");
            let may = match grant.kind {
                Kind::File => grant.wants.as_str(),
                _ => "be root",
            };
            let words = format!(
                "Until {until}, everything that {} starts may {may}.",
                grant.by.in_a_sentence()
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
            Some(_) if root.kind == Kind::File => "No protected file events yet",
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
            // The whole sentence is in the properties.
            let short = match (entry.answer, entry.times) {
                (Answer::Allowed, 2..) => format!("Allowed ({})", entry.times),
                (Answer::NotAllowed, 2..) => format!("Refused ({})", entry.times),
                _ => answer.clone(),
            };
            columns
                .row(
                    cx,
                    [
                        text(time(entry.at, now)),
                        text(entry.program.as_str()).cut_middle(),
                        text(entry.what.as_str()).cut_end(),
                        text(entry.by.words()).cut_end(),
                        named(picture, short, false),
                    ],
                )
                .id(format!("{ROW}{at}"))
                .name(match root.kind {
                    Kind::File => format!("{} {}", entry.program, entry.what),
                    _ => command(entry),
                })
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
        what(root.kind).1,
        &command(entry),
        (at == 0, at + 1 >= root.rows.len()),
        root.can_allow()
            .map(|_| button("events.allow", view::ALLOW_WORDS)),
    )
}

// --- For tests and virtual screens ----------------------------------------------------------------------------------------

/// The same for protected files.
pub fn pretended_files(now: &ZonedDateTime) -> Said {
    use doma_guard::By;
    let at = |time: &str| {
        let time: jiff::civil::Time = time.parse().unwrap_or_default();
        let at = now.date().to_datetime(time);
        let at = at.to_zoned_datetime(now.time_zone().clone());
        at.map(|at| at.timestamp()).unwrap_or_default()
    };
    let by = |name: &str, place: &str, line: &str| By {
        name: name.into(),
        place: place.into(),
        line: line.into(),
        is_owner: name.is_empty(),
    };
    let line = |time: &str, program: &str, what: &str, item: &str, by: By| Entry {
        at: at(time),
        kind: Kind::File,
        program: program.into(),
        what: what.into(),
        folder: "~/Projects/shop".into(),
        by,
        answer: Answer::NotAllowed,
        item: item.into(),
        ..Entry::default()
    };
    let claude = |line: &str| by("Claude Code", "shop", line);
    let script = "A build script of the project shop";
    let entries = vec![
        Entry {
            times: 12,
            ..line(
                "14:12",
                "build-script-build",
                "~/.ssh/id_ed25519",
                "ssh-keys",
                by(script, "shop", "claude › cargo › build-script-build"),
            )
        },
        line(
            "13:20",
            "cat",
            "~/.config/gh/hosts.yml",
            "github-token",
            claude("claude › bash › cat"),
        ),
        Entry {
            answer: Answer::Until,
            until: Some(at("17:02")),
            ..line(
                "13:02",
                "scp",
                "~/.ssh/id_ed25519",
                "ssh-keys",
                claude("claude › bash › scp"),
            )
        },
        Entry {
            used: "It is on the list, but runs with code from ~/miniconda3/lib.".into(),
            ..line(
                "11:41",
                "ssh",
                "~/.ssh/id_ed25519",
                "ssh-keys",
                by("", "", "bash › ssh"),
            )
        },
        Entry {
            answer: Answer::Always,
            ..line(
                "10:05",
                "restic",
                "~/Documents/plan.txt",
                "~/Documents",
                by("", "", "bash › restic"),
            )
        },
    ];
    let allowed = Grant {
        id: 1,
        kind: Kind::File,
        item: "ssh-keys".into(),
        wants: "open your SSH keys".into(),
        by: claude("claude"),
        since: at("13:02"),
        until: at("17:02"),
        ..Grant::default()
    };
    // The build script has ended, and nobody knows any more what was before noon.
    let cat = Refused {
        id: 2,
        thing: "github-token".into(),
        file: "~/.config/gh/hosts.yml".into(),
        who: "cat".into(),
        can_allow: true,
        ..Refused::default()
    };
    Said {
        entries,
        allowed: vec![allowed],
        refused: vec![cat],
    }
}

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
        ..Said::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowed_file_uses_show_the_caller_and_never_offer_allow() {
        let now = "2026-12-30T14:12[UTC]".parse::<ZonedDateTime>().unwrap();
        let mut said = pretended_files(&now);
        let mut entry = said.entries[1].clone();
        entry.answer = Answer::Allowed;
        entry.used = "This process has permission to open this file.".into();
        let zone = now.time_zone();
        assert_eq!(answer(&entry, zone), ("ok", "Allowed".into()));
        entry.times = 3;
        assert_eq!(answer(&entry, zone), ("ok", "Allowed 3 times".into()));
        assert!(as_text(&entry, zone).contains("claude › bash › cat"));
        assert!(as_text(&entry, zone).contains("open this file"));
        let row = as_row(&entry, zone);
        assert_eq!(
            heads(Kind::File).split('\t').count(),
            row.split('\t').count()
        );
        assert!(row.contains("Allowed 3 times\tclaude › bash › cat"));
        said.entries.insert(0, entry);
        let mut root = AsRoot::of(Kind::File);
        root.hears(said, &Filter::default(), &now);
        root.row = Some(0);
        assert_eq!(root.can_allow(), None);
        root.row = Some(2);
        assert_eq!(root.can_allow(), Some(2));
        root.arrange(
            &Filter {
                words: "Allowed 3 times".into(),
                ..Filter::default()
            },
            &now,
        );
        assert_eq!(root.rows, [0]);
    }

    /// After **Allow...**, the answer is a new line above the one that somebody has selected.
    #[test]
    fn the_same_line_stays_selected() {
        let now = "2026-12-30T14:12[UTC]".parse::<ZonedDateTime>().unwrap();
        let line = |what: &str| Entry {
            kind: Kind::File,
            what: what.into(),
            ..Entry::default()
        };
        let mut root = AsRoot::of(Kind::File);
        let hears = |root: &mut AsRoot, lines: &[&str]| {
            let said = Said {
                entries: lines.iter().map(|what| line(what)).collect(),
                ..Said::default()
            };
            root.hears(said, &Filter::default(), &now);
        };
        hears(&mut root, &["b", "a"]);
        root.row = Some(0);
        hears(&mut root, &["c", "b", "a"]);
        assert_eq!(root.entry().map(|entry| &*entry.what), Some("b"));
        hears(&mut root, &["c", "a"]);
        assert_eq!(root.row, None);
    }
}
