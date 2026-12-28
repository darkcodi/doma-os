//! Asks `journalctl` for one page after the other. It knows the format of the journal and its indexes, and reads the newest
//! lines of a large journal as quickly as those of a small one. Nothing runs between two pages.

use crate::line::{self, FIELDS, Line, Log};
use crate::pretend;
use std::fs::File;
use std::io::{self, BufRead, BufReader, ErrorKind};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// What somebody wants to see. [`Query::default`] is everything, the newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub log: Option<Log>,
    /// Errors, warnings, information.
    pub kinds: [bool; 3],
    pub source: Option<String>,
    /// Only what one service has written, and what systemd has written about it.
    pub unit: Option<Unit>,
    /// In the text or the name of the program. Large and small letters are the same.
    pub words: String,
    /// In microseconds since 1970.
    pub since: Option<i64>,
    pub until: Option<i64>,
    /// Only since the computer was started.
    pub this_start: bool,
    pub oldest_first: bool,
}

/// A service of systemd: that of the whole computer, or that of whoever is signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// Without `.service`.
    pub name: String,
    pub session: bool,
}

impl Default for Query {
    fn default() -> Query {
        Query {
            log: None,
            kinds: [true; 3],
            source: None,
            unit: None,
            words: String::new(),
            since: None,
            until: None,
            this_start: false,
            oldest_first: false,
        }
    }
}

impl Query {
    /// Whether something is left out of the log.
    pub fn is_filtered(&self) -> bool {
        let all = Query::default();
        self.kinds != all.kinds
            || self.source.is_some()
            || self.unit.is_some()
            || !self.words.is_empty()
            || self.since.is_some()
            || self.until.is_some()
    }

    fn fits(&self, line: &Line) -> bool {
        let has = |text: &str| text.to_lowercase().contains(&self.words.to_lowercase());
        self.log.is_none_or(|log| line.log == log)
            && self.kinds[line.kind as usize]
            && self
                .source
                .as_ref()
                .is_none_or(|source| line.source == *source)
            && self.since.is_none_or(|since| line.at >= since)
            && self.until.is_none_or(|until| line.at < until)
            && (self.words.is_empty() || has(&line.text) || has(&line.source))
    }

    /// Whether no other line can fit after this one.
    fn is_past(&self, line: &Line) -> bool {
        match self.oldest_first {
            true => self.until.is_some_and(|until| line.at >= until),
            false => self.since.is_some_and(|since| line.at < since),
        }
    }

    /// What the journal can leave out by itself, with its indexes. It may let through more than fits, and never less.
    fn arguments(&self, after: Option<&str>, names: &Names) -> Vec<String> {
        let mut asked: Vec<String> = Vec::new();
        if !self.oldest_first {
            asked.push("--reverse".into());
        }
        if self.this_start {
            asked.push("--boot".into());
        }
        // `journalctl` takes a time or a place to begin with, and not both.
        let begin = if self.oldest_first {
            ("since", self.since)
        } else {
            ("until", self.until)
        };
        match (after, begin) {
            (Some(cursor), _) => asked.push(format!("--after-cursor={cursor}")),
            (None, (side, Some(at))) => {
                let second = at.div_euclid(1_000_000) + i64::from(side == "until");
                asked.push(format!("--{side}=@{second}"));
            }
            _ => {}
        }
        match self.kinds {
            [_, _, true] => {}
            [_, true, _] => asked.push("--priority=warning".into()),
            _ => asked.push("--priority=err".into()),
        }
        let field = |name: &str, value: &str| format!("{name}={value}");
        let ours = |all: &[String], name: &str| -> Vec<String> {
            let ours = all.iter().filter(|one| one.starts_with("doma-"));
            ours.map(|one| field(name, one)).collect()
        };
        // Within a group, everything has to be so, and one of the groups is enough. Several values of one field are choices.
        let groups: Vec<Vec<String>> = if let Some(unit) = &self.unit {
            let name = format!("{}.service", unit.name);
            let [writes, about] = match unit.session {
                true => ["_SYSTEMD_USER_UNIT", "USER_UNIT"],
                false => ["_SYSTEMD_UNIT", "UNIT"],
            };
            vec![vec![field(writes, &name)], vec![field(about, &name)]]
        } else if let Some(source) = &self.source {
            vec![
                vec![field("SYSLOG_IDENTIFIER", source)],
                vec![field("_COMM", source)],
            ]
        } else {
            match self.log {
                Some(Log::Apps) => {
                    let me = rustix::process::getuid().as_raw().to_string();
                    vec![vec![field("_UID", &me)], vec![field("COREDUMP_UID", &me)]]
                }
                Some(Log::Doma) => vec![
                    ours(&names.sources, "SYSLOG_IDENTIFIER"),
                    ours(&names.units, "_SYSTEMD_UNIT"),
                ],
                Some(Log::Security) => vec![
                    vec![
                        field("SYSLOG_FACILITY", "4"),
                        field("SYSLOG_FACILITY", "10"),
                    ],
                    vec![field("_TRANSPORT", "audit")],
                ],
                Some(Log::System) => {
                    asked.push("--system".into());
                    Vec::new()
                }
                None => Vec::new(),
            }
        };
        let groups: Vec<_> = groups
            .into_iter()
            .filter(|group| !group.is_empty())
            .collect();
        asked.push("--".into());
        asked.extend(groups.join(&"+".to_string()));
        asked
    }
}

/// All names of programs and units that have ever written something, from an index of the journal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    pub sources: Vec<String>,
    units: Vec<String>,
}

impl Names {
    /// Without a name of Doma, there is nothing to ask for.
    fn has_ours(&self) -> bool {
        self.sources
            .iter()
            .chain(&self.units)
            .any(|name| name.starts_with("doma-"))
    }
}

/// How much to read at once.
#[derive(Debug, Clone, Copy)]
pub struct Limit {
    pub lines: usize,
    pub time: Duration,
}

/// A page is read in a tenth of a second, and is much more than a window shows. A search ends after the time here, because
/// the journal has no index of words, and reading all of it can take a minute.
pub const PAGE: Limit = Limit {
    lines: 500,
    time: Duration::from_secs(4),
};

/// Why there are no more lines on a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// It is full.
    Full,
    /// The time was over.
    Late,
    /// The journal has no more.
    Whole,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Where the next one goes on.
    pub cursor: Option<String>,
    /// The time of the last line that was looked at, whether it fitted or not.
    pub reached: Option<i64>,
    pub end: End,
}

/// Where the lines come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Journal {
    /// The one of this computer.
    Here,
    /// A made-up one, for tests and virtual screens. The real one is nobody's business there.
    Pretended,
}

impl Journal {
    pub fn new() -> Journal {
        match std::env::var_os("DOMA_SCREEN").is_some_and(|name| !name.is_empty()) {
            true => Journal::Pretended,
            false => Journal::Here,
        }
    }

    /// Reads on after a place in the journal, and gives each line that fits to `take`. Ends early if `stop` is set.
    pub fn read(
        self,
        query: &Query,
        after: Option<&str>,
        limit: Limit,
        stop: &Arc<AtomicBool>,
        mut take: impl FnMut(Line) -> io::Result<()>,
    ) -> io::Result<Page> {
        let begin = Instant::now();
        let mut page = Page {
            cursor: after.map(str::to_owned),
            reached: None,
            end: End::Whole,
        };
        let mut running = None;
        let mut lines: Box<dyn BufRead> = match self {
            Journal::Pretended => Box::new(io::Cursor::new(pretend::journal(query, after))),
            Journal::Here => {
                let is_doma =
                    query.log == Some(Log::Doma) && query.source.is_none() && query.unit.is_none();
                let names = if is_doma {
                    self.names()?
                } else {
                    Names::default()
                };
                if is_doma && !names.has_ours() {
                    return Ok(page);
                }
                let mut child = Command::new("journalctl")
                    .args(["--quiet", "--no-pager", "--output=json"])
                    .arg(format!("--output-fields={FIELDS}"))
                    .args(query.arguments(after, &names))
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()?;
                let written = child.stdout.take().ok_or(ErrorKind::BrokenPipe)?;
                running = Some(Running(child));
                Box::new(BufReader::with_capacity(1 << 16, written))
            }
        };
        let (mut taken, mut json) = (0, Vec::new());
        loop {
            if taken >= limit.lines {
                page.end = End::Full;
                break;
            }
            if begin.elapsed() >= limit.time || stop.load(Ordering::Relaxed) {
                page.end = End::Late;
                break;
            }
            json.clear();
            if lines.read_until(b'\n', &mut json)? == 0 {
                if let Some(running) = &mut running {
                    running.succeeded()?;
                }
                break;
            }
            let Some((line, cursor)) = line::read(&json) else {
                continue;
            };
            if query.is_past(&line) {
                break;
            }
            (page.cursor, page.reached) = (Some(cursor), Some(line.at));
            if query.fits(&line) {
                taken += 1;
                take(line)?;
            }
        }
        Ok(page)
    }

    pub fn names(self) -> io::Result<Names> {
        let all = |field: &str| -> io::Result<Vec<String>> {
            let found = Command::new("journalctl")
                .args(["--quiet", "--no-pager", "--field", field])
                .output()?;
            let found = String::from_utf8_lossy(&found.stdout).into_owned();
            let mut all: Vec<String> = found.lines().map(line::harmless).collect();
            all.retain(|name| !name.is_empty());
            all.sort_by_cached_key(|name| name.to_lowercase());
            all.dedup();
            Ok(all)
        };
        match self {
            Journal::Here => Ok(Names {
                sources: all("SYSLOG_IDENTIFIER")?,
                units: all("_SYSTEMD_UNIT")?,
            }),
            Journal::Pretended => Ok(Names {
                sources: pretend::sources(),
                units: Vec::new(),
            }),
        }
    }

    /// Whether this person may read what the system has written. Everybody may read what their own programs have.
    pub fn is_whole(self) -> bool {
        match self {
            Journal::Pretended => std::env::var_os("DOMA_EVENTS_OWN").is_none(),
            Journal::Here => {
                let id = std::fs::read_to_string("/etc/machine-id").unwrap_or_default();
                ["/var/log/journal", "/run/log/journal"]
                    .iter()
                    .any(|folder| {
                        let file = Path::new(folder).join(id.trim()).join("system.journal");
                        File::open(file).is_ok()
                    })
            }
        }
    }
}

impl Default for Journal {
    fn default() -> Journal {
        Journal::new()
    }
}

/// A `journalctl` that was started here. It ends with the page.
struct Running(Child);

impl Running {
    /// Why it has said nothing more, if that wasn't the end of the journal.
    fn succeeded(&mut self) -> io::Result<()> {
        let mut why = String::new();
        if let Some(mut said) = self.0.stderr.take() {
            io::Read::read_to_string(&mut said, &mut why)?;
        }
        // It also ends with 1 if nothing fits.
        match self.0.wait()?.success() || why.trim().is_empty() {
            true => Ok(()),
            false => Err(io::Error::other(line::harmless(&why))),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(query: &Query, after: Option<&str>, limit: Limit) -> (Vec<Line>, Page) {
        let mut lines = Vec::new();
        let take = |line| {
            lines.push(line);
            Ok(())
        };
        let page = Journal::Pretended.read(query, after, limit, &Arc::default(), take);
        (lines, page.unwrap())
    }

    #[test]
    fn pages_follow_each_other_without_a_gap() {
        for oldest_first in [false, true] {
            let query = Query {
                log: Some(Log::System),
                oldest_first,
                ..Query::default()
            };
            let all = Limit {
                lines: usize::MAX,
                ..PAGE
            };
            let (whole, end) = read(&query, None, all);
            assert_eq!(end.end, End::Whole);
            assert!(whole.iter().all(|line| line.log == Log::System));
            assert!(whole.is_sorted_by(|a, b| if oldest_first {
                a.at <= b.at
            } else {
                a.at >= b.at
            }));
            let (mut pages, mut cursor) = (Vec::new(), None);
            loop {
                let (lines, page) = read(&query, cursor.as_deref(), PAGE);
                pages.extend(lines);
                cursor = page.cursor;
                if page.end == End::Whole {
                    break;
                }
                assert_eq!(page.end, End::Full);
            }
            assert!(whole.len() > 2 * PAGE.lines, "{}", whole.len());
            assert!(pages == whole);
        }
    }

    #[test]
    fn a_search_ends_when_its_time_is_over() {
        let limit = Limit {
            time: Duration::ZERO,
            ..PAGE
        };
        let (lines, page) = read(&Query::default(), Some("7"), limit);
        assert_eq!((lines.len(), page.end), (0, End::Late));
        assert_eq!(page.cursor.as_deref(), Some("7"));
    }

    #[test]
    fn the_journal_uses_its_indexes() {
        let asked = |query: Query, after: Option<&str>| {
            let names = Names {
                sources: vec!["doma-explorer".into(), "firefox".into()],
                units: vec!["doma-tidy.service".into()],
            };
            query.arguments(after, &names).join(" ")
        };
        let all = Query::default();
        assert_eq!(asked(all.clone(), None), "--reverse --");
        assert_eq!(
            asked(all.clone(), Some("s=1")),
            "--reverse --after-cursor=s=1 --"
        );
        let doma = Query {
            log: Some(Log::Doma),
            kinds: [true, false, false],
            ..all.clone()
        };
        assert_eq!(
            asked(doma, None),
            "--reverse --priority=err -- SYSLOG_IDENTIFIER=doma-explorer + _SYSTEMD_UNIT=doma-tidy.service"
        );
        let system = Query {
            log: Some(Log::System),
            until: Some(5_000_001),
            ..all.clone()
        };
        assert_eq!(asked(system, None), "--reverse --until=@6 --system --");
        // What a program is called can't become an option.
        let hostile = Query {
            source: Some("--flush".into()),
            oldest_first: true,
            ..all
        };
        assert_eq!(
            asked(hostile, None),
            "-- SYSLOG_IDENTIFIER=--flush + _COMM=--flush"
        );
    }

    /// `cargo test -p doma-events -- --ignored --nocapture`. Says only how many lines there are, and not what is in them.
    #[test]
    #[ignore = "reads the journal of the computer that it runs on"]
    fn the_journal_of_this_computer_can_be_read() {
        println!("may read all of it: {}", Journal::Here.is_whole());
        for log in std::iter::once(None).chain(Log::ALL.map(Some)) {
            let (begin, mut lines) = (Instant::now(), Vec::new());
            let take = |line| {
                lines.push(line);
                Ok(())
            };
            let query = Query {
                log,
                ..Query::default()
            };
            let page = Journal::Here
                .read(&query, None, PAGE, &Arc::default(), take)
                .unwrap();
            let count = |kind: line::Kind| lines.iter().filter(|line| line.kind == kind).count();
            let kinds = line::Kind::ALL.map(count);
            println!(
                "{log:?}: {} lines {kinds:?} in {:?}, {:?}",
                lines.len(),
                begin.elapsed(),
                page.end
            );
            let mut next = Vec::new();
            let take = |line: Line| {
                next.push(line.at);
                Ok(())
            };
            Journal::Here
                .read(&query, page.cursor.as_deref(), PAGE, &Arc::default(), take)
                .unwrap();
            if let (Some(last), Some(next)) = (lines.last(), next.first()) {
                assert!(*next <= last.at, "the next page isn't older");
            }
        }
        let begin = Instant::now();
        let names = Journal::Here.names().unwrap();
        println!("{} sources in {:?}", names.sources.len(), begin.elapsed());
        let words = Query {
            words: "a word that nobody writes".into(),
            ..Query::default()
        };
        let begin = Instant::now();
        let page = Journal::Here
            .read(&words, None, PAGE, &Arc::default(), |_| Ok(()))
            .unwrap();
        println!(
            "a search for nothing: {:?} after {:?}",
            page.end,
            begin.elapsed()
        );
    }
}
