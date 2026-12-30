//! Looks for keys in what is new.

use crate::added::{self, Piece};
use crate::git::Git;
use crate::leaving::Leaving;
use doma_key_finder::{Found, Kind, Sure, find};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

/// How much is looked at. A usual push is far below, and nobody waits a minute for the first push of an old project.
#[derive(Debug, Clone)]
pub struct Limits {
    /// So many commits one by one. Of older ones, only what was in the files at that time.
    pub commits: usize,
    pub bytes: u64,
    pub time: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            commits: 1000,
            bytes: 300_000_000,
            time: Duration::from_secs(10),
        }
    }
}

/// So many keys are enough to say no.
const MOST_KEYS: usize = 100;
/// And so many places of one key.
const MOST_PLACES: usize = 50;
/// A larger file isn't read again as a whole.
const LARGE: usize = 50_000_000;

/// Where a commit has added a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At {
    /// The bytes of the path, from the top of the project.
    pub path: Vec<u8>,
    pub line: usize,
    pub commit: String,
}

/// A key that is about to leave. `Debug` doesn't print it.
#[derive(Clone)]
pub struct Key {
    pub kind: Kind,
    pub sure: Sure,
    /// Safe to show: `AWS_SECRET = "wJal..."`.
    pub shown: String,
    /// The newest commit first, and at least one.
    pub places: Vec<At>,
    value: Vec<u8>,
}

impl Key {
    /// Never for a log, an error or a window.
    pub fn value(&self) -> &[u8] {
        &self.value
    }
}

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {} at {:?}",
            self.kind.name(),
            self.shown,
            self.places
        )
    }
}

#[derive(Debug, Default)]
pub struct Looked {
    pub keys: Vec<Key>,
    /// Says what wasn't looked at.
    pub partly: Option<String>,
}

pub fn look(git: &Git, leaving: &Leaving, limits: &Limits) -> io::Result<Looked> {
    let mut commits = leaving.commits(git, limits.commits + 1)?;
    if commits.is_empty() {
        return Ok(Looked::default());
    }
    let older = (commits.len() > limits.commits)
        .then(|| commits.pop())
        .flatten();
    let mut run = Run {
        limits,
        start: Instant::now(),
        bytes: 0,
        keys: Vec::new(),
        by_value: HashMap::new(),
    };
    let mut is_whole = run.read(added::of_commits(git, &commits)?, "")?;
    if let Some(older) = &older
        && is_whole
    {
        let nothing = git
            .line(&["hash-object", "-t", "tree", "/dev/null"])
            .unwrap_or_default();
        is_whole = run.read(added::between(git, &nothing, older)?, older)?;
    }
    let partly = match (is_whole, older) {
        (true, None) => None,
        (true, Some(_)) => Some(format!(
            "This push has more than {} commits. Doma looked for keys in the newest {0}, and in the files as they were before.",
            limits.commits
        )),
        (false, _) => Some(
            "This push is very large, so Doma looked for keys only in the newest part of it."
                .into(),
        ),
    };
    let mut keys = run.keys;
    confirm(git, &mut keys)?;
    keys.sort_by(|a, b| {
        b.sure
            .cmp(&a.sure)
            .then_with(|| a.places[0].path.cmp(&b.places[0].path))
    });
    Ok(Looked { keys, partly })
}

struct Run<'a> {
    limits: &'a Limits,
    start: Instant,
    bytes: u64,
    keys: Vec<Key>,
    by_value: HashMap<Vec<u8>, usize>,
}

impl Run<'_> {
    /// Reads all that Git says, up to the limits. Returns whether that was all.
    fn read(&mut self, mut git: Child, commit: &str) -> io::Result<bool> {
        let from = git.stdout.take().expect("it was asked for");
        let is_whole = added::read(from, commit, |piece| self.piece(piece));
        if !matches!(is_whole, Ok(true)) {
            // It is this function's own child, which would write into a pipe that nobody reads.
            let _ = git.kill();
        }
        let status = git.wait()?;
        if matches!(is_whole, Ok(true)) && !status.success() {
            return Err(io::Error::other("Git couldn't read these commits"));
        }
        is_whole
    }

    fn piece(&mut self, piece: &Piece) -> bool {
        self.bytes += piece.text.len() as u64;
        let name = String::from_utf8_lossy(&piece.path);
        for found in find(&name, &piece.text)
            .into_iter()
            .filter(|found| found.sure > Sure::Unsure)
        {
            let at = At {
                path: piece.path.clone(),
                line: piece.line + found.line - 1,
                commit: piece.commit.clone(),
            };
            let value = &piece.text[found.range.clone()];
            match self.by_value.get(value) {
                Some(key) => {
                    let places = &mut self.keys[*key].places;
                    if places.len() < MOST_PLACES {
                        places.push(at);
                    }
                }
                None => {
                    self.by_value.insert(value.to_vec(), self.keys.len());
                    let Found {
                        kind, sure, shown, ..
                    } = found;
                    self.keys.push(Key {
                        kind,
                        sure,
                        shown,
                        places: vec![at],
                        value: value.to_vec(),
                    });
                }
            }
        }
        self.keys.len() < MOST_KEYS
            && self.bytes < self.limits.bytes
            && self.start.elapsed() < self.limits.time
    }
}

/// Looks at each place once more, in the whole file. A test begins far above its keys, and one new line doesn't show that.
fn confirm(git: &Git, keys: &mut Vec<Key>) -> io::Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    let mut files = git
        .call(&["cat-file", "--batch", "-z"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut ask = files.stdin.take().expect("it was asked for");
    let mut answers = BufReader::new(files.stdout.take().expect("it was asked for"));
    // The last file, because one can have many keys.
    let mut last: Option<(String, Vec<u8>, Option<Vec<u8>>)> = None;
    for key in keys.iter_mut() {
        let value = &key.value;
        key.places.retain(|at| {
            if !last
                .as_ref()
                .is_some_and(|(commit, path, _)| *commit == at.commit && *path == at.path)
            {
                let whole = file(&mut ask, &mut answers, at).ok().flatten();
                last = Some((at.commit.clone(), at.path.clone(), whole));
            }
            let Some((_, _, Some(whole))) = &last else {
                // Then what the lines alone have said counts.
                return true;
            };
            let found = find(&String::from_utf8_lossy(&at.path), whole);
            found
                .iter()
                .any(|found| found.sure > Sure::Unsure && whole[found.range.clone()] == **value)
        });
    }
    keys.retain(|key| !key.places.is_empty());
    drop(ask);
    files.wait().map(drop)
}

/// The whole file of a commit. `None` if it is very large or Git doesn't have it.
fn file(ask: &mut impl Write, answers: &mut impl BufRead, at: &At) -> io::Result<Option<Vec<u8>>> {
    write!(ask, "{}:", at.commit)?;
    ask.write_all(&at.path)?;
    ask.write_all(b"\0")?;
    ask.flush()?;
    let mut head = String::new();
    answers.read_line(&mut head)?;
    let Some(size) = head
        .trim_end()
        .strip_suffix(" missing")
        .is_none()
        .then(|| head.trim_end().rsplit(' ').next()?.parse::<usize>().ok())
        .flatten()
    else {
        return Ok(None);
    };
    let mut content = answers.take(size as u64 + 1);
    if size > LARGE {
        io::copy(&mut content, &mut io::sink())?;
        return Ok(None);
    }
    let mut whole = Vec::with_capacity(size + 1);
    content.read_to_end(&mut whole)?;
    whole.truncate(size);
    Ok(Some(whole))
}
