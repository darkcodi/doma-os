//! Makes a few sentences of many refusals: which program it was, who had started it, and whether the owner should hear of it now.

use super::kernel::Key;
use doma_guard::files::{Program, Refused, Wanted, Why};
use doma_guard::{By, clean};
use doma_protected::Hook;
use doma_who::{Chain, Kind};
use jiff::Timestamp;
use std::collections::VecDeque;
use std::path::Path;
use std::time::{Duration, Instant};

/// So many are remembered.
const MOST: usize = 200;
/// One program and one thing: a second balloon comes no sooner.
const SAME: Duration = Duration::from_secs(10 * 60);
/// One program that goes through many things.
const OTHERS: Duration = Duration::from_secs(60);
/// After this, the same is a new line of the list.
const APART: Duration = Duration::from_secs(10 * 60);
/// A program that has been quiet for so long is over for now, and its number gets into the log.
pub const QUIET: Duration = Duration::from_secs(10);
/// For whoever has typed something. By itself in a window, and in the middle of a sentence after [`By::in_a_sentence`].
const TAB: &str = "This tab of Terminal";
/// What else a program was refused, for the question.
const LATELY: Duration = Duration::from_secs(24 * 60 * 60);

/// Everything that is known about one refusal, before it is put together with others.
#[derive(Debug, Clone, Default)]
pub struct Case {
    pub refused: Refused,
    pub sort: Sort,
    /// The program for good, and for people. Two of these are the same if this is.
    pub program: String,
    /// What gets onto the list with **From now on**, if that helps.
    pub for_good: Option<Program>,
    /// Who could get it for a while, the best one first: the process and its name.
    pub above: Vec<(Key, String)>,
    pub by: By,
    pub folder: String,
    /// The process, so that the next one of it needs no look at `/proc`.
    pub who: Key,
    /// The owner hears of this one, if nothing else speaks against it.
    pub is_loud: bool,
}

/// What a refusal was about. These never become one line: whoever begins with something harmless could hide what comes after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    /// A file, whatever somebody wanted to do with it.
    #[default]
    File,
    /// A new file, which most programs miss nothing without.
    New,
    /// The name of a folder around it.
    Above,
}

#[derive(Debug)]
struct Line {
    case: Case,
    last: Instant,
    /// How many of them are in the log.
    logged: u32,
    balloon: Option<Instant>,
}

#[derive(Debug, Default)]
pub struct Refusals {
    lines: VecDeque<Line>,
    last: u64,
}

/// What to do about one that was just added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Then {
    pub id: u64,
    /// It is the first one, so it gets into the log at once.
    pub is_new: bool,
    /// It is the second one. Somebody has to look when it is quiet again.
    pub is_second: bool,
    pub balloon: bool,
}

impl Refusals {
    /// Another one of a process that is known already. `None` if it isn't.
    pub fn again(&mut self, who: Key, thing: &str, sort: Sort, now: Instant) -> Option<Then> {
        let is_it = |line: &&Line| {
            line.case.who == who && line.case.sort == sort && line.case.refused.thing == thing
        };
        let case = self.lines.iter().rev().find(is_it)?.case.clone();
        // Whether the reason is still the same was found out a moment ago.
        Some(self.add(case, now))
    }

    pub fn add(&mut self, case: Case, now: Instant) -> Then {
        let is_same = |line: &&mut Line| {
            line.case.program == case.program
                && line.case.sort == case.sort
                && line.case.refused.thing == case.refused.thing
                && line.case.refused.why == case.refused.why
                && now.saturating_duration_since(line.last) < APART
        };
        let others = self
            .lines
            .iter()
            .filter(|line| line.case.program == case.program);
        let recent = others
            .clone()
            .filter_map(|line| line.balloon)
            .any(|at| now.saturating_duration_since(at) < OTHERS);
        let is_loud = case.is_loud && !recent;
        if let Some(line) = self.lines.iter_mut().rev().find(is_same) {
            let known = &mut line.case.refused;
            known.times = known.times.saturating_add(1);
            known.last = Timestamp::now();
            line.last = now;
            let balloon = is_loud
                && line
                    .balloon
                    .is_none_or(|at| now.saturating_duration_since(at) >= SAME);
            if balloon {
                line.balloon = Some(now);
                known.balloon = Some(known.last);
            }
            let (id, times) = (known.id, known.times);
            // The last one can do something about it, and the first one may have ended.
            line.case.who = case.who;
            line.case.above = case.above;
            line.case.refused.can_allow = case.refused.can_allow;
            return Then {
                id,
                is_new: false,
                is_second: times == line.logged + 1,
                balloon,
            };
        }
        self.last += 1;
        let at = Timestamp::now();
        let mut case = case;
        case.refused = Refused {
            id: self.last,
            first: at,
            last: at,
            times: 1,
            balloon: is_loud.then_some(at),
            ..case.refused
        };
        self.lines.push_back(Line {
            case,
            last: now,
            logged: 1,
            balloon: is_loud.then_some(now),
        });
        if self.lines.len() > MOST {
            self.lines.pop_front();
        }
        Then {
            id: self.last,
            is_new: true,
            is_second: false,
            balloon: is_loud,
        }
    }

    /// How long until this one has been quiet for long enough, or how many of it still have to get into the log.
    pub fn quiet(&mut self, id: u64, now: Instant) -> Result<Option<(Case, u32)>, Duration> {
        let Some(line) = self
            .lines
            .iter_mut()
            .find(|line| line.case.refused.id == id)
        else {
            return Ok(None);
        };
        let since = now.saturating_duration_since(line.last);
        if since < QUIET {
            return Err(QUIET - since);
        }
        let new = line.case.refused.times - line.logged;
        line.logged = line.case.refused.times;
        Ok((new > 0).then(|| (line.case.clone(), new)))
    }

    pub fn get(&self, id: u64) -> Option<&Case> {
        let mut lines = self.lines.iter();
        lines
            .find(|line| line.case.refused.id == id)
            .map(|line| &line.case)
    }

    /// Those that the owner has a use for, the newest first.
    pub fn list(&self) -> Vec<Refused> {
        let mut list: Vec<Refused> = self
            .lines
            .iter()
            .map(|line| line.case.refused.clone())
            .collect();
        list.sort_by(|a, b| b.last.cmp(&a.last).then(b.id.cmp(&a.id)));
        list
    }

    /// The other things that this program was refused lately.
    pub fn also(&self, id: u64, now: Instant) -> Vec<String> {
        let Some(case) = self.get(id) else {
            return Vec::new();
        };
        let mut things: Vec<String> = Vec::new();
        for line in self.lines.iter().rev() {
            let other = &line.case;
            let thing = &other.refused.thing;
            if other.program == case.program
                && other.refused.why == Why::NotListed
                && *thing != case.refused.thing
                && !things.contains(thing)
                && now.saturating_duration_since(line.last) < LATELY
            {
                things.push(thing.clone());
            }
        }
        things
    }
}

pub fn wanted(hook: Hook) -> Wanted {
    match hook {
        Hook::Delete | Hook::DeleteFolder => Wanted::Delete,
        Hook::Create | Hook::CreateFolder | Hook::CreateLink | Hook::CreateOther => Wanted::Make,
        Hook::Change | Hook::Rename | Hook::Link => Wanted::Change,
        Hook::Connect => Wanted::Reach,
        Hook::Open | Hook::LoadCode | Hook::Control | Hook::StartControlled => Wanted::Open,
    }
}

/// Who wanted it, who has started that one, and what for: for the two sentences of the balloon.
pub fn people(chain: &Chain) -> (String, String, String) {
    let first = chain.first();
    let who = who(&first.kind, first.people());
    let asker = chain.asker();
    if asker.key() == first.key() || chain.typed() {
        // A build script comes before what has started it.
        let (starter, started) = match first.kind {
            Kind::BuildScript { .. } => starter(&chain.programs[1..]),
            _ => Default::default(),
        };
        return (who, starter, started);
    }
    let starter = asker.key();
    let started = below(chain, starter);
    let started = if started == first.name {
        String::new()
    } else {
        started
    };
    (who, above_name(chain, starter), clean(&started, 60))
}

/// The same for a program that has ended. The kernel has written down its name and its file, and `still` is the nearest one above it that is
/// there. Many build scripts take less time than a look into `/proc`.
pub fn people_without(
    name: &str,
    file: Option<&Path>,
    still: Option<&Chain>,
) -> (String, String, String) {
    let (kind, name) = match file {
        Some(file) => doma_who::kind_of_file(name, file),
        None => (Kind::Other, name.to_owned()),
    };
    let (starter, started) = still
        .map(|chain| starter(&chain.programs))
        .unwrap_or_default();
    (who(&kind, kind.people(&name)), starter, started)
}

/// A name alone doesn't say what `shop` is.
fn who(kind: &Kind, people: String) -> String {
    match kind {
        Kind::BuildScript { project, .. } if !project.is_empty() => {
            clean(&format!("A build script of the project {project}"), 60)
        }
        _ => clean(&people, 60),
    }
}

/// The outermost of these that people know, and what it has started.
fn starter(programs: &[doma_who::Program]) -> (String, String) {
    let is_somebody = |one: &doma_who::Program| is_somebody(&one.kind, &one.name);
    let Some(at) = programs.iter().rposition(is_somebody) else {
        return Default::default();
    };
    let mut below = programs[..at].iter().rev();
    let started = below.find(|one| !matches!(one.kind, Kind::Shell { .. }));
    let started = started.map(|one| one.name.as_str()).unwrap_or_default();
    let one = &programs[at];
    (who(&one.kind, one.people()), clean(started, 60))
}

/// Whether people know it as something that starts others, and not as a shell or a part of the desktop.
fn is_somebody(kind: &Kind, name: &str) -> bool {
    !matches!(
        kind,
        Kind::Terminal | Kind::KeepsShells | Kind::Shell { .. } | Kind::Doma
    ) && !name.starts_with("doma-")
        && name != "systemd"
}

fn above_name(chain: &Chain, key: Key) -> String {
    let one = chain.programs.iter().find(|one| one.key() == key);
    one.map(|one| who(&one.kind, one.people()))
        .unwrap_or_default()
}

/// What this one in a chain has started: `cargo`. Shells in between say nothing.
fn below(chain: &Chain, key: Key) -> String {
    let Some(at) = chain.programs.iter().position(|one| one.key() == key) else {
        return String::new();
    };
    let below = chain.programs[1.min(at)..at].iter().rev();
    let mut below = below.filter(|one| !matches!(one.kind, Kind::Shell { .. }));
    let one = below.next();
    one.map(|one| one.name.clone()).unwrap_or_default()
}

/// Whoever could have it for a while: the one who wants it, and then those that have started it. Never what everything comes from, because
/// then it would be for everybody.
pub fn above(chain: &Chain) -> Vec<(Key, String)> {
    let asker = chain.asker().key();
    let of_a_session = |name: &str| {
        name.starts_with("doma-") || name == "doma" || name == "systemd" || name == "greetd"
    };
    let is_somebody = |one: &&doma_who::Program| {
        !matches!(one.kind, Kind::Terminal) && !of_a_session(&one.name) && one.user != 0
    };
    let all: Vec<&doma_who::Program> = chain.programs.iter().take_while(is_somebody).collect();
    // Explorer and others start programs, too, and then that one is who wants it.
    let from = all.iter().position(|one| one.key() == asker);
    let from = from.unwrap_or(all.len().saturating_sub(1));
    all.into_iter()
        .skip(from)
        .map(|one| {
            let name = match one.kind {
                Kind::Shell { interactive: true } => TAB.into(),
                _ => clean(&one.people(), 60),
            };
            (one.key(), name)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_who::Reader;
    use doma_who::fake::{self, Made};

    fn case(program: &str, thing: &str, who: i32) -> Case {
        Case {
            program: program.into(),
            who: (who, 1),
            is_loud: true,
            refused: Refused {
                thing: thing.into(),
                ..Refused::default()
            },
            ..Case::default()
        }
    }

    #[test]
    fn many_refusals_are_one() {
        let mut refusals = Refusals::default();
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let first = refusals.add(case("cat", "ssh-keys", 7), at(0));
        assert!(first.is_new && first.balloon);
        assert_eq!(refusals.again((8, 1), "ssh-keys", Sort::File, at(1)), None);
        let second = refusals
            .again((7, 1), "ssh-keys", Sort::File, at(1))
            .unwrap();
        assert_eq!(
            (second.id, second.is_new, second.is_second, second.balloon),
            (first.id, false, true, false)
        );
        for _ in 0..498 {
            assert!(!refusals.add(case("cat", "ssh-keys", 9), at(2)).is_second);
        }
        assert_eq!(refusals.list()[0].times, 500);
        // Another thing a moment later is another line, and no balloon.
        let other = refusals.add(case("cat", "firefox", 9), at(3));
        assert!(other.is_new && !other.balloon);
        assert!(
            refusals.add(case("rg", "firefox", 10), at(3)).balloon,
            "this is somebody else"
        );
        assert_eq!(refusals.also(first.id, at(4)), ["firefox"]);
        assert_eq!(refusals.list().len(), 3);
        // The log has the first one already.
        assert_eq!(
            refusals.quiet(first.id, at(5)).unwrap_err(),
            Duration::from_secs(7)
        );
        assert_eq!(refusals.quiet(first.id, at(12)).unwrap().unwrap().1, 499);
        assert!(refusals.quiet(first.id, at(13)).unwrap().is_none());
        assert!(refusals.quiet(99, at(13)).unwrap().is_none());
        // It never stops trying.
        assert!(!refusals.add(case("cat", "ssh-keys", 9), at(599)).balloon);
        assert!(refusals.add(case("cat", "ssh-keys", 9), at(601)).balloon);
        // Tomorrow it is something new.
        assert!(refusals.add(case("cat", "ssh-keys", 9), at(90_000)).is_new);
        for number in 0..1000 {
            refusals.add(case(&number.to_string(), "firefox", number), at(90_001));
        }
        assert_eq!(refusals.list().len(), MOST);
    }

    #[test]
    fn a_build_script_and_whoever_has_started_it() {
        let folder = tempfile::tempdir().unwrap();
        let mut all = fake::claude(4000);
        let made = |pid, parent, file, words, folder| Made {
            pid,
            parent,
            file,
            words,
            folder,
            ..Made::default()
        };
        let shop = "/home/sam/Projects/shop";
        let script = "/home/sam/Projects/shop/target/debug/build/ring-1/build-script-build";
        let words = [script];
        all.extend([
            made(
                4001,
                fake::CLAUDE + 1,
                "/nix/store/r-rust/bin/cargo",
                &["cargo", "build"][..],
                shop,
            ),
            made(
                4002,
                4001,
                script,
                &words[..],
                "/home/sam/.cargo/registry/src/ring",
            ),
            made(
                4003,
                4002,
                "/nix/store/c-coreutils/bin/cat",
                &["cat", "id"][..],
                shop,
            ),
            made(
                4004,
                fake::CLAUDE + 1,
                "/nix/store/c-coreutils/bin/cat",
                &["cat", "id"][..],
                shop,
            ),
        ]);
        let reader = Reader::new(fake::proc(folder.path(), &all), vec![]);
        let chain = |pid| reader.of_pid(pid).unwrap();
        let said = |pid| people(&chain(pid));
        let of = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
        assert_eq!(
            said(4002),
            of("A build script of the project shop", "Claude Code", "cargo")
        );
        assert_eq!(
            said(4003),
            of("cat", "A build script of the project shop", "")
        );
        assert_eq!(said(4004), of("cat", "Claude Code", ""));
        let names = |pid: i32| -> Vec<String> {
            let chain = chain(pid);
            above(&chain).into_iter().map(|(_, name)| name).collect()
        };
        assert_eq!(names(4004), ["Claude Code", "This tab of Terminal"]);
        assert_eq!(
            names(4002),
            [
                "A build script of shop",
                "Cargo",
                "bash",
                "Claude Code",
                "This tab of Terminal"
            ]
        );
        // Nobody gets Terminal itself, or everything on the desktop would have it.
        assert_eq!(names(fake::SHELL), ["This tab of Terminal"]);
        assert_eq!(names(fake::SESSION), Vec::<String>::new());
    }
}
