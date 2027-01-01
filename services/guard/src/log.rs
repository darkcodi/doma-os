//! The log: one line of JSON for each entry, in a file that only root can read. It is on the disk as soon as something is decided, and
//! never grows without end.

use doma_guard::{Answer, Entry, Kind};
use jiff::{Timestamp, ToSpan};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// About 15,000 lines. Then the older half goes.
const LARGEST: u64 = 4 << 20;
/// Nobody asks what happened half a year ago.
const DAYS: i64 = 180;
/// A command can be megabytes long.
const LONGEST: usize = 8000;

/// Allowed file accesses can come by the thousand. They must never push out a refusal, a key use or a decision.
pub struct Log {
    decisions: Lines,
    accesses: Lines,
}

impl Log {
    pub fn new(folder: impl AsRef<Path>) -> Log {
        let folder = folder.as_ref();
        Log {
            decisions: Lines::new(folder.join("log.jsonl")),
            accesses: Lines::new(folder.join("accesses.jsonl")),
        }
    }

    pub fn tidy_up(&self) {
        self.decisions.tidy_up();
        self.accesses.tidy_up();
    }

    pub fn write(&self, entry: Entry) {
        self.decisions.write(entry);
    }

    /// No file name from a private log belongs in the journal, even if the disk is full.
    pub(crate) fn accesses(&self, entries: &[Entry]) -> io::Result<()> {
        self.accesses.add(entries)
    }

    pub fn read(&self, kind: Option<Kind>) -> io::Result<Vec<Entry>> {
        self.for_reader(kind, true)
    }

    pub(crate) fn for_reader(&self, kind: Option<Kind>, owner: bool) -> io::Result<Vec<Entry>> {
        let mut entries = self.decisions.read(kind)?;
        if !owner {
            entries.retain(|entry| !entry.private);
        } else if matches!(kind, None | Some(Kind::File)) {
            match self.accesses.read(Some(Kind::File)) {
                Ok(lines) if !lines.is_empty() => {
                    entries.extend(lines);
                    entries.sort_by_key(|entry| std::cmp::Reverse(entry.at));
                }
                Ok(_) => {}
                Err(error) => tracing::warn!("Allowed file accesses can't be read: {error}"),
            }
        }
        Ok(entries)
    }
}

struct Lines {
    file: PathBuf,
    largest: u64,
    /// One line at a time.
    writing: Mutex<()>,
}

impl Lines {
    fn new(file: PathBuf) -> Lines {
        Lines {
            file,
            largest: LARGEST,
            writing: Mutex::new(()),
        }
    }

    /// A log that can't be written stops nobody: the journal has the entry then.
    pub fn write(&self, mut entry: Entry) {
        for text in [&mut entry.what, &mut entry.program, &mut entry.folder] {
            if text.chars().count() > LONGEST {
                *text = doma_guard::clean(text, LONGEST);
            }
        }
        if let Err(error) = self.add(std::slice::from_ref(&entry)) {
            tracing::error!("The log can't be written: {error}. It would say: {entry:?}");
        }
    }

    fn add(&self, entries: &[Entry]) -> io::Result<()> {
        let mut line = Vec::new();
        for entry in entries {
            serde_json::to_writer(&mut line, entry)?;
            line.push(b'\n');
        }
        let _one = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut options = File::options();
        options.create(true).read(true).append(true).mode(0o600);
        let mut file = options.open(&self.file)?;
        let length = file.metadata()?.len();
        // After a power cut, half a line can be at the end.
        if length > 0 {
            let mut last = [0];
            file.seek(SeekFrom::Start(length - 1))?;
            file.read_exact(&mut last)?;
            if last != *b"\n" {
                line.insert(0, b'\n');
            }
        }
        file.write_all(&line)?;
        if length + line.len() as u64 > self.largest {
            self.tidy(self.largest / 2)?;
        }
        Ok(())
    }

    /// Leaves out what is too old. For the start of this service.
    pub fn tidy_up(&self) {
        let _one = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(error) = self.tidy(self.largest) {
            tracing::warn!("Old lines of the log stay: {error}");
        }
    }

    /// Keeps the newest lines, up to so many bytes. **What was refused without a question gets a quarter of that at most:** a program can have ten
    /// thousand of those in a row, and would push out what it did before.
    fn tidy(&self, most: u64) -> io::Result<()> {
        let since = Timestamp::now().saturating_sub((DAYS * 24).hours());
        let since = since.unwrap_or(Timestamp::UNIX_EPOCH);
        let Some(lines) = self.lines()? else {
            return Ok(());
        };
        let is_refused = |entry: &Entry| entry.answer == Answer::NotAllowed;
        let read = |line: &String| serde_json::from_str::<Entry>(line).ok();
        // The newest first, up to the first one that is too old.
        let known = lines.iter().rev().map(|line| (line, read(line)));
        let known =
            known.take_while(|(_, entry)| entry.as_ref().is_none_or(|entry| entry.at >= since));
        let known: Vec<(&String, bool)> = known
            .filter_map(|(line, entry)| Some((line, is_refused(&entry?))))
            .collect();
        let fits = |refused: bool, mut left: usize| {
            let own = known.iter().filter(move |(_, is_it)| *is_it == refused);
            let own = own.take_while(|(line, _)| {
                let fits = left.checked_sub(line.len() + 1);
                left = fits.unwrap_or(0);
                fits.is_some()
            });
            let own: Vec<&String> = own.map(|(line, _)| *line).collect();
            let bytes: usize = own.iter().map(|line| line.len() + 1).sum();
            (own.len(), bytes)
        };
        let (refused, taken) = fits(true, most as usize / 4);
        let (others, _) = fits(false, most as usize - taken);
        let mut left = [others, refused];
        let keeps = |(line, is_refused): &(&String, bool)| {
            let left = &mut left[usize::from(*is_refused)];
            let line = (*left > 0).then(|| line.to_string());
            *left = left.saturating_sub(1);
            line
        };
        let mut kept: Vec<String> = known.iter().filter_map(keeps).collect();
        if kept.len() == lines.len() {
            return Ok(());
        }
        kept.reverse();
        // Beside it, and then in its place. So a power cut leaves the one or the other.
        let new = self.file.with_extension("new");
        let mut options = File::options();
        options.create(true).truncate(true).write(true).mode(0o600);
        let mut file = options.open(&new)?;
        for line in kept {
            writeln!(file, "{line}")?;
        }
        file.sync_all()?;
        fs::rename(&new, &self.file)
    }

    fn lines(&self) -> io::Result<Option<Vec<String>>> {
        let file = match File::open(&self.file) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let lines = BufReader::new(file).split(b'\n');
        let text = |line: io::Result<Vec<u8>>| Ok(String::from_utf8_lossy(&line?).into_owned());
        lines.map(text).collect::<io::Result<_>>().map(Some)
    }

    /// The newest line first. What can't be read isn't there.
    pub fn read(&self, kind: Option<Kind>) -> io::Result<Vec<Entry>> {
        let lines = self.lines()?.unwrap_or_default();
        let entries = lines.iter().rev();
        let entries = entries.filter_map(|line| serde_json::from_str::<Entry>(line).ok());
        Ok(entries
            .filter(|entry| kind.is_none_or(|kind| kind == entry.kind))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(what: &str, days_ago: i64) -> Entry {
        let at = Timestamp::now().saturating_sub((days_ago * 24).hours());
        Entry {
            at: at.unwrap(),
            kind: Kind::Root,
            what: what.into(),
            answer: Answer::Once,
            ..Entry::default()
        }
    }

    fn whats(log: &Log) -> Vec<String> {
        let entries = log.read(None).unwrap();
        entries.into_iter().map(|entry| entry.what).collect()
    }

    #[test]
    fn the_newest_line_comes_first() {
        let folder = tempfile::tempdir().unwrap();
        let log = Log::new(folder.path());
        assert!(log.read(None).unwrap().is_empty());
        log.write(entry("one", 0));
        log.write(Entry {
            kind: Kind::Key,
            ..entry("two\nlines", 0)
        });
        assert_eq!(whats(&log), ["two\nlines", "one"]);
        assert_eq!(log.read(Some(Kind::Root)).unwrap().len(), 1);
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&log.decisions.file)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "commands can have passwords in them");
    }

    #[test]
    fn a_power_cut_costs_one_line() {
        let folder = tempfile::tempdir().unwrap();
        let log = Log::new(folder.path());
        log.write(entry("one", 0));
        let whole = fs::read(&log.decisions.file).unwrap();
        fs::write(&log.decisions.file, [&whole[..], &whole[..20]].concat()).unwrap();
        log.write(entry("two", 0));
        assert_eq!(whats(&log), ["two", "one"]);
    }

    #[test]
    fn allowed_accesses_rotate_apart_from_answers_and_refusals() {
        let folder = tempfile::tempdir().unwrap();
        let mut log = Log::new(folder.path());
        log.accesses.largest = 20_000;
        log.write(Entry {
            answer: Answer::NotAllowed,
            kind: Kind::File,
            ..entry("refusal", 0)
        });
        log.write(Entry {
            kind: Kind::Key,
            ..entry("decision", 0)
        });
        for number in 0..1000 {
            log.accesses(&[Entry {
                answer: Answer::Allowed,
                kind: Kind::File,
                private: true,
                ..entry(&format!("use {number}"), 0)
            }])
            .unwrap();
        }
        let about = fs::metadata(&log.accesses.file).unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(about.permissions().mode() & 0o777, 0o600);
        assert!(about.len() <= log.accesses.largest);
        let log = Log::new(folder.path());
        let all = whats(&log);
        assert_eq!(all[0], "use 999");
        assert!(!all.contains(&"use 0".into()));
        assert_eq!(&all[all.len() - 2..], &["decision", "refusal"]);
        assert_eq!(log.for_reader(None, false).unwrap().len(), 2);
        assert_eq!(log.read(Some(Kind::Key)).unwrap().len(), 1);
    }

    #[test]
    fn a_flood_of_refusals_pushes_nothing_out() {
        let folder = tempfile::tempdir().unwrap();
        let mut log = Log::new(folder.path());
        log.decisions.largest = 20_000;
        log.write(entry("read the key", 0));
        for at in 0..2000 {
            log.write(Entry {
                answer: Answer::NotAllowed,
                ..entry(&format!("noise {at}"), 0)
            });
            if at == 1000 {
                log.write(entry("push", 0));
            }
        }
        let all = whats(&log);
        assert!(fs::metadata(&log.decisions.file).unwrap().len() < 22_000);
        assert_eq!(all[0], "noise 1999");
        let yes: Vec<&String> = all
            .iter()
            .filter(|what| !what.starts_with("noise"))
            .collect();
        assert_eq!(yes, ["push", "read the key"]);
    }

    #[test]
    fn it_never_grows_without_end() {
        let folder = tempfile::tempdir().unwrap();
        let mut log = Log::new(folder.path());
        log.decisions.largest = 20_000;
        log.write(entry("old", DAYS + 1));
        for at in 0..500 {
            log.write(entry(&format!("line {at}"), 0));
        }
        log.write(entry(&"x".repeat(1 << 20), 0));
        let all = whats(&log);
        assert!(fs::metadata(&log.decisions.file).unwrap().len() < 40_000);
        assert!(all[0].len() < 10_000 && all[0].ends_with('…'));
        assert_eq!(all[1], "line 499");
        assert!(!all.contains(&"old".into()));

        let log = Log::new(folder.path());
        log.write(entry("old", DAYS + 1));
        log.write(entry("new", 0));
        log.tidy_up();
        assert_eq!(whats(&log), ["new"], "everything before an old line is old");
    }
}
