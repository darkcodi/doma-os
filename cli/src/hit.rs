//! `doma hit`: whether a bad package was ever on this computer. [`doma_packages::hit`] looks, and this is what it says.

use crate::error::{Error, Result};
use crate::output::Said;
use doma_guard::{Entry, Guard, Kind};
use doma_packages::hit::{self, Answers, Asked, Key, Keys, Places, Verdict};
use jiff::Timestamp;
use std::io::IsTerminal;

const MORE: &str = "\
Examples:
  doma hit arrayref@0.3.10               A crate, which is the usual kind
  doma hit npm:left-pad@1.3.0            A package of npm. pypi: is for Python
  doma hit 'arrayref@>=0.3.10, <0.3.12'  Every version in between
  doma hit arrayref                      Every version

Doma looks at your projects with all of their Git history, at Cargo's cache, at what was built, and at the Nix store. It only
reads, and asks nobody on the internet.

Exit codes:
   0  No, it was never here
   1  Yes
   9  Not found, but a place couldn't be read";

#[derive(Debug, clap::Args)]
#[command(arg_required_else_help = true, after_help = MORE)]
pub struct Args {
    /// A package and its version, such as arrayref@0.3.10
    #[arg(value_name = "NAME@VERSION", required = true)]
    names: Vec<Asked>,
    /// List each trace, too, with its place, its dates and its commits
    #[arg(long)]
    all: bool,
}

pub fn run(args: &Args) -> Result<Said> {
    let asked = args.names.clone();
    let places = Places::here().ok_or_else(|| Error::failed("You have no home folder."))?;
    let answers = hit::look(&asked, &places, &Log::read());
    let color = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let text = text(&answers, args.all, color, &places);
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

/// What the guard has written down about keys and protected files. Empty if it doesn't run here.
struct Log(Vec<Entry>);

impl Log {
    fn read() -> Log {
        let ask = async {
            let guard = Guard::system().await.ok()?;
            guard.log(None).await.ok()
        };
        // An answer without the log is better than none.
        let limit = std::time::Duration::from_secs(3);
        let runtime = crate::runtime().ok();
        let log = runtime.and_then(|runtime| {
            runtime.block_on(async { tokio::time::timeout(limit, ask).await.ok()? })
        });
        Log(log.unwrap_or_default())
    }
}

impl Keys for Log {
    fn used(&self, folders: &[String], from: Timestamp, to: Timestamp) -> Vec<Key> {
        let is_it = |entry: &&Entry| {
            matches!(entry.kind, Kind::Key | Kind::File)
                && entry.answer.is_yes()
                && (from..=to).contains(&entry.at)
                && (folders.contains(&entry.by.place)
                    || entry.by.name.starts_with("A build script"))
        };
        let key = |entry: &Entry| Key {
            name: match entry.kind {
                Kind::File => doma_guard::clean(&entry.what, 100),
                _ => format!("\"{}\" in Doma Keys", doma_guard::clean(&entry.used, 60)),
            },
            place: None,
            since: None,
        };
        let mut keys: Vec<Key> = Vec::new();
        for key in self.0.iter().filter(is_it).map(key) {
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
        if answers.answers.len() > 1 {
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
    fn only_keys_that_the_build_used_in_that_time_count() {
        let entry = |minute: i64, kind: Kind, place: &str, used: &str, answer: Answer| Entry {
            at: Timestamp::from_second(minute * 60).unwrap(),
            kind,
            what: "~/.ssh/id_ed25519".into(),
            by: By {
                name: "Codex".into(),
                place: place.into(),
                ..By::default()
            },
            answer,
            used: used.into(),
            ..Entry::default()
        };
        let log = Log(vec![
            entry(5, Kind::Key, "fix-icons", "PC", Answer::Until),
            entry(6, Kind::Key, "fix-icons", "PC", Answer::Once),
            entry(6, Kind::Key, "fix-icons", "Mail", Answer::No),
            entry(7, Kind::File, "fix-icons", "", Answer::Once),
            entry(7, Kind::Root, "fix-icons", "", Answer::Once),
            entry(7, Kind::Key, "other", "Bank", Answer::Once),
            entry(20, Kind::Key, "fix-icons", "Late", Answer::Once),
        ]);
        let at = |minute: i64| Timestamp::from_second(minute * 60).unwrap();
        let keys = log.used(&["fix-icons".into()], at(1), at(10));
        let names: Vec<&str> = keys.iter().map(|key| key.name.as_str()).collect();
        assert_eq!(names, ["\"PC\" in Doma Keys", "~/.ssh/id_ed25519"]);
    }
}
