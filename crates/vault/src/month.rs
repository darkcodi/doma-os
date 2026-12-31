//! A month with three computers that seldom see each other, wrong clocks, cuts, full disks, and a network that breaks off. **Afterwards all of
//! them have the same, and nobody misses anything that they were told is saved.**

use crate::cuts::{Computer, WORDS, two};
use crate::entry::{Entry, Stamp};
use crate::vault::Standing;
use crate::{Files, RecoveryKey, Result, Vault};
use doma_keys::{NewEntry, Secret, field};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

const DAY: u64 = 24 * 60 * 60 * 1000;
const START: u64 = 1_800_000_000_000;
/// By their seeds. On 31 December 2026, the first 200 of each kind went well.
const STORIES: std::ops::Range<u64> = 0..8;

thread_local! {
    static STORY: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// For whoever has to find out what went wrong.
fn tells(what: String) {
    STORY.with_borrow_mut(|story| story.push(what));
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        let next = self.0.wrapping_mul(6_364_136_223_846_793_005);
        self.0 = next.wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % sides
    }
}

struct One {
    computer: Computer,
    vault: Vault,
    /// Its clock is so far ahead, or behind.
    clock: i64,
}

struct Month {
    all: Vec<One>,
    there: Files,
    time: u64,
    number: u32,
    /// What somebody was told is saved, by the entry.
    saved: BTreeMap<String, Vec<String>>,
    deleted: BTreeSet<String>,
    /// All that the owner has written down.
    papers: Vec<RecoveryKey>,
    /// So many sets were sent.
    sets: usize,
}

fn login(title: &str, password: &str, at: Stamp) -> Entry {
    let mut entry = Entry::new("login", at.clone());
    entry.set("title", Some(title), at.clone());
    entry.set("password", Some(password), at);
    entry
}

fn the_file() -> Vec<NewEntry> {
    let one = |number: u32| {
        let title = format!("Import {number}");
        NewEntry::login(&title, "", "sam", Secret::new(format!("file {number}")))
            .with(field::FROM, &format!("1password:v/{number}"))
    };
    (0..3).map(one).collect()
}

impl Month {
    fn now(&self, at: usize) -> u64 {
        self.time.saturating_add_signed(self.all[at].clock)
    }

    /// One change on one computer. `Ok(false)`: there was nothing to do.
    fn changes(&mut self, at: usize, dice: &mut Dice) -> Result<bool> {
        let now = self.now(at);
        self.number += 1;
        let number = self.number;
        let one = &mut self.all[at];
        let some: Vec<(String, bool, usize)> = one
            .vault
            .entries()
            .filter(|(_, entry)| !entry.is_erased())
            .map(|(name, entry)| {
                let values = entry.earlier("password").len();
                (name.to_owned(), entry.deleted().is_some(), values)
            })
            .collect();
        let what = dice.roll(12);
        if what < 3 || some.is_empty() {
            let password = format!("new {number}");
            tells(format!("{at} adds {number}"));
            let entry = login(&format!("Site {number}"), &password, one.vault.stamp(now));
            let name = one.vault.add(entry)?;
            self.saved.insert(name, vec![password]);
            return Ok(true);
        }
        if what == 3 {
            tells(format!("{at} imports"));
            one.vault.import(&the_file(), now)?;
            return Ok(true);
        }
        let (name, is_deleted, values) = &some[dice.roll(some.len() as u64) as usize];
        match (what, is_deleted) {
            (4..=8, false) if *values < 5 => {
                let password = format!("changed {number}");
                tells(format!("{at} changes {name}: {number}"));
                one.vault.change(name, now, |entry, at| {
                    entry.set("password", Some(&password), at);
                })?;
                self.saved.entry(name.clone()).or_default().push(password);
            }
            (9, false) => {
                tells(format!("{at} deletes {name}"));
                self.deleted.insert(name.clone());
                one.vault.change(name, now, |entry, at| entry.delete(at))?;
            }
            (_, true) => {
                tells(format!("{at} brings {name} back"));
                one.vault
                    .change(name, now, |entry, at| entry.bring_back(at))?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// `breaks`: 1 before it has got there, 2 before this computer hears that it has.
    fn exchanges(&mut self, at: usize, breaks: u64) -> Result<()> {
        let now = self.now(at);
        let vault = &mut self.all[at].vault;
        vault.take_in(&self.there, now)?;
        if let Some(files) = vault.to_send(&self.there, now)?
            && breaks != 1
        {
            self.there = files.clone();
            self.sets += 1;
            if breaks != 2 {
                vault.sent(&files)?;
            }
        }
        Ok(())
    }

    fn does_something(&mut self, at: usize, dice: &mut Dice) -> Result<()> {
        match dice.roll(9) {
            0..=4 => self.changes(at, dice).map(drop),
            5..=7 => {
                let breaks = dice.roll(6);
                tells(format!("{at} exchanges, {breaks}"));
                self.exchanges(at, breaks)
            }
            _ => {
                let now = self.now(at);
                tells(format!("{at} gets a new paper"));
                let paper = RecoveryKey::generate();
                let changed = self.all[at].vault.change_words(&paper, now);
                self.papers.push(paper);
                changed
            }
        }
    }

    fn restarts(&mut self, at: usize) {
        let again = self.all[at].computer.begin();
        self.all[at].vault = again;
    }

    fn goes_on(&mut self, dice: &mut Dice) {
        let at = dice.roll(self.all.len() as u64) as usize;
        self.time += dice.roll(2 * DAY);
        match dice.roll(20) {
            0 => {
                tells(format!("{at} restarts"));
                self.restarts(at);
            }
            kind @ 1..=4 => {
                let files = dice.roll(14) as u32;
                let is_cut = kind < 3;
                let what = if is_cut { "a cut" } else { "a full disk" };
                tells(format!("{what} after {files}"));
                doma_secrets::stops::after(Some(files));
                let done = self.does_something(at, dice);
                doma_secrets::stops::after(None);
                tells(format!("  {:?}", done.err()));
                if is_cut {
                    self.restarts(at);
                }
            }
            5 => {
                let clock = [0, 0, -400, -40, 40, 400][dice.roll(6) as usize];
                tells(format!("the clock of {at} is {clock} days off"));
                self.all[at].clock = clock * DAY as i64;
            }
            _ => self.does_something(at, dice).unwrap(),
        }
    }

    /// All of them look, again and again, until nobody has anything to say.
    fn comes_to_rest(&mut self) {
        for _ in 0..12 {
            let before = self.sets;
            for at in 0..self.all.len() {
                self.exchanges(at, 0).unwrap();
            }
            if self.sets == before {
                return;
            }
        }
        panic!("they send in turns");
    }

    /// The owner reads the questions, and types the words where nothing else helps.
    fn owner_helps(&mut self) {
        for at in 0..self.all.len() {
            self.exchanges(at, 0).unwrap();
            let now = self.now(at);
            let vault = &mut self.all[at].vault;
            for asking in vault.asking().unwrap() {
                tells(format!(
                    "{at} lets in {}: {:?}",
                    asking.computer, asking.reason
                ));
                if let Err(why) = vault.allow(&asking, now) {
                    tells(format!("  {why}"));
                }
            }
            if vault.standing == Standing::Outside {
                let there = self.there.clone();
                let mut papers = self.papers.iter();
                let paper = papers.find(|paper| crate::Set::open(&there, paper).is_ok());
                tells(format!("{at} types the words"));
                vault.enter(Some(paper.unwrap()), &there, now).unwrap();
            }
            self.exchanges(at, 0).unwrap();
        }
    }

    fn ends(&mut self, strangers: bool) {
        for at in 0..self.all.len() {
            self.restarts(at);
        }
        self.comes_to_rest();
        if strangers {
            // Whoever isn't with the others says so: with a question there, or with its own words.
            let is_alone = |one: &One| !one.vault.is_together().unwrap();
            let is_said = |one: &One| {
                let vault = &one.vault;
                vault.standing == Standing::Outside || !vault.asking().unwrap().is_empty()
            };
            assert!(!self.all.iter().any(is_alone) || self.all.iter().any(is_said));
            for _ in 0..3 {
                self.owner_helps();
                self.comes_to_rest();
            }
        }
        let first: BTreeMap<&str, &Entry> = self.all[0].vault.entries().collect();
        for one in &self.all {
            let name = one.vault.computer();
            assert_eq!(one.vault.unreadable(), 0, "{name}");
            assert!(one.vault.is_together().unwrap(), "{name}");
            let own: BTreeMap<&str, &Entry> = one.vault.entries().collect();
            assert_eq!(first, own, "{name}");
        }
        for (name, values) in &self.saved {
            // Two that were the same thing are one, and that one has it.
            let mut name = name.as_str();
            while let Some(next) = self.all[0].vault.get(name).and_then(Entry::became) {
                name = next;
            }
            let entry = first.get(name).unwrap_or_else(|| panic!("{name} is gone"));
            let now = entry.get("password");
            let earlier = entry.earlier("password").iter();
            let has: Vec<&str> = now
                .into_iter()
                .chain(earlier.filter_map(|value| value.text.as_deref()))
                .collect();
            for value in values {
                assert!(
                    has.contains(&value.as_str()),
                    "{name} lost {value}: {has:?}"
                );
            }
            assert!(entry.deleted().is_none() || self.deleted.contains(name));
        }
        let imported = |entry: &&&Entry| entry.get(field::FROM).is_some();
        let imported = first.values().filter(imported);
        let imported = imported.filter(|entry| entry.deleted().is_none());
        let from: Vec<_> = imported.map(|entry| entry.get(field::FROM)).collect();
        let once: BTreeSet<_> = from.iter().collect();
        assert_eq!(from.len(), once.len(), "{from:?}");
    }
}

/// `strangers`: the tower has come in, and nobody has heard of it.
fn story(seed: u64, strangers: bool) {
    let dir = tempfile::tempdir().unwrap();
    let (pc, laptop, there) = two(dir.path());
    let tower = Computer::new(dir.path(), "tower");
    let mut vault = tower.begin();
    vault.enter(Some(&WORDS), &there, START).unwrap();
    let there = vault.to_send(&there, START).unwrap().unwrap();
    vault.sent(&there).unwrap();
    drop(vault);
    let one = |computer: Computer| One {
        vault: computer.begin(),
        computer,
        clock: 0,
    };
    let mut month = Month {
        // Half of the strangers have nobody between them who knows both.
        all: match strangers && seed % 2 == 1 {
            true => vec![one(pc), one(tower)],
            false => vec![one(pc), one(laptop), one(tower)],
        },
        there,
        time: START,
        number: 0,
        saved: BTreeMap::new(),
        deleted: BTreeSet::new(),
        papers: vec![RecoveryKey::parse(&WORDS.words()).unwrap()],
        sets: 0,
    };
    for at in (0..month.all.len() - 1).filter(|_| !strangers) {
        month.exchanges(at, 0).unwrap();
    }
    let mut dice = Dice(seed);
    STORY.set(vec![format!("story {seed}")]);
    for _ in 0..40 {
        month.goes_on(&mut dice);
    }
    month.ends(strangers);
}

/// Each thread takes some of the stories.
fn tell_all(strangers: bool) {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |why| {
        STORY.with_borrow(|story| println!("{}", story.join("\n")));
        before(why);
    }));
    std::thread::scope(|scope| {
        for first in 0..8 {
            scope.spawn(move || {
                let some = STORIES.skip(first).step_by(8);
                some.for_each(|seed| story(seed, strangers));
            });
        }
    });
}

#[test]
fn a_month_of_three_computers_loses_nothing() {
    tell_all(false);
}

/// One of them doesn't trust another one that trusts it, or neither does, each with a paper of its own. **They come to rest all the same,** and once
/// the owner has answered, all of them have everything.
#[test]
fn a_month_of_computers_that_dont_know_each_other_ends_quietly() {
    tell_all(true);
}
