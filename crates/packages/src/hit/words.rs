//! The answer in sentences.

use super::asked::{Asked, Versions, clean};
use super::keys::Reach;
use super::{Answer, Ending, Looked, Trace, Verdict, What};
use crate::Ecosystem;
use jiff::{Timestamp, tz::TimeZone};
use std::collections::BTreeSet;
use std::path::Path;

/// More than that and nobody reads the line.
const NAMES: usize = 4;
const PROJECTS: usize = 5;
const GAPS: usize = 8;

/// A path in a sentence. Whoever puts the sentence on the screen writes `~` for the home folder.
pub(crate) fn place(path: &Path) -> String {
    let text = path.to_string_lossy();
    // `clean` is for names. A path can be longer, and its end says more than its beginning.
    let plain: String = text
        .chars()
        .map(|c| {
            if c.is_control() || !is_seen(c) {
                '?'
            } else {
                c
            }
        })
        .collect();
    let count = plain.chars().count();
    if count <= 240 {
        return plain;
    }
    let end: String = plain.chars().skip(count - 200).collect();
    format!("…{end}")
}

fn is_seen(c: char) -> bool {
    c == ' ' || c.is_ascii_graphic() || c.is_alphanumeric()
}

/// `20 Aug 09:12`, with the year if it isn't this one.
fn time(at: Timestamp, now: Timestamp, zone: &TimeZone) -> String {
    let day = |at: Timestamp| at.to_zoned_datetime(zone.clone());
    let (at, now) = (day(at), day(now));
    let format = if at.year() == now.year() {
        "%-d %b %H:%M"
    } else {
        "%-d %b %Y %H:%M"
    };
    at.strftime(format).to_string()
}

/// `a, b and c`, or `a, b, c and 7 more`.
fn list(names: impl IntoIterator<Item = String>, most: usize) -> String {
    let mut seen = BTreeSet::new();
    let mut names: Vec<String> = names
        .into_iter()
        .filter(|name| seen.insert(name.clone()))
        .collect();
    if names.len() > most + 1 {
        let more = names.len() - most;
        names.truncate(most);
        names.push(format!("{more} more"));
    }
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

fn count(number: usize, one: &str, many: &str) -> String {
    // 45941 is hard to read.
    let digits = number.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    format!("{text} {}", if number == 1 { one } else { many })
}

struct Words<'a> {
    answer: &'a Answer,
    now: Timestamp,
    zone: &'a TimeZone,
}

/// The first word is `Yes.`, `No.` or `Not found`, and each entry is a line.
pub(crate) fn lines(answer: &Answer, now: Timestamp, zone: &TimeZone) -> Vec<String> {
    let words = Words { answer, now, zone };
    match answer.answer {
        Verdict::Yes => words.yes(),
        Verdict::No => vec![format!("No. Never in {}.", places(answer.asked.ecosystem))],
        Verdict::Unsure => vec!["Not found, but Doma couldn't look everywhere.".to_owned()],
    }
}

/// `The histories of a, b and 3 more are cut off.`
pub(crate) fn without_history(names: &[String], one: &str, many: &str) -> Option<String> {
    let names: BTreeSet<String> = names.iter().cloned().collect();
    let (of, end) = match names.len() {
        0 => return None,
        1 => ("history", one),
        _ => ("histories", many),
    };
    Some(format!("The {of} of {} {end}.", list(names, 3)))
}

/// Where Doma looked, what it couldn't read, and what nobody can tell.
pub(crate) fn about(
    asked: &[Asked],
    looked: &Looked,
    gaps: &[String],
    unknown: &[String],
) -> Vec<String> {
    let mut lines: Vec<String> = gaps.iter().take(GAPS).cloned().collect();
    if gaps.len() > GAPS {
        lines.push(format!(
            "And {}.",
            count(
                gaps.len() - GAPS,
                "more place like that",
                "more places like that"
            )
        ));
    }
    lines.push(all_of(asked, looked));
    let mut more =
        "It can't know about deleted projects, emptied caches, containers and other computers."
            .to_owned();
    for one in unknown {
        more.push(' ');
        more.push_str(one);
    }
    lines.push(more);
    lines
}

fn places(ecosystem: Ecosystem) -> &'static str {
    match ecosystem {
        Ecosystem::CratesIo => "a lock file, Cargo's cache or the Nix store",
        Ecosystem::Npm => "a lock file, the caches of npm and pnpm, a project or the Nix store",
        Ecosystem::PyPi => "a lock file, the cache of uv, a project or the Nix store",
    }
}

impl Words<'_> {
    fn time(&self, at: Timestamp) -> String {
        time(at, self.now, self.zone)
    }

    fn of<'a>(&'a self, is_it: impl Fn(&Trace) -> bool + 'a) -> Vec<&'a Trace> {
        self.answer
            .traces
            .iter()
            .filter(|trace| is_it(trace))
            .collect()
    }

    /// `0.3.9 and 0.3.10 `, if somebody asked for more than one version.
    fn versions(&self, traces: &[&Trace]) -> String {
        if matches!(self.answer.asked.versions, Versions::One(_)) {
            return String::new();
        }
        let versions = traces.iter().map(|trace| clean(&trace.version));
        format!("Version {} ", list(versions, NAMES))
    }

    fn yes(&self) -> Vec<String> {
        let mut lines = self.projects();
        lines.extend(self.built());
        lines.extend(self.programs());
        let is_built = |trace: &Trace| trace.what >= What::Built;
        if self.of(is_built).is_empty() {
            lines.push(
                match self.of(|trace| trace.what == What::Downloaded).first() {
                    Some(_) => self.fetched(),
                    None => "Doma found no sign that it was downloaded or built on this computer."
                        .into(),
                },
            );
        }
        if let Some(first) = lines.first_mut() {
            *first = format!("Yes. {first}");
        }
        lines.extend(self.reach());
        lines
    }

    fn projects(&self) -> Vec<String> {
        let named = self.of(|trace| trace.what == What::Named);
        // Two projects can have the same name.
        let key = |trace: &Trace| {
            (
                trace.project.clone().unwrap_or_default(),
                trace.folder.clone(),
            )
        };
        let mut names = Vec::new();
        let mut sorted = named.clone();
        sorted.sort_by_key(|trace| trace.from);
        for trace in sorted {
            let name = key(trace);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let mut lines = Vec::new();
        for one in names.iter().take(PROJECTS) {
            let is_alone = names.iter().filter(|other| other.0 == one.0).count() == 1;
            let name = match &one.1 {
                Some(folder) if !is_alone => place(folder),
                _ => clean(&one.0),
            };
            let mine: Vec<&Trace> = named
                .iter()
                .filter(|trace| key(trace) == *one)
                .copied()
                .collect();
            let from = mine.iter().filter_map(|trace| trace.from).min();
            let to = mine.iter().filter_map(|trace| trace.to).max();
            let branches = mine.iter().flat_map(|trace| match &trace.ending {
                Ending::InBranches(names) => names.as_slice(),
                _ => &[],
            });
            let branches = list(
                branches
                    .filter(|name| *name != "HEAD")
                    .map(|name| clean(name)),
                2,
            );
            let is_there = mine.iter().any(|trace| trace.is_there);
            let start = self.versions(&mine);
            let start = if start.is_empty() {
                "In".to_owned()
            } else {
                format!("{start}in")
            };
            let start = format!("{start} {name}");
            lines.push(match (from, to) {
                (Some(from), _) if is_there => format!("{start}, since {}.", self.time(from)),
                (None, _) => format!("{start} now."),
                // When the file was written last, and it has had this version since then at least.
                (Some(from), _) if is_there && mine.iter().all(|trace| trace.came.is_none()) => {
                    format!("{start}, since {} or earlier.", self.time(from))
                }
                (Some(from), _) if !branches.is_empty() => {
                    format!(
                        "{start}, since {}, and still in the branch {branches}.",
                        self.time(from)
                    )
                }
                (Some(from), Some(to)) if self.time(from) != self.time(to) => {
                    format!("{start}, from {} to {}.", self.time(from), self.time(to))
                }
                (Some(from), _) => format!("{start}, on {}.", self.time(from)),
            });
        }
        if names.len() > PROJECTS {
            lines.push(format!(
                "And in {}.",
                count(names.len() - PROJECTS, "more project", "more projects")
            ));
        }
        lines
    }

    fn built(&self) -> Vec<String> {
        let mut lines = Vec::new();
        let is_cargo = self.answer.asked.ecosystem == Ecosystem::CratesIo;
        let reports = self.of(|trace| trace.times > 0);
        let times: usize = reports.iter().map(|trace| trace.times).sum();
        if times > 0 {
            let first = reports.iter().filter_map(|trace| trace.from).min();
            let mut text = match (times, first) {
                (1, Some(first)) => format!("Built once, on {}", self.time(first)),
                (1, None) => "Built once".into(),
                _ => format!("Built {}", count(times, "time", "times")),
            };
            let is_project =
                |name: &str| self.answer.projects.iter().any(|project| project == name);
            let mut makers: Vec<Option<&str>> = Vec::new();
            for trace in &reports {
                if !makers.contains(&trace.by.as_deref()) {
                    makers.push(trace.by.as_deref());
                }
            }
            let places = |maker: Option<&str>| {
                let mine = reports.iter().filter(|trace| trace.by.as_deref() == maker);
                let names: BTreeSet<&str> =
                    mine.filter_map(|trace| trace.worktree.as_deref()).collect();
                let (own, others): (Vec<&str>, Vec<&str>) =
                    names.into_iter().partition(|name| is_project(name));
                let worktrees = match others.len() {
                    0 => None,
                    1 => Some(format!("the worktree {}", others[0])),
                    _ => Some(format!(
                        "the worktrees {}",
                        list(others.iter().map(|name| (*name).to_owned()), 2)
                    )),
                };
                format!(
                    "in {}",
                    list(own.into_iter().map(str::to_owned).chain(worktrees), 2)
                )
            };
            let who = |maker: Option<&str>| match maker {
                Some(by) => format!("by {by} {}", places(Some(by))),
                None => places(None),
            };
            text.push_str(if times == 1 || makers[0].is_some() {
                ", "
            } else {
                " "
            });
            text.push_str(&list(makers.iter().map(|maker| who(*maker)), 2));
            text.push('.');
            lines.push(text);
        }
        // A build of the build server is in its folders, too, and was counted already.
        let folders = self.of(|trace| {
            matches!(trace.what, What::Built | What::Ran)
                && trace.times == 0
                && (!trace.is_closed || times == 0)
        });
        let first = folders.iter().filter_map(|trace| trace.from).min();
        if let Some(first) = first {
            let what = match (is_cargo, times > 0) {
                (true, false) => "Built",
                (true, true) => "Also built",
                (false, _) => "Installed",
            };
            let open = folders.iter().filter(|trace| !trace.is_closed);
            let places = list(open.map(|trace| place(&trace.place)), 2);
            let places = if places.is_empty() {
                "on the build server".into()
            } else {
                format!("in {places}")
            };
            lines.push(format!("{what} on {} {places}.", self.time(first)));
        }
        if !self.of(|trace| trace.what == What::Ran).is_empty() {
            let text = if is_cargo {
                "Its own code ran while it was built."
            } else {
                "Its install script ran."
            };
            match lines.last_mut() {
                Some(last) => {
                    last.push(' ');
                    last.push_str(text);
                }
                None => lines.push(text.into()),
            }
        }
        lines
    }

    fn fetched(&self) -> String {
        let fetched = self.of(|trace| trace.what == What::Downloaded);
        let first = fetched.iter().filter_map(|trace| trace.from).min();
        let is_store = fetched.iter().all(|trace| trace.is_store);
        let versions = match self.of(|trace| trace.what == What::Named).is_empty() {
            true => self.versions(&fetched),
            false => String::new(),
        };
        let place = if is_store { " into the Nix store" } else { "" };
        let on = first
            .map(|first| format!(" on {}", self.time(first)))
            .unwrap_or_default();
        let start = if versions.is_empty() {
            "Downloaded".into()
        } else {
            format!("{versions}downloaded")
        };
        format!("{start}{place}{on}, but Doma found no sign that it was built.")
    }

    fn programs(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for trace in self.of(|trace| trace.is_doma) {
            let from = trace.from.map(|from| self.time(from)).unwrap_or_default();
            lines.push(match trace.to {
                None => format!("Part of Doma itself, since {from}."),
                Some(to) => format!("Part of Doma itself, from {from} to {}.", self.time(to)),
            });
        }
        let is_program = |trace: &&Trace| trace.what == What::Program && !trace.is_doma;
        // The same program can be there in several versions. The first line that it is in says the most.
        let mut said: BTreeSet<String> = BTreeSet::new();
        let mut say = |is_it: &dyn Fn(&Trace) -> bool, one: &str, many: &str| {
            let all = self
                .answer
                .traces
                .iter()
                .filter(is_program)
                .filter(|trace| is_it(trace));
            let names = all.filter_map(|trace| trace.project.clone());
            let names: BTreeSet<String> = names.filter(|name| !said.contains(name)).collect();
            if !names.is_empty() {
                let end = if names.len() == 1 { one } else { many };
                lines.push(format!(
                    "Part of {}, {end}.",
                    list(names.iter().cloned(), NAMES)
                ));
                said.extend(names);
            }
        };
        say(&|trace| trace.is_running, "which runs now", "which run now");
        say(
            &|trace| trace.is_used && !trace.is_running,
            "which is installed",
            "which are installed",
        );
        say(
            &|trace| !trace.is_used && !trace.is_running,
            "which is only left in the Nix store",
            "which are only left in the Nix store",
        );
        lines
    }

    fn reach(&self) -> Vec<String> {
        let exposed = &self.answer.exposed;
        let keys = exposed.keys.iter().map(|key| key.name.clone());
        let keys = list(keys, usize::MAX - 1);
        let but = match exposed.protected.len() {
            0 => String::new(),
            _ => format!(
                ", but not {}, because Doma protects that",
                list(exposed.protected.iter().cloned(), NAMES)
            ),
        };
        match exposed.could_read {
            Reach::Nothing => vec!["No keys to replace, as far as Doma can see.".into()],
            Reach::Project => {
                let mut lines = vec![
                    "Could read: the project. The build server keeps your home folder out."
                        .to_owned(),
                ];
                if !keys.is_empty() {
                    lines.push(format!(
                        "If somebody started a program that was built with it, that could read your home folder{but}. Then replace these keys: {keys}."
                    ));
                }
                lines
            }
            reach => {
                let mut lines = vec![match reach {
                    Reach::Everything => {
                        "Could read: everything on this computer, because it runs as root.".into()
                    }
                    _ => format!("Could read: your home folder{but}."),
                }];
                lines.push(match keys.is_empty() {
                    true => "Keys to replace: none that Doma knows of.".into(),
                    false => format!("Keys to replace: {keys}."),
                });
                if !exposed.unseen.is_empty() {
                    let unseen = list(exposed.unseen.iter().cloned(), NAMES);
                    lines.push(format!("Used, but never seen: {unseen}. That can stay."));
                }
                lines
            }
        }
    }
}

fn all_of(asked: &[Asked], looked: &Looked) -> String {
    let mut parts = vec![format!(
        "{} with {}",
        count(looked.projects, "project", "projects"),
        count(
            looked.locks + looked.old_locks,
            "version of a lock file",
            "versions of lock files"
        ),
    )];
    let mut add = |number: usize, one: &str, many: &str| {
        if number > 0 {
            parts.push(count(number, one, many));
        }
    };
    if asked
        .iter()
        .any(|asked| asked.ecosystem == Ecosystem::CratesIo)
    {
        add(
            looked.crates,
            "crate in Cargo's cache",
            "crates in Cargo's cache",
        );
        add(looked.builds, "build folder", "build folders");
        add(
            looked.reports,
            "report of the build server",
            "reports of the build server",
        );
        add(
            looked.programs,
            "program that names its crates",
            "programs that name their crates",
        );
    }
    if asked
        .iter()
        .any(|asked| asked.ecosystem != Ecosystem::CratesIo)
    {
        add(looked.npm, "file in a cache", "files in caches");
    }
    add(
        looked.store,
        "part of the Nix store",
        "parts of the Nix store",
    );
    format!("Doma looked at {}.", list(parts, usize::MAX - 1))
}

/// One line for each trace, the oldest first: when, what, and where.
pub fn traces(answer: &Answer, places: &super::Places) -> Vec<String> {
    let mut all: Vec<&Trace> = answer.traces.iter().collect();
    all.sort_by_key(|trace| (trace.from, trace.what));
    let at = |at: Option<Timestamp>| at.map(|at| time(at, places.now, &places.zone));
    let line = |trace: &&Trace| {
        let what = match trace.what {
            What::Named => "Named",
            What::Downloaded => "Downloaded",
            What::Built if answer.asked.ecosystem != Ecosystem::CratesIo => "Installed",
            What::Built => "Built",
            What::Ran => "Built, its code ran",
            What::Program if trace.is_running => "Part of a program that runs",
            What::Program => "Part of a program",
        };
        let from = at(trace.from).unwrap_or_else(|| "now".into());
        let mut text = format!(
            "{from:<18}{what:<28}{} {}",
            clean(&trace.version),
            place(&trace.place)
        );
        if let Some(came) = &trace.came {
            text.push_str(&format!(", since the commit {:.8} by {}", came.id, came.by));
        }
        if let (Some(went), Some(to)) = (&trace.went, at(trace.to)) {
            text.push_str(&format!(
                ", until the commit {:.8} by {} on {to}",
                went.id, went.by
            ));
        } else if let Some(to) = at(trace.to) {
            text.push_str(&format!(", until {to}"));
        }
        short(&text, &places.home)
    };
    all.iter().map(line).collect()
}

/// `~` for the home folder.
pub(crate) fn short(text: &str, home: &Path) -> String {
    match home.to_str().filter(|home| home.len() > 1) {
        Some(home) => text.replace(&format!("{home}/"), "~/"),
        None => text.into(),
    }
}
