//! `doma hit`: whether a bad package was ever on this computer. [`doma_packages::hit`] looks, and this is what it says.

use crate::error::{Error, Result};
use crate::output::Said;
use doma_guard::files::{Files, State};
use doma_guard::{Entry, Guard, Kind};
use doma_key_programs::{mover, moving};
use doma_known_holes::List;
use doma_packages::hit::{
    self, Answers, Asked, IsIn, Keys, Moved, Places, Used, Verdict, Versions,
};
use jiff::Timestamp;
use std::collections::HashSet;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;

const MORE: &str = "\
Examples:
  doma hit arrayref@0.3.10               A crate, which is the usual kind
  doma hit npm:left-pad@1.3.0            A package of npm. pypi: is for Python
  doma hit 'arrayref@>=0.3.10, <0.3.12'  Every version in between
  doma hit arrayref                      Every version
  doma hit RUSTSEC-2026-0724             What an entry of rustsec.org is about

Doma looks at your projects with all of their Git history, at Cargo's cache, at what was built, and at the Nix store. It only
reads, and asks nobody on the internet. Only for an entry that it doesn't know yet, it gets the newest list of rustsec.org.

Exit codes:
   0  No, it was never here
   1  Yes
   9  Not found, but a place couldn't be read";

#[derive(Debug, clap::Args)]
#[command(arg_required_else_help = true, after_help = MORE)]
pub struct Args {
    /// A package and its version, such as arrayref@0.3.10, or the ID of an entry of rustsec.org
    #[arg(value_name = "NAME@VERSION", required = true)]
    names: Vec<Name>,
    /// List each trace, too, with its place, its dates and its commits
    #[arg(long)]
    all: bool,
}

/// What somebody types: a package, or an entry in the public list of bad ones.
#[derive(Debug, Clone)]
enum Name {
    Package(Asked),
    Entry(String),
}

impl FromStr for Name {
    type Err = hit::NoSense;

    fn from_str(written: &str) -> std::result::Result<Name, hit::NoSense> {
        let id = written.trim().to_ascii_uppercase();
        let is_plain = |b: u8| b.is_ascii_digit() || b == b'-';
        match id.strip_prefix("RUSTSEC-") {
            Some(number) if number.bytes().all(is_plain) => Ok(Name::Entry(id)),
            _ => written.parse().map(Name::Package),
        }
    }
}

/// Everything that these names mean. One entry can be about several packages.
fn packages(names: &[Name]) -> Result<Vec<Asked>> {
    let mut asked = Vec::new();
    let mut list = None;
    for name in names {
        match name {
            Name::Package(one) => asked.push(one.clone()),
            Name::Entry(id) => {
                let entry = entry(id, &mut list)?;
                let mut seen = HashSet::new();
                for (ecosystem, package) in entry.packages().filter(|one| seen.insert(*one)) {
                    let (entry, name) = (entry.clone(), package.to_owned());
                    let versions = Versions::Listed {
                        id: id.clone(),
                        is_in: IsIn::new(move |version| entry.has(&name, version)),
                    };
                    let one = Asked::new(ecosystem, package, versions);
                    asked.push(one.map_err(|error| Error::failed(error.0))?);
                }
            }
        }
    }
    Ok(asked)
}

/// Looks into the list on this computer first. The whole list is fetched if that doesn't have it, so nobody learns which entry it was.
fn entry(id: &str, list: &mut Option<List>) -> Result<Arc<doma_known_holes::Entry>> {
    let places = doma_lookout::holes::Places::from_environment().map_err(Error::failed)?;
    let copy = places.copy();
    if list.is_none() {
        *list = copy.read().ok();
    }
    if let Some(entry) = list.as_ref().and_then(|list| list.by_id(id)) {
        return Ok(entry);
    }
    copy.update(&doma_lookout::holes::agent(), &places.list)
        .map_err(|why| {
            let text = format!(
                "{id} isn't in the list on this computer, and there is no newer one, because {why}."
            );
            Error::new("not-reachable", text)
        })?;
    let newer = copy
        .read()
        .map_err(|why| Error::failed(format!("The list of holes can't be read, because {why}.")))?;
    let entry = list.insert(newer).by_id(id);
    entry.ok_or_else(|| {
        Error::not_found(format!(
            "The list of rustsec.org has no {id} for Cargo or npm."
        ))
    })
}

pub fn run(args: &Args) -> Result<Said> {
    let asked = packages(&args.names)?;
    let places = Places::here().ok_or_else(|| Error::failed("You have no home folder."))?;
    let log = Log::read(&places.home);
    let answers = hit::look(&asked, &places, &log);
    log.tell_what_left();
    let screen = std::io::stdout();
    let color = screen.is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let mut text = text(&answers, args.all, color, &places);
    if screen.is_terminal()
        && let Ok(size) = rustix::termios::tcgetwinsize(&screen)
    {
        text = wrapped(&text, size.ws_col.into());
    }
    let has = |verdict| {
        answers
            .answers
            .iter()
            .any(|answer| answer.answer == verdict)
    };
    let exit = match (has(Verdict::Yes), has(Verdict::Unsure)) {
        (true, _) => 1,
        (false, true) => 9,
        (false, false) => 0,
    };
    Ok(Said::new(&answers, text).exit(exit))
}

/// What the guard knows about keys and protected files. Nothing if it doesn't run here.
#[derive(Default)]
struct Log {
    home: PathBuf,
    entries: Vec<Entry>,
    protected: State,
    moved: Vec<Moved>,
}

/// How long before a package came somebody can have allowed a program something that still held then.
const ALLOWED: i64 = doma_guard::files::MINUTES as i64 * 60;

impl Log {
    fn read(home: &Path) -> Log {
        let ask = async {
            let entries = Guard::system().await.ok()?.log(None).await.ok()?;
            // An older guard has no such list.
            let protected = async { Files::system().await?.state().await }.await;
            Some((entries, protected.unwrap_or_default()))
        };
        // An answer without the log is better than none.
        let limit = std::time::Duration::from_secs(3);
        let runtime = crate::runtime().ok();
        let log = runtime.and_then(|runtime| {
            runtime.block_on(async { tokio::time::timeout(limit, ask).await.ok()? })
        });
        let (entries, protected) = log.unwrap_or_default();
        Log {
            home: home.into(),
            entries,
            protected,
            moved: Log::moved_out_of(home),
        }
    }

    /// What Doma Keys says about files that keys were in before.
    fn moved_out_of(home: &Path) -> Vec<Moved> {
        let names = doma_keys::Client::connect().and_then(|mut keys| keys.names());
        let mut moved = Vec::new();
        for name in names.unwrap_or_default() {
            for was in &name.was_in {
                let Some(file) = was.file.strip_prefix("~/") else {
                    continue;
                };
                moved.push(Moved {
                    name: in_doma_keys(&name.title),
                    file: home.join(file),
                    // While the screen is locked, this comes from the moment of the lock.
                    until: if was.still {
                        Timestamp::now()
                    } else {
                        was.until
                    },
                });
            }
        }
        moved
    }

    /// If a key has left its file by hand, nobody has said when. Then it counted until now, and the next time it counts until today.
    fn tell_what_left(&self) {
        if !self.moved.is_empty()
            && let Ok(mut keys) = doma_keys::Client::connect()
        {
            let may_open = |short: &str| self.is_open(short);
            doma_loose_keys::vault::tell_what_left(&mut keys, &self.home, may_open);
        }
    }

    /// Whether looking into this file asks nobody.
    fn is_open(&self, short: &str) -> bool {
        let thing = self.protected.rules.thing_of(&format!("~/{short}"));
        !self.protected.on || thing.is_none()
    }
}

fn in_doma_keys(title: &str) -> String {
    format!("\"{}\" in Doma Keys", doma_guard::clean(title, 60))
}

impl Keys for Log {
    /// Without a gap, and nobody was allowed more in that time. A visit to an older Doma in between isn't known.
    fn is_protected(&self, file: &Path, from: Timestamp, to: Timestamp) -> bool {
        let short = file.strip_prefix(&self.home).ok().and_then(Path::to_str);
        let Some(short) = short.map(|rest| format!("~/{rest}")) else {
            return false;
        };
        let state = &self.protected;
        let Some(thing) = state.rules.thing_of(&short).filter(|_| state.on) else {
            return false;
        };
        let is_closed = state.rows.iter().any(|row| {
            row.id == thing
                && row.trouble.is_empty()
                && row.since.is_some_and(|since| since <= from)
        });
        let was_allowed = |entry: &Entry| {
            let at = entry.at.as_second();
            entry.kind == Kind::File
                && entry.answer.is_yes()
                && entry.item == thing
                && (from.as_second() - ALLOWED..=to.as_second()).contains(&at)
        };
        state.trouble.is_empty() && is_closed && !self.entries.iter().any(was_allowed)
    }

    fn is_empty(&self, file: &Path, from: Timestamp) -> bool {
        let written = file.metadata().and_then(|about| about.modified()).ok();
        let written = written.and_then(|time| Timestamp::try_from(time).ok());
        if written.is_none_or(|written| written > from) {
            return false;
        }
        let Some(places) = moving::Places::of_the_owner() else {
            return false;
        };
        // `gh` goes on keeping a word there, and the file is protected, so only one program may look.
        if file == places.gh.join("hosts.yml") {
            return mover::gh_is(&places) == moving::Uses::DomaKeys;
        }
        let short = file.strip_prefix(&self.home).ok().and_then(Path::to_str);
        short.is_some_and(|short| {
            self.is_open(short) && doma_loose_keys::look::is_empty(&self.home, short)
        })
    }

    fn moved(&self) -> Vec<Moved> {
        self.moved.clone()
    }

    fn used(&self, folders: &[String], from: Timestamp, to: Timestamp) -> Vec<Used> {
        let is_it = |entry: &&Entry| {
            matches!(entry.kind, Kind::Key | Kind::File)
                && entry.answer.is_yes()
                && (from..=to).contains(&entry.at)
                && (folders.contains(&entry.by.place)
                    || entry.by.name.starts_with("A build script"))
        };
        let key = |entry: &Entry| Used {
            name: match entry.kind {
                // `open ~/.ssh/id_ed25519`
                Kind::File => {
                    let what = entry.what.strip_prefix("open ").unwrap_or(&entry.what);
                    doma_guard::clean(what, 100)
                }
                _ => in_doma_keys(&entry.used),
            },
            // Whoever may open a file has seen what is in it.
            seen: entry.seen || entry.kind == Kind::File,
        };
        let mut keys: Vec<Used> = Vec::new();
        for key in self.entries.iter().filter(is_it).map(key) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys
    }
}

fn text(answers: &Answers, all: bool, color: bool, places: &Places) -> String {
    let mut lines = Vec::new();
    for answer in &answers.answers {
        let is_listed = matches!(answer.asked.versions, Versions::Listed { .. });
        if answers.answers.len() > 1 || is_listed {
            lines.push(format!("{}:", answer.asked));
        }
        let mut words = answer.words.iter();
        lines.extend(words.next().map(|first| {
            if color {
                colored(first, answer.answer)
            } else {
                first.clone()
            }
        }));
        lines.extend(words.cloned());
        if all && !answer.traces.is_empty() {
            lines.push(String::new());
            lines.extend(hit::traces(answer, places));
        }
        lines.push(String::new());
    }
    let is_sure = answers
        .answers
        .iter()
        .all(|answer| answer.answer == Verdict::Yes)
        && answers.gaps.is_empty();
    if !is_sure || all {
        // After one no, they belong to it.
        if answers.answers.len() == 1 && !all {
            lines.pop();
        }
        lines.extend(answers.words.iter().cloned());
    } else {
        lines.pop();
    }
    lines.join("\n")
}

/// Breaks lines between words, because a terminal does it anywhere.
fn wrapped(text: &str, width: usize) -> String {
    // In such a narrow one, nothing helps.
    if width < 20 {
        return text.into();
    }
    // Colors take no room.
    let room = |word: &str| {
        let mut inside = false;
        let seen = word.chars().filter(|c| {
            inside |= *c == '\u{1b}';
            let counts = !inside;
            inside &= *c != 'm';
            counts
        });
        seen.count()
    };
    let line = |line: &str| {
        if room(line) <= width {
            return line.to_owned();
        }
        let (mut out, mut at) = (String::new(), 0);
        for word in line.split_inclusive(' ') {
            if at > 0 && at + room(word.trim_end()) > width {
                out.truncate(out.trim_end().len());
                out.push('\n');
                at = 0;
            }
            out.push_str(word);
            at += room(word);
        }
        out
    };
    text.lines().map(line).collect::<Vec<_>>().join("\n")
}

/// `Yes.` in red and `No.` in green.
fn colored(line: &str, verdict: Verdict) -> String {
    let (code, end) = match verdict {
        Verdict::Yes => (31, line.find('.').map_or(0, |at| at + 1)),
        Verdict::No => (32, line.find('.').map_or(0, |at| at + 1)),
        Verdict::Unsure => (33, line.find(',').unwrap_or(0)),
    };
    let (word, rest) = line.split_at(end);
    format!("\u{1b}[1;{code}m{word}\u{1b}[0m{rest}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_guard::{Answer, By};

    #[test]
    fn lines_break_between_words() {
        let text = "\u{1b}[1;32mNo.\u{1b}[0m Never in a lock file\n\nshort";
        assert_eq!(
            wrapped(text, 20),
            "\u{1b}[1;32mNo.\u{1b}[0m Never in a lock\nfile\n\nshort"
        );
        assert_eq!(wrapped(text, 80), text);
        // A long path stays whole, so that somebody can copy it.
        let path = format!("in {}", "x".repeat(50));
        assert_eq!(wrapped(&path, 20), format!("in\n{}", "x".repeat(50)));
    }

    #[test]
    fn only_keys_that_the_build_used_in_that_time_count() {
        let entry = |minute: i64, kind: Kind, place: &str, used: &str, answer: Answer| Entry {
            at: Timestamp::from_second(minute * 60).unwrap(),
            kind,
            what: "open ~/.ssh/id_ed25519".into(),
            by: By {
                name: "Codex".into(),
                place: place.into(),
                ..By::default()
            },
            answer,
            used: used.into(),
            ..Entry::default()
        };
        let entries = vec![
            entry(5, Kind::Key, "fix-icons", "PC", Answer::Until),
            entry(6, Kind::Key, "fix-icons", "PC", Answer::Once),
            entry(6, Kind::Key, "fix-icons", "Mail", Answer::No),
            entry(7, Kind::File, "fix-icons", "", Answer::Once),
            entry(7, Kind::Root, "fix-icons", "", Answer::Once),
            entry(7, Kind::Key, "other", "Bank", Answer::Once),
            entry(20, Kind::Key, "fix-icons", "Late", Answer::Once),
        ];
        let log = Log {
            entries,
            ..Log::default()
        };
        let at = |minute: i64| Timestamp::from_second(minute * 60).unwrap();
        let keys = log.used(&["fix-icons".into()], at(1), at(10));
        let names: Vec<&str> = keys.iter().map(|key| key.name.as_str()).collect();
        assert_eq!(names, ["\"PC\" in Doma Keys", "~/.ssh/id_ed25519"]);
        assert_eq!(
            keys.iter().map(|key| key.seen).collect::<Vec<_>>(),
            [false, true]
        );
    }

    #[test]
    fn a_protected_key_isn_t_one_to_replace() {
        const HOUR: i64 = 3600;
        let at = |hour: i64| Timestamp::from_second(hour * HOUR).unwrap();
        let rules = doma_guard::files::Rules::default();
        let mut rows = doma_guard::files::rows(&rules);
        for row in &mut rows {
            // The passwords of apps were open for a while.
            row.since = Some(at(if row.id == "passwords" { 50 } else { 10 }));
        }
        let mut log = Log {
            moved: Vec::new(),
            home: "/home/sam".into(),
            entries: Vec::new(),
            protected: State {
                on: true,
                rows,
                rules,
                ..State::default()
            },
        };
        let is = |log: &Log, file: &str, from: i64| {
            log.is_protected(&log.home.join(file), at(from), at(60))
        };
        assert!(is(&log, ".ssh/id_ed25519", 20) && is(&log, ".config/gh/hosts.yml", 20));
        // Before the update that brought it, on no list, or with a name that everybody may open.
        assert!(!is(&log, ".ssh/id_ed25519", 9));
        assert!(!is(&log, ".local/share/keyrings", 20) && !is(&log, ".netrc", 20));
        assert!(!is(&log, ".ssh/config", 20));
        // For four hours, somebody could open the keys.
        let allowed = |hour: i64| Entry {
            at: at(hour),
            kind: Kind::File,
            item: "ssh-keys".into(),
            answer: Answer::Until,
            ..Entry::default()
        };
        log.entries = vec![allowed(15)];
        assert!(is(&log, ".ssh/id_ed25519", 20));
        log.entries = vec![allowed(17)];
        assert!(!is(&log, ".ssh/id_ed25519", 20) && is(&log, ".config/gh/hosts.yml", 20));
        log.entries.clear();
        log.protected.trouble = "This version of Linux can't protect files.".into();
        assert!(!is(&log, ".ssh/id_ed25519", 20));
    }
}
