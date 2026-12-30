//! Lock files as they were: every version of them that Git still has.
//!
//! Git runs in projects of strangers here. So it gets settings of its own, which win over those of the project: it starts no other
//! program, asks nobody and never goes online.

use super::asked::Asked;
use super::{Commit, Ending, Part, Trace, What, contains};
use crate::{Ecosystem, Kind, Package, Project};
use jiff::Timestamp;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

/// Lock files by their names, for Git. [`Kind::of`] says what each one is.
const NAMES: [&str; 6] = [
    "Cargo.lock",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "pnpm-lock.yaml",
    "uv.lock",
    "requirements*.txt",
];

const SETTINGS: [&str; 14] = [
    "core.hooksPath=/dev/null",
    "core.fsmonitor=false",
    "core.attributesFile=/dev/null",
    "core.excludesFile=/dev/null",
    "core.quotePath=false",
    "protocol.allow=never",
    "gc.auto=0",
    "maintenance.auto=false",
    "log.showSignature=false",
    "log.showRoot=true",
    "log.follow=false",
    "log.mailmap=false",
    "diff.renames=false",
    "color.ui=false",
];

/// Old lock files are read in heaps of this size, each heap by all processors.
const HEAP: usize = 64 * 1024 * 1024;
/// More branches than anybody works in.
const BRANCHES: usize = 2000;

struct Git<'a> {
    program: &'a Path,
    folder: &'a Path,
}

/// Where Git keeps its own files. Without a project around them, that is the folder itself.
fn files_of(folder: &Path) -> PathBuf {
    let usual = folder.join(".git");
    match usual.exists() {
        true => usual,
        false => folder.to_owned(),
    }
}

impl Git<'_> {
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(self.program);
        command.env_clear();
        for name in ["PATH", "HOME", "TMPDIR"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("LC_ALL", "C")
            // Otherwise Git would look for another repository in the folders above.
            .env("GIT_DIR", files_of(self.folder))
            // The settings of a project can name a folder that isn't there, and then Git does nothing at all.
            .env("GIT_WORK_TREE", self.folder)
            .current_dir(self.folder)
            .arg("--no-pager");
        for setting in SETTINGS {
            command.arg("-c").arg(setting);
        }
        command.args(args).stderr(Stdio::null());
        // Whoever waits for the answer can lose patience, and then Git has nobody to work for.
        // SAFETY: Only one system call runs between fork and exec.
        unsafe {
            command.pre_exec(|| {
                let kill = Some(rustix::process::Signal::KILL);
                Ok(rustix::process::set_parent_process_death_signal(kill)?)
            });
        }
        command
    }

    /// What Git answers to these lines.
    fn ask(&self, args: &[&str], lines: Vec<u8>) -> Option<Vec<u8>> {
        self.read(args, lines, |out| {
            let mut answer = Vec::new();
            out.read_to_end(&mut answer).ok()?;
            Some(answer)
        })
    }

    fn read<T>(
        &self,
        args: &[&str],
        lines: Vec<u8>,
        mut then: impl FnMut(&mut dyn BufRead) -> Option<T>,
    ) -> Option<T> {
        let mut command = self.command(args);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut git = command.spawn().ok()?;
        let mut input = git.stdin.take()?;
        // Git answers while it still reads, so somebody else has to write.
        let writer = std::thread::spawn(move || input.write_all(&lines));
        let mut out = BufReader::with_capacity(1 << 20, git.stdout.take()?);
        let answer = then(&mut out);
        // If not everything was wanted, Git ends when it writes on.
        drop(out);
        let ended = git.wait().ok()?;
        let _ = writer.join();
        answer.filter(|_| ended.success())
    }
}

/// A commit that changed a lock file.
struct Change {
    commit: String,
    time: i64,
    path: String,
    kind: Kind,
    old: String,
    new: String,
}

/// `000…` is no file.
fn is_file(id: &str) -> bool {
    id.bytes().any(|b| b != b'0')
}

/// What `git log -z --raw` prints: `\x01commit time`, and then `:100644 100644 old new M` and a path for each file.
fn changes(log: &[u8], ecosystems: &BTreeSet<Ecosystem>) -> Vec<Change> {
    let mut all = Vec::new();
    let (mut commit, mut time) = (String::new(), 0);
    let mut parts = log.split(|b| *b == 0);
    while let Some(part) = parts.next() {
        let text = String::from_utf8_lossy(part);
        let text = text.trim_start_matches('\n');
        if let Some(head) = text.strip_prefix('\u{1}') {
            let (id, at) = head.split_once(' ').unwrap_or_default();
            commit = id.into();
            time = at.trim().parse().unwrap_or(0);
        } else if let Some(change) = text.strip_prefix(':') {
            let path = String::from_utf8_lossy(parts.next().unwrap_or_default()).into_owned();
            let words: Vec<&str> = change.split(' ').collect();
            let name = path.rsplit('/').next().unwrap_or_default();
            let kind = Kind::of(name).filter(|kind| ecosystems.contains(&kind.ecosystem()));
            // A link with this name is no lock file. What it says is where it leads.
            let is_plain = |mode: &&str| mode.starts_with("100");
            let is_changed = words.len() == 5 && words[..2].iter().any(is_plain);
            if let Some(kind) = kind.filter(|_| is_changed) {
                all.push(Change {
                    commit: commit.clone(),
                    time,
                    path,
                    kind,
                    old: words[2].into(),
                    new: words[3].into(),
                });
            }
        }
    }
    all
}

/// Which of the packages asked for a lock file names: the number of the question, and the version.
type Named = BTreeSet<(usize, String)>;

pub(crate) fn wanted(asked: &[Asked], packages: &[Package]) -> Named {
    let mut named = Named::new();
    for package in packages {
        for (index, asked) in asked.iter().enumerate() {
            if asked.ecosystem == package.ecosystem && asked.is(&package.name, &package.version) {
                named.insert((index, package.version.clone()));
            }
        }
    }
    named
}

/// The packages in a lock file, or why nobody can tell.
pub(crate) fn named(
    asked: &[Asked],
    kind: Kind,
    content: &[u8],
) -> Result<Named, crate::Unreadable> {
    // Most files don't have the name, and reading all of one takes a hundred times longer than looking for a word.
    let mine = |asked: &&Asked| asked.ecosystem == kind.ecosystem();
    if !asked
        .iter()
        .filter(mine)
        .any(|asked| contains(content, asked.needle().as_bytes()))
    {
        return Ok(Named::new());
    }
    let text = std::str::from_utf8(content).ok();
    // Reading TOML takes thirty times longer than looking at lines, and there can be a thousand old versions of a file.
    if let Some(text) = text.filter(|text| kind == Kind::Cargo && is_as_cargo_writes(text)) {
        return Ok(wanted(asked, &in_pieces(kind, text)));
    }
    match kind.read(content) {
        Ok(packages) => Ok(wanted(asked, &packages)),
        // Somebody has committed a file in the middle of a merge, with both sides in it. Both may have been built.
        Err(error) => match (kind, text) {
            (Kind::Cargo | Kind::Uv, Some(text)) => Ok(wanted(asked, &in_pieces(kind, text))),
            _ => Err(error),
        },
    }
}

/// Whether each line is one that Cargo itself writes. Then [`in_pieces`] says the same as reading all of it.
fn is_as_cargo_writes(text: &str) -> bool {
    const STARTS: [&str; 13] = [
        "[[package]]",
        "name = \"",
        "version = ",
        "source = \"",
        "checksum = \"",
        "dependencies = [",
        " \"",
        "]",
        "#",
        "replace = \"",
        "[metadata]",
        "\"checksum ",
        "[[patch.unused]]",
    ];
    let is_known =
        |line: &str| line.is_empty() || STARTS.iter().any(|start| line.starts_with(start));
    text.lines().all(is_known) && !text.contains(['\\', '\''])
}

/// Reads `name = "…"` and `version = "…"` on lines that follow each other in a package, whatever is around them.
fn in_pieces(kind: Kind, text: &str) -> Vec<Package> {
    let value = |line: &str, key: &str| -> Option<String> {
        let rest = line
            .trim()
            .strip_prefix(key)?
            .trim_start()
            .strip_prefix('=')?;
        Some(rest.trim().trim_matches('"').to_owned())
    };
    let mut all = Vec::new();
    let (mut inside, mut name) = (false, None);
    for line in text.lines() {
        if line.starts_with('[') {
            (inside, name) = (line.trim() == "[[package]]", None);
        } else if !inside || !line.trim_start().starts_with(['n', 'v']) {
            continue;
        } else if let Some(one) = value(line, "name") {
            name = Some(one);
        } else if let (Some(version), Some(name)) = (value(line, "version"), &name) {
            // More than one version can follow a name here, one from each side.
            all.push(Package {
                ecosystem: kind.ecosystem(),
                name: name.clone(),
                version,
                source: crate::Source::Other,
            });
        }
    }
    all
}

/// What the lock files with these numbers in Git name. Those that Git doesn't have, or that nobody can read, are counted.
fn read_all(
    git: &Git,
    asked: &[Asked],
    wanted: &BTreeMap<String, Kind>,
    ends: Instant,
) -> Option<(HashMap<String, Named>, usize)> {
    let lines: String = wanted.keys().map(|id| format!("{id}\n")).collect();
    let mut all = HashMap::new();
    let mut bad = 0;
    let mut heap: Vec<(String, Kind, Vec<u8>)> = Vec::new();
    let mut read = |heap: &mut Vec<(String, Kind, Vec<u8>)>, bad: &mut usize| {
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
        let part = heap.len().div_ceil(workers).max(1);
        let answers: Vec<_> = std::thread::scope(|scope| {
            let one = |part| {
                scope.spawn(move || {
                    let part: &[(String, Kind, Vec<u8>)] = part;
                    let read = |(id, kind, content): &(String, Kind, Vec<u8>)| {
                        (id.clone(), named(asked, *kind, content))
                    };
                    part.iter().map(read).collect::<Vec<_>>()
                })
            };
            let started: Vec<_> = heap.chunks(part).map(one).collect();
            started
                .into_iter()
                .flat_map(|one| one.join().unwrap_or_default())
                .collect()
        });
        for (id, named) in answers {
            match named {
                Ok(named) if named.is_empty() => {}
                Ok(named) => {
                    all.insert(id, named);
                }
                Err(_) => *bad += 1,
            }
        }
        heap.clear();
    };
    let done = git.read(&["cat-file", "--batch"], lines.into_bytes(), |out| {
        let mut size = 0;
        let mut line = String::new();
        loop {
            line.clear();
            if out.read_line(&mut line).ok()? == 0 {
                break;
            }
            // `id blob size`, or `id missing`.
            let mut words = line.split_whitespace();
            let id = words.next()?.to_owned();
            let length = words.nth(1).and_then(|size| size.parse::<usize>().ok());
            let (Some(length), Some(kind)) = (length, wanted.get(&id)) else {
                bad += 1;
                continue;
            };
            let mut content = Vec::new();
            if length > Kind::MOST {
                std::io::copy(&mut out.take(length as u64), &mut std::io::sink()).ok()?;
                bad += 1;
            } else {
                content.reserve_exact(length);
                out.take(length as u64).read_to_end(&mut content).ok()?;
                size += length;
                heap.push((id, *kind, content));
            }
            // After each file there is an empty line.
            out.read_until(b'\n', &mut Vec::new()).ok()?;
            if size > HEAP {
                read(&mut heap, &mut bad);
                size = 0;
            }
            if Instant::now() > ends {
                return None;
            }
        }
        Some(())
    });
    done?;
    read(&mut heap, &mut bad);
    Some((all, bad))
}

/// Looks through the history of a project: all branches, stashes, and what only the reflog or nothing at all leads to any more.
pub(crate) fn look(asked: &[Asked], project: &Project, program: &Path, ends: Instant) -> Part {
    let mut part = Part::default();
    let git = Git {
        program,
        folder: &project.folder,
    };
    let ecosystems: BTreeSet<Ecosystem> = asked.iter().map(|asked| asked.ecosystem).collect();
    let patterns: Vec<String> = NAMES
        .iter()
        .map(|name| format!(":(glob)**/{name}"))
        .collect();
    let with = |first: &[&'static str]| -> Vec<String> {
        let shown = [
            "--raw",
            "-z",
            "--no-abbrev",
            "--no-renames",
            "--no-relative",
            "-O/dev/null",
            "--full-history",
            "--diff-merges=separate",
            "--format=%x01%H %at",
        ];
        let words = first
            .iter()
            .chain(&shown)
            .chain(&["--"])
            .map(|word| (*word).to_owned());
        words.chain(patterns.iter().cloned()).collect()
    };
    let log = |args: Vec<String>, lines: Vec<u8>| {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        git.ask(&args, lines)
    };

    let name = super::asked::clean(&project.name());
    let Some(known) = log(with(&["log", "--all", "--reflog"]), Vec::new()) else {
        // Without this folder it never was a repository, or it is the worktree of one that somebody has deleted.
        let is_there = git
            .ask(&["rev-parse", "--git-common-dir"], Vec::new())
            .is_some();
        if !is_there && !files_of(&project.folder).join("objects").exists() {
            part.lost.push(name);
            return part;
        }
        part.gaps
            .push(format!("Git can't read the history of {name}."));
        return part;
    };
    let mut changes_seen = changes(&known, &ecosystems);
    // Commits that nothing leads to stay for weeks after a branch is gone. If they are damaged, that is no loss.
    if let Some(lost) = lost(&git)
        && let Some(log) = log(with(&["log", "--no-walk=unsorted", "--stdin"]), lost)
    {
        changes_seen.extend(changes(&log, &ecosystems));
    }
    if files_of(&project.folder).join("shallow").exists() {
        part.cut_off.push(name.clone());
    }

    let mut files = BTreeMap::new();
    for change in &changes_seen {
        for id in [&change.old, &change.new] {
            if is_file(id) {
                files.insert(id.clone(), change.kind);
            }
        }
    }
    part.looked.old_locks = files.len();
    let Some((named, bad)) = read_all(&git, asked, &files, ends) else {
        part.gaps
            .push(format!("Git can't read the old lock files of {name}."));
        return part;
    };
    if bad > 0 {
        let files = if bad == 1 {
            "old lock file"
        } else {
            "old lock files"
        };
        part.gaps
            .push(format!("{bad} {files} of {name} can't be read."));
    }
    if !named.is_empty() {
        part.traces = traces(&git, project, &changes_seen, &named);
    }
    part
}

/// Commits that no branch, stash or reflog leads to, one on each line.
fn lost(git: &Git) -> Option<Vec<u8>> {
    let all = git.ask(
        &[
            "cat-file",
            "--batch-all-objects",
            "--unordered",
            "--batch-check=%(objecttype) %(objectname)",
        ],
        Vec::new(),
    )?;
    let known = git.ask(&["rev-list", "--all", "--reflog"], Vec::new())?;
    let known: HashSet<&[u8]> = known.split(|b| *b == b'\n').collect();
    let mut lost = Vec::new();
    for line in all.split(|b| *b == b'\n') {
        if let Some(id) = line
            .strip_prefix(b"commit ")
            .filter(|id| !known.contains(id))
        {
            lost.extend(id);
            lost.push(b'\n');
        }
    }
    (!lost.is_empty()).then_some(lost)
}

fn traces(
    git: &Git,
    project: &Project,
    changes: &[Change],
    named: &HashMap<String, Named>,
) -> Vec<Trace> {
    let nothing = Named::new();
    let of = |id: &str| named.get(id).unwrap_or(&nothing);
    // For each package and lock file, the changes that brought it and those that took it away.
    type Moves<'a> = (Vec<&'a Change>, Vec<&'a Change>);
    let mut moves: BTreeMap<(usize, String, String), Moves> = BTreeMap::new();
    for change in changes {
        let (old, new) = (of(&change.old), of(&change.new));
        for (index, version) in new.difference(old) {
            let key = (*index, version.clone(), change.path.clone());
            moves.entry(key).or_default().0.push(change);
        }
        for (index, version) in old.difference(new) {
            let key = (*index, version.clone(), change.path.clone());
            moves.entry(key).or_default().1.push(change);
        }
    }
    let now = branches(git, &moves.keys().map(|key| key.2.clone()).collect());
    let mut commits = BTreeSet::new();
    for (came, went) in moves.values() {
        commits.extend(
            came.iter()
                .min_by_key(|change| change.time)
                .map(|change| change.commit.clone()),
        );
        commits.extend(
            went.iter()
                .max_by_key(|change| change.time)
                .map(|change| change.commit.clone()),
        );
    }
    let commits = describe(git, &commits);

    let time = |change: &&Change| Timestamp::from_second(change.time).ok();
    let mut traces = Vec::new();
    for ((index, version, path), (came, went)) in &moves {
        let first = came.iter().min_by_key(|change| change.time);
        let last = went.iter().max_by_key(|change| change.time);
        let inside: Vec<String> = now
            .iter()
            .filter(|(_, at, id)| at == path && of(id).contains(&(*index, version.clone())))
            .map(|(branch, ..)| branch.clone())
            .collect();
        let latest = came.iter().chain(went).max_by_key(|change| change.time);
        let from = first.or(last).and_then(time);
        traces.push(Trace {
            asked: *index,
            version: version.clone(),
            what: What::Named,
            project: Some(project.name()),
            folder: Some(project.folder.clone()),
            place: project.folder.join(path),
            from,
            to: if inside.is_empty() {
                latest.and_then(time).max(from)
            } else {
                None
            },
            is_there: false,
            came: first
                .and_then(|change| commits.get(&change.commit))
                .cloned(),
            went: last.and_then(|change| commits.get(&change.commit)).cloned(),
            ending: match (inside.is_empty(), last) {
                (false, _) => Ending::InBranches(inside),
                (true, Some(_)) => Ending::Replaced,
                // The commit that had it was thrown away, with its branch or by an amended one.
                (true, None) => Ending::Dropped,
            },
            ..Trace::default()
        });
    }
    traces
}

/// The lock files with these paths at the ends of all branches and stashes: the branch, the path, and the number of the file.
fn branches(git: &Git, paths: &BTreeSet<String>) -> Vec<(String, String, String)> {
    let names = git.ask(
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads",
            "refs/stash",
        ],
        Vec::new(),
    );
    let names = String::from_utf8_lossy(&names.unwrap_or_default()).into_owned();
    let refs: Vec<&str> = std::iter::once("HEAD")
        .chain(names.lines())
        .take(BRANCHES)
        .collect();
    let mut questions = Vec::new();
    for name in &refs {
        // A line for each question, so such a path can't be asked for.
        for path in paths.iter().filter(|path| !path.contains('\n')) {
            questions.push((*name, path));
        }
    }
    let lines: String = questions
        .iter()
        .map(|(name, path)| format!("{name}:{path}\n"))
        .collect();
    let answer = git.ask(
        &["cat-file", "--batch-check=%(objectname) %(objecttype)"],
        lines.into_bytes(),
    );
    let answer = String::from_utf8_lossy(&answer.unwrap_or_default()).into_owned();
    let answers = answer.lines().zip(questions);
    answers
        .filter_map(|(line, (name, path))| {
            let id = line.strip_suffix(" blob")?;
            let short = name.strip_prefix("refs/heads/").unwrap_or(name);
            let short = if name == "refs/stash" { "stash" } else { short };
            Some((short.to_owned(), path.clone(), id.to_owned()))
        })
        .collect()
}

/// Who made these commits, and when.
fn describe(git: &Git, commits: &BTreeSet<String>) -> HashMap<String, Commit> {
    let lines: String = commits.iter().map(|id| format!("{id}\n")).collect();
    let format = "--format=%H%x01%at%x01%an%x01%s%x01%(trailers:key=Co-authored-by,valueonly,separator=%x02)";
    let args = ["log", "--no-walk=unsorted", "--stdin", "-z", format];
    let answer = git.ask(&args, lines.into_bytes()).unwrap_or_default();
    let answer = String::from_utf8_lossy(&answer).into_owned();
    let one = |text: &str| {
        let words: Vec<&str> = text.trim_matches('\n').split('\u{1}').collect();
        let [id, time, author, subject, helpers] = words[..] else {
            return None;
        };
        let commit = Commit {
            id: id.into(),
            time: Timestamp::from_second(time.parse().ok()?).ok()?,
            by: super::who::of_commit(author, helpers.split('\u{2}')),
            subject: super::asked::clean(subject),
        };
        Some((id.to_owned(), commit))
    };
    answer.split('\0').filter_map(one).collect()
}

/// The lock file that lies in a project at this moment, committed or not.
pub(crate) fn look_now(asked: &[Asked], project: &Project) -> Part {
    let mut part = Part::default();
    for lock in &project.locks {
        if !asked
            .iter()
            .any(|asked| asked.ecosystem == lock.kind.ecosystem())
        {
            continue;
        }
        part.looked.locks += 1;
        let read = lock
            .content()
            .and_then(|content| named(asked, lock.kind, &content));
        match read {
            Ok(named) => part
                .traces
                .extend(named.into_iter().map(|(asked, version)| Trace {
                    asked,
                    version,
                    what: What::Named,
                    project: Some(project.name()),
                    folder: Some(project.folder.clone()),
                    place: lock.path.clone(),
                    from: super::changed(&lock.path),
                    is_there: true,
                    ending: Ending::Still,
                    ..Trace::default()
                })),
            Err(error) => {
                let place = super::words::place(&lock.path);
                part.gaps
                    .push(format!("{place} can't be read, because {error}."));
            }
        }
    }
    part
}

/// Where the history of this project is, so that worktrees don't have it read again.
pub(crate) fn whose(project: &Project) -> Option<PathBuf> {
    let common = project
        .worktree_of
        .clone()
        .unwrap_or_else(|| project.folder.clone());
    project.is_repository.then_some(common)
}
