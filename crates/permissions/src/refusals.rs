//! What to say when an app fails because of an old no.

use crate::address::Pattern;
use crate::path;
use crate::questions::{Request, Verdict};
use crate::rules::{best_address, best_file};
use crate::types::{App, Everywhere, FileRule, From, Kind, Level, May, Program};
use std::collections::BTreeSet;

/// The no that stands in the way of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Which no it is. Two requests that fail because of the same one have the same.
    pub rule: String,
    /// What the app couldn't do: `read Documents`, `reach blender.org`.
    pub what: String,
    /// When the owner said it, in seconds since 1970.
    pub since: Option<i64>,
}

fn level(kind: Kind) -> String {
    format!("level {kind:?}")
}

fn address(kind: Kind, address: &str) -> String {
    format!("{kind:?} {address}")
}

fn file(line: &FileRule) -> String {
    let verb = if line.may == May::No {
        "read"
    } else {
        "change"
    };
    format!("{verb} {}", line.path)
}

fn program(line: &Program) -> String {
    format!("{:?} {}", line.from, line.program)
}

impl App {
    /// Every no of the owner by its name in [`App::said_no`].
    fn noes_by_name(&self) -> BTreeSet<String> {
        let levels = self.levels.iter().filter(|(_, is)| **is == Level::No);
        let levels = levels.map(|(kind, _)| level(*kind));
        let addresses = [Kind::Internet, Kind::Home].into_iter().flat_map(|kind| {
            let lines = self.lines(kind).iter().filter(|line| !line.allow);
            lines.map(move |line| address(kind, &line.address))
        });
        let files = self.files.iter().filter(|line| line.may == May::No);
        let files = files.chain(&self.only_read).map(file);
        let programs = self.programs.iter();
        let programs = programs.filter(|line| line.answer == Some(Level::No));
        let all = levels.chain(addresses).chain(files);
        let opens = self
            .open_with
            .iter()
            .filter(|line| line.answer == Some(Level::No));
        all.chain(programs.map(program))
            .chain(opens.map(|line| format!("open-with {}", line.program)))
            .collect()
    }

    /// Notes when each no was said. Whoever changes answers calls this afterwards.
    pub fn date_noes(&mut self, now: i64) {
        let noes = self.noes_by_name();
        self.said_no.retain(|no, _| noes.contains(no));
        for no in noes {
            self.said_no.entry(no).or_insert(now);
        }
    }

    /// Which answer of the owner refuses this. `None` if nothing does, and also for what no isolated app gets, for what the owner has
    /// never said anything about, and for looking around at home, which apps do all the time.
    pub fn refusal(&self, everywhere: &Everywhere, request: &Request) -> Option<Refusal> {
        if self.verdict(everywhere, request) != Verdict::No {
            return None;
        }
        let request = request.tidy()?;
        let kind = request.kind();
        let by_level = |what: &str| {
            let said = self.levels.get(&kind) == Some(&Level::No);
            said.then(|| (level(kind), what.to_owned()))
        };
        let (rule, what) = match &request {
            Request::File { path, change, .. } => {
                if everywhere.closes(path) {
                    return None;
                }
                let verb = if *change { "change" } else { "read" };
                let of = |line: &FileRule| {
                    let name = match line.path.as_str() {
                        "~" | "/" => "your files",
                        path => path.rsplit('/').next().unwrap_or(path),
                    };
                    (file(line), format!("{verb} {name}"))
                };
                let best = best_file(&self.files, path).map(|(_, line)| &self.files[line]);
                let only_read = || best_file(&self.only_read, path);
                match best {
                    Some(line) if line.may == May::No => of(line),
                    Some(_) if let Some((_, line)) = only_read() => of(&self.only_read[line]),
                    _ if path::parts(path).is_none_or(|parts| path::is_hidden(&parts)) => {
                        return None;
                    }
                    _ => by_level(&format!("{verb} your files"))?,
                }
            }
            Request::Internet { name, ip, .. } | Request::Home { name, ip, .. } => {
                let lines = self.lines(kind);
                match best_address(lines, name.as_deref(), *ip) {
                    Some(line) => {
                        let line = &lines[line].address;
                        let whose = match Pattern::read(line).ok()? {
                            Pattern::Below(site) => site,
                            Pattern::Everything | Pattern::AnyNumber => match (name, ip) {
                                (Some(name), _) => name.clone(),
                                (None, Some(ip)) => ip.to_string(),
                                (None, None) => return None,
                            },
                            exact => exact.to_string(),
                        };
                        (address(kind, line), format!("reach {whose}"))
                    }
                    None if kind == Kind::Home => return None,
                    None => by_level("use the internet")?,
                }
            }
            Request::Program {
                program: name,
                from,
                ..
            } => self.refused_program(name, *from, &format!("start {name}"))?,
            Request::Open { with, name, .. } => {
                let name = if name.is_empty() { with } else { name };
                let what = format!("open {name}");
                if self
                    .open_with
                    .iter()
                    .any(|line| line.program == *with && line.answer == Some(Level::No))
                {
                    (format!("open-with {with}"), what)
                } else if self.programs.iter().any(|line| {
                    line.from == From::YourApps
                        && line.program == *with
                        && line.answer == Some(Level::No)
                }) {
                    self.refused_program(with, From::YourApps, &what)?
                } else {
                    by_level(&what)?
                }
            }
            Request::Screen => by_level("record the screen")?,
            Request::Camera => by_level("use the camera")?,
            Request::Microphone => by_level("use the microphone")?,
            Request::Clipboard => return None,
        };
        let since = self.said_no.get(&rule).copied();
        Some(Refusal { rule, what, since })
    }

    fn refused_program(&self, name: &str, from: From, what: &str) -> Option<(String, String)> {
        let is_it = |line: &&Program| line.from == from && line.program == name;
        let line = self.programs.iter().find(is_it);
        if let Some(line) = line.filter(|line| line.answer.is_some()) {
            return Some((program(line), what.into()));
        }
        // Both have a level of their own, and either is an answer of the owner.
        let said = match from {
            From::App => self.own_programs.is_some(),
            From::YourApps => self.levels.contains_key(&Kind::Programs),
        };
        said.then(|| (level(Kind::Programs), what.into()))
    }
}
